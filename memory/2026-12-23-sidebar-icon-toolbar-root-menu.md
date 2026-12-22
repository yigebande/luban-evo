# 2026-12-23：侧栏 VSCode 风图标按钮 + 目录树空白处根目录菜单

## 用户诉求

1. 把「新建表」和「新建目录」两个文本按钮改为 VSCode 风格的图形图标。
2. 右击文件栏空白处（根目录）时，也出现「新建表」「新建目录」菜单项。
3. 完成后提交并 push 到 GitHub（origin: https://github.com/yigebande/luban-evo.git）。

## 图标按钮实现

- 换成 gpui-kit 自带的 Lucide 图标（不再手绘）：
  - `gpui_kit::component::Icon::new(gpui_kit::assets::IconName::FilePlus)` / `FolderPlus`，`.with_size(px(15.)).text_color(p.text2)`。
  - 在 `src/ui/mod.rs` 的 `run_editor` 把 `.with_assets(gpui_kit::assets::Assets)` 改为 `.with_assets(gpui_kit::assets::AllAssets)`：`Assets` 只包含组件默认图标，不含 `FilePlus` / `FolderPlus`；`AllAssets` 才包含完整 Lucide catalog。否则图标会渲染空白。
  - `app.rs` 新增 `use gpui_kit::component::{Icon, Sizable};`；注意原 app.rs 已有 `use gpui_kit::component::Sizable;`，加新导入时删掉旧的避免 E0252 duplicate。
- 新组件 `components::icon_button(id, tooltip, p) -> Stateful<Div>`：22×22、圆角 4、无边框，hover 时 `bg(p.hover)`，使用 GPUI `.tooltip(move |_, cx| cx.new(|_| TextTooltip { text: tooltip }).into())`；配套 `components::TextTooltip { text: &'static str }`，Render 为小号面板色 pill。
- 位置：侧栏第一行「数据库 DATABASE」右侧、绿色「已连接」之后，两个图标紧挨着：
  - id `sidebar-new-table`：FilePlus，提示「新建表」，点击 `open_new_table_dialog`。
  - id `sidebar-new-folder`：FolderPlus，提示「新建目录」，点击 `open_new_folder_dialog(this, None, window, cx)`。
- 删掉原来占一整行的两个文本按钮（`＋ 新建表` / `＋ 目录`）及其中间容器；用 `div().flex_row().items_center().gap_1()` 把已连接指示与两枚图标组合在右侧。侧栏树因此多出约 40px 纵向空间。
- 实测截图里图标正确渲染：文件轮廓 + 加号、文件夹 + 加号；hover 截图里 tooltip「新建表」出现在图标上方。

## 根目录空白处右键菜单

- `FolderContextMenu { folder: Option<String>, x, y }`：`None` = 根目录（空白处）；`Some(path)` = 目录行。
- `folder_actions.rs` 重构：
  - `open_folder_context_menu(folder, position, window, cx)`：仅当 folder 非空且存在于 `catalog.folders` 时，调私有 `open_sidebar_context_menu(Some(folder), ...)`。
  - 新 `open_root_context_menu(position, window, cx)`：调 `open_sidebar_context_menu(None, ...)`。
  - `render_folder_context_menu`：
    - 根菜单（folder None）：header 标题 `配置表` + `N 张表`（`catalog.tables.len()`）；菜单项 `新建表…`（id `ctx-root-new-table`）→ `open_new_table_dialog`；`新建目录…`（id `ctx-root-new-folder`）→ `open_new_folder_dialog(None)`。
    - 目录菜单（folder Some）：保持原 header 路径 + 子树表数，项 `新建子目录…` / `重命名…` / `删除目录…`。
    - 根菜单 id `root-context-menu` / backdrop `root-context-backdrop`；目录仍 `folder-context-menu` / `folder-context-backdrop`。
- `app.rs::render_sidebar`：`sidebar-scroll`（list 容器，flex_1 填满剩余高度）加 `.on_aux_click(...)` → 若右键则 `this.open_root_context_menu(event.position(), window, cx)`。这就是「文件栏空白处」。
- **避免子项右键冒泡覆盖根菜单**：目录行与表行已有的 `.on_aux_click` 中在分支内加 `cx.stop_propagation()`。否则右键表/目录行会先打开对应菜单，又被父级 sidebar-scroll 的 handler 替换成根菜单。实测目录行菜单、表行菜单仍保持原样，只有空白处出现根目录菜单。
- 打开根菜单仍走 `open_sidebar_context_menu`，统一关闭 overlay/dialog/search/drag_hover/table context_menu；Esc 分支已有 `folder_context_menu` 判断。
- 根菜单在 docs 截图中位于 sidebar 空白处，header `配置表 / 5 张表`，选项 `新建表…`、`新建目录…`。实测两项分别打开「新建配置表」弹窗和「新建目录」弹窗。

## 验证

- `cargo fmt --all`。
- `cargo check --all-targets --target-dir target\agent-target` 无警告。
- `cargo test --target-dir target\agent-target` 全部通过（36 个：lib 6 + auto_increment_start 4 + field_management 8 + folder_management 5 + pipeline 3 + table_management 5 + visual_backend 5）。
- 真实窗口（`target/icons-ui` 沙盒、新构建）：
  - 侧栏头部显示两枚 Lucide 图标，旧的文本按钮行已消失；悬停「新建表」显示 tooltip；点文件加号打开新建表弹窗。
  - 右键 `sidebar-scroll` 空白处 → 根菜单 `配置表 5 张表 / 新建表… / 新建目录…`；点两项分别打开对应弹窗。
  - 右键目录行仍打开 `新建子目录… / 重命名… / 删除目录…`；右键表行仍打开表菜单（没有根菜单覆盖），验证 `stop_propagation` 生效。
  - 空目录 `22`（用户本地已存在于 `protobuf/tables.proto` 的 `(luban_evo.folders)`，不是本次代码改动）正常出现在树中，顺带验证用户当前的目录元数据格式被正常读取。
- 文档截图（`target/icons-docs-ui` 沙盒，副本中临时删除了用户本地的 `paths: "22"` 仅用于干净截图；真实 protobuf 未动）：
  - 更新 `docs/images/ui-table.webp`、`ui-context-menu.webp`、`ui-folder-menu.webp`、`ui-table-desc-edit.webp`；
  - 新增 `docs/images/ui-root-context-menu.webp`（空白处根菜单）。
  - `docs/ui-guide.md`：界面地图、右键菜单表、3.4 新建目录、5.2 新建表入口、已知边界全部改为描述图标按钮 + 悬停提示 + 根目录空白右键；导入新截图；`docs/design.md` 更新 components / folder_actions / 新增 VSCode 风格侧栏入口条目；`README.md` / `docs/quickstart.md` 同步。

## 仓库 / 提交 / push

- 本提交只应包含本轮（+ 之前已提交的 5 个 commits 一起 push）：`components.rs`、`app.rs`、`folder_actions.rs`、`ui/mod.rs`、docs/README/quickstart/design/images、memory 新文件。
- **不要 stage 用户仍处于未提交状态的 `protobuf/game_config.proto` 与 `protobuf/tables.proto`**。其中 `tables.proto` 已经带有用户通过程序保存的 `option (luban_evo.folders)`（含 `paths: "22"`）、`order` 等：用户自己的改动，保持原位。
- 提交后执行 `git push origin main`（远端 https://github.com/yigebande/luban-evo.git）；推到 origin/main 时会把此前 5 个提交也一并推上。
