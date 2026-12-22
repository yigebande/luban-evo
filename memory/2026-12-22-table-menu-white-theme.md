# 2026-12-22：配置表右键菜单 / 重命名 / 删除 / 拖放，默认白色主题与字体、文案精简

## 用户诉求

- 表目前不支持重命名、删除、拖动等操作；希望把**右键菜单栏**做出来。
- 默认色调改为**白色**（用户喜欢白色）。
- 字体参考 Codex / Antigravity 的「内置中文字体」，使用无衬线中文字体；英文代码用 Consolas，其他照旧。
- 界面里的小字说明太多，希望把详细解释写进**使用说明**，选项与弹窗只保留必要短文案，做得更高级。

> 接手时 `protobuf/game_config.proto` 有用户未提交改动（删注释、折行，语义未变）。本轮未修改、未 stage、未提交该文件；提交时只 add 以下本轮涉及的文件。

## 字体调研结论（2026-12-22）

- **Codex Desktop** 的共享 UI 默认字体栈是 `-apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif`，**不内置中文字体**；macOS 系统回退 PingFang SC，Windows 回退 Microsoft YaHei 等。openai/codex#21511 的讨论与 workaround 也印证这一点（如 mac 显式选 Noto Sans CJK SC / PingFang SC）。
- **Antigravity** 默认 UI 字体是 **Google Sans**（设置里可切 System UI / Inter / Google Sans；官方 changelog 提到默认 Onyx 主题 + Google Sans 字体）。Google Sans 主要覆盖拉丁字母，中文仍由系统 sans-serif 回退，不是单独内置的中文字体。本地 `AppData\Local\Programs\antigravity\resources\app.asar` 的 CSS 也只见 `'Google Sans','Roboto',...sans-serif`。
- 本机装有 `Noto Sans SC`（`C:\Windows\Fonts\NotoSansSC-VF.ttf` / Noto Sans SC OTF 等）。因此选用 **Noto Sans SC** 作为界面正文（无衬线中文，观感接近现代编辑器），**Consolas** 用于英文代码、表名、字段名、类型、数字；字段说明等 schema 数据保持 UI 字体。
- 引入 `components::UI_FONT` / `components::CODE_FONT` 常量，替换几乎全部硬编码字体族；GPUI 主题 `font_family` / `mono_font_family` 也同步。

## 默认白色主题

- `palette(false)` 调成纯白画布 + 近白侧栏：`bg/panel/topbar #ffffff`、`sidebar #fafafa`、`header #f7f7f8`、`row_alt #fcfcfd`、`hover #f4f4f5`、`border #e8e8eb`、`text #18181b`、`accent #2563eb`、`selected #ebf3ff` 等；`export_colors(Both)` 浅色底改为 `#f1f2f4`。
- `run_editor` 初始 palette/sync 与 `LubanEvoApp::new` 均改为 `dark = false`。深色调色板仍保留，顶栏右侧可临时切换（不持久化到配置）。更新了文档和截图（docs/images 全部变为白色新界面，新增 `ui-context-menu.webp`、`ui-drag.webp`）。

## 配置表管理后端

### Schema 与 ProtoWorkspace

- `protobuf/luban_evo.proto` 的 `TableMeta` 增加 `optional int32 order = 3;`（**必须 optional**：proto3 普通 int32 的 0 与未设置无法区分，`has_field_by_name` 会把显式 0 当作未设置，拖到第一位后重载会丢顺序）。
- `schema::TableSchema` 增加 `display_order: Option<i32>` 与 `declaration_order: usize`；`SchemaCatalog::tables_in_display_order()` 按 `(order.unwrap_or(i32::MAX), 声明序号)` 排序，只影响侧栏展示，不改变 `catalog.tables` 的拓扑顺序。
- `EditableTable` 增加 `order: Option<i32>`；`from_catalog` 读取、`render_tables_proto` 在 Some 时输出 `order: N`。
- `ProtoWorkspace` 新方法：
  - `table_names_in_display_order()`
  - `rename_table(old,new)`：校验合法类型名 + 与其他表 / 所有消息 / 顶层枚举无冲突；改 `tables[idx].name`；遍历所有 `messages[*].fields` 把 `Ref` / `ListRef` 的 `target_table == old` 改为 new；不改行结构名 / list_field_name。
  - `delete_table(name)`：未找到报错；只剩一张报错；扫描所有消息的 Ref/ListRef 找引用方，若有则 `仍被引用，无法删除（引用方：…）`；Object/ListObject 指向表名或行名也阻止；移除 tables 项与 `is_table_row && name == row_name` 的 message。保留其他表的 order 值（允许空洞）。
  - `move_table(table, target_folder, before_table)`：normalize 目录；检查目标表存在且在同一目标目录；用当前展示顺序 remove 被拖表，按 before_table 插入，None 则插入到目标目录最后一张之后；对比目录+顺序，未变化返回 false（不写盘）；变化则给所有表写 0..N-1 的 `order`。文件夹 `/` 归一化逻辑抽成 `normalize_table_folder`。

### SQLite 迁移（`ConfigDb`）

- `rename_table(&mut self, new_catalog, old_name, new_name) -> Result<Vec<String>>`：
  - 前置检查旧表存在、新主表/新子表名不存在；列表子表名由新 catalog 的 list_fields 推得 `old__field → new__field`。
  - 单事务内：收集旧主表及相关子表的显式索引名 → `ALTER TABLE old RENAME TO new` → 各子表 RENAME → `DROP INDEX IF EXISTS <old names>` → `catalog_index_statements(new_table)` 按新表名重建所有显式索引（主表 index 列、子表 parent 索引、ref value 索引、object 子列 index）→ `write_tables_meta(new_catalog)` → commit。
  - SQLite 现代版本的 ALTER TABLE RENAME 会自动改写其他表外键定义里的目标表名（本机 bundled SQLite 已用测试验证跨表引用、子表外键和反查都能工作）；db 事务失败 rollback，外层 persist 仍会恢复 DB 文件备份。
- `drop_table(&mut self, old_catalog, new_catalog, table_name)`：单事务先 DROP 旧 catalog 的 repeated 子表，再 DROP 主表，刷新 `_luban_meta.tables`（用 new catalog）。
- 新 helpers：`explicit_index_names`、`catalog_index_statements`、`write_tables_meta`。

### 外层原子持久化

- `app::WorkspaceDbMigration { None, Sync, RenameTable{old_name,new_name}, DropTable{table_name} }`。
- `persist_workspace(candidate, migrate_db: bool)` 保留旧签名，映射到 `Sync` / `None`；新 `persist_workspace_with_migration(candidate, migration)`：
  - 备份两份 proto（`game_config.proto` + tables_path）；非 None 迁移还备份 DB 文件字节；
  - `validate_and_save` 成功后按分支调用 `sync_schema` / `rename_table` / `drop_table`，再 `validate_all`；
  - 任一步失败：复原 proto 字节与 DB 文件（先丢弃旧 connection 再写回、重开），恢复 catalog/workspace，`after_schema_changed`，返回错误；
  - 成功：更新 catalog/workspace，清空行级 undo，刷新状态。
- `after_schema_changed` 的空表/缺失 active_table 回退改用 `tables_in_display_order().first()`；初始化 active_table 同理。
- `rename_table` 改表名后 SQLite 旧表不再存在，因此 `catalog.tables` 的拓扑顺序可能改变，默认打开表按展示顺序选。

### 后端测试（新增 `tests/table_management_test.rs`，5 个，全部通过）

1. `rename_table_updates_refs_protos_sqlite_children_and_backlinks`：TaskTable → QuestTable；校验 ListRef/Ref 同步、tables.proto 包装消息、game_config ref、SQLite 主表+`rewards` 子表数据、Activity 反查、旧表消失、重新打开 DB 与 schema 后 `validate_all`。
2. `rename_rejects_collisions_and_invalid_names_without_mutating_workspace`：重名表 / 同名行消息 / 非法标识符的错误含关键字，失败不改旧数据；同名 no-op；旧表不存在报错。
3. `delete_rejects_referenced_tables_and_removes_independent_table_atomically`：TaskTable 被 Activity 引用、ItemTable 被 Reward 值对象引用均拒绝；删叶表 ActivityTable 后 proto/DB 同步移除、校验通过、其他表行数保留、重复 delete 报错。
4. `drag_order_and_folder_are_persisted_as_table_meta_and_survive_reload`：未设置 order 时按声明顺序；move ActivityTable 到「战斗/效果」BuffTable 前 → 顺序 [Item,Tool,Activity,Buff,Task]；no-op 与插到自己前都返回 false；保存重载仍成立；`order: 2` 写入 proto；移根目录末尾 folder 为空/order 4；`update_table_meta` 不丢 order。
5. `schema_loads_display_order_without_changing_field_resolution`：order 缺省为 None、声明序号正确、对象字段仍解析。

## UI 交互实现

### 新模块 `src/ui/table_actions.rs`

- 状态：`TableContextMenu{table_name,x,y}`、`TableDropHover::{OnTable{table_name,before}, InFolder(path), RootFolder}`、拖放载荷 `TableDragPayload`、预览视图 `TableDragPreview`（label + 捕获的点击 offset；**预览外层必须按 offset+ (14,12) padding 定位**，否则会跑偏到 pointer 左下方并挡住目标）。
- `open_table_context_menu`：校验表存在；关闭 overlay/dialog/search 并清 drag_hover；按 `window.viewport_size()` clamp 菜单位置（x ≤ width-236，y ≤ height-252，最少 8px）。
- `render_table_context_menu`：绝对定位在根节点上的全屏透明 backdrop（`occlude`，鼠标左/右键按下关闭）；菜单卡 `id=table-context-menu`、白底/圆角/边框/阴影，`.on_mouse_down(Left/Right)` stop propagation；表头显示表名（Consolas）+ 行数；菜单项 `打开`、`重命名…`、`表设置…`（若目标非 active 先 activate 再打开表设置弹窗）、有目录时 `移出目录`（调 `move_table_to_folder` 到 `""`）、`复制表名`（`cx.write_to_clipboard(ClipboardItem::new_string)` + toast）、分隔线、`删除表…`。被引用 / 唯一表时菜单项禁用 + 右侧短 hint `仍被引用` / `唯一表`。`tables_referencing` 递归检查 catalog 表 fields 的引用（`table_mentions_target`）。
- `move_table_to_folder`：clone workspace → `ws.move_table` → `persist_workspace(workspace,false)`；成功 toast `已移动到 战斗/效果：ActivityTable` / `已调整 X 的顺序` / `已移出目录：X`；失败 toast `移动失败：…`（persist 已自动回滚）。
- `finish_table_drag`：取 `drag_hover` 清除；OnTable 自己则 no-op；before=true 插到目标前；after=true 时找目标所在 folder 的后一个 sibling（**排除 dragged 自身**，否则在同目录向下拖到末尾时会传入被移除的拖拽表名导致 move_table 失败）作为 before_table，None 表示追加到目录末尾；InFolder 追加目标目录末尾；RootFolder 追加根目录。再走 `move_table_to_folder`。
- `menu_item` 轻量 div 行（不占大栈），hover/disabled/danger 状态；菜单分隔线 helper。

### 侧栏拖放接线（`app.rs::render_folder_tree`）

- 所有拖拽事件使用 `on_drag(TableDragPayload, |drag, offset, _, cx| ...)`；`on_drag_move` 的 listener 是**每个元素的全局鼠标移动监听**，不是只有 hovered 才触发！**必须在 listener 开头 `if !event.bounds.contains(&event.event.position) { return; }`**，否则每个 target 都在最后一次 mouse move 覆盖 `drag_hover`，落点会变成渲染顺序最后一个元素，导致 drop 到文件夹无反应。这是本轮踩的关键坑（`on_drop` 本身会检查 hitbox.is_hovered）。
- 拖拽目标：
  - 表行：在 row `on_drag_move` 中按 pointer_y 与 bounds 中心比较得到 `OnTable{before}`；目标自己则不设置 hover。顶/底 2px 蓝色插入线（absolute child）+ 行浅蓝底高亮。
  - 文件夹行：hover 时 `InFolder(full_path)`；蓝底高亮（rounded 4）。
  - 侧栏表头 `配置表 · N 张` 那行加 `.id("sidebar-root-drop")`，作为 `RootFolder` 落点并高亮；不需要额外常驻文字。
- 只给表行绑 `on_aux_click` 并过滤 `event.is_right_click()` 打开菜单（GPUI 的 `.on_click` 只触发左键，右键必须 aux_click）。保留左键 `.on_click` 激活表。
- 文件夹 `BTreeMap` 仍按名称排序；树构建循环从 `catalog.tables` 改为 `catalog.tables_in_display_order()`。
- `dragging = cx.has_active_drag()` 控制高亮渲染：mouse up 后 active_drag 清空，即使 `drag_hover` 还有旧值也不会残留高亮；drop 后 `drag_hover=None`。
- 预览修复后截图验证：从 ActivityTable 开始下移出现预览、悬停「效果」文件夹变蓝、释放后落盘 `folder: "战斗/效果", order:3`；随后同目录拖到 BuffTable 上方变为 order2；再拖到侧栏表头回根目录，`folder` 空、order4；CLI `validate` 均通过。

### 重命名 / 删除弹窗（`dialog.rs`）

- 新增 `Dialog::RenameTable(RenameTableState{old_name,name:Entity<InputState>,error})`、`Dialog::DeleteTable(DeleteTableState{table_name,row_count,referencing_tables,error})`。
- `open_rename_table_dialog`：预填表名；**自动 focus 输入框**（`name.update(cx, |state,cx| state.focus(window,cx))`）；清 context_menu/drag_hover。
- `render_rename_table_dialog`：460 宽，标题 `重命名表`（subtitle 空，overlay_header 现在 subtitle 为空时不渲染第二行）；“表名”标签 + 全宽 Input；错误红字；取消/保存。
- `save_rename_table`：trim；同名直接关弹窗；clone workspace→rename_table→`persist_workspace_with_migration(RenameTable{old,new})`；成功若旧表是 active 则设 active=new、locate_sidebar_table(new)、reload_table，toast `已将 old 重命名为 new`；失败保留弹窗并把 err 写 `d.error`（此时 persist 已恢复旧的 catalog/active/DB）。
- `open_delete_table_dialog`：收集引用表名（排除自己、`table_mentions_target` 递归）；row_count 取 row_counts；清 context/drag。
- `render_delete_table_dialog`：480 宽，标题 `删除配置表`；警告 `删除 X 及其 N 行数据，无法撤销。`；若有引用则红底列出 `仍被引用：A、B`；确认按钮 `.danger()` + `.disabled(blocked)`（blocked = 有引用 || catalog.tables.len()<=1）。保存按钮 id `delete-table-confirm`。
- `confirm_delete_table(window,cx)`：再次检查引用列表；clone workspace→delete_table→persist_with_migration(DropTable)；成功关 dialog/context；若删的是 active，清 sort/quick_filter（含 input set_value）/selected/inspector/focus，reload_table 并用 locate_sidebar_table 定位新的 active；非 active 不抢展开状态（**只 was_active 时 locate**，否则会把所有文件夹折叠掉）。失败保留弹窗显示 err。
- `handle_key_down` 的 Esc 分支最先检查 `context_menu` 并清掉；再走 overlay/dialog/search/editing。根 `.on_key_down` 的合成按键注入在本机 CUA/PostMessage 中未触发（临时 eprintln 没收到），真实硬件键盘逻辑保留原有路径，未作为阻塞项。
- `render` 末尾 `.when_some(context_menu, |el, menu| el.child(menu))` 确保在 dialog 之上。

## 文案精简与文档

- `overlay_header` 现在 subtitle 为空时不再渲染副标题 div。
- 删除了弹窗/浮层/侧栏里的长解释：新建表长段落、表设置两行提示、重命名/表头设置副标题、新建行/添加字段/对象字段/枚举/值对象说明段、字段表单/引用条件提示、新建/添加字段等 placeholder 改为最短名词、列表/属性抽屉操作指南、Studio 顶部与底部 info_card、表格空态第二行、状态栏右侧操作教程、表格页脚操作小字等。错误、校验、引用保护、删除确认等必要反馈保留。
- 修改的 placeholder：sidebar 筛选 `筛选表 / 目录`、quick `筛选主键 / name`、search `搜索主键 ID / name`、字段 `字段名` / `说明`、新建表各短标签、目录 `目录（可选）`、新增行 `主键值`、对象/枚举 `对象名`/`枚举名`、列表输入 `输入值` 等。
- 顶栏搜索按钮从 `⌕ 搜索主键 / 名称   Ctrl K` 缩为 `⌕ 搜索  Ctrl K`。状态栏不再有右侧长操作提示，仅保留左侧状态/错误。表格 footer 简化为行数。
- 清理 `item_editor` 提示：toast `第 N 项已更新（待保存）`、只读 `只读`、候选空态 `无可用候选`、筛选显示 `target.field · filter`、副标题仅 kind_label；删除 `item_kind_is_object` 无用函数。
- 重写 `docs/ui-guide.md`（约 300 行）为完整使用说明：启动、界面地图、右键菜单/重命名/删除/拖放细节、数据编辑、Schema/导出端/引用条件、对象库、校验导出回滚、快捷键、边界、字体调研与文案原则；README、docs/quickstart.md、docs/design.md 同步；docs/images 全部换为白色版并新增右键菜单和拖拽两张图。

## 验证汇总

- `cargo fmt --all`；`cargo test` 全部通过：单元 4 + pipeline 3 + table_management 5 + visual_backend 5，共 **17 个测试**。`cargo check --all-targets` 无 warning。
- 真实 GPUI 窗口验证（全部在 `target/` 下沙盒；未写真实 `protobuf`/`data/config.db`）：
  - 默认白色启动截图：纯白画布/侧栏、Noto Sans SC 中文、Consolas 表名/字段/类型/数字，无右侧状态栏小字与表尾提示。
  - 右键 BuffTable 显示菜单（包括 `删除表… 仍被引用` 禁用态）；菜单点击 `重命名…` 后 Edit 预填 BuffTable，点击输入/Ctrl+A/文本输入 `SkillTable` → 保存。CLI `validate` 通过，`protobuf/tables.proto` message 已变 SkillTable，ToolTable 引用仍合法；UI 侧栏更新、toast 正确。
  - 右键 ActivityTable（未引用）菜单 `删除表…` 可点 → 确认弹窗 → 确认后 proto 无 ActivityTable、DB validate 剩 4 表通过；删除非 active 表保留展开、删除 active 表（在 docs 沙盒激活 ActivityTable 后删除）回退到 ItemTable 且 validate 通过。
  - 拖放三次验证：拖 ActivityTable → 「效果」文件夹（落盘 folder=战斗/效果、order=3）；同目录拖到 BuffTable 上方 reorder（Activity order2、Buff order3）；再拖到侧栏表头回根目录（folder 空、order4）；CLI validate 每次通过。拖放截图含预览框与文件夹/插入线高亮（`target/docs-drag.png`）。
  - 选中 ItemTable 第 4 行（2001）打开新的属性抽屉截图（无多余小字），Studio 截图（无 info card / 长说明）作为 docs 新图。
  - 所有 17 测试通过后再次 `cargo build`；验证程序退出，未改真实 data 与 protobuf/game_config.proto。

## 关键坑 / 后续

- **GPUI `on_drag_move` 不是 hover-only**：内部对所有 MouseMove 事件调用每个注册的 listener，必须自行 `event.bounds.contains(&event.event.position)` 判定！drop 本身有 hitbox 过滤。拖拽预览需用 constructor 的 offset 定位，否则会固定在视图左上/遮挡目标。
- `optional int32 order = 3` 是必须的；普通 int32 无法在 proto3 区分未设置与 0。`TableSchema.tables` 仍是拓扑排序，UI 展示一律用 `tables_in_display_order()` 或 `ProtoWorkspace::table_names_in_display_order()`。
- 重命名前必须确保 proto 编译校验通过后，再在 DB 单事务里 RENAME 主表与子表、重建显式索引；对于有 `repeated` 子表的表（TaskTable）也验证了。`drop_table` 的 meta 必须用**删除后的 new_catalog** 构建，否则 `_luban_meta.tables` 会残留已删表；`drop_table` 需要旧 catalog 找 repeated 子表名。
- `rename_table` 后 UI 的 active_table 在 persist 成功时先因旧名缺失回退第一张表，再在 `save_rename_table` 里设为 new 并重载；失败路径 active_table 没被提前改，persist rollback 后正常恢复。
- 删除非 active 表后不要调用 `locate_sidebar_table(active)`，会把其它文件夹折叠；仅 active 被删时定位新 active。
- 字体：`Noto Sans SC` 是字体族名（系统已安装），`Consolas` 为等宽；没有把整个中文字体打进仓库（17MB 级资源，且本机已安装）。如未来要跨机器一致，可考虑附带 OFL 的 Noto Sans SC 并按 GPUI assets 加载。
- 后续可做：字段/枚举项/对象字段删除或重命名（SQLite 迁移更复杂）；拖拽时自动折叠/展开或自动滚动；更精细的拖拽预览尺寸；把快捷键/底色偏好持久化；UI 自动化测试直接驱动 `on_drop`。
