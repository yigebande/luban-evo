# 2026-12-21 开发记录：可视化多维配置表编辑器（当前 egui/eframe 实现；目标技术栈 Rust GPUI）

> 术语更正（用户反馈）：`AGENTS.md` 中的视觉交互层技术栈应为 **Rust GPUI**（Zed 的 GPUI），不是 "Rust GPU"。本轮（首版）落地的 `src/ui/` 当时依赖 egui/eframe（上一轮中断工作中已引入）；用户随后要求用 GPUI 重写，**当天已完成迁移，见 [2026-12-21-gpui-rewrite.md](./2026-12-21-gpui-rewrite.md)**。本文保留为首版 egui 实现的历史记录，其中模块/代码路径仅适用于迁移前。

## 本轮目标（来自用户）

在已有 proto 表头 + SQLite 存储 + bytes 导出管线之上，完成「可视化界面 / 多维表格」第一版：

1. 侧边栏目录树：展开、收起、筛选、定位当前打开文件所在目录；多张表可归入同一文件夹；
2. 可视化自定义 object 树（值对象）与枚举，供新建表格/添加字段复用；只用基本类型时可直接在表头处选择；
3. 引用字段可加条件判断（`=` / `!=` / `>` / `>=` / `<` / `<=` / `IN` / `NOT IN`，AND 组合）并按条件过滤候选；
4. 每个表头标明并可用下拉框修改导出端：`c` / `s` / `c,s`，默认 `c,s`；
5. 主键 ID 索引搜索 + `name` 全局搜索（结果只展示主键 ID 与 name）；基本类型/枚举列可按当前表头升序/降序。

## 完成内容

### 1. 承接上一轮中断的未提交工作并收口

- 上一轮（Antigravity / Gemini）已留下：`FieldMeta.export/TableMeta.folder`、`ProtoWorkspace`（`src/proto_writer.rs`）、`storage` 的 `query_rows_sorted/global_search/query_ref_candidates/find_backlinks/load_display_name_map/table_row_count`、`export_all_bytes_scoped` 与 `generate_rust_scoped/generate_ts_scoped`，以及未接线也从未编译通过的 `src/ui/{theme,sidebar,filter_builder,inspector,search}.rs`。
- 本轮修复了这些旧 UI 文件在 **egui 0.38 / eframe 0.38** 下的编译问题：
  - `App::update(ctx, frame)` 已改为 `App::ui(&mut self, ui, frame)`；侧边栏/顶栏用 `egui::Panel::left/top/... .show(ui,..)`（不再有 `SidePanel::left(ctx,..)`）；
  - `Window::open(&mut open)` 与在内容闭包里写 `open = false` 的借用冲突 → 用 `close_clicked` 标记；
  - `FieldKind::List(Box<ListItemKind>)` 在 Rust 2024 match ergonomics 下的模式匹配写法；
  - `ui.checkbox(&mut b, if b {...})` 借用冲突、`items.iter_mut()` 与 `items.len()` 冲突、`state.filter_text` 借用冲突、表格行 JSON 与 `&mut state` 冲突；
  - `Id::new` 弃用 → `Id::unique`。
- 新增 `pub mod ui`（`src/lib.rs`）、`ui` 子命令（`src/main.rs`）：
  `luban-evo [--proto-dir ... --tables-proto ... --db ...] ui [--table <Name>]`。

### 2. 新建的 UI 核心模块（`src/ui/`）

| 文件 | 说明 |
| :--- | :--- |
| `mod.rs` | 模块声明、`EditorConfig`、`run_editor`（eframe 窗口 1480×920，最小 1120×700，App id `luban-evo`） |
| `app.rs` | `LubanEvoApp` 根状态 + eframe `App::ui`；`reload_table`（ORDER BY 排序 → 当前表快速筛选 → 外键名字映射 → backlinks）；`persist_workspace` 原子保存/回滚；动作分发、顶栏/底栏/抽屉渲染 |
| `table_view.rs` | 多维表格视图：`TableViewState`、`GridColumn`（flatten + list 列）、`TableAction`；`egui_extras::TableBuilder`（粘性表头、列宽拖拽、斑马纹、选中）；表头导出端 ComboBox、可排序列表头（▲/▼/取消）、快速筛选、空表占位、**列宽超出时用 `ScrollArea::horizontal` + 固定宽度子 Ui**、表格下方统计条（固定高度子 Ui 防止被表格挤走） |
| `field_form.rs` | `FieldTypeChoice`（8 种）、`FieldDraft`（`new/new_primary_key/from_editable/normalize/to_editable`）；`render_field_draft` 统一字段表单；`describe_editable_type/describe_schema_type/ref_filter_raw` |
| `dialogs.rs` | `Dialogs` 状态容器与所有弹窗：`NewTableDialog`（含内联字段编辑）、`AddFieldDialog`、`TableMetaDialog`、`EditFieldDialog`（导出端/索引/说明/引用条件编辑）、`EnumEditorDialog`、`ObjectEditorDialog`（新建值对象）、`AddObjectFieldDialog`、`NewRowDialog`（非自增主键） |
| `studio.rs` | 对象与枚举库：左侧库列表（值对象/枚举）、右侧对象树详情（递归层级、使用处表可点击跳转）、枚举详情；新建/编辑/加字段动作 |
| 旧文件收口 | `theme.rs` 增加 `ctx.set_theme(ThemePreference::Light/Dark)` 并把 `visuals.table` 的 header/stripe/hover/selected/stroke 全部按 Palette 设置；`search.rs` 移除结果行右侧表名胶囊（只显示 #ID 与 name，表名仅悬停提示）；`inspector.rs` 主键全部只读；`sidebar.rs` 顶部标题由重复的 luban-evo 改为「配置表」 |

### 3. 关键设计决定

- **egui 0.38 主题坑**：`Context` 有独立 `dark_style/light_style`，`set_global_style` 只写当前 theme；首帧系统 theme 若从 fallback 切换会吃掉自定义 style。必须在 `apply_theme` 里显式 `ctx.set_theme(...)` 后再 `set_global_style`，并同时配置 `visuals.table` 各项颜色。这是本轮 UI 看起来像「默认蓝色选中行」的根因。
- **工具栏布局坑（0.38）**：不能在顶层直接用 `ui.with_layout(right_to_left, ...)` 包整行（会占满剩余高度导致页面垂直居中/挤成窄条）。正确方法：`ui.horizontal` 内先 `allocate_ui_with_layout(vec2(left_width, 30.0), ...)` 给标题/说明固定剩余宽度，再用 `with_layout(right_to_left, ...)` 放按钮；说明用 `Label::truncate()`。
- **空表表头坑**：`TableBuilder.header(...)` 后必须 `.body(|_body| {})` 才会完成布局/保留表头高度；只画 header 会被后续空态卡片覆盖。
- **表格高度与统计条**：给表格套固定高度 `allocate_ui_with_layout(vec2(width, grid_height),...)`，`grid_height = ui.available_height() - 30`；`TableBuilder` 设置 `.max_scroll_height(grid_height)` / `.min_scrolled_height(...)`；否则 TableBuilder/横向 ScrollArea 撑满剩余高度把统计条顶出屏幕。
- **水平滚动**：egui_extras TableBuilder 没有内置横向滚动；当 `42 + Σ列初始宽 > 可用宽` 时用 `ScrollArea::horizontal().id_salt(...).max_height(grid_height)` 包裹并 `ui.set_width(total_width)`；否则按可用宽拉伸。
- **原子保存**：`persist_workspace(candidate, migrate_db)`：暂存目录完整编译校验 → 写真实 `game_config.proto/tables.proto` →（可选）`db.sync_schema` → `db.validate_all`；任一步失败恢复 proto 旧文本与 SQLite 备份（先置 in-memory placeholder 释放连接，再写回旧字节并重新打开），恢复 workspace/catalog 后重载状态。`migrate_db=false` 用于只改导出端/说明/条件的保存（不触碰 DB）。
- **Schema 增量边界**：UI 不提供字段/表/对象/枚举改名或删除；值对象只支持追加字段（通过 `sync_schema` 对使用处无损加列）。给已有数据表添加必填引用列导致校验失败时，整次保存回滚。非自增主键表通过 `NewRowDialog` 先输入主键。
- **UI 侧初始化行**：`build_default_row` 按表头填默认：基本类型默认 0/空/false；枚举取编号 0 项；引用取 `query_ref_candidates` 第一个（无候选给出明确错误）；对象递归；list 空数组；自增主键省略，让 SQLite `AUTOINCREMENT` 分配。
- **排序**：`toggle_sort` 升序→降序→取消；仅 `LeafKind::Scalar(非 Bytes)/Enum` 可排（引用列不参与）；枚举按数值（`Unknown 0 < White 1 ...`）排。排序在 SQLite `ORDER BY` 完成，次键主键升序。
- **全局搜索**：`Ctrl+K`（`modifiers.command`）或顶栏按钮；`render_global_search` 返回 `GlobalSearchHit` 后 `jump_to_row`：切表、清筛选/排序、选中行、开详情、`sidebar.locate_table` 展开并滚动高亮、`scroll_to_pk` 一次性滚动。
- **`ProtoWorkspace::update_field_export_by_path`**（本轮新增于 `proto_writer.rs`）：支持表头中值对象子字段（如 `condition.min_level`）的导出端修改；按消息名逐段下钻 `EditableFieldType::Object/ListObject`，找不到返回明确错误。旧 `update_table_field_export` 复用该逻辑。
- **`FieldDraft::to_editable`**：在写 proto 前做字段名、枚举/对象/引用必须选择、主键标量限制、自增仅整数主键、值对象字段禁用列表等中文校验；`normalize` 自动把无效选择回退到 catalog 第一项并维护主键/自增互斥。
- **引用条件构造器接入**：用于新建表字段编辑、添加字段、添加值对象字段、以及表头右键「编辑字段属性…」；`update_table_field_meta(..., new_filter: Some(expr))` 允许清空条件 → 空字符串 → schema 解析为 `None`。
- **文本输入**：egui 的 TextEdit 在 AccessKit 下可用 UIA `setValue` 注入，适合自动化验证；`Ctrl+K`/`Esc`/`Tab` 键事件有效。窗口定向 `typeText` 对 eframe 0.38 不生效（PostMessage 未产出 WM_CHAR），未使用系统输入。

### 4. 验证过程与结果

- `cargo check --all-targets` 0 warning；`cargo build` 通过。
- 新增单元测试：`ui::table_view::tests`（2 个：grid 列/导出端/排序标志、嵌套 path 更新）、`ui::theme::tests`（theme 设置 selection/table 选中色）；`tests/visual_backend_test.rs`（4 个：导出端 .bytes 与 TS 类型裁剪、global_search/sort/backlinks、workspace 往返新建枚举/对象/表 + 嵌套导出端修改、FieldDraft 引用条件转换）。连同原有 `tests/pipeline_test.rs` 3 个全部通过（`cargo test`：3+3+4=10 个测试全部 ok）。
- 通过 CUA 在 **临时沙盒副本**（`target/ui-sandbox/protobuf` + `target/ui-sandbox/config.db`，不污染真实 proto/DB）实际运行并验证：
  - 侧边栏目录展开/收起/定位/新建表定位到「核心/装备」；
  - 新建 `EquipmentTable`（`Equipment` / `equipments`，目录 `核心/装备`）：id 自增主键 + name(string,index) + item_id(引用 ItemTable, 条件 `kind = Tool`，实时 2/5 匹配) + quality(枚举 Quality) + reward(对象 Reward 展平为 `reward.item_id`、`reward.count`)；保存成功写回 proto 并建 SQLite 表；
  - 新增行（自增 id=1、引用自动取首个合法候选 #2001/ #1001）→ 详情抽屉改 name 为「苍蓝之剑」→ 删除行 → 空表表头+空态卡片；
  - 枚举列 quality 升序/降序排序、name 快速筛选（1/5 行）、`Ctrl+K` 打开/`Esc` 关闭、全局搜索 2001 命中 #2001 精钢矿镐并跳转选中；
  - 表头导出端下拉把 quality 从 c,s 改为 s（写回 proto），添加字段 note(string, c 仅前端) 成功迁移且旧数据仍在；
  - 对象/枚举库：Reward/TaskCondition 树展示与使用表跳转；新建对象/枚举编辑器；深色主题切换。
- 真实工作区仅做只读导航、搜索与截图；未向真实 `protobuf/*.proto` 或 `data/config.db` 写入测试数据。`build/bytes` 保持与真实数据一致（如被沙盒导出覆盖，需从真实库重新 `cargo run -- export`）。

### 5. 文档

- 新增 [docs/ui-guide.md](../docs/ui-guide.md)：启动、界面地图、常用操作、表头与导出端、新建表/引用条件、对象/枚举库、校验/导出/回滚、无感设计对照、已知边界。
- 更新 [docs/design.md](../docs/design.md)：视觉交互层不再是「后续阶段」，新增第 6 节（模块划分、数据流图、关键约定与安全边界）。
- 更新 [docs/quickstart.md](../docs/quickstart.md)：新增 3.5 可视化编辑器上手与测试覆盖条目。

### 6. 已知边界 / 后续可做

- 无 Undo/Redo 栈；无字段/表/对象/枚举重命名/删除；对象仅追加字段（避免 SQLite 旧列 NOT NULL 破坏已有数据）。
- 非自增主键行要手填主键；引用条件构造器仅支持目标表顶层基本类型/枚举列（与 `parse_ref_filter` 现有约束一致）。
- 导出目录 UI 固定 `build/bytes`（相对 cwd）；Web 版未做。
- 若新增值对象被多个已有数据表使用且新增引用列无合法候选，会校验失败并回滚（符合预期，但可读错误提示依赖 `sync_schema`/`validate_all` 文案）。
- 侧边栏 `expanded_folders` 在目录改名后可能保留旧路径（无功能影响，`locate` 会重新展开新目录）；可在后续清理。
