# 2026-12-23：固定双栏字段弹窗、长结果滚动条与属性抽屉嵌套滚动隔离

## 触发

本轮反馈集中在四点：

1. 字段类型不是基本类型时，搜索框、当前值和结果仍堆在左下方，右半张卡片大面积空着；
2. 卡片偏扁，希望在放大后更接近方形，并且切换基本类型 / 枚举 / 自定义对象 / 引用时卡片面积与位置完全不变；
3. 搜索结果多时要有明确可用的滚动条；
4. 属性抽屉里展开枚举下拉后，鼠标明明位于下拉内部，滚轮却同时带动整条右侧属性栏；另外底部「先处理引用它的行，再删除」等说明小字仍然存在。

## 实现

### 1. FieldForm 固定双栏画布（`src/ui/dialog.rs`）

- 新增常量：`FIELD_FORM_LEFT_WIDTH = 440`、`FIELD_FORM_EMBEDDED_HEIGHT = 280`、`FIELD_DIALOG_WIDTH = 1000`、`FIELD_DIALOG_HEIGHT = 640`、`FIELD_REF_RESULTS_HEIGHT = 184`、`FIELD_REF_EMBEDDED_RESULTS_HEIGHT = 80`。
- `FieldForm.standalone: bool`：添加 / 编辑字段、添加 / 编辑对象字段在打开弹窗时设为 `true`；新建表 / 值对象里的内嵌字段表单保持 `false`。
- 独立弹窗外层 `modal_card` 固定为 `1000×640`（受 `max_h(relative(0.92))` 小屏约束），body 用 `flex_1().min_h_0()` 填满；`FieldForm` 根节点在 `standalone=true` 时 `h_full()`。左侧固定 `440px`：字段名 / 导出端、类型 / 是否为列表、底部索引与说明；右侧 `type_panel` 为类型专属区域，四类共用同一面板边界。
- 内嵌表单的 main row 固定 `280px`：外层的字段行与按钮仍由新建表 / 值对象弹窗自然承接，但切换类型时内层高度稳定。引用搜索在内嵌模式使用 `80px` 结果视口，避免把条件按钮挤出区域。
- 基本类型 chips 现在也放在右侧类型面板，保证同一位置在四种类型间不跳动；非基本类型的搜索框、匹配数、当前值、结果列表与引用条件全部集中在右栏。左栏「说明」输入改为 `flex_1().min_w(150px)`，不再依赖固定 `340px` 越过左栏宽度。
- 类型 Popup 的触发器仍是整条 `type_row`，延迟层展开位置与上一轮一致；固定外层画布后菜单出现 / 收起完全不参与尺寸计算。

### 2. 类型搜索全部结果 + 常驻滚动条（`src/ui/dialog.rs`）

- 删除 `FIELD_TYPE_SEARCH_LIMIT = 60` 截断与「还有 N 个匹配…」小字；枚举 / 对象 / 引用搜索现在渲染全部匹配行，长列表由滚动条承接。
- `FieldForm.type_results_scroll: ScrollHandle` 初始化时创建，三个搜索框共享；`field_type_search_input` 在 `InputEvent::Change` 时 `set_offset(point(0,0))` 回到顶部，`set_base_type` 切换分类时也重置。
- 新 helper `type_results_viewport(id, scroll, rows)`：外层 `relative / flex_1 / min_h_0 / w_full`，内层 `.id(id).h_full().overflow_y_scroll().track_scroll(scroll)`，覆盖层 `Scrollbar::new(scroll).axis(Vertical).mode(Always).viewport_from_layout()`。`Always` 只在确有溢出时绘制轨道，少量结果不会出现多余滑块；`type_search_row` 右内边距从 8 增至 14 避让滑块。
- 枚举 / 自定义对象的搜索结果区占满右栏剩余高度；引用在有查询时使用固定 `184px`（内嵌 `80px`）结果区，目标信息占固定 20px 状态行，以免搜索输入时条件区上下乱跳。引用条件区自身用 `ff-clause-scroll` 承接超长条件编辑器；右栏本身仍固定在卡片内。

### 3. 属性抽屉滚轮隔离 + 删除底部小字（`src/ui/views.rs`）

- 根因：GPUI 的 `paint_scroll_listener` 在每个可滚动 hitbox 的 bubble 监听里直接累加 offset，不会在消费后自动阻止祖先滚动。因此内层 `inspector-enum-list` 与外层 `inspector-scroll` 都会收到同一个滚轮事件。
- 修复：枚举下拉的 `panel` 增加稳定 id `inspector-enum-panel` 与 `.on_scroll(|_, _, cx| cx.stop_propagation())`。事件顺序为子滚动监听先改内层 `ScrollHandle`，随后面板监听在冒泡阶段停止传播，外层属性抽屉不再收到；指针位于搜索头部或内层已到边界时同样在面板处截断。
- 属性抽屉底部 footer 从 `justify_between` 改为 `justify_end`，删除条件分支里渲染的 `删除后可在数据页撤销` / `先处理引用它的行，再删除` 两段说明小字；保留右侧删除按钮及禁用态。

## 验证

- `cargo fmt --all`、`cargo check --all-targets`、`cargo clippy --all-targets -- -D warnings`、`cargo test` 均通过。
- 实机（`.tmp/ui-audit.db` / `.tmp/proto-many`，未触碰 `data/config.db`）：
  - 添加字段弹窗由原 `860px` 宽变成 `1000×640`；基本类型 → 自定义对象 → 引用期间，卡片外框坐标保持 `x≈242..1234, y≈166..805` 不变，只有右栏内容切换；
  - 自定义对象输入 `e` 后，搜索框 / 当前 Reward / 结果行都位于右栏；引用输入 `table` 后，4 个候选、目标 `BuffTable.id` 与「添加条件」都在右栏内；
  - 临时 proto 追加 40 个 `StressEnumNN` 后搜索 `Stress`，右侧显示「匹配 40 个」，长列表出现常驻滚动条，滚轮后可见 `StressEnum06..19`，卡片边界不变；
  - 新建配置表的嵌套字段表单（非 standalone）在基本类型与引用模式间不改变外层弹窗尺寸，引用搜索 `table` 时结果视口约 3 行、滚动条可见、添加条件按钮仍完整显示；
  - 属性抽屉第 1003 行展开 `kind` 枚举：在列表内向下滚动后，列表从 `Unknown/Currency/...` 变为 `Currency/.../Recipe` 且滚动条滑块到底，抽屉标题、id/name/description/quality 与 footer 均保持原位；继续在内层底部滚 320px、在搜索头部滚 320px，外层仍不动；
  - 底部说明小字已消失，footer 仅剩右侧「删除当前行 · 仍被引用」禁用按钮。

## 备注

- 没有改类型匹配排序、引用条件模型、保存迁移或数据校验，仅调整布局、滚动与文案。
- `1000×640` 是独立字段弹窗固定画布；应用窗口高度不足时仍由 `modal_card.max_h(relative(0.92))` 限制可视范围。
- 长结果列表不再人为截断，若未来单个库出现上千类型需要虚拟列表时，可把 `type_results_viewport` 替换为虚拟化列表而不改变右栏布局。
