# 2026-12-23：目录管理（新建 / 重命名 / 删除）+ 表说明内联编辑 + 移除表设置

## 用户诉求

- 右键菜单的「表设置」没有必要；里面「所在目录」拖放即可修改，「表说明」打开表之后在表页标题行直接改就行。
- 当前无法新建目录、删除目录或重命名目录，需要补齐这些功能。

## 实现决策

### 移除表设置

- `TableContextMenu` 去掉 `表设置…` 项；表页标题行去掉 `表设置` 按钮。
- 删除 `Dialog::TableMeta`、`TableMetaState`、`open_table_meta_dialog`、`render_table_meta_dialog`、`save_table_meta` 整条旧表单路径。
- `ProtoWorkspace::update_table_meta(table_name, folder, desc)` 保留为底层 API（表说明 / 新建表仍调用），但不再有独立设置弹窗。`move_table_to_folder` / 拖放继续负责改目录；表说明改由表页内联编辑。

### 表说明内联编辑

- `app.rs` 新增 `TableDescEdit { table_name, input: Entity<InputState> }` 状态字段 `table_desc_edit: Option<TableDescEdit>`。
- `start_table_desc_edit(window, cx)`：点击表标题行的说明文字 -> 原位变 `Input`（预填当前说明，placeholder `表说明（可选）`），订阅 `InputEvent::PressEnter / Blur -> commit_table_desc_edit`。
- `commit_table_desc_edit(cx)`：trim 后与当前 `TableMeta.desc` 比较；没变直接关闭；变了克隆 workspace → `update_table_meta(table_name, 现有 folder, 新说明)` → `persist_workspace(ws,false)`（只写 proto，不迁移 SQLite）；成功清空编辑态并 toast；失败保留输入状态（toast 红色错误）。
- `cancel_table_desc_edit(cx)`：Esc（全局键盘）清空编辑态，丢弃未提交文本。
- 表标题行说明区域加 `.id("table-desc-edit").cursor_text().hover(|s| s.bg(p.hover)).on_click(...)`；空说明显示 `添加表说明…`。`activate_table` / `after_history_apply` / `open_table_structure` 会清空编辑态。

### 目录元数据持久化（空目录也可保存）

- `protobuf/luban_evo.proto` 新增：
  - `message FolderMeta { repeated string paths = 1; }`
  - `extend google.protobuf.FileOptions { FolderMeta folders = 50002; }`
- `tables.proto` 文件级选项形如：
  ```
  option (luban_evo.folders) = {
      paths: "战斗"
      paths: "战斗/效果"
      ...
  };
  ```
  已在真实 protox 编译验证（测试 + UI 都通过）。
- `SchemaCatalog.folders: Vec<String>`：加载时把文件 option 的 paths 与所有表 `folder`（都展开祖先链）取并集，BTreeSet 排序；`all_folders()` 返回 `folders ∪ 表目录祖先`。
- `ProtoWorkspace.folders: Vec<String>`：`from_catalog` 复制；`render_tables_proto` 在 imports 后写上述 option。
- `normalize_folder_path` 提为 `schema.rs` 的 pub 函数；新增 `validate_folder_path`（拒绝空、`.`、`..`、控制字符；支持多级 `/`，反斜杠归一为 `/`）、`folder_ancestors`（含自身的祖先链）。`proto_writer.rs` 原私有 `normalize_table_folder` 删除，改调用 schema 的 `normalize_folder_path`。
- 工作区目录操作（`proto_writer.rs`）：
  - `all_folder_set()`：`folders` + tables.folder 的完整祖先集合。
  - `register_folder_path`：`add_table` / `update_table_meta` / `move_table` 后登记目录到 `folders`（新表或拖放到目录自动有目录记录）。
  - `create_folder(parent, name) -> Result<String>`：校验 name；支持 `a/b` 多级；父目录必须已存在（相对多层可自动补齐）；已存在则报错；把完整祖先链合并进 `folders`。
  - `rename_folder(old_path, new_name) -> Result<String>`：只允许改最后一段名称；禁止 `/`、空、`.`/`..`；新路径已存在则报错；用前缀 rebase 同时更新 `folders` 与所有 `tables[].folder`（子目录与表路径一起改）；表顺序/数据不变。
  - `delete_folder(path) -> Result<usize>`：删除目录及所有子目录路径记录，树内表（含子目录表）的 `folder` 改为被删目录的上一级（顶层变成 `""` 根级）；返回移动表数；表不删除、顺序不变。
- `app.rs::all_folder_paths(catalog)` 改为 `catalog.all_folders().into_iter().collect()`（包含空目录）。
- `FolderNode` 新增 `insert_folder(&[&str])` 递归创建空目录节点；`render_sidebar` 在无筛选时先插入 `catalog.folders` 再插入表节点；筛选非空时保持只显示匹配表相关的目录。
- 侧栏 `＋ 新建表` 改成和 `＋ 目录` 并排的按钮（外层层 `div().flex_1().min_w_0()`，Button 本身没有 `.flex_1()` 方法）。`＋ 目录` 调 `open_new_folder_dialog(app, None, window, cx)`。

### 目录右键菜单与对话框

- 新文件 `ui/folder_actions.rs`：
  - `FolderContextMenu { folder, x, y }`；`LubanEvoApp.folder_context_menu: Option<FolderContextMenu>`。
  - `open_folder_context_menu(folder, position, window, cx)`：校验目录存在、清除 overlay/dialog/search/drag_hover/table context_menu、按 viewport clamp；设置 folder menu。
  - `render_folder_context_menu`：header 显示完整目录 + `N 张表`（包含所有子目录表数）；菜单项 `新建子目录…` / `重命名…` / `删除目录…`；使用全屏透明 backdrop 关闭；外观与表右键菜单一致（w 218）。
  - `table_actions.rs` 的 `menu_item` / `menu_divider` 改为 `pub(crate)` 供复用。
- 目录行（`app.rs::render_folder_tree`）加 `.on_aux_click(...)`：右键调用 `open_folder_context_menu(&path, event.position(), window, cx)`。
- `app.rs::render()` 在表右键菜单后追加 `folder_context_menu` 渲染；Esc 分支先处理 folder menu 再处理 table menu；`open_table_context_menu` 清空 folder menu、`open_folder_context_menu` 清空 table menu。
- `dialog.rs` 新增：
  - `Dialog::FolderName(FolderNameState { parent, old_path: Option<String>, name, error })`：新建或重命名共用；`open_new_folder_dialog`（root 或 parent）、`open_rename_folder_dialog`（预填最后一段叶子名）。`render_folder_name_dialog` 标题 `新建目录` / `新建子目录 · 父目录` / `重命名目录 · 旧路径`，输入 `目录名`；rename 时有一行提示「只改最后一段名称，子目录与其中的表会一起更新」；按钮 `取消` / `创建` 或 `重命名`。
  - `Dialog::DeleteFolder(DeleteFolderState { path, table_count, error })`：`open_delete_folder_dialog` 计算整个子树的表数量；`render_delete_folder_dialog` 显示影响：`其中 N 张表会移到上一级（父目录或根目录），表与数据不会被删除。` 空目录显示「目录内没有表，只删除目录本身。」；`删除目录` 为 danger 按钮。
  - `save_folder_name(window, cx)`：读 name、旧路径/父目录，克隆 workspace 调 rename/create → `persist_workspace(ws,false)`；成功关闭弹窗、清空目录过滤（同时 `sidebar_filter_input.set_value("", window, cx)`）并 toast；失败保留弹窗，`d.error=Some`。
  - `save_delete_folder(cx)`：workspace.delete_folder → persist false；成功关闭弹窗并按 moved 数显示 toast；失败保留弹窗并显示错误。
- `open_add_field_dialog` 等原有逻辑不受影响；所有目录保存都走 `WorkspaceDbMigration::None`，不迁移 SQLite 行。

## 测试

- 新增 `tests/folder_management_test.rs`（5 个）：
  1. `empty_and_nested_folders_roundtrip_through_proto_and_catalog`：创建根空目录 `新目录`、在 `运营` 下创建多级 `新子/更深`；validate_and_save 后 catalog.folders / all_folders 包含，表 folder 不变；tables.proto 含 option 和 paths；重新 load 保持；重载后可继续在 `新目录` 下建 `下一级`。
  2. `renaming_folder_rebases_all_descendant_folders_and_table_paths`：先建 `运营/暂存`，把 `运营` 改为 `业务`；Task/Activity folder → `业务/玩法`，Item/Buff 不变；folders 旧前缀全部替换；展示顺序不变；重载保持。
  3. `deleting_folder_moves_subtree_tables_to_parent_and_keeps_siblings`：建 `核心/空子`，删 `核心/道具` 返回移动 2；Item/Tool folder 变 `核心`，其他表不变；`核心/空子` 留存；`核心/道具` 移除；顺序不变。
  4. `folder_operations_reject_invalid_or_conflicting_input_without_mutation`：重复创建、`..`、`a/../b`、控制字符、缺失父目录、重命名到已有目录（战斗→核心）、带 `/`、`..`、源不存在、删不存在、删/重命名根目录都报错，folders 与 tables 完全不变。
  5. `updating_description_keeps_folder_metadata_and_tables_stable`：`update_table_meta(..., 核心/道具, "  新的道具说明  ")` 后 trim 存 desc、folder / folders 不变。
- `cargo fmt --all`、`cargo check --all-targets --target-dir target\agent-target` 无警告。
- `cargo test --target-dir target\agent-target` 全绿：lib 单测 6 + auto_increment_start 4 + field_management 8 + folder_management 5 + pipeline 3 + table_management 5 + visual_backend 5 = **36 个**。

## 真实窗口验证（`target/folder-ui` 独立沙盒，新构建 `target/agent-target/debug/luban-evo.exe`）

- 主表页标题行不再有 `表设置` 按钮；显示表说明可直接点击。右键 ItemTable 的菜单为：打开 / 表结构… / 重命名… / 移出目录 / 复制表名 / 删除表…（无表设置）。
- 点击标题行说明 → 出现原位带蓝色 focus ring 的 Input；Ctrl+A 输入 `新的道具说明` 回车 → 状态栏「已更新 ItemTable 的表说明」，tables.proto 的 `TableMeta` desc 改成新文字、folder/order 保持不变；`validate` 通过。
- 点击侧栏 `＋ 目录` → 「新建目录」弹窗输入 `新目录`、点 `创建` → 侧栏出现计数 0 的空目录；tables.proto 出现 `option (luban_evo.folders)` 含 paths: `新目录` 和原有各级目录；状态栏「已创建目录 新目录」。
- 右键空目录 `新目录` → 菜单「新目录 / 0 张表」+ 新建子目录… / 重命名… / 删除目录…。点重命名 → 弹窗标题「重命名目录 · 新目录」预填 `新目录`，改为 `临时目录` 确认 → proto folders 中 `新目录` 换为 `临时目录`。
- 右键 `临时目录` → 删除目录 → 确认框「删除目录 临时目录 及其所有子目录？」/「目录内没有表，只删除目录本身。」→ 确认后目录消失，proto folders 中无 `临时目录`。
- 右键 `运营`（2 张表）→ 重命名… → 改 `业务` → proto folders `运营`/`运营/玩法` 变成 `业务`/`业务/玩法`，TaskTable/ActivityTable folder → `业务/玩法`；订单顺序不变。测试时曾误点新建子目录而出现 `业务/业务` 空目录，是脚本坐标错误，不是功能 bug。
- 空目录新建/重命名/删除均写入 tables.proto，`validate` 全库通过。

## 文档

- `docs/ui-guide.md`：安全提示、界面地图、表右键菜单移除表设置；3.1 去掉表设置描述；新增 `3.4 表说明与目录管理`（表说明内联、目录新建/重命名/删除规则）；原 3.4 表结构页 → 3.5，原 3.5 自增起点 → 3.6；删除 5.4 表设置；更新已知边界；增加内联说明与目录右键菜单截图。
- 更新截图：`docs/images/ui-table.webp`（新主界面）、`ui-context-menu.webp`（无表设置的新菜单），新增 `ui-table-desc-edit.webp`、`ui-folder-menu.webp`。
- `docs/design.md`：新增 `folder_actions.rs`、更新 `dialog.rs` / `views.rs`、新增「表说明与目录元数据」数据流；`docs/quickstart.md` 和 `README.md` 同步。

## 注意事项

- 空目录用 `tables.proto` 文件级 `(luban_evo.folders)` option 持久化；`FolderMeta` 是 `luban_evo.proto` 的新消息 + FileOptions extension 50002。不要再使用单独的文件夹 JSON/数据库侧表。
- `create_folder` 父目录存在性检查用的是「传入的 parent」而不是相对路径展开后的直接父级，否则 `create_folder("运营","新子/更深")` 会误报（测试踩过）。
- `Button` 没有 `.flex_1()`；侧栏并排按钮外层包 `div().flex_1().min_w_0()`。
- 用户原有未提交 `protobuf/game_config.proto`、`protobuf/tables.proto` 未改动、未暂存、未提交；`protobuf/luban_evo.proto` 本轮改了 FolderMeta 扩展，可提交。
- 本轮提交建议：`feat: add folder management and inline table descriptions`（以实际 git log 为准）。构建/测试继续用 `target/agent-target`。
