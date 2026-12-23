# 2026-12-24：稀疏行网格、范围剪贴板、稀疏自增与类型删除

## 触发

本轮需求包含六项：导出跳过空行；自增主键不再严格 `max+1`，只需不小于当前最小键且不重复；支持行换位、插入 / 删除与行列复制 / 剪切；支持单元格矩形和整行范围选择；内容不足时用空白行补满视口并允许操作落入空槽；枚举与值对象支持删除。

## 数据模型

- 主表 DDL 增加内部列 `_luban_order INTEGER NOT NULL DEFAULT 0`。它不属于 `flatten_fields`，不会进入 JSON、Protobuf `.bytes` 或导出字段。
- `ConfigDb::query_rows_layout` 返回与每行对应的 `(order, row)`；默认查询按 `_luban_order, pk` 排序，显式列排序仍按所选列与 pk。旧库没有该列时按主键顺序读取；`sync_schema` 的现有迁移 / 回灌链路会重建新列并按原顺序写入 `0..N-1`。
- 删除 / 剪切整行只删除真实数据库行，`_luban_order` 留下空洞。`reload_table` 把空洞和尾部补屏槽位保存在 `grid_slots`，但 `all_rows`、`total_rows`、校验、引用候选与导出器只看到真实行，因此不会写出空槽。
- `upsert_row_tx_at` 支持新行写入指定 `desired_order`；普通新增取 `MAX(order)+1`，已有主键更新保留原位置。`make_room_at_order` 把目标槽及之后的实际行整体后移；`set_row_orders` 批量更新交换 / 移动结果。
- `UndoEntry::Insert/Delete` 保存 `order`，`UndoEntry::Reorder` 保存前后 `(pk, order)` 集合；update 不改变位置。

## 稀疏自增主键

- 不再用 SQLite `last_insert_rowid()` / `sqlite_sequence` 决定新增主键。`next_auto_increment_pk` 取 `max(auto_increment_start, MIN(existing_pk))` 为下界（空表取起点），逐值查询并返回第一个未占用整数。
- 例：1001–1003 与 2001–2002 并存时新增返回 1004；人工插入 1500 不改变后续寻找空位的方向。删除中间键可被回收；删除最小键后下界随新的最小键上移，因此不会生成低于当前最小键或重复的 ID。
- 仍保留 `INTEGER PRIMARY KEY AUTOINCREMENT` DDL、`sqlite_sequence` 维护作为兼容元数据；显式主键仍可插入预留区间或原地更新。

## 网格交互（`src/ui/grid_ops.rs`）

- `GridSelection { anchor, focus, mode: Cells | Rows }` 随表标签保存；`GridSlot::{Row, Blank}` 描述实际行与空洞 / 补屏槽。`render_table_page` 按窗口高度至少生成可填满视口的槽数，`render_blank_grid_row` 给空槽相同列宽、边框、行号与可点击 / 可放置状态。
- 单击或 Shift 点击单元格形成 / 扩展矩形范围；`GridRangeDragPayload` 支持跨单元格拖选。点击 / Shift 点击行号形成整行范围；`GridRowDragPayload` 挂在行号手柄上，行根节点 `on_drop` 接收换位目标。
- 选中后表格上方显示操作条：单元格范围为复制 / 剪切 / 粘贴 / 清空；整行范围为上移 / 下移 / 复制行 / 剪切行 / 粘贴 / 删除行。焦点不在文本编辑框时 `Ctrl+C/X/V` 与 `Delete/Backspace` 走相同路径。
- `GridClipboard::{Rows, Cells}` 为应用内同表剪贴板；复制同时写 TSV 到系统剪贴板。整行复制保留完整 JSON 与列表子表内容，粘贴时自增表移除旧主键生成新 ID；非自增表拒绝自动复制主键。
- 整行剪切先对全部选中行做反向引用检查，任一行仍被引用则整批取消；成功删除后保留空洞。粘贴剪切行保留主键，目标已有行时先 `make_room_at_order` 后移；剪切剪贴板粘贴一次即消费。
- 单元格剪切 / 清空把字段恢复为类型默认值（标量默认、枚举 0、引用首个合法候选、列表空）；主键列不可剪切 / 清空，粘贴单元格时也跳过主键列。粘贴到空槽时，自增表自动 `build_default_row` 并在该 `order` 写入，再覆盖复制到的非主键列。
- 行移动在无排序 / 无快速筛选的稀疏视图进行：落在实际行上交换两者 `order`，落在空槽上迁入该槽并把原位置留空。排序或筛选生效时结果是紧凑列表，先提示清除条件再移动。
- 双击空白槽位可立即在该 `order` 创建默认自增行。

## 类型删除

- `ProtoWorkspace::delete_enum(proto_name)` 支持顶层和嵌套枚举；`delete_value_object(name)` 只允许顶层非表行消息。
- `type_references(target)` 递归遍历全部消息字段，精确匹配 `EditableFieldType::{Enum,ListEnum,Object,ListObject}` 并列出 `Message.field`；仍被引用时直接报引用路径，不进入暂存或写盘。
- Studio 的值对象 / 枚举标题新增 `删除值对象` / `删除枚举` 按钮，打开 `Dialog::DeleteStudioType` 确认框。未引用类型由 `validate_and_save` 暂存编译后经 `persist_workspace(..., true)` 的 Sync 路径落盘；失败保留弹窗并显示原因。

## 验证

- `cargo fmt --all -- --check`、`cargo clippy --all-targets -- -D warnings`、`cargo test` 全部通过；全量为 67 项测试。
- 新增 `tests/sparse_grid_test.rs`：验证删除中间行留下 `order` 空洞、manifest / `.bytes` 不含空槽、空槽可写回指定 `order`、内部列不泄漏到行 JSON、稀疏自增回收中间键且不低于当前最小键、预留 1500、批量交换与 `make_room_at_order`。
- 新增 `tests/type_deletion_test.rs`：新增临时枚举 / 值对象后可删除并重读确认；Quality、BuffType、Item.ItemEnum、Reward 被引用时删除直接拒绝。
- 更新 `auto_increment_start_test` 与 `pipeline_test`：旧断言“删最高键也不复用、严格递增”改为“从最小键向上填首个空洞、配置起点仍是下界”。
- 隔离目录 `%TEMP%\luban-evo-grid-5b8f5951409644e88b7b7905b1967be5` 实机验证（不触碰项目 `data/config.db` 与用户 proto 改动）：
  - 5 条真实数据的 `ItemTable` 自动铺出 6..21 等空白行，状态栏仍为“5 行”；点击单元格后出现范围操作条，属性抽屉正常打开。
  - Shift 点击得到“已选 2 × 2 个单元格”，蓝色范围精确覆盖对应行列；复制按钮显示“剪贴板：已复制单元格”，粘贴按钮由禁用变可用。
  - 把 2 × 2 的 name / description 复制到下方空槽后，自动生成主键 1004、1005 两行；中间原有空槽保留，其他未复制字段取默认值，实际行数 5 → 7。
  - 点击行号得到“已选 1 行”和整行操作条；把 1004 上移入空槽后行号 6 为 1004、原位置变空；撤销后恢复到行 7，提示“已撤销：移动行 #1004”。
  - 剪切 1004 后行 6、7 都成为空槽，剪贴板显示“已剪切行”；在行 6 粘贴后保留主键 1004 并插回行 6，剪贴板消费、粘贴禁用。
  - 剪切单元格 `name` 后该格与属性抽屉都变为空串，剪贴板显示“已剪切单元格”。
  - Studio 显示“删除值对象 / 删除枚举”按钮；打开 Reward 的删除确认框并确认时，因 TaskTable 仍引用 Reward 而拒绝，原定义保留。随后把引用检查前移到 ProtoWorkspace，用户看到简要引用路径而非暂存目录编译日志，并新增单测覆盖。

## 边界与取舍

- 空行是稀疏顺序空洞 / 补屏虚拟槽，不是伪造的全默认数据库记录；这避免“全默认值”误判为坏数据，也让导出天然只含真实行。
- 剪贴板目前只支持同表内部粘贴；复制内容会写入系统 TSV，但不读取外部系统剪贴板。非自增主键表的整行复制被拒绝，剪切移动仍受支持。
- 多行剪切 / 删除沿用逐行 Undo 记录，撤销一次恢复一行而非整批；单次操作失败时可能已成功的前序行仍可逐项撤销。
- 嵌套对象定义仍可在当前嵌套编辑器增删字段；本轮删除入口覆盖顶层值对象与 Studio 列出的全部枚举定义，不提供嵌套对象整类型删除。
