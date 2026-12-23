# 2026-12-23：属性抽屉就地编辑（标量输入框 / 枚举下拉）、四分类类型下拉 + 搜索、拖动排序动画

## 触发

`draft/draft.md` 的临时修改文档（含红框标注的截图）提出：

1. 枚举类的选择在编辑处给一个左对齐的下拉框 + 滑动条，不再新开窗口 / 画布；
2. 可直接写入的基本类型直接给输入框，不再有「编辑」按钮；
3. 添加字段的类型选择改为下拉框，只显示「基本类型 / 枚举 / 自定义对象 / 引用」四项；
   - 基本类型展开所有基本类型；
   - 枚举不展开全部，输入搜索，精确匹配排在模糊匹配之前；
   - 自定义对象让用户输入并同样支持搜索；
   - 引用同枚举；
   - 另加「是否为列表」单选；
4. 删掉表结构页红框里的三处小字：顶部「N 个字段 · N 行 · 主键 … · 表说明」、右侧「修改后点保存生效」、嵌套定义标题后的「直接定义在这张表内 · 随表保存」；
5. 拖动表结构表头行时，行要跟随鼠标，并带滑动动画。

## 实现

### 1. 属性抽屉就地编辑（新模块 `src/ui/inspector.rs`）

- `LubanEvoApp.inspector_text_edits: Vec<InspectorTextEdit>`：当前行里每个「可写入标量」叶子的常驻 `InputState`。
  - 可写入 = 非主键、非 `bool`、非 `bytes` 的 Scalar（`collect_inline_scalar_leaves` 递归展开 `FieldKind::Object`）。
  - `InspectorTextEdit { table_name, pk, path, scalar, input, error, last_synced, revert_pending, _sub }`。
  - 订阅 `InputEvent::{PressEnter, Blur, Change}`：Enter 提交并允许失败时在字段下方显示错误；Blur 提交，解析失败则 `revert_pending = true`（下一次渲染还原）；Change 清掉错误。
  - **关键踩坑：不要在渲染同步里用 `is_focused(window)` 决定是否改写文本**。最初 `sync` 在 `!focused && text != canonical` 时重置输入框；窗口焦点切换到另一个输入框时，GPUI 会先触发一次渲染（`is_focused` 已经为 false）再派发 `InputEvent::Blur`，于是正在输入的文本在 blur 提交前就被重置成旧值，模糊提交永远读到旧文本。修复：绑定里存 `last_synced`，只有行值文本（canonical）真的变了（外部提交 / 撤销 / 重做 / 换行）或 `revert_pending` 时才 `set_value`，其余时候不覆盖用户正在输入的文字。
  - `commit_inspector_text` 成功提交后写回 `last_synced = json_val_plain(value)`，让渲染同步把输入框规范化为持久化后的文本；`value == current` 但写法不同（例如 `01` → `1`）时设 `revert_pending` 归一化。
  - `flush_inspector_text_edits` 接在 `flush_pending_edits` 末尾；`undo_row` / `redo_row` 入口也先调用它（因为撤销 / 重做原本跳过 flush）。`Esc` 顺序：先关枚举下拉，再 `cancel_focused_inspector_text` 还原聚焦输入，最后才关闭属性抽屉。
  - `handle_key_down` 的 `text_focus` 增加 `inspector_text_focus(window, cx)`，避免在输入框里按 ↑↓ 触发选行。
  - 清除时机：`select_row_inner` 换行时、`update_visible_rows` 选中行被筛选掉时、`clear_transient_ui` 切标签时。`reload_table` 不清，靠 `sync` 对齐。
- `inspector_enum_dropdown: Option<InspectorEnumDropdown>`：点击枚举触发行展开 / 收起；只对同一行同一枚举叶有效。
  - 触发按钮占满属性列宽，文字左对齐（`text_align(TextAlign::Left)` + flex_1），右侧箭头；展开后紧接在字段下方显示面板（不遮挡、不弹窗）。
  - 面板顶部为搜索框（按项名使用 `ranked_type_matches`，精确 → 前缀 → 子串 → 模糊），列表最大高度 188px（约 7 行，8 项的 ItemEnum 就可滚动）。
  - **常驻滚动条**：默认 `overflow_y_scrollbar()` 的 ScrollbarMode 是 `Scrolling`（滚动后淡出），不满足“一个滑动条”。改用 `ScrollHandle` + 手动 `.overflow_y_scroll().track_scroll(&scroll)` + 覆盖层 `Scrollbar::new(&scroll).mode(ScrollbarMode::Always).viewport_from_layout()`；行右侧内边距从 8 增到 14 避让滚动条。滚动条 overlay 会插入全区域 hitbox，但 GPUI 的滚动条只在拖动滑块时 stop_propagation，行点击正常（实现与 gpui-component `Scrollable` 相同）。
  - 选中项调用 `commit_cell_value(pk, path, JsonValue::String(variant))` 走统一校验 / Undo / reload，然后关下拉。
- 删掉 `Overlay::Value` / `ValueInputState` / `open_value_input` / `save_value_overlay`（属性抽屉不再用弹窗）；`Overlay::Enum` / `EnumPicker` 保留给网格双击枚举（未在本次文档中要求改动）。网格双击标量仍走原有 `CellEdit` 内联框。

### 2. FieldForm（`src/ui/dialog.rs` + `src/ui/field_form.rs`）

- `FieldTypeChoice`：
  - 新增 `BASE_CHOICES = [Scalar, Enum, Object, Ref]`（注意顺序，用户要求的四选项顺序）；
  - `base()`、`with_list(bool)`：与旧 8 种类型互换；
  - `label()` 的 Ref 从「引用其他表」改为「引用」；列表 label 也同步为「列表 · 引用」；
  - 删掉 `TABLE_CHOICES` / `OBJECT_CHOICES`。
- `field_form.rs` 新增 `MatchRank { Exact, Prefix, Substring, Fuzzy }`、`match_rank(candidate, query)`（同时比较完整路径小写与最后一段短名，子序列为模糊匹配）、`ranked_type_matches(&[&str], query)`（按 rank 稳定排序，同档保留声明顺序）。加了 3 个单测。
- `FieldForm` 新增状态：`type_menu_open`、`enum_search_input`、`object_search_input`、`ref_search_input`、`_subs`；搜索框修改时只 `cx.notify()`，渲染时直接读 `InputState::value()` 并排名。
- 新渲染结构：
  - 第一行不变（字段名 + 导出端）；
  - 第二行：`类型 [基本类型 ▾] (是否列表复选框)`；
  - 展开时渲染 4 行 inline 菜单（基本类型 / 枚举 / 自定义对象 / 引用；每行 `ff-type-option-*`）；选中后 `set_base_type` 保留当前列表勾选并关菜单；
  - `是否为列表` 用自绘复选框（14px 方框 + 勾）；`allow_list=false`（值对象字段）或主键编辑锁定时隐藏；切换保留当前分类；
  - 基本类型：全部 `ScalarType::ALL` chips（主键锁定时 disabled）；
  - 枚举：搜索框 + 当前选中值行；**只有搜索词非空时才渲染结果列表**（用户要求不展开全部），结果行 `ff-enum-*`，右侧显示「N 项」；无匹配显示提示；最多 60 条，超过提示继续输入；
  - 自定义对象：同样搜索框 + 当前值 + 输入后才展示结果（`ff-object-*`，右侧「N 字段」），选后清空搜索；
  - 引用：搜索框 + 输入后才展示结果（`ff-reftable-*`，右侧「N 字段」）；选中后 `set_ref_target` 重置过滤条件；保留目标信息 `→ 表.主键 (类型)` 与引用条件构造器；
  - 结果列表使用 `overflow_y_scrollbar()`（默认 Scrolling 模式；属性抽屉的枚举下拉才是常驻模式）。
  - 删掉原来枚举类型 / 对象类型 / 引用目标表的全量 chips 与「基本类型」「枚举类型」等冗余标签（分类下拉本身已显示名称）。
- 所有弹窗共用 FieldForm（新增字段 / 编辑字段 / 新建表子表单 / 值对象字段），因此一起生效。

### 3. 表结构拖动排序（`src/ui/schema_editor.rs`、`src/ui/views.rs`）

- 新常量 `SCHEMA_ROW_HEIGHT = 56.`，行从 `min_h(48) + py(7)` 改为固定 `h(56)`（**动画位移必须与实际行高一致**）。
- `SchemaFieldDragPayload { field: EditableField, ordinal, width }`；`SchemaFieldDragPreview { field, ordinal, width }` 渲染与真实行同宽同高、同列对齐（左侧拖拽手柄 + 序号徽标，中段字段名 / 类型 / #tag / 徽章 / 说明，右侧 210px 操作列留白占位，accent 边框 + 阴影）。GPUI `on_drag` 预览自动随鼠标，且 `cursor_offset` 让浮层左上角保持在鼠标按下时的抓取点（不再需要旧实现那样自行加 offset padding）。宽度在 `render_table_structure` 里用 `window.viewport_size().width − 46 − (sidebar_open?248:0) − 24` 估算。
- 新状态：`schema_field_drag: Option<SchemaFieldDragState { field_number }>`、`schema_row_motions: BTreeMap<u32, SchemaRowMotion { seq, from }>`、`schema_row_motion_seq: u64`；删除 `SchemaFieldDrop` / `schema_field_drop`（并全局替换 dialog/tabs 里 6 处清理语句）。
- **实时换位**：`on_drag_move` 在命中的行（当前渲染序号的 idx）上用指针 y 与 bounds 中心比较 `insert_after`，调用 `drag_schema_field_over_row(payload, idx, insert_after, cx)`：首次开始拖动清旧 motions 并设置 drag；取被拖字段当前 index、算 target，不同则 `reorder_schema_draft_field` 立刻改草稿。松手 `finish_schema_field_drag` 只清 drag 状态（顺序已在草稿里）；若指针在行外松手导致 on_drop 不触发，渲染期 `!cx.has_active_drag()` 时兜底清 `schema_field_drag`。
- **滑动动画**：`reorder_schema_draft_field` 前后比对字段编号序列，`changed_row_offsets(before, after, row_height)` 返回 `(field_number, (old_index - new_index) * 56)`；为每个位移字段递增 seq 写入 motions。渲染每行时若存在 motion，包一层 `with_animation(("schema-row-motion-", field.number, seq), Animation::new(210ms).with_easing(ease_in_out), |el, t| el.top(px(from * (1 - t))))`。
  - 逻辑：换位后行按新槽位布局；`top`（GPUI 默认 position: relative）从旧位置偏移开始，动画归零即滑到新槽位。
  - 第一版用 190ms `ease_out_quint`，大部分位移在前 60ms 完成，观感接近瞬间跳变；改成 210ms `ease_in_out` 更能看到滑动。
  - ↑↓ 按钮共用同一重排函数，所以按钮调整顺序也有滑动动画。
  - 被拖字段的行在列表中保留并用 `.bg(accent_soft).opacity(0.45)` 淡化（浮动行跟随鼠标），其余行滑动让位。原来的蓝色插入线（`show_before` / `show_after`）删除。
  - 打开结构页 / `discard_schema_draft` / 保存成功时清空 motions。
  - 单测：`changed_row_offsets` 断言 [1,2,3,4] → [2,3,1,4] 的偏移为 1:-112、2:+56、3:+56，4 不动；相同顺序无 motion。
- 注意 GPUI `on_drag_move` 回调里 `let payload = event.drag(cx)` 借用了 cx，传给接收 `&mut Context` 的方法前要 `.clone()`（`SchemaFieldDragPayload` 是 Clone）；或者在 clone 后借 `&payload`。

### 4. 删除红框小字（`views.rs`）

- 表结构页：删掉整行 `meta`（`N 个字段 · N 行 · 主键 … · 表说明`）与 `row_count` / `pk_name` 计算；只保留右对齐的「拖放整行或 ↑↓ 调整顺序」提示（红框外），删掉「· 修改后点保存生效」。
- 嵌套定义标题：删掉「直接定义在这张表内 · 随表保存」。

## 验证

- `cargo fmt --all`、`cargo clippy --all-targets -- -D warnings`：0 warning。
- `cargo test`：lib 16（新增 field_form 3 + schema_editor 1 个单测）+ 各集成测试全过（具体总数见本轮最终输出；之前 60，加 4 个 lib 单测 = 64）。
- 实机（临时 db `.tmp/ui-test.db`，不碰 data/config.db）：
  - 属性抽屉：name / description / durability 显示为输入框；Enter 提交后网格 / 标题 / 状态栏同步「已写入 … 并通过全库校验。」；✓ 失焦提交（切到另一个输入框）在修复 `last_synced` 后生效；Esc 还原。
  - 枚举下拉：Currency 字段展开后在字段下方出现搜索框 + 8 项列表 + 常驻滚动条；选 Material 后网格更新、列表面板收起、状态栏成功。
  - FieldForm：基本类型初始界面（分类下拉 + 是否列表 + scalar chips）；下拉四项齐全；枚举搜索 ItemEnum → 精准命中唯一 Item.ItemEnum（8 项），选择后「当前 Item.ItemEnum」；勾选「是否列表」后切到引用，引用搜索 table → 4 个候选（BuffTable / ToolTable / TaskTable / ActivityTable + 字段数）；对象搜索 Rew → Reward（2 字段）；输入不存在的 Item → 0 匹配提示。引用搜索 `table` 后数据也正常渲染。
  - 表结构页：顶部 meta / 右侧「修改后点保存生效」/ 嵌套说明都消失；行固定 56 高；模拟多次鼠标移动拖动 quality 行：整行浮层跟随指针，行实时换位（草稿变脏、标签出现圆点、未保存 / 保存 / 重置变为可用），松手后顺序保留在草稿中。
  - 拖动动画在截图里能看到滑动中的行（预览覆盖处与 dim 占位行错位，说明 motion 生效）；没有录制帧率级验证，但 GPUI with_animation 的标准路径 + 单测偏移公式。
- 未验证 / 保留：网格内双击枚举仍是旧的 `Overlay::Enum` 弹窗（本轮文档红框指向属性抽屉）；列表项编辑器内枚举仍为 chips；`FieldForm` 结果列表的滚动条为默认 Scrolling 模式（只在滚时显示）。
- 临时测试数据库 `.tmp/ui-test.db`、测试进程与截图草稿不提交；重启后用干净 db 截图。

## 文档

- `README.md`、`docs/ui-guide.md`（表结构页描述、调整字段顺序、4.4 属性抽屉、5.2 新建表、5.3 添加字段与引用条件等）、`docs/quickstart.md`、`docs/design.md`（内联编辑、表结构拖动动画、四分类下拉与匹配算法、属性抽屉就地编辑状态）均已更新。
- 本轮 memory 即本文件；索引见 `memory/README.md`。
