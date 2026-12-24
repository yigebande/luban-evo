# luban-evo Demo 快速上手指南

本指南演示完整闭环：**配置表头（`.proto`） -> 配置表内容（SQLite） -> 导出 `.bytes` -> 前后端加载使用**。

全程**无需安装外部 `protoc` 或 `sqlite3` 命令行工具**（已通过 `protox` 与 `rusqlite(bundled)` 内置）。

---

## 1. 校验表头定义（Schema）

查看 [luban_evo.proto](../protobuf/luban_evo.proto)、[game_config.proto](../protobuf/game_config.proto)、[tables.proto](../protobuf/tables.proto)，然后运行：

```powershell
cargo run -- schema check
```

工具会自动编译 `.proto`、校验对象树与单层外键引用规则、计算拓扑依赖顺序，并输出完整的表头结构树。

> **改了 proto 之后不用重新编译，也不用清库**：`.proto` 由 `protox` 在运行时动态加载（`build.rs` 不依赖 `protobuf/`）；下次启动 UI 或执行任一 CLI 命令（`list` / `validate` / `put` / `import` / `export` …）时，`sync_schema` 会用上次同步的 `schema_snapshot` 按字段编号把 SQLite 自动对齐（改名保留数据、仅改类型的字段重置默认值、嵌套变化递归迁移），并自动 `REINDEX` 修复旧版本遗留的损坏索引。`init --reset` 仍是唯一会清空数据的显式命令。

---

## 2. 初始化 SQLite 并配置表内容

```powershell
# 1) 根据 proto 自动生成 SQLite 主表、repeated 子表、外键约束和 B-Tree 索引
cargo run -- init --reset

# 2) 导入示例数据（按拓扑顺序事务写入并校验外键与过滤条件）
cargo run -- import data/seed.json

# 3) 按需单行写入/更新（支持枚举名或枚举数字；开启 auto_increment 的表省略主键时自动递增分配）
cargo run -- put ItemTable '{"id":2003,"name":"黑曜石锄","description":"高级农具","kind":"Tool","quality":"Purple"}'
cargo run -- put ToolTable '{"item_id":2003,"durability":220,"buff_id":3002}'  # 自动分配 tool_id=3

# 4) 验证过滤条件拦截：尝试让 Tool 引用非 Tool 类型道具（1003 为回复药剂 Consumable）-> 会报错拒绝
cargo run -- put ToolTable '{"item_id":1003,"durability":10,"buff_id":3001}'

# 5) 利用 SQLite 索引条件查询
cargo run -- list ItemTable --where "kind = 4"

# 6) 全库数据完整性校验
cargo run -- validate
```

---

## 3. 导出二进制 `.bytes` 文件

```powershell
cargo run -- export --out build/bytes
```

会在 `build/bytes/` 下生成：
- `ItemTable.bytes`
- `BuffTable.bytes`
- `TaskTable.bytes`
- `ToolTable.bytes`
- `ActivityTable.bytes`
- `manifest.json`

可使用内置解码器直接检查任意 `.bytes` 文件内容：

```powershell
cargo run -- inspect ToolTable build/bytes/ToolTable.bytes
```

---

## 3.5 可视化多维配置表编辑器（Rust GPUI，Zed 层级 + DBX 密度）

```powershell
# 启动可视化编辑器（默认打开第一张表；可加 --table ItemTable 直接打开指定表）
cargo run -- ui
cargo run -- ui --table ItemTable
```

视觉层使用 **Rust GPUI**（`gpui-kit 1.0` / `gpui 0.3.0` / `gpui-component`）；首次编译依赖会花几分钟。默认是浅色工作台（白色画布 + 浅灰外壳），菜单 `视图 → 外观` 可切到中性暗色；中文字体 **Noto Sans SC**，英文代码与标识符 **Consolas**。

界面由 **菜单栏 → 活动栏 / 配置库侧栏 → 工作区标签栏 → 数据网格 / 表结构 / 常驻属性栏 → 状态栏** 构成。左右侧栏边界可拖动调宽；低频全局动作在菜单与状态栏，首屏每页只保留一个实心主操作：

- **标签页工作区**：每张表一个标签，切换时保留独立的筛选 / 排序 / 选中行 / 列宽与列对齐 / 撤销栈 / 滚动位置；`对象与枚举` 为独立标签；草稿有未保存圆点；`Ctrl+Tab` 切换、`Ctrl+W` 关闭，标签栏 `+` 新建表；
- **菜单与快捷键**：`文件 / 编辑 / 视图 / 数据 / 构建 / 帮助`；`Ctrl+K` 全局搜索（结果展示主键、名称、所属表与目录；`↑↓`、`Enter`、`Esc`）、`Ctrl+Z` / `Ctrl+Shift+Z`、`Ctrl+B` 侧栏、`Ctrl+Enter` 新增行、`F1` 快捷键与关于；右侧属性栏常驻，可用鼠标拖动左边界调宽；
- **配置表与目录**：右键表行 / 目录行 / 目录树空白处；拖放表调整顺序或移动目录；`配置库` 标题右侧的新建表 / 新建目录图标；空目录与层级保存在 `tables.proto`；面包屑右侧可直接点击修改表说明；
- **稀疏虚拟化数据网格**：`uniform_list` 只渲染可见槽位，数据不足一屏时由空白槽补满；行位置由内部 `_luban_order` 保存，删除 / 剪切会留下可复用空洞，导出只写实际行。单元格是最小选区，点击或拖选只高亮命中单元格，点击最左侧行号才选择整行；拖选没有跟随指针的提示浮层。数据网格的右键菜单会智能保持或切换整行 / 单元格选区，提供数值列分组求和、复制、剪切、粘贴、删除或清空以及整行上移 / 下移；`Ctrl+C/X/V/Delete` 快捷键保留。行号不能拖动换位；复制行自动生成新主键，剪切行粘贴后保留主键移动，所有写入与位置调整可撤销；双击仍进入标量 / Bool / 枚举 / 引用 / 列表编辑，其中枚举用正下方自适应宽度下拉，不弹居中卡片；切换行 / 标签 / 视图 / 菜单动作前自动提交；
- **列宽与对齐**：首屏按每列内容自动适配宽度，文本列最多按 30 个字符计宽；拖动表头右边界可手动调宽，双击该边界按当前整表内容重新适配；标题行右侧的对齐图标可把单元格内容在左对齐 / 居中 / 右对齐间切换（表头始终左对齐）。网格总宽超过画布时显示常驻横向滚动条；
- **焦点与取消选择**：只有点击中央表页的空白底色、控件缝隙或按 `Esc` 才取消选择；右侧属性栏和左侧配置库内无论点哪里都不会取消当前网格选区。点击新建表“基础信息”卡片、弹窗或属性栏的空白处会让输入框失焦，失焦后再次点击输入框仍可正常聚焦与输入；
- **表结构页（显式保存草稿）**：扁平字段列表展示顺序、字段名、类型、`#N`、PK / 索引 / 导出端与说明；整行拖放时整行浮层跟随指针、跨过中线立即换位并带 210ms 滑动动画（`↑↓` 等价），编辑 / 删除 / 添加先进入内存草稿，`未保存` 与标签圆点提示，点 `保存` 才写回 proto 与 SQLite；`重置` 丢弃草稿；修改类型时只重置该字段并在编辑弹窗中警告；自增主键可设起点，实际分配从 `max(起点, 当前最小主键)` 向上找首个空位，不要求严格 `max+1`；数据页 `数据 → 添加字段…` 遇到脏草稿会自动切回结构页并纳入草稿；面包屑里的表名可点击返回数据视图；
- **表内嵌套定义**：表结构页底部「嵌套定义」面板直接新建 / 编辑本表的嵌套枚举与嵌套对象（对象内可继续嵌套）；对象字段可增 / 改 / 删，嵌套类型会出现在 `添加字段` 的枚举 / 对象类型选择器里；不用离开表结构页或手改 proto；
- **常驻属性栏 / 列表编辑器**：固定在右侧并占据自己的宽度，不因选中行而突然出现；扁平键值布局；可写入的标量直接内嵌输入框（Enter / 失焦提交、Esc 还原）；枚举为左对齐下拉框，在字段下方就地展开可搜索、带常驻滚动条的候选项；引用选择器顶部可按主键 / 名称即时筛选候选（候选超过 200 仅渲染前 200 并提示总数）；反向引用可点击跳转（首屏最多渲染 100 条）；删除行固定在底部并显示禁因；
- **添加字段类型选择**：类型下拉只列 `基本类型 / 枚举 / 自定义对象 / 引用`，菜单与选择框同宽、同左缘并贴在正下方；选中后右栏展开具体内容，枚举 / 对象 / 引用输入关键字才展示匹配（精准 → 前缀 → 子串 → 模糊），另有「是否为列表」单选；
- **新建配置表标签页**：`Ctrl+N` 直接打开“新建配置表”标签；左侧“基础信息”五个输入框同宽、同左缘纵向对齐，点击卡片空白会移开焦点且不阻碍重新点击输入；表头字段列表复用正式结构页草稿机制，按每一行自身内容的实测宽度独立决定是否简化：短字段保留完整摘要，只有放不下的行才只留可单行省略的字段名；文字操作列放不下时整列改为图标以腾出正文空间。右侧预览按最长代码行与总行数建立真实滚动范围，横纵滚动条在独立边槽中显示；按住滑块期间持续显示，松手后静止满两秒才隐藏，点击边槽或滚动后重新显现；可拖动分隔条调整左右宽度。`创建配置表` 成功后当前标签转为新表的数据页；
- **对象与枚举库**：在独立标签中定义 / 编辑值对象与枚举，复用关系可一键跳到使用表；未使用的顶层值对象和枚举（含列表中列出的嵌套枚举）可确认后删除，仍被字段引用时拒绝并保持 proto 不变；
- **校验、导出与范围**：`构建 → 校验全库` / `导出 .bytes`，导出范围可在菜单或状态栏切换（`全部` / `前端 c` / `后端 s`）；
- **安全**：所有结构保存先编译校验再原子落盘，失败完整回滚；引用条件未改时原样保留，字符串中的引号、反斜杠与空格可往返；行级 Undo 按标签保留（64 步），结构变化只清空实际受影响表（含依赖对象 / 枚举的表）的历史，新建未使用对象 / 枚举与元数据修改不再误清；新建配置表草稿和真实表结构一样保留在当前会话，创建失败时保留输入、字段与错误，新建对象打开字段子表单时 `Esc` 先只收起子表单并还原焦点。

完整操作说明、快捷键表与边界见 [ui-guide.md](ui-guide.md)；界面截图见 [README](../README.md#可视化编辑器预览)。

---

## 4. 前后端代码生成与消费示例

### 4.1 后端消费（Rust + `prost`）

```powershell
# 从同一份 protobuf/*.proto 生成 Rust 结构体与强类型 GameTables 加载器
cargo run -- codegen --lang rust --out examples/backend_rust/src/generated

# 运行后端示例：加载 build/bytes/*.bytes 并解析 Tool -> Item/Buff、Activity -> Task -> Reward
cargo run --manifest-path examples/backend_rust/Cargo.toml -- build/bytes
```

### 4.2 前端消费（TypeScript / Node.js + `protobufjs`）

```powershell
# 生成 TypeScript 类型声明与基于 protobufjs 的加载器
cargo run -- codegen --lang ts --out examples/frontend_ts/generated

# 安装前端依赖并运行（Node 24+ 原生支持直接运行 .ts）
npm --prefix examples/frontend_ts install
node examples/frontend_ts/index.ts
```

---

## 5. 运行自动化测试

```powershell
cargo test
```

测试覆盖：
- 拓扑排序、稀疏自增主键（从不低于当前最小键的地址回收空洞，允许预留区间，显式主键原地更新）、稀疏行位置 / 导出跳过空槽 / 复制剪切粘贴、全链路 SQLite 写入与原地更新、外键防误删、导出与反解码一致；
- `Tool.item_id` 过滤条件（`kind = Tool`）与空引用拦截；
- Schema 校验拦截：外键复用为主键、非整数自增主键、嵌套两层引用、循环引用、`map` 容器、直接嵌入独立配置表行类型。
- 可视化后端：导出端范围裁剪 `.bytes` 与生成 TS 类型、全局索引搜索、基本类型/枚举列排序、外键反查、字段草稿转换、表头工作区往返（新建枚举/值对象/表、嵌套字段导出端修改）。
