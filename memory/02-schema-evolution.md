# 02 · Schema 演进、原子保存与表/目录管理

> 职责：说明“改 Schema 后如何不丢数据”“哪些结构操作已支持”“失败时靠什么回滚”。表结构页面的交互见 [03-schema-editing-ui.md](./03-schema-editing-ui.md)。

## 可编辑模型与真源

`src/proto_writer.rs::ProtoWorkspace` 是 `.proto` 的内存可编辑镜像：保存表、嵌套消息/枚举、字段声明顺序、对象限定路径及目录元数据。`from_catalog` 从 descriptor 递归重建，保留嵌套定义和声明顺序；`render_game_config_proto` / `render_tables_proto` 将模型写回文本，`validate_and_save` 先在暂存目录编译并校验，再原子替换真实 proto。

编辑模型区分三个不同概念：

- `catalog.tables` 的拓扑顺序服务于建表与依赖解析。
- `tables_in_display_order()` / `ProtoWorkspace::table_names_in_display_order()` 只按 `TableMeta.order`（缺省接声明序号）服务侧栏展示。
- 行消息字段顺序是 `.proto` 的声明顺序，决定网格与结构页列顺序；Protobuf `#N` 字段编号才是跨 Schema 变更的数据身份。

## 直接修改 Proto 后的自动对账

`.proto` 是运行时数据，不需要重编 Rust。UI 启动和 `init`（非 reset）/ `import` / `put` / `delete` / `list` / `validate` / `export` 等 CLI 入口都会先 `sync_schema`。最终流程如下：

1. **空库**：直接按当前 Schema 建表、索引、子表与元数据。
2. **结构未变**：补齐缺失索引、清理不再期望的索引，应用自增起点设置，写入最新 `schema_snapshot`，再检查数据库健康。
3. **Schema 与上次快照不同且数据库仍与快照一致**：按**字段编号**迁移。改名但存储形态兼容的字段保留数据；值对象与 `list<object>` 递归处理；仅存储形态不兼容的字段取新类型默认值；已不存在的字段丢弃；仍在使用但已删除的枚举项回退到新的 0 号默认项；新增必填引用取首个合法候选，无候选则失败。整个过程在一个重建事务内完成并做全库校验。
4. **没有快照或快照已与旧库脱节**：走原始 SQLite 兜底，按列名、类型兼容性搬运可识别数据，`repeated` 子表按 `_parent_id` / `_seq` 重组，再汇入同一个重建流程。
5. **健康检查**：`PRAGMA integrity_check` 异常时先 `REINDEX` 修复旧版遗留的损坏索引；修复后仍异常才报错。

`_luban_meta.schema_snapshot` 是增量判断基线。重建会按旧行序回填并保留旧 `sqlite_sequence` 兼容值；稀疏空洞不是业务数据，迁移后真实行的相对顺序不变，内部位置重新连续编号。事务结束会恢复 `PRAGMA foreign_keys = ON`。只有显式 `init --reset` 会清空数据；普通启动/命令不会。

典型约束：旧库没有快照时，升级前已经发生的字段改名只能按列名识别，可能把新列初始化为默认值；首次成功同步后会建立快照。新增必填引用列而目标表无合法候选、或引用条件变化使旧数据非法时，同步失败并回滚，应用会阻止带病写入。

## 已支持的结构操作

### 配置表

- **重命名** `rename_table`：校验合法 Protobuf 类型名并拒绝表、消息、顶层枚举冲突；同步改包装消息以及所有 `Ref` / `ListRef.target_table`（递归到值对象与嵌套对象）。SQLite 单事务重命名主表、所有 repeated 子表、显式索引和元数据，并验证反查与数据仍可用。只改表标识，不改行结构名、列表字段名或字段名。
- **删除** `delete_table`：仍被任何表/对象/列表字段引用时拒绝；只剩一张表时拒绝。确认后同时删除 proto 包装与行结构、SQLite 主表/子表/索引/元数据及对应标签。
- **移动与排序** `move_table`：拖入目录或插到目标表前后；结果归一化为目录路径和从 0 开始的 `TableMeta.order`，允许 order 出现空洞但后续移动可重排连续值。纯元数据操作，不迁移行、不清行撤销。
- **表说明** 通过 `update_table_meta` 写 `TableMeta.desc`；最终界面在表页面包屑右侧原位编辑，不再有独立“表设置”弹窗。

### 目录

- `luban_evo.proto` 的 `FolderMeta { repeated string paths }` 经 file-level extension `50002` 写入 `tables.proto` 的 `option (luban_evo.folders)`；`SchemaCatalog` 将显式路径与所有表目录的祖先链取并集，空目录因此可持久化。
- `create_folder(parent, name)` 支持多级名并自动补齐祖先；`rename_folder` 只改末段并 rebase 子目录与所有表的目录前缀；`delete_folder` 删除整棵目录记录，但把其中所有层级的表移到被删目录的上一级（顶层则根级），从不删表或改行顺序。
- 目录名拒绝空、`.`、`..`、控制字符；反斜杠归一为 `/`。冲突/非法操作在修改前失败。

### 表字段

- 顶层字段可新增、改名、改类型/选项、删除和重排；`update_table_field` / `delete_table_field` 供立即提交入口使用，`replace_table_fields` 供表结构草稿整批提交。
- 字段编号是迁移身份：新增字段取当前最大编号 + 1；重排、改名不改 `#N`。主键不可删除；主键/自增身份与存储类型受保护，字段编号不可编辑。主键改名会递归更新所有引用的 `target_field`。
- `migrate_table_schema` 先按旧 Schema 取完整数据快照，再按字段编号与存储形态转换：改名保留值；只有被改存储类型的字段重置为新类型默认值，其他列（尤其主键）保留；删除字段丢弃对应列；最后在事务中按新 Schema 重建并校验。
- 删除或改名被其他表引用过滤条件使用的字段时，不会自动重写过滤字符串；新 Schema 的编译/校验会报出依赖路径并回滚，用户需先改引用条件。

### 枚举、值对象与嵌套类型

- Schema 递归收集任意层级的嵌套枚举/对象；对象类型以相对 package 的限定路径标识，例如 `Item.Detail.Bonus`。可编辑模型保留嵌套消息与枚举的声明顺序，并在所属作用域内选择最短合法类型名。
- `ProtoWorkspace` 支持 `add_nested_enum` / `upsert_nested_enum`、`add_nested_object`、`add_field_to_object` / `update_object_field` / `delete_object_field`；对象内还可继续嵌套。字段 CRUD 会触发对账/迁移，只重置被改类型的子字段，兄弟字段保留。
- 同一消息的兄弟嵌套枚举共享枚举值命名空间，默认项名要避开已占用值名（例如已有 `Unknown` 时用 `Default`），冲突会提前给出可读错误。
- `delete_enum` 可删除未使用的顶层或嵌套枚举；`delete_value_object` 只删除未使用的顶层值对象。`type_references` 递归检查全部字段并返回 `Message.field` 路径；仍被引用时直接拒绝，proto 不变。

## 原子保存与回滚边界

结构保存统一经过 UI `persist_workspace_with_migration`：

1. 备份 `game_config.proto`、`tables.proto`（需要迁移时还包括 SQLite 文件字节）。
2. 在候选 `ProtoWorkspace` 上 `validate_and_save`；失败不触碰真实文件。
3. 根据 `WorkspaceDbMigration` 执行：`None`（纯元数据）、`Sync`（建表/新增未使用枚举等对账）、`RenameTable`、`DropTable` 或 `RebuildTable`。
4. 执行 `validate_all`，成功才更新活动 catalog/workspace 并清理相关缓存；任一步失败则恢复两份 proto 与数据库字节、重新打开数据库并恢复旧状态。

元数据快路径只改 proto 与内存元数据，不重载整表行。结构操作对撤销和草稿的影响遵循“只清实际受影响范围”：元数据不清理；结构差异只影响真正变化的表及使用被改枚举/对象的表；失败时保留草稿并显示错误。

## 当前边界

- 类型本身（顶层/嵌套枚举、值对象、嵌套对象）不能在 UI 中改名；嵌套对象整类型暂无删除入口。可直接改 `.proto` 后重启，由自动对账收口。
- 主键的字段编号、类型、自增身份不可在 UI 修改；这些变更会影响所有外键与子表结构，当前有意不开放。
- 自动对账与字段保存仍以整库重建/全库校验换取简单可靠；会保留数据与序列，但大库耗时后续可再优化。
- 自动对账发生的枚举项删除/类型不兼容会有默认值回退，这是保证直接改 proto 后仍可打开与编辑的有意取舍。

## 验证索引

`tests/proto_reconciliation_test.rs`（直接改 proto 的加列/改名/改类型/删除/嵌套/坏索引/旧库兜底）、`tests/nested_types_test.rs`、`tests/field_management_test.rs`、`tests/table_management_test.rs`、`tests/folder_management_test.rs`、`tests/type_deletion_test.rs`。
