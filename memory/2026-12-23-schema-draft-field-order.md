# 2026-12-23：表结构草稿显式保存 + 字段拖放 / ↑↓ 排序

## 用户诉求

「目前的表结构还不支持我调整每个字段之间的顺序，我希望能够添加这样一个功能：每当用户调整完表结构之后，必须选择保存才能真正保存，不要在调整的过程中默认自动保存。」

## 交互语义

- 表结构页现在是一个**显式保存的草稿编辑器**：字段重排、编辑、删除、添加全部只修改内存草稿，不写 proto / SQLite。
- 顶部新增 `未保存` 标记（仅在草稿与已保存底稿不同的时候出现）、`重置`、`保存`：
  - `保存`：无改动时禁用；把整个草稿一次写入 proto 并执行一次 `RebuildTable` 迁移；成功清空未保存标记并 toast；失败保留草稿、在页面上方与状态栏显示错误。
  - `重置`：恢复最近已保存结构。
  - `返回数据`：不保存草稿，但也不清草稿。只要字段结构没有被其他入口改变，再次进入同一表的表结构页还能继续编辑同一份草稿。
- 草稿只存在当前 App 会话的 `schema_drafts: BTreeMap<表名, TableSchemaDraft>` 中，退出后不保留。
- 表数据页标题行的 `＋ 添加字段` 仍保留原有「保存字段即提交」的立即入口，不走草稿；表结构页内所有入口都必须再点页面右上角 `保存`。
- 字段弹窗在草稿模式（表结构页）确认按钮叫 `确定`（不是「保存字段」），避免误以为已经落盘；删除字段确认框文案改成「从表结构草稿中移除 ...」+「保存表结构后该列及其数据将被删除」+`移除`。

## 字段排序

- 每行字段卡可整行拖动：`on_drag(SchemaFieldDragPayload)` + `SchemaFieldDragPreview` 显示浮动字段名；`on_drag_move` 根据指针在目标行的上半 / 下半给出 `SchemaFieldDrop { insert_at }`，行顶部 / 底部显示蓝色插入线；`on_drop` 调 `LubanEvoApp::finish_schema_field_drag`。
- 每行额外有 `↑` / `↓` 小按钮（边界禁用），等价于拖放。
- `TableSchemaDraft::move_field(from, insert_at)` 中 `insert_at` 定义为「移除源字段前在 fields 中的插入位置（0..=len）」；`target = if insert_at > from { insert_at - 1 } else { insert_at }`；`target == from` 为 no-op。↑ 传 `idx - 1`；↓ 传 `idx + 2`（因为移除自身后索引要减一）。单元测试覆盖前移、后移、移到末尾、无操作与越界。
- UI 左侧 `顺序` 徽标现在显示**当前展示位置**（`idx+1`），字段名旁额外显示 `#N`（Protobuf 字段标签）。重排 / 改名不改 `number`；新增字段 `number = 草稿当前最大 number + 1`。
- **重要底层修复**：`prost-reflect` 的 `MessageDescriptor::fields()` 是按字段编号排序，不保留 `.proto` 声明顺序。把 `schema.rs::parse_message_fields` 改为按 `descriptor_proto().field`（原始 `DescriptorProto` 字段声明顺序）构建 `FieldDescriptor` 再解析，否则重排保存后下一次 `SchemaCatalog::load` 会把字段顺序还原成编号顺序。改完后 `SchemaCatalog.tables[].fields` 顺序等于 `.proto` 声明顺序，数据网格列顺序和重启后的表结构页顺序都跟随保存的顺序；`ProtoWorkspace::from_catalog` 重建也保留此顺序。

## 草稿模型与状态同步

- 新增 `src/ui/schema_editor.rs`：
  - `TableSchemaDraft { original_fields, fields, error }`，`from_workspace(&ProtoWorkspace, table_name)` 从行消息复制；`is_dirty()` = `fields != original_fields`（`EditableField` / `EditableFieldType` 本次新增 `PartialEq, Eq` derive）。
  - `reset`, `field_index`, `next_field_number`, `move_field`。
  - `SchemaFieldDragPayload`, `SchemaFieldDrop`, `SchemaFieldDragPreview`（Render）。
  - `sync_schema_drafts`：`after_schema_changed` 里调用；遍历已有 drafts：底稿（original_fields）仍等于 workspace 当前字段 → 保留草稿；否则用最新 workspace 重建（保存成功后会回到 fresh 底稿，脏标志清除；表被删除则丢弃）。保存失败 workspace 回滚到原字段，草稿保留未保存状态。
  - `ensure_schema_draft(table_name)`：首次打开/渲染时创建；底稿一致则不清已有草稿。
  - `open_table_structure`：设 `view = MainView::Schema`、active_table、ensure 草稿、清弹窗/菜单/搜索/拖放状态。表页 `表结构` 按钮和侧栏右键 `表结构…` 都改走它。
  - `save_schema_draft`：克隆 workspace → `replace_table_fields(table_name, draft.fields)` → `persist_workspace_with_migration(candidate, WorkspaceDbMigration::RebuildTable{table_name})`。成功/失败处理如上。
  - `discard_schema_draft`, `reorder_schema_draft_field`, `finish_schema_field_drag`。
- `LubanEvoApp` 新字段 `schema_drafts: BTreeMap<String, TableSchemaDraft>`、`schema_field_drop: Option<SchemaFieldDrop>`。
- `render_table_structure`（views.rs）完全改读草稿字段（`EditableField`，类型名由 `describe_editable_type` 渲染）而不是 `TableSchema.fields` 快照；字段数 / 主键名也取草稿。`ensure_schema_draft` 每次渲染兜底检查。
- 草稿模式下弹窗的数据来源改为草稿：
  - `AddFieldState` / `EditFieldState` / `DeleteFieldState` 新字段 `draft_mode: bool`（`view == MainView::Schema`）。
  - `open_add_field_dialog` 草稿模式编号取 `draft.next_field_number()`；`open_edit_field_dialog` / `open_delete_field_dialog` 草稿模式按草稿字段取 `EditableField` / 类型标签。
  - `save_add_field` / `save_edit_field` / `confirm_delete_field` 草稿模式只改 `schema_drafts[table].fields`，检查重名（编辑排除自身），成功后清 dialog、清拖放、无持久化；错误写回 form/dialog.error；非草稿路径继续原来的立即持久化实现。

## `ProtoWorkspace::replace_table_fields`

- 新方法，一次提交完整行消息字段（表结构页 `保存` 使用）：`validate_fields_basic` → 校验必须且只能有一个 primary_key、主键必须保留原 `number` / `auto_increment` / 存储类型（`editable_field_storage_type_eq`）→ 禁止非主键 auto_increment → 主键改名时更新所有 `Ref` / `ListRef` 的 `target_field` → `self.messages[msg_idx].fields = new_fields`。
- 允许：保留主键的前提下其他字段改名 / 类型 / 选项 / 删除 / 新增 / 任意重排；字段 tag 不变；旧字段匹配由 DB 迁移层按 number 完成。
- 测试 `replacing_fields_rejects_primary_key_loss_type_change_and_duplicates` 验证删主键 / 改主键类型 / 重名守卫且失败不改 workspace。
- 测试 `staged_field_reorder_rename_delete_and_add_are_committed_as_one_draft` 一次草稿混合：顺序 `[id,description,name,kind,quality]` → `[id,detail(改名),name,kind,stackable(新#6)]` 且删除 quality；校验保存后 catalog 顺序为声明顺序、numbers 保持 `[1,3,2,4,6]`，迁移数据保留且新列默认 false、旧列名字对应值保留。

## 真实窗口验证（`target/draft-ui` 独立沙盒，`target/agent-target/debug/luban-evo.exe`）

- 表结构页显示顺序徽标、`#N`、`↑` `↓` 按钮、`返回数据` / `＋ 添加字段` / `重置` / `保存`；无改动时保存/重置禁用。初始 schema 为原始 5 字段。
- 点 `↑` 交换 name/description 后出现 `未保存`，`保存` 亮起，SHA256 确认 `game_config.proto` 字节完全未变。点 `重置` 恢复原顺序（Save 禁用）。再次 `↑` 后再保存：proto 中 Item 字段顺序变为 `id, description, name, kind, quality`；SQLite `PRAGMA table_info(ItemTable)` 列顺序同样变化；CLI validate 全库通过；5 行数据不变；toast「已保存 ItemTable 的表结构」，未保存消失。
- 拖拽 quality 到第一行：拖动中显示浮动 `quality` 与第 1 行顶部蓝线，松开后 draft 顺序变为 `[quality,id,description,name,kind]`，文件仍未变。重置验证了草稿丢弃。
- 编辑 description → `desc2`：弹窗确认按钮为 `确定`，确认后文件 hash 未变、页面显示 `未保存`；再点保存后 proto 改名，DB 迁移成功，数据保留。`render_delete_field_dialog` 的 draft 文案、按钮 `移除` 正确；删除 `name` 只改草稿，文件未变。
- 通过表结构页 `＋ 添加字段` 新增 `weight`（int32）：草稿显示 `weight #6` 在第 5 顺序，文件未变；再保存后 proto / SQLite 增加 `int32 weight = 6`，旧字段数据保留，新列全为 0。期间误点坐标确认纯属脚本问题，不是 UI bug。
- 失败路径：草稿删除被 ToolTable 引用过滤条件依赖的 `kind` 后点保存：全库 schema 校验失败，页面顶部红条显示 `新 Schema 校验未通过，未修改任何 .proto 文件: ToolTable.item_id 的过滤条件 'kind = Tool' 引用了目标表 ItemTable 中不存在的字段 'kind'`，状态栏红色错误；工作区文件仍为已保存状态、CLI validate 通过；草稿保留 `未保存`，点 `重置` 可恢复。验证了失败后草稿/错误不丢且不会半保存。

## 测试与验证

- `cargo fmt --all`；`cargo check --all-targets --target-dir target\agent-target` 无警告；`cargo test --target-dir target\agent-target` 全部通过：
  - lib 单测 6（原 4 + schema_editor 2）
  - auto_increment_start 4
  - field_management 8（原 6 + 2）
  - pipeline 3
  - table_management 5
  - visual_backend 5
  - 合计 **31 个**。
- 文档：`docs/ui-guide.md` 3.4 重写为「草稿与显式保存」「调整字段顺序」「修改字段」「删除字段」「添加字段」，3.5 / 5.3 / 7 / 9 同步；`docs/design.md`、`docs/quickstart.md`、`README.md` 更新；更新 `docs/images/ui-table-structure.webp`，新增 `docs/images/ui-schema-field-drag.webp`（拖拽时浮动字段名 + 蓝线截图）。

## 边界 / 后续

- 草稿仅当前 App 会话；退出不保留。多个表的草稿可并存于 map，但某一表的外部 schema 修改会重置该表的未保存草稿（`sync_schema_drafts` 按底稿变化判断），当前没有离开前确认弹窗。
- 表结构页的 `保存` 一次重建目标表（`RebuildTable`，内部仍是先旧库所有表快照 → 全表单事务重建 / 回灌 → 全库校验 → 外层 proto/db 备份回滚）；纯重排也走同一路径，数据保留但会用一次事务。
- 用户原有 `protobuf/game_config.proto` 与 `protobuf/tables.proto`（BuffType / order / ToolTable 移动等）仍未改动、未 stage、未提交。
- 本次提交应为 `feat: add staged table structure editing and field reordering`（以实际 git log 为准）；构建/验证仍使用 `target/agent-target`，不要覆盖用户可能正在运行的 `target/debug` 进程。
