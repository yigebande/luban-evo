# 2026-12-22 续：表结构页 / 字段编辑与删除、枚举弹窗光圈修复、对象与枚举序号标号

## 用户本轮诉求

1. 新建 / 编辑枚举弹窗里，最上面和最下面输入框的蓝色焦点光圈会被滚动容器裁掉一部分。
2. 之前找不到编辑表头的入口。希望每张配置表有一个**独立的表结构展示页**，只在这里编辑表头；用户应能**修改、删除**表的表头（顶层字段）。用户还提到“每次修改表头，那第 1 列就会被置为默认的 0 值”——本次按“不应破坏第 1 列数据”的 bug 来修复：迁移保留主键列，只有变更存储类型的那个字段重置为新类型默认值。
3. 在“对象与枚举库”点击对象 / 枚举时，给字段 / 枚举项加“序号标号”。

> 接手时用户未提交改动：`protobuf/game_config.proto` 新增 `BuffType` 枚举与 `Buff.buff_type`；`protobuf/tables.proto` 五张表都加了 `order`，`ToolTable` 移到 `核心/道具`。这些是用户改动，本轮没有回滚、没有 stage / commit 它们。
>
> 用户还开着一个 `target\debug\luban-evo.exe ui`（PID 4760，无 --proto-dir，使用真实工作区）。本轮所有构建 / 测试改用 `--target-dir target\agent-target`，UI 验证用独立沙盒，未打断用户正在使用的窗口。

## 修复 1：枚举弹窗焦点光圈

- 根因：`render_enum_dialog` 中 `enum-form-list` 同时有 `max_h` + `overflow_y_scroll()`，滚动容器裁剪了首尾行输入框超出内容边界的蓝色 outline / glow。即使实际行数未触发滚动，`overflow_y_scroll` 也会裁剪。
- 修复：给列表加 `p_2()`（8px 四向内边距），`max_h` 300→316，注释说明滚动容器会裁剪溢出绘制。新截图实测第一行与最后一行聚焦时蓝圈完整。

## 修复 2：对象与枚举库序号标号

- `views.rs` 新增 `schema_ordinal_badge(index, palette)`：24×22、近白底、细边、Consolas 小数字。
- `schema_field_tree(field, ordinal, depth, p)`：每层字段树在 header 最前显示 `ordinal`（本地 1..N）；顶层调用 `enumerate`，嵌套对象 / 列表对象的子字段递归时也按本地序号从 1 开始；当前种子数据恰好与 proto field.number 一致。
- 枚举详情变体列表每行加 `idx+1` 徽标，右侧仍显示枚举数值，两者含义不同。
- 截图确认 Reward 的 item_id/count 显示 1/2；Quality 左侧 1..6、右侧 0..5。

## 功能 3：独立表结构页

### MainView 与入口

- `MainView` 增加 `Schema`（仍 `Copy`）；`views::render_main` 分发 `render_table_structure`。
- 表页标题行新增 `表结构` 按钮（`table-structure`，outline），点击后 `view=Schema` 并关闭编辑 / 弹层 / 菜单。
- 右键菜单新增 `表结构…`（`ctx-table-structure`）：先 `activate_table` 再设 `view=Schema`；菜单 y 轴 clamp 从 252 调到 286 以容纳新菜单项。
- 顶栏面包屑 `Table | Schema` 分支：Schema 时末尾追加 `表结构`。
- Schema 视图保留侧栏 active 高亮；属性抽屉条件 `view==Table && inspector_open` 仍不会显示。

### 页面内容（`views::render_table_structure`）

- 顶部：表名（Consolas）+ `表结构` 徽标 + `行结构 · 列表字段` 徽标；表说明；右侧 `返回数据`（回 Table 并 reload_table）与 `＋ 添加字段`（复用 open_add_field_dialog，保存后仍在 Schema 页）。
- 元信息：`N 个字段 · M 行 · 主键 X`。
- 列头 `编号 / 字段 / 操作`；字段卡片：`schema_ordinal_badge(field.number)`（真实 proto tag）、字段名/类型（Consolas）、说明、`PK / PK·自增 / 索引 / c / s / c,s` 标记、`编辑` 与 `删除`（PK 的删除按钮显示 `主键` 并禁用）。
- 每张表都有至少 PK，无空列表分支（无 active_table 时返回空态）。

### 编辑字段 UI

- 新增 `Dialog::EditField(EditFieldState{table_name,field_name,form,error})` 与 `Dialog::DeleteField(DeleteFieldState{table_name,field_name,type_label,row_count,error})`；`render_dialog` 新增两个分支。
- `FieldForm` 增加 `original: Option<EditableField>` 与 `from_existing(window,cx,field,catalog,palette,source_table)`：
  - 用 `FieldDraft::from_editable` 预填 name/desc 输入框，设置 allow_pk=false、allow_list=true。
  - 渲染类型选择条时若原字段是主键，`type_locked=true`：所有类型 chip `.disabled(true)` 且不挂 on_click（避免改 PK 类型）。
  - `to_editable`：编辑原 PK 时要求 type_choice==Scalar 且 scalar 等于原类型，调用 to_editable_for_scope(true,..) 后强制恢复原 number / primary_key / auto_increment；编辑非 PK 时用 scope(false, allow_list)，只保留原 number。
  - `changes_storage_type()`：比较当前 draft 与 original 的存储类型（Scalar/Enum/Ref 的 scalar/table/field/Object/各 List 形态；忽略 target filter、desc、export、index），用于在编辑弹窗显示 `改变类型会重置该列数据` 的必要安全提示（用户要求小字精简，但这是改类型会改写该列数据的必要告知）。
- `open_edit_field_dialog`：从 workspace.table_field 取 EditableField，clone catalog/palette，创建 form Entity，设置 dialog。
- `render_edit_field_dialog`：标题 `编辑字段 · 表.字段`，子标题空；body = FieldForm + 可选改类型提示 + 错误 + 取消 / 保存字段（860 宽，可容纳类型 chips）。
- `save_edit_field`：读 form.to_editable → clone workspace → update_table_field → `persist_workspace_with_migration(WorkspaceDbMigration::RebuildTable{table_name})`；成功关弹窗、toast `已更新字段 表.字段` 或 `已将字段 old 重命名为 new`；错误同时写入 dialog.error 和 form.error 并保留弹窗。
- `render_delete_field_dialog`：520 宽；警告 `删除字段 表.字段（类型）及其数据，无法撤销。`、当前行数、若 PK 则 `主键字段不可删除` + 禁用确认；错误红字；按钮 `取消` / `删除字段`（danger）。
- `confirm_delete_field`：workspace.delete_table_field → persist_with_migration(RebuildTable)；成功 toast `已删除字段 表.字段`；失败保留弹窗。

## 功能 4：字段修改 / 删除的后端

### ProtoWorkspace（proto_writer.rs）

- `table_field(table_name, field_name) -> Option<EditableField>`：按表的 row_message_name 找行消息，返回字段 clone（编辑弹窗预填数据）。
- `update_table_field(table_name, old_field_name, updated) -> Result<()>`：
  - 字段名合法性、表/行消息/旧字段存在性；
  - 强制 `updated.number = old.number`；禁止修改 `primary_key` / `auto_increment`；PK 字段类型不可改（`editable_field_storage_type_eq` 比较存储类型，过滤条件变更允许）；
  - 同消息内非自身的重名校验；将 updated 替换进 fields 后 `validate_fields_basic(...,allow_list=true)`；
  - 若字段名变化，遍历所有消息的所有字段：Ref/ListRef 里 target_table==table_name 且 target_field==old_name → 改为新名称（重命名 PK 时使所有外键 / 列表引用与目标列一致）。
- `delete_table_field(table_name, field_name)`：禁止删除主键（`主键字段不可删除`）；从其行消息移除该顶层字段；validate_fields_basic。引用过滤表达式若引用被删字段，后续 protoc + SchemaCatalog 校验会失败并回滚（未自动改写 filter；已在文档写明）。
- 新增 helper `editable_field_storage_type_eq`。

### SQLite 迁移（storage.rs）

- 先做了一次未改变行为的重构：把 `init_schema` 中建表/子表/索引/写 `_luban_meta` 的主体提取为 `fn create_schema_objects(conn: &Connection, catalog: &SchemaCatalog) -> Result<Vec<String>>`，`init_schema` 仍负责事务、可选 reset、drop + 调用 helper；`tx` 以 Deref 传给 helper。
- 新 `ConfigDb::migrate_table_schema(&mut self, old_catalog, new_catalog, changed_table) -> Result<Vec<String>>`：
  1. 按旧 Schema 对每张表调用 `query_rows_conn(&self.conn, table, None, None)` 得到完整 JSON 数据快照（含 repeated 列表）。
  2. 对 changed_table 的每个新字段，找 old_table 中同 `number` 且 `same_field_storage_shape` 的旧字段；不兼容 / 新字段用 `default_json_for_kind(new_catalog, kind, label)` 生成默认值：数值 0、float 0.0、Bool false、String ""、Bytes []、Enum 编号 0 项名、List []、Object 递归、Ref 用 `query_ref_candidates` 第一个合法候选（无则报明确错误）。
  3. `transform_rows_for_changed_schema`：按字段编号匹配旧字段；存储形态兼容（Scalar 相同/Enum 同 proto 名/Ref 同 scalar,target_table,target_field/Object 同名/List 对应项相同）时保留旧值并按新字段名写 key；不兼容时用 defaults 里的值；被删字段自动丢弃；其他字段（包括主键）原样保留。
  4. 关闭 `PRAGMA foreign_keys=OFF`，在一个 `Transaction` 内：按旧 catalog 逆序 DROP 所有旧子表与主表 → `create_schema_objects(&tx,new_catalog)` → 按 new_catalog 拓扑顺序对所有表逐行 `upsert_row_tx` 回灌（子表由 JSON list 自动重建）→ `validate_all_tx(&tx,new_catalog)`（含 foreign_key_check、手动 ref/filter/enum 校验）→ commit。
  5. 无论成功失败执行 `PRAGMA foreign_keys = ON`；结果与恢复 PRAGMA 错误合并返回。任何回滚后旧表仍在。新增 `foreign_keys_enabled()` 便于测试。
- 注意：`validate_all_tx` 的 foreign_key_check 在 FK=OFF 事务内也会运行；外部保存流程另有 proto/DB 文件备份兜底。
- DDL 中主键 / auto、外键、repeated 子表、索引全部由新 Schema 重新生成。

### WorkspaceDbMigration（app.rs）

- 增 `RebuildTable { table_name }` 分支：`db.migrate_table_schema(&old_catalog,&new_catalog,table_name)` 带 context 失败信息 + `validate_all(new_catalog)`，仍由 `persist_workspace_with_migration` 进行 `.proto` / DB 文件备份恢复与 undo 清空、after_schema_changed 刷新。

## 测试

- 新增 `tests/field_management_test.rs`（6 个）：
  1. 非主键字段改名：data 保留、字段编号 / 新 desc 正确、reopen 后校验通过。
  2. 主键字段 `ItemTable.id → item_id`：update_table_field 同步 Reward ref target_field；迁移后主列改名、值不变、TaskTable.rewards 子表数据保留、ToolTable/TaskTable 反查仍命中。
  3. 改类型：`BuffTable.duration: int32 → string`；id/name/description/bonus_value/buff_type 保留，仅 duration 变成 ""（验证主键第 1 列不变 0）。
  4. 删除字段：`TaskTable.rewards`（ListObject）删除并移除子表，再删除 `TaskTable.description`；id/name/condition 保留，ActivityTable 行不变；删除 PK 报错。
  5. 字段守卫：改名冲突、PK 改类型、PK 改 auto 标记、删 PK、删不存在字段均报错。
  6. 失败迁移回滚：把 ToolTable.item_id 的过滤条件从未改存储类型的 `kind = Tool` 改为 `kind = Material`（新 Schema 可编译），旧数据不满足新过滤 → migrate 返回过滤错误；之后旧 catalog `validate_all` 仍过、行数 2、`foreign_keys_enabled()==true`。
- 旧 `tests/table_management_test.rs::schema_loads_display_order_without_changing_field_resolution` 因用户已为 tables.proto 设置 order，原先断言 TaskTable.display_order==None 失败；改成若 Some(order) 则 order>=0，不再依赖用户是否显式写 order。
- `cargo test --target-dir target\agent-target` 全通过：**23 个**（单元 4 + field_management 6 + pipeline 3 + table_management 5 + visual_backend 5）。
- `cargo fmt --all`、`cargo check --all-targets` 无 warning。

## 真实窗口验证（全部在 `target/field-ui` 独立沙盒）

- 独立构建 `target/agent-target/debug/luban-evo.exe`（用户正在用的 `target/debug/luban-evo.exe` 被运行中进程锁定；未中断用户进程）。
- 新 UI 启动：表页标题行出现 `表结构` 按钮；点击后进入独立表结构页（表名 + 面包屑 + 字段编号 / 名称 / 类型 / 说明 / PK / 索引 / 导出端 / 编辑 / 删除）。
- 通过 UI 编辑 `ItemTable.description` 改名 `detail`：保存后页面与状态栏 toast 更新，CLI validate 通过，CLI list 确认 5 行 description 值迁到 detail、id/name/kind/quality 全部保留。
- 通过 UI 删除 `ItemTable.detail`：确认框 → 删除后表结构 4 字段、CLI validate 通过、ItemTable 5 行 id/name/kind/quality 保留；其他表引用正常。
- 通过 UI 编辑 `BuffTable.duration` int32 → string：类型选择条点击 string → 保存；CLI list 确认 duration 都为 ""，id 3001/3002 与其他字段原值保留，validate 通过（与自动化测试一致）。
- 右键菜单新增 `表结构…` 且菜单内容完整显示；三处布局与旧截图一致。
- 新建枚举弹窗：点 `+ 添加枚举项` 到 4 行，分别点第一行 Unknown 与最后一行输入框，两处焦点蓝圈均完整显示（p_2 padding 生效）。
- 对象 Reward：item_id / count 左侧 1、2 徽标；Quality 详情左侧 1..6，右侧数值 0..5；新截图已替换 `docs/images/ui-studio.webp`，新增 `ui-table-structure.webp`，并刷新 `ui-table / ui-context-menu / ui-drag` 截图。
- 文档：`docs/ui-guide.md` 增加 3.4 表结构页、字段编辑 / 删除 / 迁移与边界说明、序号标号；README / quickstart / design 同步；新 memory 追加索引。

## 关键经验与边界

- 用户真实 app 进程运行中会锁 `target\debug\luban-evo.exe`，`cargo test` 默认 target 会链接失败 `failed to remove file ... luban-evo.exe`（exit 5）；不要杀用户 app，改用 `--target-dir target\agent-target` 构建测试，UI 验证可用该目录的 exe + 独立沙盒。
- `MainView` 加 `Schema` 后所有 match 必须同步；`app.rs` 顶栏只用 `Table | Schema` 共用分支，Studio 分支独立。
- 改表头字段类型时重置“被改字段”而不是主键列：`transform_rows_for_changed_schema` 按 field.number 与存储形态决定保留/默认值。UI 的 FieldForm 要显式锁定原 PK 的 type choice，并在 to_editable 里恢复原 PK/auto 身份；后端 update_table_field 再校验一次。
- 重命名主键必须同步 `Ref/ListRef.target_field`（update_table_field 遍历所有 messages）；SQLite 靠快照全库重建来更新所有外键列名，不能只用 ALTER RENAME COLUMN 局部处理（还有子表 _parent_id 等）。
- 重建时所有表都要先 DROP 再建；`old_catalog.tables` 逆序 drop 子表+主表，防止 old fields 的 child 残留。外键 PRAGMA OFF 在事务外设置；结束必须恢复 ON，并用 `foreign_keys_enabled` 测试确认。
- 删除或改名被引用过滤表达式使用的字段当前不会自动改 filter 文本；新 Schema 的过滤解析会报错并回滚，文档列为边界，后续如需要可做 AST 重写。
- PK / auto_increment 身份与字段编号本轮不可编辑；若未来需要更换主键/字段编号，必须设计跨表外键与子表 _parent_id 的协调迁移。
- 所有表格结构变更仍会清空行级 undo；弹窗/表单新边界沿用原来的 stack 安全（轻量 Button，未增加重型 gpui_component::Button）。
