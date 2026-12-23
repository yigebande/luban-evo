# 2026-12-24：范围拖选去掉跟随浮层，数据行取消拖动换位

## 需求与取舍

- 在尚未选中任何单元格时按住左键拖选，指针旁会出现“选择范围”胶囊，遮挡数据并像可点击按钮；期望是只看到选区高亮，手感接近电子表格。
- 选中的行号可被直接拖到别处换位，容易误操作。数据行不应可拖动，改变位置沿用整行复制 / 剪切后粘贴。
- 曾把行值编辑器改成底部横向属性带并实机检查；多字段表会显著压缩网格高度，用户明确否决。最终完整恢复原右侧 344px 属性抽屉及其就地编辑状态，不保留底部布局代码或文案。

## 网格交互（`src/ui/grid_ops.rs`、`src/ui/views.rs`）

- `GridRangeDragPreview` 改为 `GridSelectionDragPreview`：仍借 GPUI 的 drag session 接收跨单元格指针移动，但 `Render` 只返回 0×0 的透明空 `div`，因此不会绘制跟随指针的按钮、阴影或背景。单元格光标改为 `Crosshair`，提示可拖选而不是可抓取按钮。
- 删除 `GridRowDragPayload`、`GridRowDragPreview`、行号的 `.on_drag(...)`，以及真实行 / 空槽根节点的 `.on_drop(...)`；行号与空白行不再触发 `move_grid_row_to_slot`。操作条 `上移` / `下移` 与整行复制 / 剪切 / 粘贴仍保留，底层仍生成 `UndoEntry::Reorder`。
- 真实单元格在左键 `on_mouse_down` 就建立当前单元格锚点；`on_click` 仍负责松手后的普通单击展开属性抽屉及双击编辑。这样即使此前 `grid_selection == None`，快速拖选也有锚点，不依赖第一帧 `on_drag_move` 才创建选区。
- `extend_grid_selection` 在旧选区缺失或锚点变化时可直接建立新选区；若沿用旧状态兜底，会记住 `inspector_open`，重建锚点后恢复原值。拖选期间右侧抽屉保持原开合状态，避免 344px 抽屉突然出现导致列宽在指针下跳动；普通单击仍在松手后按原逻辑打开抽屉。
- 选择仍按表标签保存；拖选只更新 `GridSelection { anchor, focus, mode }` 并 `notify`，既有整行 / 单元格范围复制、剪切、粘贴、清空和撤销重做路径未改。

## 文档与记忆

- `README.md`、`docs/quickstart.md`、`docs/ui-guide.md` 的 4.4 节、`docs/design.md` 同步写明：无拖选浮层、行号不可拖动、行换位走复制 / 剪切粘贴或操作条上下移；`memory/README.md` 增加本轮索引。

## 验证

- 隔离沙盒为临时复制的 `protobuf/`、SQLite 与 `data/seed.json`，未触碰工作区 `protobuf/game_config.proto` 的用户改动或 `data/config.db`。
- `ToolTable` 未选中任何单元格时从第一行 `item_id` 拖到 `durability`：拖动中及松手后均显示 `已选 1 × 2 个单元格` 的蓝色范围，截图未见“选择范围”胶囊，右侧抽屉保持关闭且列位置稳定；普通单击后原右侧 `Tool #1` 属性抽屉正常出现，双击 `durability` 仍进入原内联输入框。
- 继续拖住已显示选区：右侧抽屉原有布局保留；拖动左侧行号跨多行时行顺序不变、无“移动行”预览，也无整行高亮位移。
- 整行选中后操作条 `剪切行` → 选目标行 → `粘贴` 实机成功：剪切后原位置变空槽，粘贴后原主键行移动到目标槽、行数恢复且 toast 为“已粘贴 1 行”；`Ctrl+C` 可复制整行，按钮与快捷键共用同一剪贴板状态。
- 曾临时验证底部栏（现已撤回）的枚举向上 Popup、标量输入、列表编辑入口与横向滚动均可用；恢复后右侧抽屉实机截图与原版一致。
- `cargo fmt --all -- --check`、`cargo clippy --all-targets -- -D warnings`、`cargo test` 通过（见本轮最终校验）。
