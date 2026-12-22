# 2026-12-23：Zed 式工作台刷新、虚拟化网格与编辑安全加固

## 用户诉求 / 约束

- 从 `main` 独立分支更新，**不要合入 main**；可连续多次提交、可开子 Agent 汇报、root 审核；审批关闭，不请求确认。
- 目标：Zed / DBX 式层级化桌面界面；首屏克制，低频功能收进菜单栏；整齐、精致、对齐；每个小阶段 code review，清理死代码 / 低频 helper，模块职责单一，性能与内存效率最大化。
- 遵循 `wugan-design` 与 AGENTS（skills、memory、协作式提交、docs）。

## 分支与提交

分支 `feat/zed-workspace-refresh`（从 `main` `67ace6c` 创建）：

1. `d21e9b8` chore: checkpoint pending proto fixture updates — 原样带入用户未提交的 `protobuf/game_config.proto`、`protobuf/tables.proto`（BuffType、folders/order、`"22"` 目录），未改内容。
2. `744ef08` feat: rebuild editor shell with menus, tabs and virtualized grid — 新外壳、四页视觉、性能内核、死代码清理、快捷键映射。
3. `3e37eb5` fix: harden edits, search state and schema draft reconciliation — 独立评审后的正确性 / 交互 / 性能加固。
4. `517249c` docs: refresh workspace guide, design notes and UI screenshots — README / design / quickstart / ui-guide + 13 张新截图 + 2 张补充截图。
5. `9a3a45c` fix: preserve per-tab scroll position and recent table navigation — 每标签滚动句柄、排序 / 编辑后选中行回视区、Ctrl+B 回最近表、ToggleInspector 勾选状态。
6. 本文件所在提交：docs 细节同步 + memory 索引与复盘。

未 push，未合并 main。

## 实现要点

- **工作台**：36px 菜单栏（文件/编辑/视图/数据/构建/帮助 + 搜索）、46px 活动栏、248px 配置库侧栏、标签栏、主画布、344px 属性抽屉、26px 状态栏；默认浅色，菜单可切中性暗色。`commands.rs` 统一命令注册表（enabled/checked/shortcut/execute）；`menus.rs` 数据驱动菜单；`tabs.rs` 每表独立状态（含滚动句柄）、`last_table` 回最近表、Studio 标签。
- **数据页**：`uniform_list` 虚拟化，只构建可见行；弹性列宽；粘性表头；面包屑 + 可编辑表说明 + 历史/结构/新增行；快速筛选在 `all_rows` + `row_indices` 内存快照上执行；筛选时工具条与状态栏均显示 `筛选 N / M 行`。每标签保存 `UniformListScrollHandle`；切换回来保留滚动位置；排序 / 编辑重排后选中行滚回视区。
- **属性抽屉 / Studio / 表结构页**：扁平键值布局、长字符串最多 4 行换行、Bool 胶囊、枚举当前值即按钮、引用候选、反查限前 100 条并显示总数；Studio 对象/枚举扁平行 + 使用方跳转；表结构草稿显式保存、草稿圆点、类型变更警告（已下沉 FieldForm 实时刷新）、主键锁图标 + `不可删`、`#N` tooltip、拖拽用 OpenHand 光标。
- **性能**：
  - quick filter 仅重建索引（0 SQL）；display_names 只加载当前表引用目标；commit 不再重复刷新 / 重载；快速筛选后不再重查 SQLite；过滤条件变化时无多余整表加载。
  - `query_ref_candidates` 用 Rust 过滤且 `include_repeated=false` 不再 materialize 子表；`query_rows_conn` 每 repeated 字段一次批量加载，`remove` 转移所有权（不再 clone）。
  - 全局搜索 140ms 尾沿 debounce + epoch + pending + Enter 立即查询；↑↓ 经 `ScrollHandle` 滚动到选中项；查询变化回到顶部。
  - 元数据-only（表说明 / 目录 / 顺序 / 导出端）保存走快路径：不重查行、不重算行数；草稿用 `rebase_metadata` 三方合并；`RebuildTable` 去掉重复 `validate_all`。
  - `CellEdit` / `TableDescEdit` / `ValueInputState` 自己持有 Input 订阅并随状态释放；常驻 3 个输入订阅保留在 `_subs`。
- **正确性**：
  - `flush_pending_edits` 在切换行 / 排序 / 打开结构 / 切表 / 关闭 / 新建 / Studio / 搜索 / 菜单动作 / 新增行 / 弹窗 / 右键菜单 / Bool 切换前提交；解析失败保留编辑并中止；失败主动 `cx.notify()` 让 toast 可见。
  - Bool 双击走 `toggle_bool_cell`（先 flush 再读最新行），抽屉 Bool 胶囊走 `set_bool_cell`（先 flush 再设目标值）。
  - 快速筛选输入放弃已失焦且解析失败的编辑并提示；`update_visible_rows` 若隐藏编辑行也退出编辑，避免不可见 Input 阻塞导航。
  - Ctrl+W / Ctrl+Tab 等编辑中允许（先 flush）；Ctrl+Z/Y 仍受 Enabled 与 `undo_row` / `redo_row` 守卫（表结构页不误触行撤销）。
  - 引用过滤原文 `original_filter` 保真；`to_filter_expr` / `unquote_value` 支持 `''`/`""` 转义与首尾空格；`parse_paren_list` 也支持 IN / NOT IN 引号转义与空白。
  - 元数据导出端变更不判废脏草稿：`rebase_schema_drafts_after_metadata` 保留 pending 改写与重排；用户明确改过的导出端保留草稿值。
- **清理**：删除 `pill`、旧 `GridColumn` 死字段、未用 helper/import；删除过时截图文稿引用；`cargo clippy --all-targets` 0 warning（本轮在 `-D warnings` 语义下验证）。

## 评审（三轮）

- 初始只读审计：perf-audit（虚拟化、筛选 N+1、display_names、ref candidates、repeated 子表、upsert 全库校验等）、ui-structure-audit、flow-audit（内联编辑丢值、搜索方向键、过滤保真、草稿冲突、子表单等）→ 主要 P0/P1 已修。
- 独立评审（基于 `744ef08`）：
  - **perf-review**：确认虚拟化/内存筛选/候选过滤/批量加载有效；指出全局搜索无 debounce、commit 全库校验 + 全表重载、元数据/清筛选/返回视图重复 reload、ref candidates 无上限、children 全表扫描 + 双份 clone、迁移重复 validate、IN 引号等 → 已修 debounce、元数据/清筛选/返回视图 reload、截图、candidate 不带 children、remove、重复 validate、IN 引号；其余列为遗留。
  - **ux-review**：确认层级/密度/对齐成立；P1：rail tooltip 压住标题、微字号/浅灰对比不足、抽屉长文本截断、筛选计数矛盾；P2：面包屑假 affordance、排序不可发现、图标热区 / 命名、主键行像删除、默认 c,s 噪声；P3：入口重复、Studio 计数重复、滚动位置。→ 已修 tooltip（当前视图不弹）、muted `#63666e` / warn `#8a4f0b` 提高对比、关键元文字 10.5–11.5px、Inspector 长字符串 4 行、筛选计数一致、排序 tooltip、icon_button 26px / tab close 22px、统一「新建配置表 Ctrl+N」/「新建目录 Ctrl+Shift+N」、主键锁图标 `不可删`、`#N` tooltip、OpenHand 拖动、Studio 计数明确为「N 对象 · N 枚举」；其余保留为改进项。
  - **diff-review**：三轮 P1 全部修复并验证：
    1. Bool 快捷操作绕过 flush 丢值 → helper + 两处接入。
    2. 解析失败无 notify / 菜单不消失 → notify + 菜单先清。
    3. 类型 warning 不随 FieldForm 重绘 → 下沉 FieldForm。
    4. 搜索 debounce 期间 Enter 用旧 hits → pending / 清旧 hits / Enter 强制查询。
    5. 无效编辑被筛选隐藏后阻塞导航 → 筛选前放弃失焦失败编辑 + 隐藏时退出。
    6. 数据页改导出端清掉脏结构草稿 → `rebase_metadata` + 单测。
    7. 搜索 ↑↓ 选中项不滚动 / 查询不重置 → ScrollHandle + track_scroll + scroll_to_item/top；已在 10k 沙盒实测 ↓×14 选中行在视区、查询变化回顶。
    8. Ctrl+W / Ctrl+Tab 编辑中死键 → 编辑中允许，由 flush 拦截解析失败。
    9. 标签滚动位置丢失 / 排序或编辑重排后选中行离视口 → TableTabState 保存 `UniformListScrollHandle`，restore 保留 offset（无 offset 时才 Center 选中），toggle_sort 与 commit_cell_value 重载后 `scroll_to_selected_row`；已在 10k 沙盒实测：滚到第 2 行开顶 → 点 TaskTable 新标签 → 切回 ItemTable，视口仍在同一位置。
- 最终 P2 处理：`return_to_table_tab` 改为优先 `last_table`（最近查看表），无则第一个表标签；`ToggleInspector` checked 增加 `view == Table` 条件；其余保留为改进项：模态内 Tab 焦点陷阱、Enter 统一提交、子表单 Esc 逐层关闭、覆层写库失败就地错误未完整实现；快速筛选兜底会把保存失败但语法合法的编辑也当作解析失败放弃（可进一步区分 parse/write 错误并回滚筛选输入）；过滤字符串反斜杠转义三处未统一（`C:\` 这类值仍可能在重写表达式时报引号未闭合）；带 `where_clause` 的 `query_rows_conn` 仍全量扫描 repeated 子表；无关的 Sync 迁移（新建表/对象/枚举、创建目录）仍清空所有标签撤销栈；全库搜索仍在 UI 线程做 SQL 查询；upsert 为每条写入跑 `validate_all`（安全换性能）；`migrate_table_schema` 仍整库重建且可能回退 `sqlite_sequence`；ref picker 候选无上限 / 无搜索；list<ref> 添加区每次渲染重查候选；窄窗口（<~1366 logical 双面板）会横向滚动且未设最小窗口；面包屑仍为静态层级文本。

## 性能 / 验证数据

- 性能沙盒 `target/zed-perf`（非仓库数据）：`ItemTable` 10005 行、`TaskTable` 2002 行、`TaskTable__rewards` 4000 子行；debug 启动约 1.7s。
- 实测（真实窗口 + `PrintWindow` / PostMessage）：
  - 10k 行首屏仅渲染可见行，滚动到 48–69 行正常；quick filter 输入 `20000` 后可见 1 / 10005；状态栏 `筛选 1 / 10005 行`，后改为工具条与状态栏一致。
  - 搜索 `1` 得 40 条，↓×14 后高亮 #10009 并自动滚入视区；Enter 跳转到 #12001 后虚拟列表滚动到第 2006 行并打开 inspector；之前已实测 ↓+Enter 选中第二项。
  - 标签滚动：滚动后点击 TaskTable 新标签再切回 ItemTable，首行仍停在同一位置（`scroll-before-switch.png` / `scroll-after-return.png`）。
  - 编辑后点另一行提交并写库；无效数字编辑 abc25 点击另一行：选中行不变、编辑保留、状态栏红色错误可见（已实测最新 build）。
  - 类型切换 int32 时警告立即出现（已实测最新 build）。
- 最终校验（`9a3a45c` 后）：
  - `cargo fmt --all -- --check`：通过
  - `cargo clippy --all-targets --target-dir target/zed-target -- -D warnings`：0 warning
  - `cargo test --target-dir target/zed-target`：**42 passed**（lib 10 + auto_increment 4 + field 8 + folder 5 + pipeline 3 + table 5 + visual_backend 7）
- 截图：`docs/images/` 13 张新主截图 + `ui-filter.webp`、`ui-type-warning.webp`；旧 `ui-drag.webp`、`ui-schema-field-drag.webp`、`ui-root-context-menu.webp` 因视觉过时移除；根目录菜单改为 `ui-root-menu.webp`。

## 已知边界 / 后续

- 未做：setter 全库校验按行收窄；迁移只重建依赖闭包 + 保住 sqlite_sequence；ref picker 上限/搜索；list<ref> 候选取缓存；全局搜索后台线程 / FTS；模态键盘可达性（focus trap / Enter / Tab）；面板宽度拖拽与最小窗口；macOS 实机只为兼容性推理（本轮在 Windows 验证）。
- 交互约定：行级 Undo 按标签保留最多 64 步；非 None migration 清空全部标签历史；元数据保存不清历史；统计 / 选择 / 筛选状态按标签；关闭带草稿标签不删草稿。详见 `docs/ui-guide.md` 与 `docs/design.md`。
