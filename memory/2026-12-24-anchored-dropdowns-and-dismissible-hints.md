# 2026-12-24：表头 / 枚举锚定下拉、字段类型菜单对齐与属性抽屉标题精简

## 触发

本轮 `draft/draft.md` 的四类反馈集中在浮层位置与冗余提示：

1. 表头导出端标记悬停时出现的「导出端：前端 c + 后端 s · 点击修改」说明要移除；
2. 选择 `c,s` 导出端时不能再弹居中画布卡片，应直接在表头标记下方展开；
3. 网格双击枚举单元格时也不能弹居中卡片，应在该单元格下方就地展开全部枚举项，宽度按所有选项中排版最长的文本计算，不能截断较长名称；
4. 字段表单的「类型」下拉向左错位，菜单需要与上面的类型选择框同宽、同左缘；属性抽屉标题下的 `表名 · 行属性` 小字要删除。

## 实现

### 1. 锚定菜单共用透明收起层（`src/ui/overlays.rs`）

- `ExportMenu` 不再携带标题 `label`，`EnumPicker` 不再携带 `field_label`；`open_export_menu` 同步收敛参数。
- `render_overlays` 不再用 `modal_backdrop + modal_card` 绘制导出 / 枚举卡片。`Overlay::Export` 与 `Overlay::Enum` 现在只保留活动状态，二者分别渲染 `overlay-export-dismiss` / `overlay-enum-dismiss`：这是全窗口透明、可遮挡命中与拦截滚轮的点击接收层，点外部只清空 `overlay`，不改变背景亮度。
- 真正可见的菜单放在 `gpui_base::Popup` 的 `POPUP_PRIORITY` 延迟层中，因此位于透明接收层之上；Popup 自带的 `occlude()` 保证点在选项上不会穿透到接收层。

### 2. 表头导出端就近展开（`src/ui/views.rs`）

- 删除导出按钮的 `TextTooltip` 与三种 `export_tip` 文案。
- 每个导出标记改成 `Popup(TopLeft, offset=4px)` 的触发器；仅当 `Overlay::Export` 的表名与字段路径匹配该列时挂载 `export_dropdown_menu`（宽 174px，三项：`c,s · 前后端`、`c · 仅前端`、`s · 仅后端`）。
- 点选仍调用 `set_field_export`，继续走 proto 原子写回、SQLite metadata fast path 与 toast 反馈；菜单关闭后表头和属性抽屉的导出标签同步刷新。

### 3. 网格枚举下拉与动态宽度（`src/ui/views.rs`）

- `render_grid_row` 接收 `Window`，仅给命中的枚举单元格外套 `Popup(TopLeft, offset=2px)`；触发器 `cell.w_full().h_full()` 填满该网格单元，延迟内容 `grid-enum-dropdown` 左缘贴单元格并在下一行展开。其他类型的单元格保持原路径。
- `enum_dropdown_width(window, variants) -> Pixels` 通过 `window.text_system().layout_line` 以 `CODE_FONT`、11.5px 对每一个变体名做真实文字排版，取最大 `LineLayout::width`，加 24px 横向余量、保底 96px；宽度不依赖当前值、可见行数或固定卡片尺寸。菜单和候选行都不做省略号截断。
- 菜单 `max_h(280px)` 且 `overflow_y_scroll()`；候选多于可视高度时可滚轮浏览全部项，宽度仍由完整变体集合中的最长项决定。每项保持 28px 高，当前值用 `accent_soft / accent_text` 高亮；点选调用 `commit_cell_value`，成功后清空 `overlay`，与属性抽屉共用同一校验、Undo、reload 与 backlinks 刷新路径。

### 4. 字段类型菜单与抽屉标题（`src/ui/dialog.rs`、`src/ui/views.rs`）

- 根因：上一轮 `Popup` 包住整条 `type_row`，而该行还包含 44px 标签与「是否为列表」区域，所以延迟菜单从整行左缘开始，视觉上明显偏左。
- 修复：把 `selector` 单独作为 `Popup` 触发器，宿主与菜单都固定为 `FIELD_FORM_CONTROL_WIDTH = 190px`，仍用 `TopLeft + offset 6px`；`type_row` 再把标签、`Popup` 与可选列表勾选拼起来。菜单与类型选择框同宽、同左缘，点选仍调用 `set_base_type` 并触发右栏内容切换。
- 属性抽屉头部删除 `format!("{} · 行属性", table.name)` 副标题节点，仅保留 `行消息名 #主键 + 显示名` 与右侧关闭按钮。

## 验证

- `cargo fmt --all`、`cargo check --all-targets`、`cargo clippy --all-targets -- -D warnings`、`cargo test` 均通过，64 项测试全部成功。
- 实机使用 `%TEMP%\luban-evo-verify-3fb8d89e4eea48dfbaab2f5d4c33ddfa` 隔离副本（复制 proto 与 SQLite，不触碰项目 `data/config.db`）：
  - 悬停表头 `kind` 的导出标记不再出现提示框；点击 `c,s` 后 174px 菜单出现在标记正下方，背景不变暗、无居中卡片；选择 `s · 仅后端` 后表头变为橙色 `s`、属性抽屉出现 `s` 标签，toast 确认已写回隔离 proto。
  - 双击 `ItemTable` 第一行 `kind` 单元格后，8 个 `ItemEnum` 选项直接出现在该单元格下方，当前 `Currency` 高亮；点选 `Tool` 后单元格与属性抽屉同步为 `Tool`，下拉收起且 toast 显示已写入并通过全库校验。
  - 仅在隔离 proto 的 `ItemEnum` 追加 `ExtremelyLongEnumerationVariantNameForWidth` 与 14 个 `StressVariantNN` 后重启：下拉宽度从普通列表的约 146 物理像素扩展到约 423 物理像素，长名称完整显示；8 格滚轮后可见 `StressVariant05..14`，滚动期间宽度不收缩，证明宽度由全部变体而非可见项决定。
  - 打开 `对象与枚举 → 添加字段` 弹窗并展开「类型」：菜单外框与上方选择框左右缘在 1 个物理像素内对齐（同一 190 logical px 宽度），点击「自定义对象」后右栏切换且弹窗边界不变。
  - 属性抽屉头部只显示 `Item #1001 金币`，标题下不再出现 `ItemTable · 行属性`；底部按钮保持原样。
- 额外观察到现有交互顺序：属性抽屉关闭时，双击的第一下会先因 `select_row` 打开抽屉并改变列宽，第二下可能落到相邻列；本轮未改动这一既有模型，实机枚举验证在抽屉已打开、列宽稳定后进行。
- 全量测试发现两处测试把 `Item.description` 的 `export/desc` 文案写死，与用户当前未提交的 proto 元数据调整冲突：`proto_reconciliation_test` 改为按字段声明前缀定位待删除行，`visual_backend_test` 改为依据 `catalog` 中该字段当前 `export` 判断服务端声明是否应包含它。生产 proto 未被本轮改写，两项测试在原始元数据与当前元数据下都表达同一语义。

## 备注

- `draft/` 与用户未提交的 `protobuf/game_config.proto` 改动均未纳入本轮提交；隔离验证里的变体追加与导出端修改只存在于 `%TEMP%` 副本。
- 本轮 UI 调整遵循 `wugan-design`：去掉提示小字和模态遮罩，让控件就在操作对象旁展开，并确保长选项不截断、列表可滚动。
