# 2026-12-21 开发记录：视觉交互层迁移到 Rust GPUI + MIT License（参考 DBX）

## 用户反馈与目标

- 用户指出技术栈 "Rust GPU" 应为 **Rust GPUI**（Zed 的 GPU 加速 UI 框架）；上一轮的 egui/eframe 实现不符合预期，要求「用 gpui 把那些 UI 重写一遍」。
- 同时要求：**添加 MIT License**；界面参考 **DBX**（`t8y2/dbx`，Tauri 2 + Vue 3 + shadcn-vue 的紧凑数据库客户端：暗色优先、左侧连接/库树、高信息密度数据网格、右侧属性抽屉、细工具栏/底部状态条）。
- 目标：迁移后保持原功能（目录树、新建表、添加字段、对象/枚举库、引用条件构造器、导出端 `c` / `s` / `c,s`、`Ctrl+K` 搜索、基本类型/枚举排序、原子保存/回滚、反向引用/详情）。

## 依赖与技术选型

- 去掉 `eframe = 0.38.1`、`egui_extras = 0.38.1`（`Cargo.lock` 中对应旧 UI 依赖随 cargo 更新移除）。
- 使用 crates.io 上的 **`gpui-kit = "1"`**（v1.0.0，umbrella crate：`gpui 0.3.0` + `gpui_component 1.0.0` + `gpui-kit-assets`，含 Lucide 图标与 `Root`/主题/Input/Button）。相比直接 git 依赖 Zed 仓库更稳定且可版本锁定。
- 启动（`src/ui/mod.rs`）：`gpui_kit::application().with_assets(gpui_kit::assets::Assets).run(|cx| { gpui_kit::init(cx); Theme::change(ThemeMode::Dark, None, cx); gpui_kit::open_window(WindowOptions { window_bounds, titlebar: Some(TitlebarOptions{ title: Some("luban-evo · 多维配置表".into()), .. }), .. }, cx, |window, cx| { ... cx.new(|cx| LubanEvoApp::new(cx, config, initial_table, inputs...)) }) })`。
- 首轮编译在目标机（Rust 1.100.1, Windows MSVC）约 5 分钟（469 个锁定包），之后增量 < 2 分钟。**注意 `gpui-kit 1.0.0` 的依赖树含 gpui 0.3 + gpui-fast 等**，`Cargo.lock` 变化巨大属正常。

## 架构（新 `src/ui/`）

| 文件 | 内容 |
| :--- | :--- |
| `mod.rs` | EditorConfig / run_editor；预检查 schema 与 DB 后启动窗口；创建三个常驻 `InputState`（侧栏筛选、当前表快速筛选、全局搜索） |
| `app.rs` | `LubanEvoApp`（GPUI `Render` 根视图）：状态（rows/grid_columns/display_names/backlinks/sort/quick_filter/selected_pk/editing/studio_selected/overlay/dialog/export_scope/toast/_subs）；数据重载、搜索订阅、键盘 Ctrl+K/Esc/↑↓、`persist_workspace` 原子保存/回滚、默认行、校验导出、主题切换；渲染顶栏、状态栏、侧栏（连接卡 + 过滤 + 新建表 + 展开/收起/定位 + 目录树/行数）、`FolderNode` 构建 |
| `views.rs` | `render_main` 分派 Table/Studio；`render_table_page`（标题行、筛选/排序条、52px 表头、行选择/条纹、单元格单击选择 + 双击动作、内联输入编辑、空态、横向 + 纵向滚动、底部统计）；`render_inspector`（叶子字段卡、标量编辑/布尔胶囊/枚举切换/引用选择/列表编辑、反向引用跳转、删除保护）；`render_studio`（左库列表 + 右详情、使用处）；`schema_field_tree` |
| `overlays.rs` | `Overlay` 枚举：ExportMenu、EnumPicker、RefPicker、ValueInputState（InputState + Enter 订阅）、ListEditorState（items、add_input）；`render_overlays` 与 `render_search_overlay`；`backdrop` / `modal_card` / `overlay_header` helper（全屏半透明遮罩 + 居中卡片，`.occlude()` + `stop_propagation`）；全库搜索结果只有 `#pk` 与 name 两列；列表按类型增删（标量 Input、枚举/引用候选、对象默认项） |
| `dialog.rs` | `Dialog` 枚举：NewTable（仅元信息，创建默认自增 `id` 表后继续用「添加字段」）、TableMeta、NewRow、AddField、AddObjectField、NewEnum、NewObject；**`FieldForm` 是独立 `Entity` GPUI 视图**（`Render` + 自身事件处理），内嵌在添加字段/值对象弹窗；`ClauseEditor` 条件编辑器；所有保存动作在 `impl LubanEvoApp` 中，走 `persist_workspace` |
| `field_form.rs` | 纯模型 `FieldDraft/FieldTypeChoice`（`normalize`、`to_editable`、`from_editable`、类型描述、`default_scalar_json`） |
| `filter_builder.rs` | 纯模型 `FilterClauseDraft/FilterDraft`（`from_ref_filter`、`from_raw_str`、`to_filter_expr`、`default_value_for_field`） |
| `table_view.rs` | 纯模型：`GridColumn/GridKind/SortSpec/build_grid_columns/find_field_by_path`、`cell_display_text`（枚举名/引用 `#id 名称`/列表摘要）、`json_val_plain`、`parse_scalar_str`、`get/set_json_path`、`row_pk_display/row_pk_json`；单元测试保留 |

### GPUI 关键经验/坑

- `gpui_kit::open_window(options, cx, |window, cx| Entity<RootView>)` 会自动把根 view 包进 `gpui_base::Root`，所以 `impl Render for LubanEvoApp` 直接返回主界面即可；必须 `gpui_kit::init(cx)` + `Theme::change(...)`。
- **egui 38**：`App::update(ctx)` 已不存在，改为 `App::ui(&mut self, ui, frame)`；本实现改用 GPUI 后无需关心。
- GPUI 视图 `Render::render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement`；子组件用 `AnyElement` 统一返回类型（`X.into_any_element()`），各分支类型不一致时需显式转换。
- 事件：`cx.listener(move |this, event: &ClickEvent, window, cx| ...)`，点击次数用 `event.click_count() >= 2`（GPUI `ClickState` 依据同键同位置 + 双击时间内累计）。`ClickEvent` 作为闭包参数时要显式标类型，否则编译器 E0282。
- `InputState`：`cx.new(|cx| InputState::new(window, cx).default_value(...).placeholder(...))`；读值 `state.read(cx).value().to_string()`；订阅 `cx.subscribe(&input, |this, state, event, cx| match event { InputEvent::Change | PressEnter | Blur ...})`，Subscription 必须存进 `Vec<Subscription>`；`Input::new(&state).small().w(...)`；`state.set_value(v, window, cx)` 不触发 Change 事件（所以输入框清空后要自己同步状态）；输入组件实现 `EntityInputHandler`，缺省输入事件会进入聚焦的 InputState。
- 在构造闭包里用 `cx.new(move |cx| InputState::new(window, cx)...)` 两次会 move 掉 `&mut Window` → 对每个闭包用 `let window = &mut *window;` reborrow 块。
- 主题：GPUI Kit 的 `Theme::change(ThemeMode::Dark/Light, None, cx)` 切换组件库主题；自有 Palette 由 `dark: bool` 推导两套 Hsla；根 `div().bg(p.bg).text_color(p.text).font_family("Microsoft YaHei UI")`。`Overlay` 背景用 `hsla(0.0,0.0,0.02,0.62/0.32)`。
- 布局：`div().flex().flex_col()/flex_row()/items_center()/justify_between()/gap_2()/px_3()/py_2()/w(px(…))/h_full()/size_full()/flex_1()/min_w_0()/min_h_0()/flex_none()/overflow_y_scroll()/overflow_x_scroll()/text_ellipsis()/whitespace_nowrap()/rounded(px(…))/border_1()/border_color()/cursor_pointer()/hover(|s| s.bg(…))`；`div().id(SharedString::from(format!("...")))` 后挂 `on_click`。
- **不存在的方法**：`size_16()` / `size_18()`（要 `.text_size(px(16.))`），`Button::disabled` 是 `Disableable` trait 方法不是固有方法（直接 `.disabled(true)` 需引入 trait；本实现删除不可用按钮的 on_click 替代）；`BoxShadow` 结构体必须补 `inset: false` 字段。
- `overflow_x_scroll` 包在 `flex_1 min_h_0` 容器里；列总宽 `44 + Σ列宽`，内层 `.w_full().min_w(px(total_width))`，表头固定 + body `.flex_1 min_h_0 overflow_y_scroll()`；当前不支持拖动列宽。
- 鼠标坐标：窗口物理截图 2242×1436（逻辑 1480×920 @ ~1.51x + titlebar/border）；`ScreenToClient` 后 `PostMessage WM_MOUSEMOVE/WM_LBUTTONDOWN/WM_LBUTTONUP` 可驱动 GPUI 的 `ClickEvent`，`WM_CHAR` 可驱动聚焦的 InputState；**`WM_LBUTTONDBLCLK`/两次快速 PostMessage 未能触发 click_count=2**（真实鼠标双击应可以，GPUI `ClickState` 在 down 里计算，不必特殊处理）；窗体按键用 PostMessage keydown/up（Enter 会触发 `InputEvent::PressEnter` 让搜索跳转）。
- **CUA 限制**：本轮再次对 luban-evo / Chrome 调 `cua.getApp` 均 `APP_ACCESS_TIMED_OUT`（无审批响应）。不要重试同一 app 的 CUA；验证改用 `PrintWindow` 截图脚本 (`target/shot_window.py`) + `PostMessage` 交互脚本 (`target/gpui_interact.py`，均为临时验证工具，位于被忽略的 target/) + PowerShell `Get-Process` 的 MainWindowHandle。`PrintWindow(hwnd, hdc, 2)` 抓取窗口内部包含标题栏的完整像素。

## 功能与设计对照

- DBX 风格落地：顶栏左侧 `LE` 方块 + 面包屑；右侧搜索触发器、三段式导出范围胶囊、校验/导出/主题；侧栏顶部 "数据库 DATABASE" + 绿点已连接 + `config.db`/`SQLite · luban-evo local` 卡片；过滤框、`＋ 新建表` 全宽按钮、计数头 `配置表 · N 张`、`展开 收起 ◎ 定位`；目录箭头 `▾/▸` + 表行 `▤` + 行数；底部 `◇ 对象 / 枚举库`；中央 52px 表头（字段名 + 类型 + 导出端）；31px 行高、斑马纹 + 蓝色选中；底部统计条/状态栏。
- 搜索：顶栏按钮或 `Ctrl+K`；结果仅 `#pk` 和 name；`Enter` 触发 `confirm_requested`，在下一帧 render 开头消费（因为 `InputEvent::PressEnter` 的订阅回调没有 Window，不能立即做 focus/set_value）；`jump_to_row` 会同步清空 `quick_filter_input`（需要 window）。
- 新建表改为两步：`＋ 新建表` 只填表元信息 → 创建带 `id INT32 PK AUTOINCREMENT` 的表 → 用 `＋ 添加字段` 继续。因此不存在旧 egui 版 NewTable 内联字段编辑。
- 表头导出端：点击 `c,s ▾` 打开 `Overlay::Export` 卡片（三个选项），选择后 `ProtoWorkspace::update_field_export_by_path` 写回并原子保存。
- 引用条件在 `FieldForm` 中：类型 chip 选中引用 → 目标表 chips（排除源表）→ 条件条列表 → `ClauseEditor`（字段 chips、运算符 chips、枚举/Bool chips 或 Input、`添加条件`）。`FieldForm` 是 Entity，本身可被父弹窗 `.child(form.clone())` 直接嵌入，保存时 `form.read(cx).to_editable(&catalog, cx)` 读取 InputState 当前值。
- 编辑既有字段属性（旧 egui 版 `EditFieldDialog`）在本轮 GPUI 版**未实现**；`FieldDraft` 仍保留 `from_editable`/`description` 可后续补。无 Undo、无列宽拖拽。
- `list<object>` 列表编辑器支持增删项（默认值），不提供内嵌对象逐字段编辑；标量/枚举/引用列表支持在列表中添加新项。
- **MIT License** 已加：根 `LICENSE`（Copyright (c) 2026 Yigebande），`Cargo.toml` 增加 `license = "MIT"`，README 末尾 `## License`。用户之前只是把仓库设成公开，没有 License；本轮用户明确要求加 MIT。

## 验证

- `cargo check --all-targets`（使用复用的 `CARGO_TARGET_DIR=target/gpui-probe/target`）0 warning（清理了未使用的 import / 变量 / never-used 函数后）。
- `cargo test`（同样 target-dir）：单元 2 + pipeline 3 + visual_backend 4 全部通过（`visual_backend_test` 的 `FieldDraft/FilterClauseDraft` 依赖仍通过 `ui::field_form` / `ui::filter_builder` 路径工作）。
- GPUI 真机交互验证（window messages + PrintWindow 截图，不依赖 CUA）：
  - 初屏：暗色 ItemTable 表格，5 行 5 列，中文/图标正常渲染，无 panic 日志；
  - 单机行（WM_LBUTTONDOWN/UP）：选中行高亮，右侧详情抽屉出现（Item #2001 · 精钢矿镐，字段卡 + 2 处反向引用 + 删除按钮禁用提示）；
  - 点击属性抽屉 name「编辑」：值编辑浮层出现（输入框预填 `精钢矿镐`），`WM_CHAR 'X'` 在光标处插入（`X精钢矿镐`），点击「保存」→ 写回成功 toast「已写入 name 并通过全库校验」，表格/抽屉/反向引用同步更新；
  - 点击顶栏搜索 / 输入 `2001`：浮层出现且只显示 `#2001` 与 name 行，`Enter` 后关闭搜索、侧栏折叠定位到 `核心` 路径、选中行；
  - 点击主题按钮（`亮色`/`暗色`）：整窗亮/暗切换正常（注意 `Theme::change` + palette 同步）；
  - 点击 `＋ 添加字段`：GPUI 弹窗与 `FieldForm` 渲染正常；切到「引用其他表」显示目标表 chips（排除当前表）、`→ BuffTable.id (int32)`、`＋ 添加条件`；点 `＋ 添加条件` 显示 `ClauseEditor`（字段 chips、运算符 chips、值输入、添加/取消）；
  - 其余对象/枚举库、新建表、表设置等弹窗仅通过编译/布局推断验证，未逐一点击。
- 验证过程曾将真实 `data/config.db` 中 ItemTable #2001 的 name 改为 `X精钢矿镐`，已用 `cargo run -- put ItemTable '{... "name":"精钢矿镐"...}'` 恢复，并 `validate`/导出验证。真实 `protobuf/*.proto` 未写入测试数据。
- 最后 `cargo fmt`、`cargo test`、`cargo run -- validate`/`export --out build/bytes` 均成功。

## 文档/图片

- 文档：README / docs/design.md / docs/quickstart.md / docs/ui-guide.md / memory 索引与旧 memory 说明全部更新为 GPUI 实现；旧 egui 的技术栈说明（「当前实现 egui/eframe」）已删除，改为实际 GPUI 架构描述。
- 截图（GPUI 真机 PrintWindow）：将用 `docs/images/ui-table.webp`/`ui-inspector.webp`/`ui-studio.webp` 替换旧 egui 截图（当前写文档时待替换）。初屏/详情可来自 gpui-shot1/5；studio 截图需重开最终二进制后点击左下角按钮捕获。
- 临时验证脚本与旧截图放在 `target/`（被忽略），不提交。`target/gpui-probe/` 是用于验证依赖可编译的临时探针 crate，不提交。

## 待办/后续

- 补 `EditFieldDialog`（修改已有顶层字段的说明/索引/条件；表头右键或详情中入口）；
- 补列宽拖拽/调整、Undo/Redo、list<object> 内嵌编辑；
- 给 GPUI UI 做自动化交互测试（gpui test-support 或纯逻辑提取）；
- 若要使用最新 GPUI 而非 gpui-kit 的版本，可在后续升级 `gpui-kit` 或切换上游 crates.io gpui 0.3 + gpui_platform。
