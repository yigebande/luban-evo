# 2026-12-24：表格右键菜单、选区状态机与属性抽屉解耦

## 触发

- 截图两个红框要求去掉：表页右上“双击单元格编辑 · ↑↓ 选行”提示，以及选区操作条右侧“复制行 / 剪切行 / 粘贴 / 删除行”等操作。
- 选中整行后关闭右侧属性抽屉，再点操作条“上移 / 下移”，抽屉会自行弹出；移动、粘贴等网格操作不应和属性抽屉联动。
- 整行与单元格的求和、复制、剪切、粘贴要进入数据网格自己的鼠标右键菜单，不能与左侧文件树的配置表右键菜单混用；菜单需识别当前是整行选区还是单元格范围。

## 界面收敛与错误修复

- `views.rs` 删除宽屏下的只读快捷键提示；`render_grid_selection_bar` 删除复制、剪切、粘贴、删除 / 清空按钮。操作条现在只显示选区摘要、剪贴板状态及整行范围的“上移 / 下移”。
- `grid_ops.rs::move_grid_row_to_slot` 删除末尾的 `self.inspector_open = true`；`paste_grid_clipboard` 在入口记录 `inspector_was_open`，粘贴行 / 单元格后只在该状态原本打开且仍有选中主键时保留抽屉，不再强制打开。
- 普通单击仍按原逻辑打开右侧 344px 属性抽屉；拖动、右键、移动、粘贴均不额外改变其开合状态。布局继续保留右侧属性抽屉，不改底部或左侧布局。

## 数据网格右键菜单（`src/ui/grid_context.rs`）

- 新增独立 `grid_context_menu: Option<GridContextMenu>`，与侧栏 `context_menu`、目录 `folder_context_menu` 互斥；打开任一菜单或切标签 / 搜索 / 弹窗 / 弹层时清理其余菜单。`Esc`、透明 backdrop、菜单动作均关闭。
- 真实行 / 空槽的行号挂 `on_aux_click(GridContextTarget::Row)`，真实单元格 / 空槽单元格挂 `on_aux_click(GridContextTarget::Cell)`；都由表格网格自己处理，不触碰侧栏配置表菜单。
- 用现有 `GridSelectionMode::{Cells, Rows}` 作为两状态机：`next_grid_context_selection(existing, target)` 在当前选区命中右键目标时返回原选区（例如整行选区中右键任意单元格仍为整行；多单元格范围内部右键不被拆散），未命中时重置为目标的单个单元格或单行；空槽也可成为粘贴目标。
- 状态切换通过原 `click_grid_cell` / `click_grid_row` 更新活动主键，但暂存并恢复 `inspector_open`，右键不会意外展开属性抽屉。
- 菜单头部实时标明状态，如“整行 · 已选 1 行”或“单元格 · 已选 1 × 1 个单元格”。动作随状态改写为“复制行 / 剪切行 / 删除行”或“复制单元格 / 剪切单元格 / 清空单元格”，禁用态显示剪贴板为空、来自另一张表、无数值或含主键等原因，并保留 `Ctrl+C/X/V`、`Delete` 提示。
- 右键菜单动作复用现有 `copy_grid_selection`、`paste_grid_clipboard`、`delete_grid_selection`，所以规则保持一致：主键列不可剪切 / 清空，整行剪切做反向引用保护，同表剪贴板有效，移动与粘贴可撤销。

## 选区求和

- `sum_grid_selection(selection, columns, slots, rows)` 为纯函数，按列输出 `GridColumnSum { label, total }`。只汇总 `GridKind::Leaf(LeafKind::Scalar(Int32|Int64|Uint32|Uint64|Float|Double))`；字符串、Bool、枚举、引用 ID、列表、bytes、空槽全部跳过。
- `Rows` 汇总所有可求和列，`Cells` 只汇总列边界内的可求和列；每列独立求和，不把语义不同的列混成一个无意义总计。整数用 `i128` 累加并加千分位，混入浮点时转 `f64`，最多保留 6 位小数并去除尾零；单列菜单 hint 直接显示结果，多列显示紧凑摘要或“N 列 · 点击查看”，点击后 toast 给出完整逐列结果。
- 无可用数值项时“求和”禁用并显示“无数值”；数值主键按数值列参与，引用 ID 因语义是外键而不参与。

## 文档与验证

- `README.md`、`docs/quickstart.md`、`docs/ui-guide.md`、`docs/design.md` 更新网格操作条、右键菜单、状态识别、求和口径与抽屉解耦；`memory/README.md` 增加索引。
- 新增 `grid_context` 三个单测：命中保持 / 未命中重置的状态转换；跳过空槽 / 文本 / Bool / 引用且精确合并整数与浮点；整数千分位与浮点尾零格式。
- 隔离沙盒实机验证（临时 proto / SQLite / seed，不触碰用户 `protobuf/game_config.proto` 与 `data/config.db`）：
  - 宽屏表页不再显示“双击单元格编辑 · ↑↓ 选行”；选整行后操作条只剩摘要和上移 / 下移，红框里的复制 / 剪切 / 粘贴 / 删除文字消失。
  - 关闭属性抽屉后点击“下移”，行顺序从 `[1,2]` 变为 `[2,1]`、toast 提示“已将行 #1 移动到第 2 行”，右侧抽屉保持关闭。
  - 未选中时右键 `durability` 单元格：自动建立单元格选区且不打开抽屉，菜单显示“求和 300 / 复制单元格 / 剪切单元格 / 粘贴（剪贴板为空）/ 清空单元格”；点击求和 toast 为“求和：durability 300”。
  - 整行选区中右键范围内任意单元格：仍显示“整行 · 已选 1 行”，求和行为 `tool_id 1 · durability 150`，动作为复制行 / 剪切行 / 删除行。
  - 右键“剪切行”后行位置留下空槽，右键空槽时求和 / 复制 / 剪切禁用而粘贴可用；右键粘贴恢复原主键行。单元格右键复制后菜单粘贴可用，执行后 toast 为“已粘贴 1 × 1 个单元格”，抽屉始终未自行弹出。
- `cargo fmt --all -- --check`、`cargo clippy --all-targets -- -D warnings`、`cargo test` 全通过（最终 70 项）。
