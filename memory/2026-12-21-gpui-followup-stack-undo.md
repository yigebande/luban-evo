# 2026-12-21 续：列表编辑器 Stack Overflow 修复、撤销/重做与新表初始字段

## 背景 / 用户反馈

- 用户反馈：本轮 GPUI 版「在一个表头（它是列表）里面想添加元素时发生 Stack Overflow」；并说明 Gemini 接手后改了一部分内容但始终因报错无法继续，要求检查是否已修并继续开发。
- 接手时工作树状态（`git status`，相对 `37e943f`）：只有 4 个改动/新增文件，**没有提交**：
  - 改 `src/ui/field_form.rs`：加 `normalize_excluding(catalog, exclude_table)`（引用目标自动避开源表）和 `to_editable_for_scope(allow_pk, allow_list, catalog)`（拆开主键与列表权限；旧 `to_editable` 保留并用 `allow_list = allow_pk` 兼容）。内部逻辑本身是对的。
  - 改 `src/ui/table_view.rs`：`format_list_value` 增加 `display_names` 参数并解析引用名称（`format_object_item_summary` 支持 `list<object>` 摘要如 `#1001 金币 ×500`）；新增 `UndoEntry` / `UndoStack` 纯数据模型（Update / Insert / Delete，最多 64 步）。
  - 新增 `build.rs`：MSVC 下 `/STACK:8388608`（8 MB 主线程栈）。
  - 新增 `src/ui/components.rs`（**文档注释已完成，但未在 `mod.rs` 声明、也没有任何调用方**）：`sync_gpui_theme`、`BtnVariant`、`BackdropTarget`、`ui_btn`、`ui_chip`、`pill`、`enum_pill_colors`、`field_label`、`modal_backdrop`、`modal_card`、`overlay_header`。
  - **编译失败点**：`table_view::format_list_value` 签名已改为 3 个参数，但 `views.rs:1000`（属性抽屉）仍按 2 个参数调用 → E0061。`cargo check` 直接挂在这一点，所以 Gemini "总是因错误进行不下去"。
  - Gemini 没有写新的 memory。没有代码引用 `components.rs`，也没有引用 `UndoStack`。

## 复现（复现基于 37e943f 的旧二进制 + 默认 1MB 栈）

1. 启动 `luban-evo.exe ui --table TaskTable`（debug）。
2. 单击第 1 行 `rewards` 单元格 → 右侧属性抽屉显示 `编辑列表…`。
3. 单击 `编辑列表…`：进程**立刻** stderr `thread 'main' ... has overflowed its stack`，窗口消失，`target\repro.log` 只有这一行（无 backtrace：栈溢出不是可 unwind 的 panic）。
   - 即实际在**打开列表编辑器**时已经溢出；用户说「想添加元素时」是同一路径（打开后点添加会再次渲染并立即崩，我们随后验证了）——不是列表逻辑里的无限递归（`render_list_overlay` / `add_list_scalar` / `default_list_item_json` 都无自递归）。
4. 只应用 `build.rs`（并修掉 views.rs 调用点）后重建：窗口打开列表编辑器、点「＋ 添加默认 Reward」添加第 3 项、保存列表全部成功。证明是 **debug 构建栈帧过大**（Windows 主线程默认 1MB，macOS/Linux 通常 8MB；GPUI 组件库 Button 较重），不是数据/逻辑死循环。

## 修复与整合（最终状态）

### 1) 低栈帧 Button 适配层（Gemini 设计落地）

- `mod.rs` 增加 `pub mod components;`；`mod.rs` 启动时用 `components::sync_gpui_theme(true, &palette(true), cx)` 替代单独的 `Theme::change`，并把当前 Palette 写入线程局部 `ACTIVE_PALETTE`（`set_active_palette`，`app::render` 开头同步；`toggle_theme` 同步调用 `sync_gpui_theme`）。这样按钮、Input 的 Focus Ring、Scrollbar 等都用同一套 DBX 配色。
- 在 `components.rs` 里新增了一个 **drop-in `Button` 包装**（同名 `Button`，不是 gpui_component 的原版）：
  - `Button::new(impl Into<ElementId>)` + `.label / .small / .compact / .primary / .outline / .ghost / .danger / .disabled / .w_full / .on_click`，实现 `IntoElement`（`type Element = AnyElement`，`into_element` 返回 `ui_btn(...).into_any_element()`）。
  - `.small()` 为兼容旧调用保留为 no-op（默认 28px 高度）；`.compact()` → 24px；多行 label 会拆成 flex-col 行（不挤压固定高度）。
  - `disabled(true)` 时不挂 on_click（禁用按钮真的点不动）；内部通过 `Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>` 擦除回调类型 —— 用到的 4 个 UI 文件只替换了 import（不再引 `gpui_component::button::Button`），64 处 Button 调用点一行没改！
  - 这是比逐个重写 Button 更省事、后续仍保持相同 builder 写法的做法。
- **验证根因**：把 `build.rs` 临时移走（1MB 默认栈）重建，用同样的方式打开 `TaskTable › rewards` 列表编辑器 —— 正常打开、无崩溃（截图 `target/verify-nostack.png` 显示 3 项摘要 `#1001 金币 ×500` 等）。所以仅轻量 Button 已经修掉本次 Stack Overflow；`build.rs` 的 8MB 栈仍恢复保留（给其它深层渲染 debug 场景保险，release 不受影响）。
- `components::modal_backdrop/card/overlay_header` 已接管原 `overlays.rs` 里的同名 helper（原 helper 已删）：`BackdropTarget::{Overlay, Dialog, Search}`，**顺带修复**点击搜索浮层遮罩原来只清空 `overlay` 而不关闭 `search.open` 的问题；卡片加 `.occlude()` + `on_click stop_propagation` + 最大高度 740。
- 已把 `overlays.rs` / `dialog.rs` 的 `backdrop(..., cx, card)` 调用迁移成 `modal_backdrop(id, BackdropTarget::…, p, cx, card)`。

### 2) FieldForm 作用域与新表初始字段

- `FieldForm` 增加 `allow_list: bool`，构造签名现在是 `FieldForm::new(window, cx, number, allow_pk, allow_list, catalog, palette, source_table)`；使用：
  - 已有表「添加字段」：`allow_pk=false, allow_list=true`（**旧 GPUI 版的 bug**：我们之前把 allow_pk 当 allow_list 用，导致「添加字段」根本没有列表类型可选；现在 8 种类型全可用了）。
  - 值对象字段/新建对象内联字段：`false,false`（仅 4 种非列表）。
  - 新建表的初始字段：`true,true`（可选主键和列表）。
- `FieldForm::to_editable` 改为调用 `d.to_editable_for_scope(self.allow_pk, self.allow_list, catalog)`；`new` / `set_type` / `set_ref_target` / scalar 选择都改调 `normalize_excluding(&catalog, source_table)`，引用默认目标不会自引用；新建表时 source 为 None（所有现有表可选）。
- `NewTableState` 增加 `fields: Vec<EditableField>`、`form: Option<Entity<FieldForm>>`。`open_new_table_dialog` 默认 `fields = vec![default_pk_field()]`（`id int32 PK auto_increment`）。弹窗现在显示表头字段清单（编号 / 字段名 / 描述的类型 / export / `PK · 自增` / 说明 / 移除），`＋ 添加表头字段` 打开 `FieldForm`（await 保存回 fields，重复字段名/第二主键会报错并留在表单）。`save_new_table` 校验：至少 1 个字段、正好 1 个主键、名字和编号无重复，然后用整个 fields 调 `ws.add_table(table, fields)`；创建完可继续「添加字段」。
- `save_new_object_field` / `save_add_field` 读取表单时已用新 flags。

### 3) Undo / Redo（Gemini 的 UndoStack 落地）

- `LubanEvoApp` 新增 `pub(crate) undo: UndoStack`。
- 记录点：
  - `commit_cell_value` 成功后 push `UndoEntry::Update { table_name, pk, before: 修改前完整行, after: 修改后完整行, label: "编辑 {path}" }`（覆盖表格内联编辑、枚举选择器、引用选择器、列表编辑器保存、属性抽屉各种编辑）。
  - `insert_default_row` 成功后 push `UndoEntry::Insert { table_name, pk, row: 含 pk 的完整行, label: "新增行 #pk" }`。
  - `views::delete_current_row` 成功后 push `UndoEntry::Delete`（保存删除前完整行）。
- 应用：
  - `app.apply_history_entry(entry, undo: bool)` 直接调 `db.upsert_row` 或 `db.delete_row` 并返回到期的主键（撤销 Insert 返回 None；重做 Delete 返回 None），走全库校验。`after_history_apply` 清筛选/sort/overlay/dialog/editing，切到条目所属表，选中目标行（如还有），`reload_table` + `refresh_backlinks`；仅当切换表时才 `locate_sidebar_table`（避免每次撤销都折叠侧栏）。
  - `undo_row`：pop_undo → 失败 push_undo_only 放回；成功 push_redo。`redo_row` 反之。入口 guard：有 dialog / overlay / search.open / editing 时 return。
  - `handle_key_down`：Ctrl+Z → undo，Ctrl+Shift+Z 或 Ctrl+Y → redo（Ctrl+K 之后、Esc 之前；modifiers.alt 不触发）。
  - `persist_workspace` 成功（表头/枚举/对象/导出端/目录说明等 schema 编辑）→ `undo.clear()`；`activate_table`/`jump_to_row` 真正切表 → `undo.clear()`。避免旧行快照与 schema 或跨表混乱。
  - 标题行在 `表设置` 前加了两个 compact ghost 按钮：`撤销` / `重做`，分别按 `can_undo()/can_redo()` disabled，点击走 `undo_row/redo_row`。标签没用 emoji 箭头（避免字形缺失）。
- 注意：如果撤销 Insert 时该行已经被其他记录引用，`db.delete_row` 会被 FK 拒绝 → 失败提示并把条目放回 undo。撤销表头结构变更不在本次范围（结构编辑自己的事务失败有回滚；成功后历史被清空）。
- 没有为撤销改 `storage.rs` API（已确认 `upsert_row` 对自增主键带显式非零值会走普通 INSERT…ON CONFLICT DO UPDATE，可恢复/重做）。

### 4) 列表 / 刷新其它改进

- 修 `views.rs` 调用 `format_list_value(&leaf.field, &value, &display_names)`（Gemini 的编译错误点）。
- `overlays::render_list_overlay` 的条目预览也使用 `display_names`：`list<object>` 显示 `format_object_item_summary`（如 `#1001 金币 ×500`、`#2001 精钢矿镐 ×1`），`list<ref>` 显示 `format_ref_value`；不再在列表浮层里显示原始 JSON。
- 列表 `list<object>` 的说明文案改为「支持增删项；不能在这里逐字段编辑对象内容」。`list<bool>` 等标量列表仍走输入框 + 添加项（`parse_scalar_str` 校验）。

## 验证

- `cargo check --all-targets` 0 warning；`cargo test` 12 passed：lib 4（原 2 + `format_list_value_resolves_reference_names` + `undo_stack_roundtrip_and_limit`）、pipeline 3、visual_backend 5（原 4 + `field_draft_scope_allows_table_lists_but_not_object_lists_or_self_refs`）。
- 用真实 GPUI 窗口 + 窗口消息（PostMessage mouse/char；见 `target/shot_window.py`、内联 python）在**沙箱副本** `target/ui-sandbox/` 上验证（`--proto-dir target/ui-sandbox/protobuf --tables-proto tables.proto --db target/ui-sandbox/config.db`，未污染真实 data/config.db）：
  1. `TaskTable` 打开 `rewards` 列表编辑器（已带轻量 Button；无 build.rs 也成功，有 build.rs 也成功）→ 点「＋ 添加默认 Reward」→ 3 项 → 点「保存列表」→ `cargo run -- list TaskTable` 确认 `rewards` 第 3 项 `{"item_id":1001,"count":0}` 落库，底部 toast「已写入 rewards 并通过全库校验」；
  2. 保存后标题行「撤销」亮起 → 点击 → DB 回到 2 项、toast「已撤销：编辑 rewards」；再点「重做」→ DB 又 3 项（CLI 确认 count: 0 存在）；
  3. 打开「新建配置表」→ 填 SmokeTable / Smoke / smokes → `＋ 添加表头字段`（此时表单已有 8 种类型含 4 种列表以及「主键」）→ 设置 `tags` 为 `列表 · 基本类型` → 添加 → 点「创建配置表」→ 成功出现 `SmokeTable` 页签（表头 `id int32 PK 自增`, `tags list<bool>`，0 行）；`tables.proto` 含 `message SmokeTable`，`validate` 通过（6 张表）；
  4. SmokeTable 「＋ 新增第一行」→ id=1 → 属性抽屉打开 `tags` 列表 → 输入 `true` 点「＋ 添加项」→ 保存列表 → CLI 确认 `{"id":1,"tags":[true]}`；沙箱 `validate` 通过。
- 真实 GPUI 截图（`target/verify-*.png`，不进 git）：`verify-main.png` 轻量按钮主界面；`verify-list.png`/`verify-list-added.png`/`verify-saved.png` 列表编辑流程（有友好摘要）；`verify-undone.png` undo 后（重做已亮）；`verify-newtable.png`、`verify-newtable-form.png`、`verify-newtable-added.png`、`verify-newtable-created.png` 新表弹窗流程；`verify-scalar-list.png`... `verify-nostack.png` 无 build.rs 也能打开列表。
- 未改真实的 `protobuf/`、`data/seed.json`；`data/config.db` 在这轮没有成功写过（只读打开；保存测试全在沙箱）。原始复现时曾在真实 DB 上执行过一次列表编辑，只打开浮层就崩了，没有保存。

## 后续/仍待办

- `list<object>` 逐字段编辑（现在只能从表头默认值新增/删除整项）尚未实现。
- 编辑已有顶层字段的属性（说明/索引/条件）对话框还没有（本轮未扩展）。
- 撤销栈只在内存里（关闭窗口即清空），且不覆盖表头结构编辑；更新时 Ctrl+Z 在输入框聚焦时的按键归属未特别处理（已 guard dialog/overlay/search/editing）。
- `build.rs` 的 `/STACK` 只在 MSVC 生效；Unix 默认 8MB 栈。如果以后换 nightly 编译或开启 link-dead-code 等可观察栈消耗。
- 可考虑把 `FieldForm::to_editable` 旧 wrapper（`allow_list = allow_pk`）清掉——目前为了兼容旧测试（`to_editable(true/false)`）保留。
