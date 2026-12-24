# luban-evo 游戏配置系统设计

## 1. 核心理念：存储、结构与交互彻底解耦

`luban-evo` 将游戏配置的三个职责彻底分离，从根源消除传统 Excel 方案的痛点：

| 层级 | 载体 | 职责 | 解决的痛点 |
| :--- | :--- | :--- | :--- |
| **表头定义层（Schema）** | `protobuf/*.proto` | 声明表结构、字段类型、枚举、主键、索引、外键引用；同时直接作为前后端的结构体定义唯一真源（SSOT） | 消除表头合并单元格与前后端结构体重复维护；天然 Git Diff 友好 |
| **内容存储层（Storage）** | `SQLite`（及可追踪的 JSON 种子） | 存储配置表行内容、维护 B-Tree 索引与外键约束、支持 SQL 条件检索与反查 | 解决“无索引搜索困难”与“无外键导致霰弹枪式修改” |
| **运行时交付层（Export）** | 标准 Protobuf `*.bytes` | 校验通过后按表导出紧凑二进制文件，前后端直接用各自语言的 Protobuf 库加载 | 跨语言零粘合代码、体积小、反序列化快 |
| **视觉交互层（UI）** | **Rust GPUI**（`gpui-kit 1.0` / `gpui 0.3.0` / `gpui-component`，`src/ui/`）；界面参考 DBX 的紧凑数据库客户端 | 面向策划与程序的无感交互编辑体验（遵循 `wugan-design` skill）：目录树、多维表格、对象/枚举库、引用条件构造器 | 彻底摆脱 Excel 视觉与数据耦合；编辑前即校验，失败自动回滚 |

---

## 2. 表头对象树与 Protobuf 映射约定

每一张配置表在 [tables.proto](../protobuf/tables.proto) 中定义为一个顶层 `message`（例如 `ItemTable`），且**有且仅有一个 `repeated <RowMessage>` 字段**。

每张表的行消息（Row Message）都是一棵**有向无环对象树**，对应 5 类节点：

| 对象树节点类型 | Protobuf 表达方式 | 约束说明 | SQLite 映射方式 |
| :--- | :--- | :--- | :--- |
| **基本变量类型**（叶子） | `int32` / `int64` / `uint32` / `uint64` / `float` / `double` / `bool` / `string` / `bytes` | 不可嵌套；主键必须为独立的非外键标量（整数主键可启用 `auto_increment: true`） | 主表同名标量列（自增主键映射为 `INTEGER PRIMARY KEY AUTOINCREMENT`） |
| **自定义枚举类型**（叶子） | `enum Quality { ... }` / 嵌套 `enum ItemEnum { ... }` | 不可嵌套；写入与校验阶段严格检查枚举合法性 | `INTEGER` 列（读写 JSON 支持枚举名或数值） |
| **对其他表头的引用**（特殊叶子） | 标量字段 + `[(luban_evo.field).ref = { table, field, filter }]` | **引用层数最大为 1 层**；不可空引用；不可嵌套引用；不可循环引用；**不可作为当前表主键**；支持过滤条件 | 带 `REFERENCES` 外键约束与自动索引的标量列 |
| **其他 object**（树节点） | 嵌套值对象 `message`（如 `TaskCondition`、`Reward`） | 只能是纯值对象，**禁止直接嵌入其他配置表的行类型**，禁止循环嵌套 | 以 `字段__子字段` 展平为主表列，保留查询与外键能力 |
| **容器\<其他 object\>**（树节点） | `repeated <T>`（如 `repeated Reward`、`repeated int32`） | 当前仅支持 `list`（`repeated`），明确拒绝 `map` | 规范化子表 `<Table>__<field>(_parent_id, _seq, ...)`，保留顺序并执行外键约束 |

---

## 3. 原示例问题剖析与解决方案

在早期 `protobuf/` 示例中存在三个典型设计难题，本方案已逐一解决：

1. **如何在 `.proto` 中描述 `Tool` 关联 `Item` 中的 `Tool` 类道具并关联 `Buff`？**
   - 通过 [luban_evo.proto](../protobuf/luban_evo.proto) 定义标准 Protobuf Custom Options（`extend google.protobuf.FieldOptions`），在保持 100% 标准 Proto3 语法的前提下表达独立自增主键与外键约束：
     ```protobuf
     message Tool {
         int32 tool_id = 1 [(luban_evo.field) = {
             primary_key: true,
             auto_increment: true
         }];
         int32 item_id = 2 [(luban_evo.field) = {
             ref: { table: "ItemTable", field: "id", filter: "kind = Tool" }
         }];
         int32 durability = 3;
         int32 buff_id = 4 [(luban_evo.field) = {
             ref: { table: "BuffTable", field: "id" }
         }];
     }
     ```
   - 效果：`Tool` 拥有独立的自增主键 `tool_id`（不复用被引用表 `ItemTable` 的主键），写入时省略 `tool_id` 即可由 luban-evo 的稀疏分配器从 `max(配置起点, 当前最小主键)` 起寻找首个空闲 ID；`item_id` 作为普通外键引用 `ItemTable.id`，且 `luban-evo` 强制校验目标 `Item` 必须满足 `kind = Tool`（若指向 `Consumable` 道具或空引用 `0`，写入与导出都会立即报错拦截）。
2. **`Task.rewards` / `Activity.tasks` 直接嵌入整条 `Item` / `Task` 导致数据冗余与霰弹枪修改**
   - 改为 `Reward { int32 item_id [(ref -> ItemTable.id)]; int32 count; }` 和 `repeated int32 task_ids [(ref -> TaskTable.id)]`。
   - 修改 `ItemTable` 中的道具名称、品质、描述时，所有引用它的 `ToolTable`、`TaskTable`、`ActivityTable` 均无需修改。
3. **`tables.proto` 中的 `message Tool` 与 `game_config.proto` 同包重名 + `Quality.Unkown` 拼写错误**
   - 已修正为 `message ToolTable { repeated Tool tools = 1; }` 与 `Quality.Unknown = 0`。

---

## 4. 强约束校验清单

`luban-evo` 在两个阶段执行强校验：

### 4.1 Schema 编译期校验（`schema check`）
- `tables.proto` 中每个表消息必须且仅有一个 `repeated <Message>` 字段。
- **独立主键原则（全局约束）**：每张表必须拥有独立的自有主键，**禁止将外键引用（`ref`）字段声明为当前表主键**；`auto_increment: true` 仅允许标注在整数类型主键上（非主键、字符串字段、嵌套值对象字段均禁止开启）。
- 禁止使用 `map<K, V>` 容器。
- 禁止将独立配置表行类型直接嵌入另一张表（必须改用 `ref`）。
- 禁止值对象循环嵌套。
- **单层引用限制**：`ref` 指向的目标字段必须是目标表的自有主键且**自身不能也是 `ref`**（防止两层及以上嵌套引用）。
- **无环依赖（DAG）**：对全部配置表执行拓扑排序，检测到任何自引用或循环引用立即报错；同时该拓扑序用于 SQLite 建表与批量导入顺序。
- **过滤条件预解析**：提前校验 `filter` 中的列名与枚举/标量字面量是否合法。

### 4.2 数据写入与导出期校验（`import` / `put` / `validate` / `export`）
- 开启 SQLite `PRAGMA foreign_keys = ON`，主表与 `repeated` 子表全部受原生外键与 `ON DELETE RESTRICT` 保护。
- 禁止空引用（`NULL`、整数 `0`、空字符串）。
- 校验全部 `ref.filter` 条件（如 `Tool.item_id` 对应道具的 `kind` 必须为 `Tool`）。
- 校验全部枚举列值是否落在合法枚举定义范围内。

---

## 5. 端到端数据流

```mermaid
flowchart LR
    P["protobuf/*.proto<br/>表头与结构体唯一真源"] --> SC["luban-evo schema check<br/>protox 编译 + 对象树/引用校验"]
    SC --> DB["SQLite (data/config.db)<br/>主表 + repeated 子表 + 外键 + 索引"]
    S["data/seed.json 或 CLI put"] --> DB
    DB --> EXP["luban-evo export<br/>全库校验 + DynamicMessage 编码"]
    EXP --> BYTES["build/bytes/*.bytes<br/>标准 Protobuf 二进制"]
    P --> CG["luban-evo codegen<br/>生成前后端代码与加载器"]
    CG --> BE["Backend (Rust / prost)"]
    CG --> FE["Frontend (TypeScript / protobufjs)"]
    BYTES --> BE
    BYTES --> FE
```

---

## 6. 可视化编辑器（Rust GPUI 实现：Zed 层级 + DBX 密度）

入口：`luban-evo ui [--table <TableName>]`；启动参数 `--proto-dir / --tables-proto / --db` 与 CLI 其他命令一致。
详细操作见 [ui-guide.md](ui-guide.md)。

视觉技术栈：**Rust GPUI**。依赖 `gpui-kit 1.0`（底层 `gpui 0.3.0` + `gpui-component`），采用保留模式视图（`Entity<V>` + `Render`）与 GPUI 输入实体（`InputState`）。布局参考 Zed：36px 菜单栏、46px 活动栏、默认 248px 配置库侧栏、标签栏、编辑器画布、默认 344px 的常驻属性栏、26px 状态栏；左右侧栏占据各自宽度且边界可拖动调整（只在当前会话保存）。数据密度参考 DBX。默认浅色（白色画布 + 浅灰工作区外壳），可会话内切到中性暗色。中文正文 **Noto Sans SC**，英文代码 / 标识符 **Consolas**。

### 6.1 模块划分（`src/ui/`）

| 模块 | 职责 |
| :--- | :--- |
| `mod.rs` | 模块入口、`EditorConfig`、`run_editor`：`gpui_kit::application().with_assets(AllAssets).run(...)`，`gpui_kit::init` + `components::sync_gpui_theme` + `open_window` 创建窗口（`Bounds::centered` 适配可见桌面；最小 1100×680 且不大于可见桌面）并注入常驻 `InputState`（侧栏筛选、快速筛选、全局搜索）；`install_global_shortcuts` 注册应用级 keystroke interceptor，窗口创建完成后对真实窗口句柄激活前台 |
| `commands.rs` | 应用命令注册表 `AppCommand`：菜单 / 键盘 / 帮助页共享同一份 Enabled / Checked / Shortcut 定义与 `execute_command`；纯函数 `command_for_shortcut` 及单元测试；命令执行前的统一编辑 flush 与 modal 门禁 |
| `menus.rs` | 顶部菜单栏（`TopMenu`、`render_menu_bar`）、下拉菜单与 backdrop（`render_menu_overlay`）、菜单条目构建；共享右键菜单 `menu_item` / `menu_divider` 与 `popover_shadow` 视觉 |
| `tabs.rs` | 工作区标签页：`WorkspaceTab::{Table(TableTabState), Studio}`；每表独立筛选 / 排序 / 选中行 / 列宽与对齐 / Undo / 滚动句柄；`open_table_tab` / `open_studio_tab` / `switch_to_tab` / `close_tab` / `cycle_tab` / `retarget_table_tab` / `remove_table_tabs` / `clear_row_history_for_table`；`render_tab_strip`（图标、草稿圆点、关闭、新建） |
| `components.rs` | 低栈帧基础组件：轻量 `Button`（支持可选 Lucide 图标，替代 gpui_component 的巨型 Button，避免 Windows debug 栈溢出）、`ui_btn` / `ui_chip` / `icon_button` / `TextTooltip`、`icon()` 统一尺寸着色、`popover_shadow`、`modal_backdrop` / `modal_card` / `overlay_header`；`UI_FONT` / `CODE_FONT`；`sync_gpui_theme` 同步 gpui-component 主题 |
| `app.rs` | 根视图 `LubanEvoApp`（`Render`）：状态、`all_rows` + `row_indices` 数据快照、重载 / 排序 / 内存快速筛选 / 全局搜索、原子保存 `persist_workspace`、行级 Undo；活动栏、配置库侧栏与目录树、状态栏、菜单/弹窗接线、`flush_pending_edits`、快捷键分派；`collect_ref_targets` 引用目标收集与 `refresh_display_names_for` |
| `views.rs` | 主面板：`render_table_page`（面包屑 + 可编辑表说明 + 历史/结构/新增行操作、快速筛选工具条、固定列宽表头与列边界拖动 / 对齐按钮、常驻横向滚动条、`uniform_list` 虚拟行与 `render_grid_row`、空态）、`render_table_structure`（扁平字段面板、草稿、拖放排序、显式保存；面包屑表名可点击回数据视图）、`render_inspector`（常驻空态 / 行属性，扁平键值字段、枚举/引用/列表入口、反向引用、固定删除 footer）、`render_studio`（对象与枚举库）；字段 / 枚举使用方与辅助单测 |
| `grid_ops.rs` | 稀疏网格状态与交互：`GridSelection` / `GridSlot`、无浮层的范围拖选、内部行列剪贴板、复制 / 剪切 / 粘贴 / 清空、上下移动、空槽自动建行；方法直接复用 `ConfigDb` 的稀疏顺序 API 与 `UndoEntry` |
| `grid_context.rs` | 数据网格专属右键菜单 `GridContextMenu`：以 `Cells` / `Rows` 为状态的选区转换、命中范围保持 / 范围外重置、数值标量列分组求和、复制 / 剪切 / 粘贴 / 删除入口与唯一单测 |
| `schema_editor.rs` | 表结构草稿：`TableSchemaDraft { original_fields, fields, error }`、`from_workspace`、`is_dirty`、`move_field`（拖放相邻换位的统一索引语义）、`ensure_schema_draft`、`sync_schema_drafts`、`open_table_structure`、`discard_schema_draft`、`save_schema_draft`、`finish_schema_field_drag` 与移动单测；新表哨兵草稿也走同一状态机 |
| `new_table.rs` | 新建配置表标签页：`NewTableEditorState`（五个元数据输入 + 双轴预览滚动句柄）、`NEW_TABLE_KEY`、默认自增主键草稿、`open_new_table_tab`、`render_new_table_editor` 与 `save_new_table_tab`；复用表结构字段面板/字段弹窗，成功后原地转为真实表标签 |
| `table_actions.rs` | 配置表管理：侧栏表行右键菜单 `TableContextMenu`、表拖放载荷 / 预览 / 落点 `TableDragPayload` / `TableDragPreview` / `TableDropHover`、`move_table_to_folder` 与显示顺序持久化 |
| `folder_actions.rs` | 目录行 / 根目录右键菜单 `FolderContextMenu { folder: Option<String>, x, y }` 与打开/渲染入口；目录 CRUD 在 `dialog.rs`，持久化在 `proto_writer.rs` |
| `overlays.rs` | 浮层：`Ctrl+K` 全局搜索（主键 ID / 名称 / 所属表与目录、`↑↓` 捕获、结果计数）、按条件过滤的引用选择器（本地搜索输入 + ScrollHandle + 前 200 渲染）、列表编辑（缓存 `list<ref>` 前 24 候选）与 `Overlay::ListItem`；`Overlay::Export` / `Overlay::Enum` 只保留活动状态，并渲染透明的全局点击收起层，真正的导出 / 枚举菜单由 `views.rs` 中对应表头或单元格的 `Popup` 延迟层绘制 |
| `item_editor.rs` | 列表项编辑器 `ListItemEditorState`：`list<object>` 字段树或标量/枚举/引用根值拆成 `ItemLeafEditor`（Scalar / Bool / Enum / Ref）；引用候选按条件预取；保存 / 取消返回父 `ListEditorState` 草稿，不改其它未保存项 |
| `dialog.rs` | 配置弹窗与 `FieldForm` / `ClauseEditor`：目录 / 表重命名与删除确认、新增行、添加 / 编辑 / 删除字段、对象字段、枚举、值对象、快捷键与关于（`Dialog::Help`）；打开弹窗聚焦输入；草稿模式与立即模式均保留错误；类型变更警告在 FieldForm 内即时刷新；新建对象子表单打开时禁用外层创建，Esc 先收起子表单并还原焦点 |
| `field_form.rs` | 字段草稿模型 `FieldDraft` / `FieldTypeChoice`：`normalize` / `normalize_excluding`（引用避开源表）、`to_editable_for_scope` 校验、`original_filter` 无损粘性、类型描述与默认值 |
| `filter_builder.rs` | 引用条件草稿 `FilterDraft` / `FilterClauseDraft`；字符串表达式转义（`'` → `''`）与往返单测 |
| `table_view.rs` | 网格视图模型：对象展平列、排序判断、单元格显示（#id 名称 / 列表摘要 + 引用名称解析）、JSON 路径、标量解析、`UndoStack` / `UndoEntry` 与单测 |
| `type_badge.rs` | 变量类型统一视觉：`TypeBadgeCategory::{Scalar, Enum, Object, Reference}`、`type_badge_colors`（浅色半透明 / 暗色低透明度同色系）、`type_badge` 及 `editable_type_badge` / `schema_type_badge`；网格表头、结构页、拖拽预览、属性栏、对象库、列表编辑器与字段表单共用同一组件和尺寸常量 |

### 6.2 关键数据流

```mermaid
flowchart LR
    CMD["AppCommand / 快捷键 / 菜单"] --> GRD["flush_pending_edits<br/>提交单元格 / 表说明"]
    GRD --> ACT["标签 / 视图 / 数据动作"]
    ACT --> WS["ProtoWorkspace 草稿"]
    WS --> STG["validate_and_save<br/>暂存目录编译校验"]
    STG --> SYNC["SQLite 迁移<br/>sync_schema / rename_table / drop_table / migrate_table_schema"]
    SYNC --> VAL["validate_all<br/>外键 / 条件 / 枚举 / 空引用"]
    VAL --> OK["提交：catalog / workspace / 标签 / 行快照刷新"]
    STG -. 任一步失败 .-> RB["回滚 .proto 与 SQLite 备份<br/>保留弹窗或草稿错误"]
    ACT --> DB["ConfigDb：upsert_row / delete_row<br/>query_rows_sorted / global_search / find_backlinks"]
    DB --> SNAP["all_rows 行快照<br/>row_indices 可见索引"]
    SNAP --> GRID["uniform_list 虚拟网格<br/>快速筛选 = 重建 row_indices（0 SQL）"]
```

### 6.3 关键约定与安全边界

- **命令与快捷键**：`AppCommand` 是唯一动作源；`menus.rs`、`LubanEvoApp::handle_keystroke`、快捷键帮助都引用它。窗口启动时由 `install_global_shortcuts` 注册 `App::intercept_keystrokes`：它在 action / 文本输入解析前接收按键，`handle_keystroke` 返回 `true` 时调用 `cx.stop_propagation()`，未处理的字符原样交给输入控件。不要再把全局快捷键挂在根 `div().on_key_down`：GPUI 只沿焦点节点的祖先链派发，窗口无焦点节点时根容器不会收到事件。无焦点或网格获得键盘时方向键 / `Delete` 驱动行选择；Input 聚焦时这些导航与 `Ctrl+C/X/V` 让路，但 `Ctrl+K` 等显式全局命令仍可用。菜单根据 `is_enabled` / `is_checked` 自动置灰或打勾；非撤销类命令在 `execute_command` 开头统一调用 `flush_pending_edits`，避免编辑草稿被菜单动作静默丢弃。`Ctrl+K`、`↑↓` 搜索导航、`Enter` 打开、`Ctrl+Tab` / `Ctrl+Shift+Tab` 切换标签、`Ctrl+B` 侧栏、`Ctrl+Enter` 新增行、`Ctrl+N` / `Ctrl+Shift+N`、`Ctrl+W`、`F1` 帮助等由纯函数映射并测试。右侧属性栏不再提供开关命令。菜单点击、hover 切换与点击外部关闭由 `render_menu_overlay` 的 backdrop 处理；`Esc` 按 open_menu → 右键菜单 → overlay → dialog → search → 编辑 → 表说明 → 还原属性栏输入 → 清空网格选区顺序逐层处理。
- **标签页与每标签状态**：`tabs` 保存 `TableTabState`（表名、Table/Schema 视图、排序、快速筛选、选中主键、focus 字段、`BTreeMap<列名, ColumnStyle>`、UndoStack、`UniformListScrollHandle` 与 `ScrollHandle` 横向滚动）；`save_active_tab_state` 在切换 / 打开 / 关闭 / 新建前快照，`restore_tab_state` 恢复并重新加载行、同步筛选 Input 值；已有滚动偏移时保留，否则将选中行居中。排序与编辑提交重载后调用 `scroll_to_selected_row`，保证重排后的选中行仍在视区；`last_table` 记录最近表，从 Studio 经 `Ctrl+B` 返回时优先回到它。`open_table_tab` 复用已有标签；`activate_table` 额外切到数据视图；`open_table_structure` 切到 Schema；Studio 使用独立 `WorkspaceTab::Studio`。重命名通过 `retarget_table_tab` 同步标签与草稿 key，并清空被重命名表的历史（其它表保留）；删除通过 `remove_table_tabs` 切到相邻标签或回退到 Studio；切标签前先 flush 编辑。标签栏脏点来自 `schema_drafts[table].is_dirty()`。
- **内联编辑提交**：`commit_inline_edit` / `commit_table_desc_edit` / `flush_inspector_text_edits` 返回 / 暴露成功状态；`flush_pending_edits` 依次提交单元格、表说明与常驻属性栏输入框的未提交文本，解析失败时保留编辑并返回 `false`，调用方（切换行、排序、打开结构、切换 / 关闭 / 打开标签、Studio、搜索、导出菜单、新增行、弹窗、右键菜单等）必须中止状态变更。`commit_cell_value` 对同值写入直接关闭输入且不产生 Undo；成功后只 reload 一次并刷新 backlinks。撤销 / 重做在编辑中由 Enabled 条件禁用，`undo_row` / `redo_row` 额外检查 `view == Table`、dialog / overlay / search / editing / table_desc_edit，并在入口先让属性栏里未提交的文本按同一规则落盘，避免把未保存文本与回放后的行值错位。`Esc` 先收起枚举下拉，再还原当前聚焦的属性栏输入框，最后清空网格选区。属性栏输入框持有焦点时 ↑↓ 与复制/粘贴等留给文本编辑，`Ctrl+K` 等全局命令仍由应用级拦截器响应。
- **虚拟网格与内存筛选**：`reload_table` 只在切表、排序、数据写入 / 迁移、手动刷新时调用：SQL 一次取完整排序行到 `all_rows`，`row_indices` 记录筛选命中；`refresh_display_names_for` 只加载当前表字段树实际引用到的目标表显示名；`refresh_backlinks` 仅在选中变化或 reload 后执行。快速筛选输入只调用 `apply_quick_filter(table)`：按主键或 `name` 的 lowercase contains 重建 `row_indices`，选中行被筛掉则清空活动行并让常驻属性栏回到空态，不查 SQLite。`reload_table` 末尾调用 `sync_grid_column_styles`：新列按整表内容建立自然宽度与默认对齐，已有列保留用户拖动 / 重置 / 对齐选择，已删除或改名留下的旧键被清除。`views.rs` 用 `uniform_list` 按可见 range 调用 `render_grid_row`，`grid_scroll: UniformListScrollHandle` 负责纵向定位，独立的 `grid_hscroll: ScrollHandle` 负责横向定位；`render_grid_row` 直接读取已加载的 `all_rows` 切片，避免整表 clone。10k 行（含 2k 任务 / 4k repeated 奖励）真实窗口已验证滚动、快速筛选、搜索跳转与编辑提交。
- **列宽、对齐与分栏**：`ui/grid_layout.rs` 是该层唯一布局模型。`ColumnStyle { width, align }` 按 `col_name` 存入当前标签；`auto_fit_width` 用两行表头、类型徽标、导出端胶囊与当前整表内容计算自然宽度：类型文字按 `HEADER_META_PIXELS_PER_UNIT` 估算后加 `TYPE_BADGE_PADDING_X × 2`，导出端计入 ` ▾` 与控件内边距，再加徽标/胶囊间距和列左右内边距后与内容宽度取最大；全角字符按两个显示单位计，纯文本最多测量前 30 个字符，其他列上限 48 个字符并在 84–680px 间钳制。默认数值列右对齐、其余左对齐；表头右侧对齐按钮按左 → 中 → 右循环，只作用于数据单元格，表头始终左对齐。表头与行共享固定像素宽，尾部弹性空槽只填满余下画布，不参与滚动宽度；总宽超视口时原生 `overflow_x_scroll` 横移，`ScrollHandle + Scrollbar::axis(Horizontal).mode(Always)` 作为底部常驻滚动条。列边界与左右分栏都通过 `ActiveResize { target, origin_x, start_width }` 记录按下起点，由根视图 `on_mouse_move` 计算水平位移、`on_mouse_up` 结束，因此指针离开 6px 热区也不会丢拖动；侧栏 190–360px、属性栏 280–480px。双击列边界调用 `auto_fit_column` 以当前整表内容重算。引用/列表不能排序；基本类型（非 bytes）与枚举可排序。
- **引用候选与 repeated 子表**：`query_ref_candidates` 用 `query_rows_conn_inner(..., include_repeated = false)` 只读取主表行（不再为候选顺带加载全部 repeated 子表），随后直接用目标字段 JSON 转 SQL 值（枚举名解析为整数、缺省按 DB 默认）调用 `evaluate_filter_clause`，不再每行每条件发 SQL；候选仍按主键升序并带摘要。`query_rows_conn` 先读完主查询并收集命中父主键，再对每个 repeated 字段批量加载 `SELECT _parent_id, ... ORDER BY _parent_id, _seq`；带 `WHERE` 时按命中父主键分块参数化 `_parent_id IN (?, ...)`（原始 WHERE 只求值一次，注释 / UNION / 非确定函数不会分叉），无 WHERE 时一次全扫；按父主键分组后 `remove` 转移所有权灌入每行 JSON，消除按行 × 列表字段的 prepare/query N+1 与额外 clone。测试覆盖条件过滤（`kind IN (...)`、`quality = Golden`）、WHERE + 子表（含 `--` 尾注释）与列表顺序。
- **引用选择器 / 列表候选**：`RefPicker` 打开时一次性读取全部候选（按条件在 Rust 中过滤），顶部 `search_input` 订阅本地大小写 contains（主键 / 显示名 / 摘要）并按 `ScrollHandle` 重置滚动；仅渲染前 200 个匹配并提示总数。`query_ref_candidates` 失败改为 toast + 不打开空浮层。`ListEditorState` 打开时缓存 `list<ref>` 前 24 个候选与总数，渲染不再重查数据库。候选全量 materialize 仍保留（后续可改后台分页 / 查询下推）。
- **过滤表达式往返**：`FilterDraft::from_raw_str` 解析失败时返回空 clauses，但 `FieldDraft.original_filter` 保存原始表达式与解析快照；用户未改条件时 `ref_parts` 原样写回，避免改写空格 / 引号 / 不支持的写法。`to_filter_expr` 对字符串用 `'...'` 并将 `'` 转义为 `''`，保留首尾空格；`schema.rs::unquote_value` 对应反转义 `''` / `""`；反斜杠按字面量处理（`split_and_clauses` 不再把 `\` 当转义符），因此 `'C:\'` 可安全往返；`parse_paren_list` 对 IN / NOT IN 使用同一套双写引号 / 空白规则，并允许带引号的空串（`IN ('')` / `IN ('', 'a')` / `IN ('a', '')`）。严格解析失败且原文含反斜杠时回退旧 `\'` 兼容扫描以读取历史 proto，写回时统一规范化为 SQL 双写。切换引用目标表（仅在目标确实变化时）才重置条件；点击当前目标表直接返回。
- **导出端（`FieldMeta.export`）**：`c` / `s` / `c,s`，缺省 `c,s`；表头第二行右侧按钮直接写回 proto，不再挂 `TextTooltip`。点击标记后由 `Popup(TopLeft, offset=4px)` 在按钮正下方展开 174px 紧凑菜单（`c,s · 前后端` / `c · 仅前端` / `s · 仅后端`），`Overlay::Export` 只标识活动表头；`overlays.rs` 的透明 `overlay-export-dismiss` 接收外部点击并关闭，不绘制变暗遮罩或居中卡片。默认 `c,s` 弱化为中性文本，`c` / `s` 用彩色标签；菜单或状态栏切换导出范围。`export --scope` / `codegen --scope` 按端裁剪字段（主键永远保留）。
- **全局搜索**：`ConfigDb::global_search` 对主键做精确 / contains、对 `name` 做 contains（SQLite `LIKE`，转义 `%` / `_` / `\`），跨表合并后按精确主键优先、截断 40 条；结果展示 `#pk`、名称、表名与目录，跳转打开标签并定位行。输入采用 140ms 尾沿 debounce：`search_epoch` 递增，后台计时器到点后仅在 epoch 仍最新且搜索框仍打开时查询；新查询立即清空旧 hits 并置 `pending`（overlay 显示「正在搜索…」），空输入立即清空，不触发查询。`render_search_overlay` 的 ↑↓ 通过根 `.capture_key_down` 在 Input 消费前处理，选中项变化时经 `ScrollHandle` 滚入可视区；查询变化重置滚动到顶部；Enter 若仍在 debounce 窗口内则立即强制查询再确认。搜索入口与活动栏 / 菜单栏均先 flush 待提交编辑并关闭残余右键菜单；`jump_to_row` 先改好目标标签状态再恢复，只做一次全量加载。
- **表头索引与排序**：主键 / 外键 / `name` / 枚举 / index 字段按 `storage::create_schema_objects` 建索引；排序仅基本类型（非 bytes）与枚举，枚举按整数编号排序以保持 `Unknown < White < ...` 语义，引用 / 列表不参与。`SchemaCatalog.tables` 按拓扑排序，`tables_in_display_order` 按 `(order.unwrap_or(MAX), declaration_order)` 展示。
- **结构编辑边界与原子性**：配置表支持重命名 / 删除 / 拖放顺序与改目录；每个表结构页可重排 / 修改 / 删除顶层字段（主键不可删，主键类型、主键标记、自增标记与字段编号不可改）；值对象与枚举支持删除但不可改名（值对象可追加字段、枚举项可增改；仍被字段引用时删除入口直接报出引用路径并拒绝修改 proto）。`persist_workspace_with_migration` 先暂存编译校验，再写真实 proto，然后按 `WorkspaceDbMigration`（`None` / `Sync` / `RenameTable` / `DropTable` / `RebuildTable`）迁移并校验；失败恢复 `.proto` 与 SQLite 备份、workspace/catalog 并重载界面。`None` 走元数据快路径：不重查 SQLite 行 / 子表 / 显示名、不重算行数，只刷新当前列定义（导出端）与 Studio 选择；同时 `rebase_schema_drafts_after_metadata` 按字段编号三方合并草稿底稿（未改动字段取新导出端、改过其它属性的字段跟随新导出端、明确改过导出端的保留草稿值），保留 pending 编辑；`None` 保留历史。其余 migration **按受影响表清历史**：`Sync` 与 `RebuildTable` 都用 `changed_tables_for_sync` 对比新旧 `TableSchema`（含嵌入的 `EnumSchema` / `ObjectSchema`，因此 enum/object 修改会波及使用表；主键改名导致引用方 `RefSchema.target_field` 变化也会波及；新增表与未使用的新枚举不产生变化表）；`RenameTable` 由 `retarget_table_tab` 清被改名表，`DropTable` 随标签移除；`clear_row_history_for_table` 同时处理活动 `self.undo` 与后台标签。`RebuildTable` 的 `migrate_table_schema` 内部已 `validate_all_tx`，不再重复全库校验。重命名在提交前迁移 tab 名与 `schema_drafts` key，并保留选中行 / inspector；`after_schema_changed` 不再重置侧栏展开状态；`clear_quick_filter` / `show_table_data_view` 只重建可见行或切视图，不再为纯 UI 状态重查 SQLite。快速筛选输入会先放弃已失焦且解析失败的编辑（toast 区分 parse 失败与写入失败），若筛选隐藏编辑行也会退出编辑并提示，避免不可见 Input 阻塞后续导航。
- **表结构草稿（显式保存）**：`TableSchemaDraft` 保存 `original_fields` 与草稿 `fields`；进入结构页 / 缺失时 `ensure_schema_draft` 建立底稿，字段编辑 / 删除 / 添加弹窗（`draft_mode`）与拖放排序只改 `draft.fields`，不持久化；`is_dirty` 决定 `未保存`、保存 / 重置可用与标签圆点。`save_schema_draft` 克隆 workspace → `replace_table_fields` → `persist_workspace_with_migration(RebuildTable)`；失败保留草稿与错误；`sync_schema_drafts` 在 schema 变化后按底稿一致保留，否则用最新 workspace 重建。`render_table_structure` 仅在草稿缺失时兜底 ensure（避免每帧 clone）。数据页添加字段遇到脏草稿时切回结构页并把添加纳入草稿，避免静默覆盖。
- **表结构拖动排序（实时换位 + 滑动动画）**：`SCHEMA_ROW_HEIGHT = 56` 固定行高；`SchemaFieldDragPayload` 携带字段快照、起始序号、列表宽度与当前 `action_column_width`，`SchemaFieldDragPreview` 渲染等宽整行浮层并随指针移动（GPUI 的 `on_drag` 预览自动跟随）。`SchemaFieldDragState` 只记正在拖的字段编号；`on_drag_move` 把指针位置与当前命中行中线比较得到插入槽位，`drag_schema_field_over_row` 立刻调用 `reorder_schema_draft_field` 改 `draft.fields`（因此草稿顺序就是实时预览，松手只需 `finish_schema_field_drag` 清状态）。`reorder_schema_draft_field` 通过 `changed_row_offsets` 记录每个位移字段的 `(old - new) × 行高` 为 `schema_row_motions`（带递增 `seq`）；行渲染用 `with_animation(id, 210ms ease-in-out)` 在 `top` 上从起始偏移归零，实现让位滑动；被拖字段的行用 `accent_soft` 低透明度占位。拖动期间若 `has_active_drag()` 已结束（包括在行外松手）渲染期自动清理残留状态；打开结构页 / 重置 / 保存会清空行动画状态。
- **一次提交整个表头**：`ProtoWorkspace::replace_table_fields` 校验基本字段约束、必须且只能有一个主键、主键必须保留原编号 / 类型 / 自增身份，允许其他字段改名 / 类型 / 选项 / 删除 / 新增 / 重排；主键改名同步改写所有 `Ref` / `ListRef` 的 `target_field`。表结构页 `保存` 调用后走 `WorkspaceDbMigration::RebuildTable`（一次 `migrate_table_schema` 事务）。新增字段编号 = 草稿当前最大编号 + 1；`SchemaCatalog::parse_message_fields` 按 `DescriptorProto.field` 声明顺序解析，使重排持久化后列顺序在重启后保持。单测与 `tests/field_management_test.rs` 覆盖合并草稿、主键 / 重名守卫与声明顺序。
- **字段迁移（`migrate_table_schema`）**：按旧 Schema 用 `query_rows_conn` 读取每张表的完整 JSON 快照（现受益于批量 repeated 加载）；重建前 `read_auto_increment_sequences` 记录 `sqlite_sequence`（仅作 SQLite 兼容元数据）；临时关闭 `PRAGMA foreign_keys`，在单事务内按 diff 重建全部表 / 子表 / 索引，保留兼容字段旧值（改名按字段编号匹配）、只对不兼容类型字段填新默认值，再拓扑回灌；`restore_auto_increment_sequences` 把每个自增主键表的序号恢复到 `max(旧序号, 当前 seq, start - 1)`，新版本的应用分配已不依赖该序号；随后 `validate_all_tx`；失败回滚并恢复 `PRAGMA foreign_keys = ON`，外层再文件级回滚。当前实现仍会重建全库（后续可收敛到受影响依赖闭包）。
- **表展示顺序与元数据**：`TableMeta.order = 3` 保存显式顺序；`move_table` 归一化写回 0..N-1；`FolderMeta.paths = 1` 与 `tables.proto` 文件选项 `(luban_evo.folders)` 持久化空目录；`create_folder` 支持 `/` 多级并校验；`rename_folder` 改最后一段并 rebase 所有子目录与表 `folder`；`delete_folder` 删除子树并把表移到上一级（顶层到根），不删数据。表说明点击面包屑右侧变 Input，Enter / 失焦保存 `persist_workspace(..., false)`，Esc 取消；均属 `None` migration，不迁移 DB、不清 Undo。
- **稀疏自增主键分配（`FieldMeta.auto_increment_start`）**：仅整数自增主键可设起点，缺省 / 0 等价于 1。`next_auto_increment_pk(conn, table)` 取 `max(起点, SELECT MIN(pk))` 为下界（空表取起点），逐值查询主键占用并返回首个空位；因此允许 1001–1003、1500、2001–2002 并存，新增省略主键时依次得到 1004、1005，删除中间键后回收该洞；删除最小键后下界随当前最小键上移，绝不生成低于最小键或重复的 ID。`upsert_row_tx_at` 让显式主键仍可原地更新或占用预留区间，`ensure_auto_increment_start` / 迁移中的 `sqlite_sequence` 只保留 SQLite DDL 兼容，不再决定应用分配。
- **对象与枚举先定义后使用**：对象/枚举字段只能从库中已定义类型选择；值对象新增字段通过 `sync_schema` 无损扩展使用方表。Studio 字段与枚举项采用扁平行（`schema_field_tree`、变体面板），使用方按钮跳转到配置表标签。
- **字段表单与四分类类型选择**：`FieldForm` 只显示 `FieldTypeChoice::BASE_CHOICES`（基本类型 / 枚举 / 自定义对象 / 引用）四选项的分类下拉 + `是否为列表` 勾选（`base()` / `with_list()` 与旧的 8 种类型无损互转；`allow_list=false` 的对象字段隐藏列表勾选；主键编辑时锁定）。左栏宽 `440px`，采用 `44px` 固定标签列与 `190px` 主控件宽度，字段名、类型下拉与底部选项/说明保持同一节奏。`基本类型` 分支只渲染宽 `420px` 的多行紧凑 chips，不设置 `h_full`、灰底或外框，不再为对齐枚举搜索而预留大盒子；枚举 / 自定义对象 / 引用仍用 `flex_1 + h_full` 的固定右栏承载搜索、结果和引用条件。独立字段弹窗由 `standalone=true` 的 `FieldForm` 填满 `1000×640`，新建值对象的内嵌表单仍使用固定 `280px` 主内容高度。类型选择器包在 `gpui_base::Popup`（`TopLeft + 6px`、固定 190px 宿主），菜单与选择框同宽同左缘。`ranked_type_matches` 按 `Exact → Prefix → Substring → Fuzzy` 排列，枚举 / 对象 / 引用只在非空查询后显示匹配；`type_results_scroll` 由三类搜索共享，`type_results_viewport` 用 `ScrollHandle + Scrollbar::Always`。添加 / 编辑字段、新表草稿添加/编辑字段、值对象字段共用该表单。
- **新建配置表标签页与 Proto 预览（`ui/new_table.rs`）**：`Ctrl+N` 创建哨兵草稿标签，元数据五个输入同左缘同宽，字段面板复用 `render_schema_fields_panel`；中间 8px 分隔条通过 `resolve_new_table_split` / `ActiveResize` 动态分配左右宽度。右侧只读预览由 `render_new_table_preview` 生成；`preview_code_canvas_size` 按最长行字符数（等宽 7px）和真实行数计算显式内容画布，`track_scroll` 才能得到非零 `max_offset`，这是滚动条可拖动的前提。Scrollbar 位于代码视口外的 14px 右边槽/底边槽，不与文本重叠。滚动条可见性由共享状态机 `PreviewScrollbarState`（`Hidden / Visible / Dragging` + generation）管理：`ScrollbarHandle` 包装器在滑块按下/松手时调用 `start_drag` / `end_drag` 写入 `Dragging` 或新的 `Visible` 代次；只有 `Visible` 且 generation 未被刷新时 2 秒任务才会隐藏，拖动中的滚动、旧代次计时器都不能卸载滚动条。松手后下一次渲染同步挂上完整 2 秒计时；`on_scroll` 与点击隐藏后的边槽热区都会重新显现并刷新代次。`save_new_table_tab` 成功后把当前标签原地替换为真实表。
- **表结构操作列与行级自适应摘要**：字段列表行不显示 `#N` 标签、导出前的“导出”文字、行尾 `↑/↓` 按钮与表头“操作”标题；只保留字段名、类型、PK/索引/`c,s` 等徽标（`c`/`s` 仍用彩色标签）与说明。每行完整摘要宽度用窗口真实文本度量计算（`12.5px` 半粗字段名、`11px` 类型、`10.5px` 徽标文字加 `16px` 左右内边距、`10px` 导出 `c,s` 文本、摘要项间距 `2×8px`、徽标间距 `4px` 与 `8px` 取整余量）。操作列在同一面板内保持统一：仅当 `row_width ≥ 100px 固定边框/内边距/间距/顺序列 + 144px 文字操作列 + 当前最大行需求` 时使用 `SCHEMA_ACTION_COLUMN_WIDTH = 144px`（`64px` 编辑 + `76px` 删除 + `4px` 间距）；否则整列缩成 `SCHEMA_COMPACT_ACTION_COLUMN_WIDTH = 56px` 的编辑 / 删除（或锁）两个带提示 `26px` 图标，先为正文释放空间。随后正文按行独立比较 `schema_field_full_row_requirement ≤ row_width − 100px − 操作列宽`：放得下的行继续显示字段名、类型、徽标与说明；只有放不下的那一行才降级为仅字段名，并用 `min_w_0 + max_w_full + overflow_hidden + whitespace_nowrap + text_ellipsis` 单行省略超长名称，短字段不会因别的行放不下而一起简化。表头、真实行与 `SchemaFieldDragPreview` 共用同一度量和 `action_column_width`，拖动浮层与真实行逐列对齐。
- **网格枚举锚定下拉**：双击枚举仍由 `open_enum_picker` 将表名、主键、字段路径、全部变体和当前值写入 `Overlay::Enum`，但 `render_overlays` 仅生成透明的 `overlay-enum-dismiss`；`render_grid_row` 只在命中的那个枚举单元格外套 `Popup(TopLeft, offset=2px)`，延迟内容 `grid-enum-dropdown` 直接贴在单元格下一行。`enum_dropdown_width(window, variants)` 用 `window.text_system().layout_line` 以 `CODE_FONT 11.5px` 实测每个变体名，取最大排版宽度加 24px 水平余量并保底 96px；不按当前值或固定卡片宽度计算，也不对选项文本做 ellipsis。菜单最大高 280px、`overflow_y_scroll` 承接超长列表；点选调用 `commit_cell_value` 写回并收起，`Esc` 或透明层外部点击关闭。
- **稀疏行模型与内部顺序**：每张主表 DDL 额外包含 `_luban_order INTEGER NOT NULL DEFAULT 0`，不进入 `flatten_fields`、JSON 或导出字段。`query_rows_layout` 同时返回 `(order,row)`；`reload_table` 保持 `all_rows / all_orders` 对齐，默认无筛选视图在 `grid_slots` 中把 `0..=max(order)` 的空洞展开为 `GridSlot::Blank`，排序 / 筛选视图则紧凑排列并在尾部补空槽。`render_table_page` 按窗口高度至少生成填满视口的虚拟槽数；空槽只存在于 UI，不写 DB，所以 `export_all_bytes_scoped` 与 manifest 的 `row_count` 天然跳过它们。迁移旧库时 `query_rows_layout_conn` 检测不到 `_luban_order` 就按主键顺序读取，重建时 `upsert_row_tx_at` 按回灌顺序写回 0..N-1。
- **网格范围选择、右键菜单与内部剪贴板（`ui/grid_ops.rs`、`ui/grid_context.rs`）**：`GridSelection { anchor, focus, mode: Cells|Rows }` 按标签保存。单元格是选择的最小单位：单元格左键按下建立 `Cells` 锚点，Shift 点击与 `GridRangeDragPayload` 只扩展矩形；`GridSelectionDragPreview` 为 0×0，不绘制跟随指针的浮层。只有行号响应点击 / Shift 点击形成 `Rows` 选区；`selected_pk` 只决定属性栏展示哪一行，不再为 `Cells` 模式渲染整行底色，因此拖选起始行不会显示成整行被选中。右侧属性栏常驻且宽度独立，选择或拖动不会改变列宽。选区摘要条已移除，数量只在右键菜单标题中显示；表格尾部空槽与弹窗 / 属性栏 / 侧栏的空白区域会清空选区，`Esc` 同样可回到无选区。`next_grid_context_selection` 在右键命中当前范围时保持原状态、命中范围外则重置为目标单格或单行；右键菜单提供求和、复制、剪切、粘贴、删除 / 清空，整行模式另提供上移 / 下移。`sum_grid_selection` 只遍历命中的数值标量列，跳过空槽、字符串、Bool、枚举、引用、列表与 bytes，以 `i128` / `f64` 累加并逐列格式化。`GridClipboard::Rows/Cells` 仅允许同表粘贴；复制范围同时写 TSV 到系统剪贴板。复制行删除主键后由稀疏分配器取新 ID，`make_room_at_order` 腾出连续槽，剪切行保留主键并检查引用，单元格剪切 / 清空按类型恢复默认值并跳过主键。`UndoEntry::Insert/Delete` 记录 order，`UndoEntry::Reorder` 保存前后位置映射。
- **枚举 / 值对象删除**：`ProtoWorkspace::delete_enum` 处理顶层与嵌套枚举，`delete_value_object` 只允许顶层非表行消息；二者先由 `type_references` 递归扫描全部消息字段，列出 `Message.field` 引用路径并拒绝删除；未被引用时从可编辑模型移除，经 `validate_and_save` 暂存编译后由 `persist_workspace(..., true)` 的 Sync 路径落盘。Studio 的确认弹窗复用 `Dialog::DeleteStudioType`，失败保留弹窗并在内部显示原因。
- **常驻属性栏就地编辑状态**：`render_inspector` 在 Table 视图始终返回默认 344px、可拖到 280–480px 的右侧面板；没有活动行时渲染“属性 · 未选择行”的空态，选行后显示 `RowMessage #PK 名称`，不再有 `inspector_open` 开关、关闭按钮或 `Ctrl+Shift+I` 命令。`ui/inspector.rs` 的 `InspectorTextEdit { table, pk, path, scalar, input, error, last_synced, revert_pending }` 与 `InspectorEnumDropdown { table, pk, path, query, search_input, scroll }` 挂在 `LubanEvoApp` 上；`sync_inspector_edits` 只按旧行值文本的**外部变化**刷新输入框，避免失焦事件与渲染顺序把正在输入的内容覆盖。`Enter` / 失焦提交，解析失败时 Enter 保留文本并在字段下报错，失焦则 `revert_pending` 还原；`Esc` 还原当前聚焦输入。枚举下拉用 `ScrollHandle + Scrollbar::mode(Always).viewport_from_layout()`，搜索走统一排名函数，选中项调用 `commit_cell_value` 进入校验、Undo 与 reload。`inspector-enum-panel` 在冒泡阶段停止滚动，使内层列表独占滚轮。输入框与按钮先消费按下事件并 `prevent_default`；属性栏内部不承接选区清空，只有中央表页背景层会清空选区。`modal_card` 与基础信息卡片在容器自身的冒泡 `on_mouse_down` 中检查 `window.default_prevented()`，只对真正未被控件接管的空白/标签点击 `window.blur`；不能使用覆盖整张卡片的透明兄弟层，因为输入框取得焦点后该兄弟 hitbox 仍会收到同一事件并把焦点立刻清掉。
- **对象 / 枚举库与帮助**：Studio 是独立标签，活动栏进入 / 切回；`Dialog::Help` 展示快捷键与关于，F1 或 `帮助 → 快捷键与关于…` 打开。
- **Windows debug 栈溢出防护**：`gpui_component::Button` 的巨型泛型在深层渲染函数会累积 debug 栈帧；保留 `components::Button` 轻量包装（可选 icon + on_click），`build.rs` 在 MSVC 下加 `/STACK:8388608` 作为额外保险。
- **列表项编辑的事务边界**：列表与列表项编辑器只改 `ListEditorState.items` 草稿；`保存此项` 写回 items 草稿并返回列表，最后的 `保存列表` 才 `commit_cell_value` 走整行 SQLite 校验与 Undo；取消某项不会丢其它已改项。常驻的搜索 / 筛选 / 侧栏输入订阅保存在 `_subs`；一次性编辑（单元格、表说明）的订阅由 `CellEdit` / `TableDescEdit` 自己持有，属性栏的常驻输入框与枚举搜索框由 `InspectorTextEdit` / `InspectorEnumDropdown` 持有，切行 / 切标签时随状态一起回收。新建表标签页的五个基础输入同样以订阅触发父视图重绘，使右侧 Proto 预览随输入实时更新。

- **运行时 Proto 加载与 build.rs**：表头由 `protox::Compiler` 在每次启动 / 每条 CLI 命令时从 `protobuf/*.proto` 动态编译为 `FileDescriptorSet`，不生成也不 include 任何编译期 Rust 类型。`build.rs` 显式 `cargo:rerun-if-changed=build.rs`，避免 Cargo「包内任意文件变化就重跑 build script」的默认行为把改 `.proto` 误判成需要重编 Rust。
- **Schema 自动对账（`sync_schema`，启动 / CLI 入口自动调用）**：每次成功建表、重命名、删表、`migrate_table_schema` 都把当前 `TableSchema[]` JSON 存进 `_luban_meta.schema_snapshot`。下次 `sync_schema`：
  1. 数据库列与 catalog 完全一致（且快照的「数据形态」一致）：只补索引 / 自增下界 / 快照元数据，并运行 `PRAGMA integrity_check`；
  2. 列形态变化但 DB 仍与上次快照一致：`migrate_tables_from_snapshot` 读取所有旧表 JSON，按**字段编号**构造新行（顶层与嵌套对象 / `list<object>` 递归 transform：同一存储形态搬运旧值、改名保留、仅不兼容字段用新默认值，枚举项被删时回退默认项），单事务 drop 全部用户表 → `create_schema_objects` → 回灌 → 恢复 `sqlite_sequence` → `validate_all_tx`；失败整体回滚；
  3. 没有快照（升级前的旧库）或快照已与 DB 脱节：`rebuild_from_raw_database` 直接读原始 SQLite 行，按**列名**尽力保留同名字段值并重建；
  4. 始终 `sync_indexes_to_catalog`（删多余索引、`CREATE INDEX IF NOT EXISTS` 补齐缺失索引）并 `ensure_database_healthy`：旧实现曾在 `ALTER TABLE ADD COLUMN` 前 `CREATE INDEX`（SQLite 会留下指向空列的损坏索引，写入时报 `SQLITE_CORRUPT_INDEX`）。现在检测到 `PRAGMA integrity_check` 的 `row N missing from index …` 会先 `REINDEX` 无损修复；仍失败才抛出带处置建议的错误。`init_schema(reset=true)` 会清空全部用户表（包括已移除列表字段遗留的子表）后重建，仍只用于显式 `init --reset`。
- **表内嵌套定义模型**：`ProtoWorkspace` 的 `EditableMessage` 增加递归的 `nested_messages: Vec<EditableMessage>`（`name` 为相对 package 的限定路径，如 `Item.Detail.Bonus`），嵌套枚举仍挂在所属消息的 `nested_enums` 且 `owner_message` 使用同一路径。`ProtoWorkspace::from_catalog` 从 descriptor 的 `child_messages` / `child_enums` 递归重建并保留声明顺序；`render_message` 递归缩进输出真实嵌套的 `message` / `enum`；对象字段类型用限定路径存储（`EditableFieldType::Object("Item.Detail")`），渲染时在所属作用域内省略公共前缀。`SchemaCatalog` 递归收集所有层级的枚举到 `enums`，并新增 `nested_objects` / `all_object_types` / `find_object_type` / `relative_type_name`，供字段类型选择器与校验使用。表结构页 `render_nested_definitions` 在同一面板中列出枚举与对象并支持：新建嵌套枚举（自动避开同作用域枚举值命名冲突）、新建嵌套对象、对象 `＋ 字段` / `＋ 嵌套枚举` / `＋ 嵌套对象`、对象字段 `编辑` / `删除`、枚举 `编辑`；入口分别走 `add_nested_enum` / `upsert_nested_enum` / `add_nested_object` / `add_field_to_object` / `update_object_field` / `delete_object_field`。嵌套修改通过 `persist_workspace(..., true)` 的 `Sync` 路径进入上面的快照迁移；`kind_storage_equal` 递归比较嵌套字段树决定是否需要 rebuild。
- **CLI 自动对账**：`init`（不带 `--reset`）以及 `import` / `put` / `delete` / `list` / `validate` / `export` 都经 `open_synced` 先 `sync_schema`；`init --reset` 仍是唯一显式清库入口。`LubanEvoApp::new` 在已存在 DB 且发生调整时弹出 toast「已按 Proto 自动对齐 SQLite 结构…」，不再静默。
