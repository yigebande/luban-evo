# 共性问题与维护准则

> 这里沉淀跨模块、容易复发的问题模式，不记录某次需求的前后反复。具体功能现状见各模块文档；验证/提交隔离见 [PROJECT-CONVENTIONS.md](./PROJECT-CONVENTIONS.md)。

## 速查表

| 症状或改动点 | 先检查的共性规则 | 典型落点 |
| :--- | :--- | :--- |
| 输入框失焦后值回到旧文本、切换动作丢编辑 | 渲染不要靠焦点猜状态；动作前统一 flush | `inspector.rs`、`app.rs::flush_pending_edits` |
| 拖放落点乱跳、右键被父级覆盖、滚一个小面板带动整页 | GPUI 事件会广播/冒泡，必须自行 hit-test/截断 | `table_actions.rs`、`views.rs`、`inspector.rs` |
| 无控制台启动或点击网格后快捷键失效、输入框吃掉字符 | 全局快捷键放 `App::intercept_keystrokes`，只消费真正处理的键；不要依赖焦点路径上的根 `on_key_down` | `ui/mod.rs::install_global_shortcuts`、`ui/app.rs::handle_keystroke` |
| 表头类型被截断、同一类型在不同面板颜色不一致 | 类型徽标统一走 `type_badge.rs`，列宽 / 行宽计算复用其 padding / font 常量 | `ui/type_badge.rs`、`grid_layout.rs`、`schema_editor.rs` |
| 下拉撑高弹窗、长文本截断、锚点偏左、滚动条消失 | 可见菜单放延迟层并锚定真实触发器；布局尺寸保持固定 | `dialog.rs`、`views.rs`、`components.rs` |
| Windows debug 栈溢出、滚动卡顿、逐帧查库 | 小栈帧组件；虚拟化；状态变化才查询/计算 | `components.rs`、`build.rs`、`views.rs`、`overlays.rs` |
| 自定义选项丢失、字段顺序重启后变化、`order: 0` 消失 | Protobuf reflection 有排序/扩展/缺省语义陷阱 | `schema.rs`、`proto_writer.rs`、`storage.rs` |
| 改字段/改 proto 后数据错列、索引损坏、迁移回退 | 分清五种顺序；按字段编号与存储形态迁移；先列后索引 | `schema.rs`、`storage.rs` |
| 失败后留下半套 proto/DB，或元数据操作误清 Undo | 文件级备份 + 事务；失效范围按实际 diff 计算 | `app.rs::persist_workspace_with_migration`、`tabs.rs` |
| 过滤表达式往返变形、子表重复/漏读、外键更新误删 | 原文保真、SQL 双写规则、参数化查询、正确 upsert | `schema.rs`、`storage.rs`、`filter_builder.rs` |

## 1. 输入与焦点：以持久化值为锚，渲染只做幂等同步

**最终约定**：输入实体保存 `last_synced`（上次确认的规范文本）并只在外部 canonical 值真的变化或显式要求还原时 `set_value`。渲染拿不到可靠的“这次失焦会提交什么”，不能据此覆盖用户正在输入的内容。

背景是 GPUI 的派发顺序：焦点从 A 切到 B 时，A 的 `Blur` 事件派发前可能已经先发生一次渲染，此时 `is_focused(window)` 已为 false；若渲染看到“不聚焦且文本不同”就重置成旧值，紧接的 Blur 提交只能读到旧文本。`inspector.rs` 因此采用 `last_synced + revert_pending`。

对应规则：

- 解析失败且仍聚焦时保留输入并显示错误；失焦失败才标记还原；按 `Esc` 明确还原。
- `InputState::set_value` 不会触发 `Change`。程序化清空/恢复输入后，需要同步自己的筛选状态或 pending 状态，不能等 Change 回调。
- 切换行、排序、打开结构页、切/关标签、打开弹窗/菜单、新增行等动作前调用 `flush_pending_edits`；返回值失败就中止状态变更。撤销/重做在入口也先同步属性栏文本。
- 行/筛选变化后，失效的编辑状态要退出，不能让不可见 Input 继续占据焦点。

## 2. GPUI 事件：拖拽移动是广播，普通事件会冒泡

- `on_drag_move` 会把它注册到的每个元素都叫一遍，并非只通知命中元素。监听器开头用 `event.bounds.contains(&event.event.position)` 或等价 hit-test 过滤；否则绘制顺序靠后的元素会覆盖 `drag_hover`。真正落下时仍以 `on_drop` 的 hitbox 为准。
- 右键是 `on_aux_click` 并检查右键状态；左键 `on_click` 不负责右键。嵌套可点击区域若要独占右键，必须 `stop_propagation`，否则侧栏根菜单会覆盖表/目录菜单。
- “点击空白失焦”不能在输入框聚焦前让祖先无条件 `window.blur`，也不能用覆盖全卡的透明兄弟节点：GPUI 中兄弟 hitbox 都可能收到同一次 mouse down，透明底层的 `blur` 会在输入框聚焦后再次执行，导致失焦后再也点不回输入。正确做法是在卡片/容器根节点冒泡 `on_mouse_down` 中检查 `window.default_prevented()`：`gpui-component::Input` 与按钮已先取得焦点/消费事件时跳过，只有真正未消费的空白或标签点击才 `window.blur`。`modal_card` 与新建表基础信息卡片都按此模式实现；`tests/new_table_interactions_test.rs` 覆盖重新聚焦与输入。
- 分栏 / 列边界拖动不要依赖指针始终停在 6px 热区或额外 `on_drag` 会话。`begin_resize` 在 `on_mouse_down` 记录 `ResizeTarget`、起点 x 与初始宽度，根视图 `on_mouse_move` 仅在 `event.dragging()` 时更新，`on_mouse_up(Left)` 清理；这样指针离开手柄也不丢拖动，且不产生预览浮层。
- 数据行没有拖动行为时不要绑定 drag payload；用 `cx.has_active_drag()` 控制高亮，拖动结束后不让旧 hover 残留。范围拖选只需 drag session 跟踪指针时，可返回零尺寸预览，视觉上只留选区高亮。
- GPUI 滚动监听也在冒泡阶段累加 offset；嵌套滚动区消费后要在适当层级 `on_scroll |_, _, cx| cx.stop_propagation()`。属性栏枚举面板在搜索头部和到边界时也必须截断外层。
- GPUI 的按键监听挂在元素上时只会沿当前焦点节点到根的路径派发；没有焦点节点时根容器的 `on_key_down` 根本不运行，Input 聚焦时组合键还可能先被控件消费。应用级快捷键必须用 `App::intercept_keystrokes`（订阅要保存在活着的实体/局部变量中），回调里仅对实际处理的 keystroke 调 `cx.stop_propagation()`，普通输入原样放行；Windows 后端的平台级 `activate()` 是空实现，窗口创建后还要通过真实 `AnyWindowHandle::update(... window.activate_window())` 激活前台。
- 延迟 `Popup` 位于普通层之上并自带遮挡；若还要“点击外部关闭但不压暗页面”，把透明接收层放在普通 overlay，把可见菜单放 Popup/deferred 层，不能二者顺序反置。

## 3. 浮层与布局：锚定真实控件，尺寸由外层承诺

- 菜单锚定的是用户正在看的控件，不是包着标签的整行。字段类型 Popup 必须以 190px 选择器为 trigger；若包整条 `type_row`，菜单会从标签左缘展开并视觉偏左。
- 表头导出菜单贴标记下方；网格枚举 trigger 填满单元格，菜单与单元格同左缘。枚举宽度取所有变体名排版最大值并加固定余量/保底值，不能按当前值或可见前几项计算；列表滚动时宽度保持稳定。
- 浮层不能作为普通流式子元素撑高父卡片。独立字段弹窗固定画布、左侧固定列、右侧固定内容区，展开类型菜单或切换类型只换内部内容；内嵌表单也保留固定主内容高度。
- 不要为了跨分类几何一致而强迫小控件占满搜索面板：`FieldForm` 的基本类型只有标量 chips，应使用内容高度的紧凑容器；只有需要搜索结果的枚举 / 对象 / 引用才占固定 `flex_1 + h_full` 右栏。新表草稿状态较大时在 `TableTabState` 里用 `Option<Box<_>>`，避免 `WorkspaceTab` 枚举被 Clippy 判定为 variant 过大。
- 需要稳定对齐的按钮/列使用共享常量与固定盒模型，文本长短（如“不可删”与“删除”）不能改变相邻列位置。
- 可被分栏挤压的字段行必须做“行级自适应摘要”，不能按面板固定断点把全部行一起简化：先用窗口真实字体度量计算每行完整摘要宽度（只含字段名、类型与徽标，不含已删除的 `#N`、导出前缀、上下箭头和“操作”标题），再根据当前最大行需求决定是否将操作列从 `144px`（编辑/删除文字按钮）缩成 `56px` 两图标；之后每行拿自己的需求与 `row_width − 100px固定 chrome − 操作列宽` 比较，放得下的短行保持完整，只有放不下的那一行才降级为单行可省略字段名（`min_w_0 + max_w_full + overflow_hidden + whitespace_nowrap + text_ellipsis`）。否则会出现面板还有大量空白却把短字段一起简化的浪费，或者拖宽面板切换操作列时整列跳变。真实行、表头与携带 `action_column_width` 的 `SchemaFieldDragPreview` 共用同一判定。
- 需要“始终可发现”的滚动条用 `ScrollHandle + track_scroll + Scrollbar::Always`，让轨道只在有溢出时绘制；查询变化或切换分类把 offset 归零。滚动容器会裁剪溢出的焦点框/outline，记得给内边距留绘制空间。
- 只读不换行代码的滚动句柄不会从 `whitespace_nowrap` 自动推出横向 `max_offset`；必须在内容根上给出按最长行字符数计算的显式宽高，否则滚动条看似存在但 `max_offset = 0`，既不能拖也不会滚动。需要“静止两秒后隐藏、点击/滚动再出现且按住期间不隐藏”的代码面板，不能只靠 `on_scroll` 刷新计时器（按住滑块不动时没有滚动事件）。用 `PreviewScrollbarState` 状态机（`Hidden / Visible / Dragging` + generation）配合 `ScrollbarHandle::start_drag/end_drag` 包装句柄：按下即进入 `Dragging` 并使旧计时器失效，松手生成新代次并在下一次渲染挂完整两秒计时，只有 `Visible` 且代次匹配的计时器能隐藏；隐藏时仅保留视口外侧的边槽热区，滚动条占独立 gutter，不覆盖代码。
- 网格列宽不由弹性 grow 决定：`ColumnStyle` 首次按整表内容计算固定像素宽，表头与虚拟行共享同一宽度；拖边界只改一个列键，双击调用同一个 `auto_fit_width`。不要把当前筛选结果当自动宽度依据，否则输入筛选会跳列；新列首次出现时才自动计算，已有列保留用户选择。
- 几何调整后同时检查展开前后父卡片边界、最后一行滚动可见、窄视口 max-height 与 pointer 是否仍能命中。

## 4. 栈帧与渲染热路径：先缩状态/组件，再谈增加资源

- Windows MSVC debug 主线程默认栈约 1MB，远小于 Unix。GPUI 组件库的重型 Button 与大型枚举值/视图状态可令普通弹窗渲染溢出。当前有两层保护：`components::Button` 是低栈帧替代品，`Overlay::ListItem` 等大状态用 `Box`；`build.rs` 在 MSVC 加 `/STACK:8388608`。新增复杂 overlay/dialog 时不要把大结构直接塞进枚举，也不要在渲染路径恢复重型组件。
- 数据网格用 `uniform_list` 只构建可见行；快速筛选在内存快照上重建索引，不逐键查库；只在 reload/选中变化时加载真正需要的引用目标显示名和反查。
- 打开引用选择器/列表时一次性取候选并缓存渲染上限与搜索键；不要让每一帧每候选 `lowercase`、查数据库或重新过滤。列表引用只展示前 24 个、选择器只渲染前 200 个时仍保留全部候选的搜索语义。
- 全局搜索用 140ms 尾沿 debounce、epoch 防旧响应覆盖、Enter 立即查询。任何异步化/分页优化都不能让旧查询回写新结果。
- `upsert_row` 全库验证、迁移整库重建是有意保守的正确性边界；若收窄到按行/依赖闭包，必须新增等价回归测试，不能只换实现。

## 5. Protobuf 反射：库返回的顺序、缺省值和扩展不一定等于源文件

- `prost_types::FileDescriptorSet` 的普通反序列化会丢自定义 `FieldOptions` 扩展。需要 `protox::Compiler::encode_file_descriptor_set()` 的原始字节并交 `prost_reflect::DescriptorPool::decode()`；这是 `primary_key/ref/export` 等选项能被读到的前提。
- `MessageDescriptor::fields()` 按字段编号排序。要保留 `.proto` 声明顺序（结构页与网格列顺序），从 `descriptor_proto().field` 的原始顺序重建；不能直接把 reflect 迭代结果当展示顺序。
- proto3 普通标量的默认值与“未设置”不可区分。需要区分显式 0 的元数据（`TableMeta.order`）必须是 `optional`，渲染器在 `Some(0)` 时写出值，否则拖到第一位后重启会丢。
- Protobuf 的嵌套枚举值写入父作用域命名空间；同一表行消息下两个嵌套枚举不能都声明 `Unknown = 0`。生成默认项名要避开已占用值，并在写盘前编译校验冲突。
- 对象类型以限定路径而非裸短名参与可编辑模型；在某个 owner 内渲染时可用最短合法相对名，但查找、引用改写和删除检查必须用完整路径递归。

## 6. 五种“顺序/身份”不能混用

| 概念 | 作用 | 改变后的结果 |
| :--- | :--- | :--- |
| `TableMeta.order` | 侧栏表展示顺序，可缺省 | 只改元数据与 UI 顺序 |
| `catalog.tables` 拓扑序 | 建表、导入、导出的依赖顺序 | 不应拿来重排侧栏或列 |
| 行消息字段声明顺序 | 结构页和网格列顺序 | 重排保存后写回 proto 字段文本顺序 |
| Protobuf 字段编号 `#N` | 跨 Schema 版本的数据身份 | 重排/改名不变，新字段取最大编号+1 |
| `_luban_order` | SQLite 内部真实行位置 | 稀疏空洞/移动行；不属于业务数据或导出 |

另外，自增 ID 与行位置也是两套独立空间：新 ID 可回收中间数字空洞，但不代表行会填回某个顺序槽。

## 7. Schema 迁移：先证明旧数据是什么，再决定保留还是重置

- 有快照时按字段编号和存储形态搬运：改名不改类型应保留；只有被改存储类型的字段重置；对象子字段与 repeated object 递归处理。无快照的旧库只能按列名兼容性兜底，已改名的新列无法从旧库识别。
- 对账的 `schema_snapshot` 必须与数据库实际结构一致才可当作可信基线；否则走 raw rebuild。不能只看当前 `.proto` 猜旧列。
- DDL 顺序是“表/新列已存在”之后才建对应索引。旧实现先给尚不存在的列建索引时 SQLite 可能接受 `CREATE INDEX`，随后 `ALTER TABLE ADD COLUMN` 留下不一致索引，普通查询/validate 看不出，更新才报 `SQLITE_CORRUPT_INDEX`。新流程已调整顺序；历史坏索引用 `PRAGMA integrity_check` 发现并 `REINDEX` 修复。
- 重建在关闭外键的事务内 drop/create/backfill/validate，再恢复 `PRAGMA foreign_keys = ON`；要恢复旧行序与 SQLite 兼容序列。`validate_all_tx` 即使在 FK=OFF 时也要执行手动引用/过滤/枚举检查。
- 新增必填引用、改变过滤条件可能使旧数据非法。这时迁移失败并回滚是正确行为，不应通过静默清默认值或清库“修复”。

## 8. 事务、草稿与历史：失效范围由实际影响决定

- 结构保存顺序固定为：暂存编译 → 备份 proto/DB → 写 proto → SQLite 迁移 → 全库校验 → 提交；失败恢复原文件与旧连接。不要新增一条绕过暂存校验或直接写真实 proto 的捷径。
- 元数据（表说明、目录、展示顺序、导出端）只走快路径，不 reload 行、不清行 Undo、不丢表结构草稿；导出端变化要用三方 rebase 吸收新底稿，同时保留 pending 改名/类型/重排。
- 结构变更只清实际受影响表的历史。用新旧 Catalog 的语义 diff，不按“执行了 Sync 就清全部”；`RebuildTable` 可能改变引用方字段名，保守地按全量 diff。新建未使用类型不应误伤任何表。
- 草稿失败时保留未保存内容与错误；只有事务成功才更新底稿、清脏点。顶层结构草稿与嵌套定义即时保存是两套明确模型，不能为了统一而静默提交用户未点保存的顶层修改。
- `UPDATE` 用 `ON CONFLICT(pk) DO UPDATE`，避免 `INSERT OR REPLACE` 的先删后插触碰外键限制或级联副作用；撤销失败要把历史项放回栈中。

## 9. 查询与过滤：原文优先保真，程序改写必须规范且参数化

- `filter` 是用户写在 proto 里的文本。未编辑时保留 `original_filter` 原样往返；只有结构化编辑后才按统一规则重写，避免 UI 打开一次就悄悄改变字符串。
- 最终读写规范：单引号用 `''` 双写、双引号用 `""`、反斜杠是普通字符；`IN` / `NOT IN` 允许带引号的空串但拒绝裸空元素。严格解析失败且原文含反斜杠时才回退历史 `\'` / `\"` 读取，重写后规范化为双写；这是兼容读取而不是新语法。
- 不要从用户 `WHERE` 构造子查询再嵌入原 SQL。`--` 尾注释、UNION、非确定函数都会让二次求值分叉或语法失败。带过滤读取 repeated 子表时，先只读父查询得到命中主键，再释放 statement，按父键分块 `_parent_id IN (?, …)` 参数化加载；不传 WHERE 时可保持一次全量批加载。
- 引用候选先在内存按预解析条件求值，SQL 值转换与枚举名解析遵循存储映射；不要恢复逐行逐条件查询的 N+1。重构候选时同时回归过滤等价性、空引用/非法枚举与排序。

## 新增问题时的归档判断

只有满足以下任一条才写入本文档：同一类根因已在两个以上功能出现；若再犯会导致数据丢失、半保存或安全边界破坏；或属于 GPUI / Protobuf / SQLite 的固定机制陷阱。一次性文案、像素微调、已经解决的某次误点或临时测试坐标不进入长期记忆；在对应模块文档保留最终规则即可。
