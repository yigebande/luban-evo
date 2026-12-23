# luban-evo

> 基于 **Protobuf 表头 + SQLite 存储 + Rust GPUI 多维配置表编辑器** 的游戏配置工具链。
> 灵感来自 [luban](https://www.datable.cn/)，目标是把表头定义、数据存储与可视化交互彻底解耦。

> **视觉交互层**：**Rust GPUI**（`gpui-kit 1.0`，底层 `gpui 0.3.0` + `gpui-component`）。采用 Zed 式层级工作台与 DBX 式数据密度：菜单栏、活动栏、配置库侧栏、多标签工作区、虚拟化数据网格、扁平属性抽屉与状态栏；默认浅色，可切换中性暗色。中文正文用 **Noto Sans SC**，表名 / 字段 / 类型 / 数字用 **Consolas**。

![luban-evo 可视化多维配置表](docs/images/ui-table.webp)

## 为什么做 luban-evo

- **存储与交互解耦**：表头定义写在 `protobuf/*.proto`，数据存 SQLite，不再依赖 Excel 合并单元格；
- **天然 Git 友好**：表头是纯文本 proto，数据是 SQLite（种子 JSON 可追踪）；
- **外键引用与反向引用**：引用可选目标表并加条件（如 `Tool.item_id -> ItemTable.id` 且 `kind = Tool`），支持反查“谁引用了我”；
- **索引搜索**：按主键 ID 或 name 跨全库搜索（`Ctrl+K`）；结果包含所属表与目录，`↑↓` 选择、`Enter` 跳转；
- **导出端可见可控**：每列表头直接显示 `c` / `s` / `c,s` 导出端（默认 `c,s` 弱化显示）；点击标记会在其正下方展开紧凑下拉菜单，选择后写回 proto，不弹居中卡片或变暗遮罩；`构建` 菜单与状态栏可切换导出范围；导出 `.bytes` 与生成代码按端裁剪；
- **可视化表头设计**：目录树、对象/枚举库、新建表 / 添加字段弹窗、可视化引用条件构造器；表结构页支持整行拖放 / `↑↓` 重排：拖动时整行浮层跟随指针，跨过其他行中线即实时换位，并以 210ms 滑动动画让位；字段类型用四分类下拉（基本类型 / 枚举 / 自定义对象 / 引用）+「是否为列表」单选，菜单延迟浮层与类型选择框同宽、同左缘并贴在其正下方，只覆盖下方内容、不撑高弹窗；字段编辑弹窗采用固定尺寸双栏画布，类型搜索与结果集中在右栏，长结果列表带常驻滚动条且在类型切换时不会移动或缩放弹窗；枚举 / 对象 / 引用只在输入后显示匹配结果（精准匹配置顶，支持模糊匹配）；
- **编辑器式工作台（本轮升级）**：顶部菜单 + 活动栏 + 工作区标签 + 底部状态栏；每个配置表标签保留自己的筛选、排序、选中行、属性抽屉与撤销历史；草稿在标签上以圆点提示；`F1` 查看快捷键与关于；
- **配置表与目录管理**：侧栏表行右键支持打开、表结构、重命名、移出目录、复制表名、删除表；拖动表行可调整顺序或移动目录。`配置库` 标题右侧有「新建配置表」/「新建目录」图标按钮；右键目录可新建子目录 / 重命名 / 删除目录，右键树空白处或根目录拖放区可新建 / 移回根级；空目录持久化到 `tables.proto` 的 `(luban_evo.folders)`；
- **表结构页（显式保存的草稿编辑）**：面包屑 + 表结构页，扁平字段列表（拖拽手柄、顺序、字段名、类型、`#N`、约束、说明、排序与编辑操作）；**所有调整先进入内存草稿，只有点 `保存` 才写入 proto 与 SQLite**；`重置` 可丢弃草稿；草稿以标签圆点和 `未保存` 徽标提示；字段改名 / 类型迁移保留未受影响的数据，类型变更只重置被改字段，并在编辑弹窗中警告；整数自增主键可设**自增起点**；
- **表内嵌套定义**：表结构页底部新增「嵌套定义」面板，可直接新建 / 编辑**只属于这张表的嵌套枚举与嵌套对象**（对象内还可以继续嵌套），不用离开表结构页，也不必手改 proto。嵌套对象字段可内联新增 / 改名 / 改类型 / 删除；保存后所有引用该对象的表同步迁移，嵌套枚举可直接作为表头字段类型选用。「对象与枚举库」保留给跨表共享的类型；
- **Proto 动态加载 + SQLite 自动对账**：`.proto` 在启动时由 `protox` 动态读取（修改 proto 不会触发 Cargo 重编 Rust）；启动 UI 或执行任一 CLI 命令都会自动把 SQLite 对齐到当前 proto。新增字段（包括带索引 / 外键 / 嵌套对象的列）先加列再建索引；改名 / 改类型 / 删除 / 嵌套变化按上次同步快照与字段编号无损迁移（只有被改类型的字段重置为默认值）；旧版本遗留的损坏索引会被 `PRAGMA integrity_check` 发现并 `REINDEX` 自动修复。**不再需要 `init --reset` 或手动清库**；
- **虚拟化高性能网格**：`uniform_list` 仅构建可见行；快速筛选在内存行快照上完成、不重查 SQLite；仅加载当前表引用到的目标表显示名；`repeated` 子表一次分组加载；引用候选在内存中过滤而不是逐行 SQL；10k 行场景已实测可即时滚动与筛选；
- **安全编辑**：表头变更先编译校验再原子落盘；SQLite 迁移或全库校验失败时自动回滚；编辑提交在切换行 / 标签 / 视图 / 菜单动作前自动落盘，解析失败会中止切换而非静默丢输入；引用过滤表达式未改动时原样保留，字符串引号与空格可安全往返；
- **撤销 / 重做**：行级数据编辑（字段、枚举、引用、列表、新增行、删除行）支持工具栏按钮、`编辑` 菜单与 `Ctrl+Z` / `Ctrl+Shift+Z` / `Ctrl+Y`；**按标签保留**历史（最多 64 步）。结构变化只清空**实际受影响表**的历史：新建表 / 新增未使用枚举不会误伤其它标签；重命名、删除、重建表或修改其依赖对象 / 枚举时才清空对应表。

## 快速开始

需要 Rust stable 工具链（当前使用 edition 2024）。首次编译 GPUI 依赖会花费几分钟，之后增量编译很快。

```powershell
# 1. 校验 proto 表头
cargo run -- schema check

# 2. 初始化 SQLite 并导入示例数据（data/config.db 在 .gitignore 中）
cargo run -- init --reset
cargo run -- import data/seed.json

# 3. 启动可视化多维配置表编辑器（Rust GPUI）
cargo run -- ui
cargo run -- ui --table ItemTable

# 4. 全库校验 / 导出二进制 .bytes
cargo run -- validate
cargo run -- export --out build/bytes

# 5. 生成前后端强类型代码
cargo run -- codegen --lang rust --out examples/backend_rust/src/generated
cargo run -- codegen --lang ts --out examples/frontend_ts/generated
```

> 改了 `protobuf/*.proto` 之后**不需要重新编译**：proto 是运行时动态加载的，`build.rs` 也不依赖 `protobuf/`。重新打开 UI 或执行任一 CLI 命令（`list` / `validate` / `put` / `export` …）都会自动对齐 SQLite 并保留数据；`init --reset` 只在确实想清空数据时使用。

## 可视化编辑器预览

| 主界面：浅色主题 + 标签页 + 虚拟网格 | 暗色主题 + 属性抽屉 |
| :--- | :--- |
| ![主界面](docs/images/ui-table.webp) | ![暗色主题与属性抽屉](docs/images/ui-dark.webp) |

| 全局搜索（带所属表 / 目录） | 表结构页（显式保存的草稿） |
| :--- | :--- |
| ![全局搜索](docs/images/ui-search.webp) | ![表结构页](docs/images/ui-table-structure.webp) |

| 表内嵌套定义（嵌套枚举 + 嵌套对象） | 编辑字段（类型变更警告） |
| :--- | :--- |
| ![表内嵌套定义](docs/images/ui-nested-definitions.webp) | ![编辑字段时类型变更警告](docs/images/ui-type-warning.webp) |

| 对象与枚举库 | 文件菜单与命令栏 |
| :--- | :--- |
| ![对象与枚举库](docs/images/ui-studio.webp) | ![文件菜单](docs/images/ui-menu.webp) |

| 表行右键菜单 | 目录右键菜单 / 根目录菜单 |
| :--- | :--- |
| ![表右键菜单](docs/images/ui-context-menu.webp) | ![目录右键菜单](docs/images/ui-folder-menu.webp) |

- **工作台层级**：36px 菜单栏（`文件` / `编辑` / `视图` / `数据` / `构建` / `帮助` + 搜索入口）、46px 活动栏（配置表 / 对象与枚举 / 搜索）、配置库侧栏、标签栏、编辑器画布、属性抽屉与 26px 状态栏。低频全局动作（校验、导出、导出范围、主题、目录展开/定位）收进菜单与状态栏，数据页只保留 `新增行` 一个实心主操作；
- **标签与上下文**：每张表一个标签；`表结构` 是同一标签内的二级视图（标签图标切换为结构图标）；草稿有未保存圆点。点击侧栏表行复用已有标签；`对象与枚举` 是独立标签；关闭标签会切到相邻标签；
- **目录与菜单**：表 / 目录 / 根目录三套右键菜单；表行、根目录区支持拖放；表说明在面包屑右侧点击编辑；`视图` 菜单可展开 / 折叠全部目录、定位当前表、切换亮暗主题；
- **数据网格**：粘性表头、可虚拟滚动的固定行高网格、弹性列宽（最小宽度 + 生长权重，默认 1480 窗口下铺满且打开抽屉不横向溢出）、列排序、内存快速筛选、基本类型 / 枚举 / 引用 / 列表专用编辑入口；双击枚举单元格会在该单元格正下方就地展开轻量下拉，不弹居中卡片，宽度按所有选项实测的最长文本自适应，选项多时在固定最大高度内滚动；
- **属性抽屉 / 列表编辑器**：扁平字段布局；基本类型直接在抽屉内输入（Enter / 失焦提交，否则 Esc 还原），枚举用左对齐下拉框在字段下方就地展开（搜索 + 常驻滚动条，不弹窗）；引用候选按条件过滤；反向引用最多渲染前 100 条并可跳转；删除行固定在底部并显示禁因；
- **对象与枚举库**：值对象字段与枚举项采用与表结构一致的扁平行；使用方配置表按钮可直接跳转；
- **安全与反馈**：弹窗自动聚焦首个输入；提交 / 取消 / 校验失败不静默丢输入；`Esc` 按层级关闭；状态栏显示最近操作与错误，并常驻可见 / 总行数与导出范围。

详细使用说明（菜单、快捷键、标签、草稿、撤销、拖放、引用条件、导出、字体与已知边界）见 **[docs/ui-guide.md](docs/ui-guide.md)**。

## 项目结构

```
protobuf/        表头与结构定义（唯一真源：luban_evo.proto / game_config.proto / tables.proto）
data/seed.json   可追踪的示例配置数据
src/schema.rs    proto 编译校验、表头对象树、引用解析
src/storage.rs   SQLite 建表/外键/索引、排序、全局搜索、反查、批量 repeated 加载
src/exporter.rs  全库校验 + 动态 Protobuf .bytes 导出（可按导出端裁剪）
src/codegen.rs   Rust / TypeScript 强类型结构体与加载器生成
src/proto_writer.rs  可视化编辑器使用的 ProtoWorkspace（表头结构化编辑与原子落盘）
src/ui/          Rust GPUI 编辑器：app / commands / menus / tabs / views / dialog / overlays / components 等
docs/            设计文档、快速上手、UI 使用指南与截图
memory/          每轮开发沉淀的架构决策、评审、踩坑与待办
examples/        Rust (prost) 与 TypeScript (protobufjs) 消费示例
tests/           端到端与可视化后端测试
```

## 数据流

```mermaid
flowchart LR
    P["protobuf/*.proto<br/>表头与结构体唯一真源"] --> SC["schema check<br/>protox 编译 + 对象树/引用校验"]
    SC --> DB["SQLite (data/config.db)<br/>主表 + repeated 子表 + 外键 + 索引"]
    S["data/seed.json 或 UI / CLI put"] --> DB
    DB --> UI["GPUI 编辑器<br/>标签页 + 内存行快照 + 虚拟列表"]
    UI --> DB
    DB --> EXP["export<br/>全库校验 + .bytes（按 c / s 裁剪）"]
    EXP --> BYTES["build/bytes/*.bytes"]
    P --> CG["codegen（按导出端裁剪）"]
    CG --> BE["Backend (Rust / prost)"]
    CG --> FE["Frontend (TypeScript / protobufjs)"]
    BYTES --> BE
    BYTES --> FE
```

## 文档

- [设计文档 docs/design.md](docs/design.md)
- [快速上手指南 docs/quickstart.md](docs/quickstart.md)
- [luban-evo 使用说明 docs/ui-guide.md](docs/ui-guide.md)
- [开发记忆索引 memory/README.md](memory/README.md)

## 测试

```powershell
cargo test
cargo clippy --all-targets -- -D warnings   # 当前 0 warning
```

覆盖：proto 表头校验与对象树约束、自增主键与独立主键、外键与引用过滤条件、SQLite 写入/导出/反解码、导出端范围裁剪 `.bytes` 与 TS 类型、全局搜索与列排序、反向引用、`ProtoWorkspace` 往返与原子落盘、表重命名 / 删除迁移与引用保护、拖放顺序持久化、字段草稿转换、字段结构草稿保存（重排 / 改名 / 删除 / 新增一次迁移）、声明顺序解析、引用候选内存过滤、repeated 子表批量加载、字符串过滤引号与空格往返、快捷键映射。

## 已知边界

- 表支持改名、删除、拖放排序 / 改目录；配置表顶层字段可修改 / 删除 / 重排（主键不可删；主键类型 / 主键与自增标记 / 原字段编号不可改）。表结构页的「嵌套定义」支持新建 / 编辑嵌套枚举与嵌套对象（含对象内继续嵌套、嵌套对象字段的增删改）；类型本身仍不支持在 UI 中改名 / 删除（可直接改 proto，重启后自动对齐 DB）。仍被引用或唯一的表不能删除；表改名只改表标识，不改行结构名 / 列表字段名。
- 表结构页的字段重排、编辑、删除与添加都先进入内存草稿，必须点 `保存` 才写入 proto 与 SQLite；`重置` 丢弃草稿，草稿不跨应用会话保留。数据页 `数据 → 添加字段…` 仍为立即提交入口；若该表已有未保存草稿，会自动切到表结构页并纳入草稿，避免静默覆盖。
- 目录（包括空目录）保存在 `tables.proto` 的 `(luban_evo.folders)`；删除目录会同时删除子目录，但其中表移到上一级，表与数据不删除；目录、表说明、导出端、拖放顺序属于元数据操作，不改 SQLite 行，也不清空撤销。
- 自增起点（`FieldMeta.auto_increment_start`）只适用于整数自增主键，是后续新主键的下界；已有行不会被改写，调低起点不会回退 `sqlite_sequence`。
- Undo/Redo 仅覆盖行级数据编辑（字段值 / 新增行 / 删除行），按标签保留（最多 64 步）；结构变化只清空实际受影响表（含依赖对象 / 枚举变化的表）的历史，元数据修改不会；不覆盖表管理、表头、枚举、对象等结构变更（结构保存失败会完整自动回滚）。
- 窗口最小 1100×680（同时不超过可见桌面）；弹窗最大高度为视口的 92%。网格列按最小宽度 + 弹性权重填满可用宽度，暂不支持手动拖拽列宽；双面板（侧栏 + 344px 抽屉）在窄于约 1426 logical 时仍会水平滚动。全局搜索使用 140ms 尾沿 debounce 并最多返回 40 条，查询仍在 UI 线程执行（后续可继续后台化）；快速筛选只匹配主键与 `name`。引用选择器可按主键 / 名称本地筛选（输入后 Enter 选择首项）；候选超过 200 时仅渲染前 200（搜索仍覆盖全部候选，当前值置顶）；`list<ref>` 添加入口显示前 24 个并提示总数。
- 桌面原生 GUI（Windows / macOS / Linux），暂无 Web 版。默认浅色主题，深浅切换不持久化。

## License

[MIT + NO CLAUDE License (MITNC-1.0)](LICENSE) © 2026 Yigebande

本仓库采用由 MIT 派生、明确排除 Anthropic 的 `MITNC-1.0` 源码可用许可（source-available，非 OSI Open Source）；第三方依赖保留各自许可证。完整条款见 [LICENSE](LICENSE)，许可模板与说明见 [the-shop/mitnc](https://github.com/the-shop/mitnc)。
