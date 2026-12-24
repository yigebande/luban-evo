# 04 · 工作台、导航与配置库管理

> 职责：记录 GPUI 编辑器的最终外壳、命令、标签、搜索，以及配置表和目录在界面中的管理方式。数据编辑见 [05-data-grid-and-editing.md](./05-data-grid-and-editing.md)，结构编辑见 [03-schema-editing-ui.md](./03-schema-editing-ui.md)。

## 技术形态与视觉基线

- 界面完全采用 Rust GPUI：`gpui-kit = "1"`（当前文档对应 `gpui 0.3.0` / `gpui-component`），保留模式 `Entity` + `Render`，输入使用 `InputState`。
- 视觉层级参考 Zed：36px 菜单栏、46px 活动栏、默认 248px 的可调宽配置库侧栏、标签栏、中央画布、默认 344px 的可调宽常驻属性栏、26px 状态栏；数据密度参考 DBX。左右面板占据独立宽度，不覆盖网格。
- 默认浅色：白色数据画布、近白面板、浅灰外壳、蓝色选区。`视图 → 外观` 只切换当前会话的中性暗色，重启回到浅色。
- 中文正文 `Noto Sans SC`，表名/字段/类型/代码/数字 `Consolas`；字体来自系统，GPUI 主题与自绘 Palette 通过 `components::sync_gpui_theme` 同步。
- 变量类型统一使用 `src/ui/type_badge.rs`：基本类型（含标量列表）浅绿、枚举（含枚举列表）紫、Object / 值对象（含对象列表）蓝、引用（含引用列表）橙；浅色主题是浅色半透明圆角底，暗色主题使用同色系低透明度晕染底。`type_badge`、`editable_type_badge`、`schema_type_badge` 是唯一渲染入口，颜色、字号、内边距与高度都从该模块常量派生；不要在页面内另写硬编码类型文字颜色。
- `src/ui/mod.rs` 用 `AllAssets` 而非默认 `Assets` 加载资源，侧栏的 Lucide `FilePlus` / `FolderPlus` 才可见；`components::icon_button` 使用 `TextTooltip` 提供悬停提示。
- 模块职责以 `docs/design.md` 的 `src/ui/` 表为准：`app` 根状态与动作，`views` 主画布，`dialog/overlays` 输入层，`tabs` 标签状态，`commands/menus` 命令与菜单，`grid_layout` 列宽 / 对齐 / 分栏拖动，`grid_ops/grid_context` 数据网格，`schema_editor` 结构草稿，`new_table` 新建表草稿标签与实时预览，`table_actions/folder_actions` 配置库管理，`inspector/item_editor` 属性与列表编辑。

## 命令、菜单与快捷键

`src/ui/commands.rs::AppCommand` 是动作单一注册表；顶部菜单、快捷键匹配与 `F1` 帮助都从它读取 enabled / checked / shortcut。菜单和右键菜单不直接维护另一套业务分支。

- 顶部菜单固定为 `文件 / 编辑 / 视图 / 数据 / 构建 / 帮助`，低频全局动作收在这里；首屏只保留配置表操作与数据任务所需的主要入口。
- 主要命令键：`Ctrl+K` 搜索、`F1` 帮助、`Ctrl+N` 新建配置表、`Ctrl+Shift+N` 新建目录、`Ctrl+W` 关标签、`Ctrl+Tab` / `Ctrl+Shift+Tab` 切标签、`Ctrl+B` 侧栏、`Ctrl+Enter` 新增行、`Ctrl+Z` / `Ctrl+Shift+Z` / `Ctrl+Y` 行撤销重做。右侧属性栏常驻，已移除 `ToggleInspector` 命令与 `Ctrl+Shift+I`。
- 全局快捷键由 `install_global_shortcuts` 注册到 `App::intercept_keystrokes`，统一调用 `LubanEvoApp::handle_keystroke`；`mod.rs` 在窗口打开后对真实 `AnyWindowHandle` 调用 `activate_window()`，不能只调用窗口创建前的 `cx.activate(true)`。不要恢复根 `div().on_key_down` 作为全局入口：GPUI 只沿焦点节点祖先链派发，无焦点节点时根容器收不到按键，而且 Windows 上平台级 `activate` 为空实现。拦截器只在 `handle_keystroke` 返回 `true` 时 `stop_propagation`，普通字符留给当前 Input；无焦点时方向键 / Delete 驱动网格，Input 聚焦时这些导航、`Ctrl+C/X/V` 与 `Ctrl+Z/Y` 文本历史让路，但 `Ctrl+K` / `F1` / 标签与新建等放行的显式全局命令仍可用；不被模态允许的命令（如模态内 `Ctrl+Enter`）返回 `false` 交给控件。搜索跳转 / 关闭搜索与点击网格 / 行号调用 `window.blur` 清掉输入焦点；`move_row_selection` 优先按 `selected_pk` 定位当前行，搜索跳转后的 ↑↓ 从目标行继续。
- 非撤销类命令执行前统一 `flush_pending_edits`，提交单元格、表说明与属性栏文本；解析失败保留编辑并中止切换/动作。撤销/重做自身在 `undo_row` / `redo_row` 入口先同步属性栏未提交文本，但忙时由 enabled 状态禁用。
- `Esc` 按层级关闭：顶部菜单 → 表/目录/网格右键菜单 → overlay → dialog → 搜索 → 内联编辑 → 表说明 → 属性栏枚举下拉 / 输入还原 → 清空当前网格选区。属性栏不会关闭。
- 弹窗/浮层打开会清掉互斥的菜单与拖动状态；输入框聚焦时全局方向键、删除、复制/粘贴必须让路给文本编辑，显式全局命令仍由应用级拦截器响应。

## 标签与每表状态

`WorkspaceTab::{Table(TableTabState), Studio}` 构成工作区。

- 每张表一个标签，`表结构` 只是同一标签内的二级视图，图标随视图变化；对象与枚举库是独立 Studio 标签，不占表标签。`Ctrl+N` 新建的是额外草稿标签：`TableTabState.table = NEW_TABLE_KEY`、`view = Schema`，显示名“新建配置表”，`new_table: Option<Box<NewTableEditorState>>` 保存五个元数据输入、左右分栏的左宽偏好与预览滚动句柄，字段仍在 `schema_drafts[NEW_TABLE_KEY]`。同一时刻只复用这一个新表草稿标签。
- `TableTabState` 保存表名、视图、排序、快速筛选原文、选中主键、焦点字段、选区、`BTreeMap<col_name, ColumnStyle>`、行级 UndoStack（Box 降低枚举体积）、`UniformListScrollHandle`、横向 `ScrollHandle` 与新表编辑状态；`NewTableEditorState` 也以 Box 存储，避免撑大 `WorkspaceTab` 枚举。切换标签前保存，回来时恢复全部状态；新表标签切换回来保留元数据、字段草稿与预览滚动位置。真实表已有滚动偏移优先保留，否则把选中行居中；列宽与对齐只在当前会话、按标签保存。
- 从侧栏点表复用已有标签；关闭当前标签切相邻标签，没有表标签时回 Studio；`last_table` 记录最近配置表，`Ctrl+B` 从 Studio 返回时优先它。
- 重命名表时 `retarget_table_tab` 同步标签 key、活动视图与结构草稿 key，并清该表历史；删除表用 `remove_table_tabs` 移除视图。
- 标签草稿圆点反映对应 `TableSchemaDraft::is_dirty()`；关闭已有表的标签不会删本会话草稿，关闭“新建配置表”标签或点取消则清理 `NEW_TABLE_KEY` 草稿与编辑器状态。创建成功后沿用当前 tab 索引原地替换为真实 `TableTabState::new(table_name)` 并进入数据页。

## 配置库侧栏

### 三套右键菜单

| 区域 | 入口 | 最终菜单 |
| :--- | :--- | :--- |
| 配置表行 | `on_aux_click` 右键 | 打开、表结构…、重命名…、移出目录（有目录时）、复制表名、删除表… |
| 目录行 | 目录自己的右键处理 | 新建子目录…、重命名…、删除目录… |
| 目录树空白处 | `sidebar-scroll` 的右键处理 | 新建表…、新建目录… |

表/目录行的右键处理器必须 `stop_propagation`，否则会冒泡到 sidebar 根处理器并被替换成根菜单。删除被引用表/唯一表的菜单项禁用并显示短原因；菜单按视口钳制位置，透明 backdrop、`Esc` 或点外部关闭。

### 创建与拖放

- 侧栏标题右侧是 VSCode 风 Lucide 图标按钮：文件加号新建配置表、文件夹加号新建目录，悬停显示名称与快捷键；不再占一整行文本按钮。
- 只有**配置表行**可拖动排序/移目录；数据网格行不可拖动。拖动表出现带抓取偏移的预览；目标是目录行、另一张表上半/下半或侧栏底部 `根目录` 拖放区，分别表示追加/插到目标前/后/移回根级。
- `on_drag_move` 对每个目标自行 hit-test；同目录向下拖时要排除被拖表自身来寻找“目标后一张”。实际移动由 `ProtoWorkspace::move_table` + `persist_workspace(..., None)` 完成，写 `folder` 与 `order`，不改行数据或撤销。
- 文件夹节点按展示顺序装配表，未过滤时先插入 `catalog.folders` 中的空目录，所以空目录也显示 `0`。根目录区既显示连接状态也可作为落点。

### 说明与目录操作

- 表说明在表面包屑右侧直接显示；点击原位变输入框，`Enter` / 失焦提交，`Esc` 取消。未变化不写盘；变化只更新 `TableMeta.desc`。切换表、撤销回放、进入结构页会结束旧编辑态。
- 新建/重命名目录共用一个名称弹窗；创建支持 `a/b` 多级。重命名只改末段并同步全部子目录与表路径。删除目录先显示影响表数，确认后把整棵子树中的表上移到父级，目录记录移除、表与顺序保留。
- 目录过滤输入在结构保存导致 active 表变化时会同步；目录 CRUD 清空过滤并 toast 新状态。

## 全局搜索

- 全局搜索入口是 `Ctrl+K`、活动栏搜索或菜单栏搜索。按主键 ID 或 `name` 查找，结果包含 `#主键`、名称及所属表/目录；`↑/↓` 移动选中项并保证滚入视区，`Enter` 跳转，查询变化回到顶部。
- 每次查询 140ms 尾沿 debounce；状态含最新 epoch、pending 与旧结果失效。debounce 期间按 Enter 会立即查询而不是消费旧结果，过期响应不得覆盖新查询。UI 当前最多返回 40 条，SQL 仍在 UI 线程执行。
- 跳转统一清当前筛选/排序、选中目标行并让常驻属性栏显示它、展开并定位侧栏目录，再滚到主键行。
- 引用选择器和列表编辑属于数据编辑层，分别见 [05-data-grid-and-editing.md](./05-data-grid-and-editing.md)。

## 窗口与响应式边界

- 初始窗口 1480×920，由 `Bounds::centered` 限制在可见桌面；最小 1100×680 且不超过桌面可视区域。弹窗最大高度为视口的 92%，长帮助/枚举/字段列表在弹窗内部滚动。
- 视口较窄时数据页切换紧凑工具条：缩短筛选与统计、隐藏冗余操作提示并允许换行。左右分栏由 `ActiveResize` + 根视图 `on_mouse_move` / `on_mouse_up` 拖动：配置库宽 190–360px，属性栏 280–480px；不持久化。网格列宽溢出时不是压缩侧栏，而是保留列宽并显示常驻横向滚动条。
- 桌面原生 UI 面向 Windows/macOS/Linux；当前只在 Windows 实机验收，其他平台依赖 GPUI 兼容性。

## 验证索引

`commands.rs` 单测覆盖快捷键映射和修饰键门禁；`grid_context.rs` 等覆盖状态；集成验证主要靠隔离工作区下的真实窗口交互。界面行为变更后至少执行 `cargo fmt --all -- --check`、`cargo clippy --all-targets -- -D warnings` 与 `cargo test`。
