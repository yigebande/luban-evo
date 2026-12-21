# 2026-12-21 续：可真正编辑的嵌套列表项（list<object> 逐字段修改 / 删除）

## 用户诉求

- 上一轮的 Stack Overflow 已修复并推送（`18ff94e`）。用户粗略看过功能后说「感觉功能还行，接下来继续开发吧。我想要真正编辑一下里面的数据，而不是只能新增，希望能够支持修改和删除。」
- 结合上一轮用户正在看 `TaskTable.rewards` 这类 `list<object>` 表头，实际缺口是：列表编辑器只能「添加默认 Reward」与「× 删除整项」，拿不到列表项内部字段的修改入口，标量 / 枚举 / 引用列表项也只能删除或新增而不能直接改某项；行/单元格/属性抽屉虽有修改和删除，但列表里没有真正可编辑的数据表单。
- 另有工作区注意：接手后 `git status` 显示 `protobuf/game_config.proto` 有未提交改动（只删了几段注释、把 `tool_id` 的 option 从多行折成一行；语义没变，疑似用户用 app 改过导出端之类被 `ProtoWorkspace` 重排）。**不是本轮我们的改动，未 stage / 未提交，也没 revert 用户文件**；本轮提交前要只 `git add` 自己的文件。

## 本轮实现

### 新模块 `src/ui/item_editor.rs`

- `ListItemEditorState { list: ListEditorState, index, item: JsonValue, leaves: Vec<ItemLeafEditor>, error }`
  - `list` 是进入前暂存的父列表状态（含其 items 草稿、`add_input` 等）。保存或取消某项后把它放回 `Overlay::List(list)`。
- `ItemLeafEditor { path, label, desc, kind, input: Option<Entity<InputState>> }`
  - `path` 是相对当前项 root 的 JSON 路径（`[]` 表示根标量 / 枚举 / 引用项本身）；`label` 是 `a.b` 形式的人类可读名。
  - `ItemLeafKind`：`Scalar { scalar, editable }`（bytes 为只读）、`Bool`、`Enum { variants }`、`Ref { target_table, target_field, filter_text, candidates }`。
  - `list<object>` 的字段树递归展平：`FieldKind::Object` 继续递归，`FieldKind::List` 在值对象内本就不允许，跳过；`Scalar/Bool/Enum/Ref` 各成一个叶子。
  - 引用叶子在进入编辑器时用 `db.query_ref_candidates(&catalog, r)` 预取候选（带条件过滤），在 UI 上显示 `#id 名称` 胶囊。根为引用/枚举的列表项也变成单个叶子。
  - 文本叶子会用当前值初始化 `InputState`（根为 Null 时用 `default_scalar_json` 填默认值）；Bool 用两个胶囊；Enum 用变体胶囊；Ref 用候选胶囊。
- 入口 `open_list_item_editor(app, index, window, cx)`：
  - `app.overlay.take()` 拿出 `Overlay::List(list)`，取 `list.items[index]` clone 为 `item`，构建 leaves，写入 `Overlay::ListItem(Box::new(...))`。Box 避免 ovlerlay enum 栈帧膨胀（debug stack 敏感）。
  - 若 index 越界：把 list 原样放回，不崩。
- `Overlay::ListItem(Box<ListItemEditorState>)`（overlays.rs）。`render_overlays` 增加 `Overlay::ListItem(_) => self.render_list_item_overlay(cx)`。
- `render_list_item_overlay`：
  - `modal_card("overlay-list-item-card", 720.)`；标题 `编辑列表项 · {field_name} #{index+1}`，副标题 `{kind_label} · 修改字段后点击「保存此项」，再点「保存列表」写回整行`。
  - body `div().id("list-item-editor-scroll").overflow_y_scroll()`，每叶子一卡片：label + 类型（如 `→ ItemTable.id` / `enum · N 项` / `int32`）+ desc；再按 kind 给控件。
  - Bool/Enum/Ref 胶囊用 `components::ui_chip(...).on_click(cx.listener(...))` 直接修改 `this.overlay` 中的 `state.item`（`set_json_path`；根叶子直接替换 `state.item`）。
  - 底部按钮 `取消` / `保存此项`。
- `LubanEvoApp::save_list_item_edit(cx)`：
  - take 出 `Overlay::ListItem`；逐个可编辑 Scalar 叶子读 input 的字符串并 `parse_scalar_str`，拼成 `(path, value)`；解析失败 → 放回 state 并设置 `state.error`（弹窗不关，显示错误）。
  - 应用 updates 到 item（根路径直接替换）；替换 `list.items[index] = item`；清 `list.error`；overlay 放回 `Overlay::List(list)`；toast 提示「已更新列表第 N 项；点击『保存列表』写回此行。」——**不直接写 SQLite**。
  - 路径写失败（对象结构异常）→ 回到列表编辑器并把错误写到 `list.error`。
- `LubanEvoApp::cancel_list_item_edit(cx)`：take → 原 `state.list`（items 还是进入前的内容，因为编辑只改 `state.item`）放回 `Overlay::List`，`list.error=None`。保留此前在列表里对其它项的增删 / 修改草稿。
- `components::BackdropTarget` 新增 `ListItem`；`modal_backdrop` 的 match：`ListItem => this.cancel_list_item_edit(cx)`。列表项编辑器遮罩点击 = 取消此项（不会把整个列表草稿丢掉）。
- `app.handle_key_down` 的 Esc 分支：若 `self.overlay` 是 `Overlay::ListItem(_)` → `cancel_list_item_edit`，否则像以前一样 `overlay=None`。避免在项编辑器里按 Esc 丢掉整张列表草稿。
- 列表编辑器行（`overlays::render_list_overlay`）：
  - 每行依次放序号、友好摘要预览、`编辑`（outline compact，id `list-edit-{idx}`）→ `open_list_item_editor(this, idx, window, cx)`、`×`（ghost，删除 item）。
  - 头部副标题改为 `支持编辑 / 删除 / 追加；保存时整行校验`；对象列表提示改为「点击每行的『编辑』可修改对象字段（引用按条件过滤、枚举点选）；已排好的改动会保留到『保存列表』。」
  - `pretty_item_kind` 从私有改为 `pub(crate)` 供 item_editor 使用。
- 相关导入调整：`item_editor.rs` 使用了 `components::{BackdropTarget, Button, modal_backdrop, modal_card, overlay_header, ui_chip}`、`field_form::default_scalar_json`、`table_view::{get_json_path,json_val_plain,parse_scalar_str,set_json_path}`、storage::RefCandidate。编译无 warning。

### 与已有功能的关系

- `commit_cell_value` 未改：最后点击列表的「保存列表」仍用 `JsonValue::Array(items)` 走原来的整行 `upsert_row` + 全库校验 + Undo Update 记录。因此：
  - 列表项编辑（如 Reward.item_id 引用条件/外键）只在保存列表时最终校验；中间草稿可暂时不完整。
  - `撤销` / `重做` 对整次列表保存生效（是一次 UndoEntry::Update），不是每个叶子。
- 列表行新增仍走原来的 add area（标量 Input + `添加项`、枚举 chip、引用候选 chip、对象默认值 `＋ 添加默认 X`）；现在新增后也能用行内 `编辑` 继续改字段。
- 值对象内部字段不允许再嵌套 list（schema 约束），所以 item editor 只处理 Scalar/Bool/Enum/Ref/Object 递归叶子；bytes 只读仍保持。
- 没有实现 schema 字段的修改 / 删除（列头、枚举项等），本轮只说行内数据 / 列表项数据；已有的表头增量限制继续有效。

## 验证（沙箱副本，未改真实 data）

沿用 `target/ui-sandbox/`（含之前 SmokeTable 等；真实 `protobuf/game_config.proto` 的未提交注释改动没碰）。

1. 启动 sandbox `TaskTable`；单击第 1 行 rewards → 属性抽屉「编辑列表…」→ 列表编辑器现在每行有 `编辑` / `×`。截图 `target/verify-item-list.png` / `verify-list-crop.png`。
2. 点第 1 项 `编辑`（列表覆盖层在原第一行，屏幕坐标要按裁剪图算：原图 2242×1436，`list-edit` 按钮中心约 (1472,628)）→ `verify-item-editor.png`：`编辑列表项 · rewards #1`，`item_id → ItemTable.id` 5 个引用候选胶囊（当前 #1001 金币选中），`count int32` 输入框 500。
3. 点引用候选 `#2001 精钢矿镐` → 点 `保存此项` → 回列表，第一项预览变为 `#2001 精钢矿镐 ×500`，toast「已更新列表第 1 项；点击『保存列表』写回此行」；此时 CLI 读 DB 仍是旧 `(1001,500)`（证明草稿未写库）。
4. 再点第一项 `编辑` → 点 count 输入 → PostMessage 发 VK_END、3×VK_BACK、WM_CHAR `600` → 输入框显示 600（`verify-item-count.png`）；同时 item_id 胶囊已是 #2001 选中。`保存此项` → 列表显示 `#2001 精钢矿镐 ×600`（`verify-item-saveditem.png`），DB 仍未变。
5. 点 `保存列表`（坐标约 (1508,935)）→ toast 已写入；`cargo run -- --proto-dir target/ui-sandbox/protobuf --tables-proto tables.proto --db target/ui-sandbox/config.db list TaskTable --where "id=4001"` 确认 `"item_id": 2001` 且 `"count": 600`。
6. 点标题行 `撤销` → 再查 DB，count 600 不再存在（整次列表保存被撤销）；随后关闭 app。**重做未在这轮再次验证**（上一轮对列表保存的 redo 已测过；同一 Undo Update 机制）。
7. `cargo fmt`、`cargo check --all-targets`（no warnings）、`cargo test` 12 项全部通过（4 unit + 3 pipeline + 5 visual）；本轮没有新增自动化测试（item_editor 需要 App/DB 状态，暂为手动窗口验证）。
8. 沙箱 `SmokeTable` 的 `tags list<bool>` 列表行现在也有 `编辑`，应显示 true/false 胶囊（本轮没有再次点验证，但代码路径同 Bool 叶子）；`TaskTable.condition` 是嵌套 Object，其 min_level/target_count 会作为 `condition.min_level` / `condition.target_count` 叶子在对象列表项编辑器里展开（同理只做了编译验证，未逐字段点击输入）。
9. 顺带验证了行级删除 / 撤销 / 重做：沙箱 `SmokeTable`（无引用）第 1 行 → 属性抽屉 `删除当前行` → DB 无行；点 `撤销`（删除后无可选中行，属性抽屉关闭，标题按钮右移：原图约 (1774,158)）→ DB 中 `{"id":1,"tags":[true]}` 恢复，且抽屉重新展开（按钮布局回到较窄布局的 (1190,153)/(1266,153)）；点 `重做` → DB 行再次删除。结果：UndoEntry::Delete 的正反向都通过 GUI 验证，`db.upsert_row` 能把已删除行连主键/列表值完整恢复。注意撤销/删除后属性抽屉开合会改变标题行按钮的 x 坐标，手动测试点按钮前按当前截图 / crop 重新定位。

## 可能的坑 / 复用经验

- **双阶段保存**：列表项编辑必须回到 List 草稿，绝不能直接 commit_cell_value（否则 index/尚未保存的其它项/最终保存列表按钮语义会乱）。`ListItemEditorState.list` 保存父草稿就是为此。
- `state.leaves` 里的 `Entity<InputState>` 读值用 `state.read(cx).value().to_string()`，跟其它编辑器一样；InputState 的订阅不需要（点击按钮时读取即可）。文本输入按 Enter 不会提交此项（需点 `保存此项`），目前设计如此。
- 借用坑：在 `render_list_item_overlay` 的 `match &leaf.kind` 里，`for (vname,num) in variants` 若闭包捕获 `vname` 引用会 E0597（leaves 生命周期不足）→ 循环体内先 `let vname = vname.clone()` 再用；Ref 候选本来就 clone pk_json。
- `Overlay` 现在有 6 个变体且 `ListItemEditorState` 较大 → 用 `Box` 包住避免 enum 过大与栈帧压力；新按钮一律走 `components::Button`。
- 坐标计算：窗口 screenshot 2242×1436 是物理像素（逻辑窗口 1480×920 @约1.5x + 系统标题栏）；点击前用 `ScreenToClient` 转客户区再 PostMessage。要精确点按钮时，先 crop 原图（不是预览缩放图）读坐标；小按钮上一轮多次点偏 1~10px 浪费了时间。
- 真实 DB 不使用、只用 sandbox；`--proto-dir target/ui-sandbox/protobuf --tables-proto tables.proto --db target/ui-sandbox/config.db ui` 的全局参数要放在 `ui` 之前。CLI list 也要带同样的 `--proto-dir` 才能识别 sandbox 里新增的 SmokeTable。

## 后续可做

- 列表项里的 `bytes` 编辑（hex/base64 输入）、`list<object>` 新增项时可选模板 / 复制已有项；
- 为 item_editor 抽纯逻辑单元测试（leaf 展平 / save 合并 / path 解析），或用 gpui test 做窗口测试；
- `Delete` 键删除选中行/列表项，删除前确认对话框；行级 Delete 目前仍需从属性抽屉底部按钮点；
- 表头字段属性编辑（已有旧 egui 版思路）、字段/表删除（需要迁移与约束设计，风险高，不在本轮范围）。
