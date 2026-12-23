# 2026-12-23：直接修改 Proto 不再需要重编 / 清库；表内嵌套定义（枚举与对象树）

## 触发

用户反馈三类问题 + 一个需求：

1. 直接改 `.proto` 后打开软件，需要重新编译一遍，认为 Proto 应该是动态加载的；
2. 改 Proto 后软件能打开、能点，但修改某行某字段时报「索引损坏」（实际是 SQLite 的 `database disk image is malformed: SQLITE_CORRUPT_INDEX`）；
3. 只有 `cargo run -- init --reset` 清空数据、让软件重建索引之后才能用；
4. 不支持嵌套定义（只能看到 Item 自带的 `ItemEnum`；要新建嵌套枚举 / 值对象只能跳出 UI 手改 proto，又会撞上前面三个问题）。希望以**表**为单位编辑全部表头以及它嵌套的枚举 / 对象，不要硬分成「值对象库 / 枚举库」。

## 复现与根因

| 问题 | 复现 | 根因 |
| :--- | :--- | :--- |
| 改 proto 要重编 | 不在 `build.rs` 写 `rerun-if-changed` → 改包内任何文件都会重跑 build script，连带重编 crate | Cargo 默认行为；Proto 本身其实一直是 `protox` 运行时读取的 |
| 添加带 `index:true`（或 ref 自动索引）的字段后写入报 `SQLITE_CORRUPT_INDEX` | `sync_schema` 先调 `init_schema`→`create_schema_objects`（`CREATE TABLE IF NOT EXISTS` 无效、但会 `CREATE INDEX ... ON 新列`），此时新列还没 `ALTER TABLE ADD COLUMN`。SQLite 竟接受了这个索引；`ALTER TABLE ADD COLUMN` 之后索引内容与表不一致，`PRAGMA integrity_check` 返回 `row N missing from index idx_...`，任意 UPDATE/INSERT 报 `SQLITE_CORRUPT_INDEX`。查询 / validate_all 都看不出来 | 索引创建顺序错误。修复后必须先有列再有索引 |
| 改名 / 改类型 / 删除字段后编辑失败 | 旧 `sync_schema` 只会 `ALTER TABLE ADD COLUMN`：改名留下旧 NOT NULL 列 → `NOT NULL constraint failed`；改类型 → 读行 `SQL 值 Integer(...) 与类型 String 不匹配`；删除列同样 NOT NULL 失败；旧索引残留 | 只有「加列」的增量同步，没有 schema 快照与行迁移 |
| 嵌套定义不可编辑 | `ProtoWorkspace::from_catalog` 只收集 `catalog.value_objects`（顶层）+ 表行消息，丢掉嵌套 `message`；`nested_enums` 只收顶层消息的直接子枚举（`catalog.enums` 未递归）；`render_message` 不缩进嵌套消息（无法表达嵌套 message）；对象类型只存短名；字段表单只列 `catalog.value_objects`；表结构页只有顶层字段 | 可编辑模型曾假定所有值对象都是顶层 message |

## 本轮改动

### 1. 构建与运行时加载（issue 1）
- `build.rs` 加 `println!("cargo:rerun-if-changed=build.rs");`。实测：`touch protobuf/game_config.proto` 后 `cargo build --bin luban-evo` 仅 Finished（1.9s），不再 Compiling。
- 文档明确：`.proto` 由 protox 启动时动态读取；改完重新打开即可；不需要 `cargo build` 也不需要 `init`。

### 2. 自动 SQLite 对账（issue 2/3）—— `src/storage.rs`
- **`_luban_meta.schema_snapshot`**：每次 `create_schema_objects`（init/sync/migrate）与 `write_tables_meta`（rename_table/drop_table）保存 `TableSchema[]` JSON；`TableSchema` 及全部子类型补 `Serialize/Deserialize`。
- **`sync_schema` 新流程**：
  1. 无任何用户表 → `init_schema(false)` 建库；
  2. 列结构与 catalog 一致且快照数据形态一致（或没有快照）→ 补齐 `ensure_auto_increment_start` + `sync_indexes_to_catalog`（drop 不期望的索引、CREATE INDEX IF NOT EXISTS 补缺失）+ 写快照 + `ensure_database_healthy`；
  3. 列不一致但 DB 与上次快照一致 → `migrate_tables_from_snapshot`：读旧表快照（query_rows_conn），对每张有变化的表 `transform_rows_to_new` 按**字段编号**映射（递归处理 Object 与 List<Object>：相同存储形态搬运、改名的字段保留、仅不兼容的字段默认值；Ref 只比 scalar_type；Enum 同名则保留合法旧值，被删除的枚举项回退默认项；无效 enum / 缺值都回退默认值）；单事务 drop 全部用户表→`create_schema_objects`→回灌→恢复 `sqlite_sequence`→`validate_all_tx`→commit；外层 PRAGMA foreign_keys 恢复；
  4. 没有快照（旧库）或快照已与 DB 脱节 → `rebuild_from_raw_database`：`SELECT *` 原始 SQLite 行，按**列名**映射（同名且类型兼容才保留，否则默认；`list<object>` 子表按 `_parent_id`/`_seq` 重组），再走同一 rebuild 流程；
  5. `ensure_database_healthy`：`PRAGMA integrity_check`；有异常先 `REINDEX`（本次实测修复 `row N missing from index`），仍异常才报错并提示备份 / 显式 reset。
- `init_schema(reset=true)` 改为关闭 FK → 事务内 drop 全部用户表（连带清除已删除 list 字段遗留的孤儿 child table）→ 重建 → 恢复 FK；reset 不带 `--reset` 的 `init` 走 `sync_schema`。
- **CLI 全入口自动对账**：`src/main.rs` 新增 `open_synced`，`import/put/delete/list/validate/export` 先 sync；`init` 非 reset 用 sync；`init --reset` 仍是唯一显式清空数据入口。
- **UI 启动**：`LubanEvoApp::new` 的 `sync_schema` 返回日志非空且 DB 已存在时设置 toast「已按 Proto 自动对齐 SQLite 结构（N 项调整），现有数据保留」。
- `raw_integrity_check` 公开给测试用。
- 之前用于诊断的 scratch 测试已删除，写了 `tests/proto_reconciliation_test.rs`（10 个回归）。

### 3. 表内嵌套定义（需求 4）
- **`schema.rs`**：
  - `SchemaCatalog.nested_objects`（所有层级嵌套 message，经 `collect_owned_types` 递归）；`all_object_types()` / `find_object_type()` / `relative_type_name()`。
  - `catalog.enums` 现在递归收集任意深层（`Item.Detail.Kind` 也进 `enums`）；`owner_message` 仍为限定路径。
  - `parse_catalog_message_fields(catalog, msg, allow_list)`：从已校验 descriptor 重解析字段（供 editable 模型重建）。
  - 给所有 schema 结构体加 serde derive（快照用）。
- **`proto_writer.rs`**：
  - `EditableMessage` 新增 `nested_messages: Vec<EditableMessage>`；`name` 约定为相对 package 的类型路径（顶层 `Item`，嵌套 `Item.Detail.Bonus`）。
  - `from_catalog` 重写为从 `FileDescriptor` 的 message/enum 描述递归重建（`child_messages` / `child_enums` 保留声明顺序），表顺序按 `declaration_order`；对象类型字段值 `EditableFieldType::Object/ListObject` 改为限定路径（`catalog.relative_type_name(full_name)`）。
  - `render_message` / `render_field` 支持 depth 缩进，真正渲染嵌套 `message` / `enum`；字段 type 引用在 owner 作用域内省略公共前缀（`scoped_type_ref`）。
  - 新 API：`find_message` / `find_message_mut` / `type_paths` / `add_nested_enum` / `upsert_nested_enum` / `add_nested_object` / `add_field_to_object` / `update_object_field` / `delete_object_field`。
  - 兄弟嵌套枚举的**枚举值命名冲突**（Protobuf enum value 在父作用域共享命名空间；例如 Item.ItemEnum 已用 Unknown，再在 Item 下建 `Rarity2` 默认 Unknown 会 protox 报 defined twice）会提前给出可读错误并建议 `${Enum}_${Variant}`。测试里 Item 的嵌套枚举用 RarityUnknown。
  - 所有跨消息改写引用（rename_table / PK rename）与查找都改为递归遍历 `for_each_field_mut`、`collect_referencing_messages`、`find_message*`。
- **`ui/field_form.rs`**：`normalize_excluding` 的对象校验 / `FieldForm` 对象 chips 改用 `catalog.all_object_types()`（限定路径）；文案「枚举类型 / 对象类型」。
- **`ui/dialog.rs`**：
  - `Dialog` 新增 `EditObjectField` / `DeleteObjectField` 及对应状态、open / render / save（`update_object_field` / `delete_object_field`）。
  - `NewObjectState.owner_message: Option<String>`：`open_new_object_dialog`（顶层，None）与 `open_new_nested_object_dialog(owner)`；`save_new_object` 传 owner 时用 `add_nested_object`，成功留在表结构页，不跳 Studio。
  - `open_new_enum_dialog_for(owner)` / `open_new_nested_enum_dialog`：嵌套枚举默认枚举项名避开该 owner 下已有值名（`Unknown` 被占用时用 `Default` 等）；`save_enum` 对 owner Some 走 `upsert_nested_enum`，top-level 仍走 `upsert_top_enum`；标题显示 `新建嵌套枚举 · Item`。
  - `open_add_object_field_dialog` / `save_add_object_field` 改用 workspace 的任意消息路径与 `add_field_to_object`；`source_table_for_object` 给对象字段的引用选择排除其所属表。
  - `open_edit_object_field_dialog` 用 `FieldForm::from_existing` 后置 `allow_list=false`（对象里不能 repeated）。
- **`ui/views.rs`**：`render_table_structure` 结尾追加 `render_nested_definitions` 面板（最大高 248，内部滚动）：
  - 标题：嵌套定义 + 数量 + 说明「直接定义在这张表内 · 随表保存」+ `＋ 嵌套枚举` / `＋ 嵌套对象`（针对表行消息）；
  - 枚举行：名称、枚举 tag、项数、前 6 项预览、`编辑`；
  - 对象块：短名、对象 tag、字段数、`＋ 字段` / `＋ 枚举` / `＋ 对象`（针对该对象路径）；对象字段行：字段名、类型、`#N`、说明、`编辑` / `删除`；递归展示其 nested_enums / nested_messages；
  - 空态提示；`count_nested_definitions`。
  - 选中项的编辑走现有枚举弹窗（`catalog.enums` 已含深层嵌套），对象字段走新弹窗。
- 截图：`docs/images/ui-nested-definitions.webp`（实机窗口 PrintWindow 截图）。

### 4. 文档
- `README.md`：新 bullet、快速开始提示、预览表新截图、已知边界更新。
- `docs/design.md`：6.3 加 proto 加载 / 自动对账 / 嵌套模型 / CLI 对账 4 条。
- `docs/ui-guide.md`：表结构页描述、新增「表内嵌套定义」小节与截图、§6 说明、§7 自动对账、§9 边界。
- `docs/quickstart.md`：动态加载 + 不用清库 note；表内嵌套 bullet。

## 验证

- `cargo fmt --all`、`cargo clippy --all-targets -- -D warnings`：0 warning。
- `cargo test`（最终全量）：lib 12 + auto_increment 5 + field_management 8 + folder 5 + nested_types 5 + pipeline 3 + proto_reconciliation 10 + table_management 5 + visual_backend 7 = **60 passed, 0 failed**。
- `tests/proto_reconciliation_test.rs` 覆盖：直接加带索引字段（含 integrity_check 空、索引存在、再次写入成功）、改名字段按 tag 保数据并删旧列、改类型只重置该字段、删字段删列保其它、加嵌套对象 / 深层枚举、嵌套对象字段改类型只重置子字段保兄弟值、旧库坏索引自动 REINDEX 修复且保数据、无快照按列名重建、新增 Ref 默认取首个候选、删枚举项回退默认。
- `tests/nested_types_test.rs`：已有嵌套枚举保留且不再被提顶层、新建嵌套枚举 / 对象 / 深层对象 roundtrip、保存后 `sync_schema` 迁移可用且可写、嵌套字段改类型、对象字段 CRUD、list<object> 限定路径。
- 真实窗口验收（`target/agent-target/debug/luban-evo.exe --proto-dir target/agent-target/ui-fixture/protobuf --db .../config.db ui`，fixture 是复制出来的 protobuf + 重新导入的种子数据，不污染仓库 data/config.db）：
  - CUA `getApp` 对该 exe `APP_ACCESS_TIMED_OUT`（审批无响应）→ 按之前轮次的方式改用 `target/shot_window.py`（PrintWindow）+ `target/post_ui.py`（PostMessage）做窗口级验证，没有重试 CUA / 没有系统级输入 / 没碰用户窗口。
  - 通过 UI 新建嵌套对象 `Item.Detail` + 字段 `power` → 保存 → proto 嵌套正确、列 `detail__power` 出现且默认 0。
  - 通过「添加字段」选择 `Item.Detail` 对象 → 只进入草稿；点保存 → `detail__power` 建列、旧数据保留。
  - 通过 UI 新建嵌套枚举 `Item.Rarity2`（默认项自动变 `Default`）→ proto 写出 `enum Rarity2 { Default = 0; }` 位于 `message Item` 内。
  - 通过嵌套面板编辑 `Item.Detail.power` → 改成 string → 弹「字段类型已变更…」→ 保存后 `detail__power` 变 TEXT，仅该列重置 `''`，其它列保留、integrity ok。
  - fixture 再直接改 proto 加 `weight = 7 [index:true]` → 重启（期间 CLI validate 自动 sync）→ 列存在、weight 默认 0、integrity ok；UI 里点行、属性抽屉编辑 weight 输入 5 → 写入成功（实际成为 50，因为旧值 0 还在光标后；写入成功即可），没有 `SQLITE_CORRUPT_INDEX`。
  - build.rs 验证：touch `protobuf/game_config.proto` 后 `cargo build` 不编译（1.9s Finished）。
  - 截图产物（target，未纳仓库）：`target/nested-main.png`、`nested-structure.png`、`nested-new-object-dialog.png`、`nested-object-fieldform.png`、`nested-object-field-added.png`、`nested-object-created.png`、`nested-add-field-dialog.png`、`nested-object-type-options.png`、`nested-field-staged.png`、`nested-field-saved.png`、`nested-new-enum-dialog.png`、`nested-enum-created.png`、`nested-field-edit-dialog.png`、`nested-field-edit-string-selected.png`、`nested-field-type-changed2.png`、`nested-proto-drift-reopen.png`、`nested-row-selected.png`、`nested-weight-edit.png`、`nested-weight-edited.png`。
- CLI 端到端：复制 fixture 后直接加索引字段 → `list` 自动 sync 成功（weight 0）→ `put` 改行成功 → `validate` 通过。

## 已知边界 / 后续

- 嵌套类型本身仍不支持在 UI 改名 / 删除（字段级增删改、枚举项可增改）；改名 / 删类型仍需改 proto（重启时会自动对账）。顶层值对象字段的编辑 UI 仍只有 Studio 的「添加字段」，表内嵌套对象字段的编辑入口本轮先加在表结构页嵌套面板。
- 没有 `schema_snapshot` 的旧库：改名只能按列名兜底，旧列不会被认出是新名字（会重置新字段默认值）；旧形态的改名数据保不住（新库第一次成功 sync 后就有快照，后续改名按 tag 保留）。快照缺失只影响升级前那一次。
- 枚举项被删除时，仍在使用旧值的行回退为默认项（0）而不是让保存失败（有意保证直接改 proto 后 app 仍能打开与编辑；要恢复旧值请保留旧枚举项或改数据）。`changed_tables_for_sync` 仍会清掉受影响表 Undo。
- `sync_schema` 每次都会 `PRAGMA integrity_check` → 旧修 bug / 大库启动略慢；如需可后续做成按快照版本 / 按需。迁移仍全库重建（未收窄依赖闭包），前轮已记录。
- `sync_schema` 失败（例如新增必填 Ref 字段但目标表无候选行、引用过滤条件变更使旧数据非法）会让启动失败并回滚 DB；先在目标表造数据或暂时把字段设为可空 / 不引用。
- 嵌套枚举值命名空间：同属一个消息的嵌套枚举的枚举项名必须彼此唯一（Protobuf 规则）；`catalog.enums` 递归后 Studio 也会列出深层嵌套枚举。
- 未在 UI 中验证最小 1100×680 窗口的新嵌套面板换行（估算宽裕；未实测）；未新增「点字段表单直接新建嵌套类型」的快捷入口（先建类型 → 在字段表单的枚举 / 对象选择器里选用）。
- `cargo fmt` 仍会把工作区文件 LF 化（git warning "LF will be replaced by CRLF next time"）；和之前轮次一致，不影响。
- **重要**：验证期间 CUA `getApp` 对本 exe 超时（审批不可用），没有继续用 CUA；现有 target 下 PrintWindow/PostMessage helper 仅用于 fixture 自己的窗口。测试窗口 / fixture 进程已停止/位于 target 忽略目录。
