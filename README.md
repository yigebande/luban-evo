# luban-evo

> 基于 **Protobuf 表头 + SQLite 存储 + Rust GPUI 多维配置表编辑器** 的游戏配置工具链。
> 灵感来自 [luban](https://www.datable.cn/)，目标是把表头定义、数据存储与可视化交互彻底解耦。

> **视觉交互层**：用 **Rust GPUI** 重写（依赖 `gpui-kit 1.0`，其底层为 `gpui 0.3.0` + `gpui-component`）。默认是纯白画布 + 近白侧栏的紧凑数据工作台，左侧库树、高密度数据网格、右侧属性抽屉；中文正文用 **Noto Sans SC**，表名 / 字段 / 类型 / 数字等英文代码内容用 **Consolas**。

![luban-evo 可视化多维配置表](docs/images/ui-table.webp)

## 为什么做 luban-evo

- **存储与交互解耦**：表头定义写在 `protobuf/*.proto`，数据存 SQLite，不再依赖 Excel 合并单元格；
- **天然 Git 友好**：表头是纯文本 proto，数据是 SQLite（种子 JSON 可追踪）；
- **外键引用与反向引用**：引用可选目标表并加条件（例如 `Tool.item_id -> ItemTable.id` 且 `kind = Tool`），支持反查“谁引用了我”；
- **索引搜索**：按主键 ID 或 name 跨全库搜索（`Ctrl+K`，结果只展示主键 ID 与 name），基本类型 / 枚举列支持升降序排序；
- **导出端可见可控**：每个表头都有 `c` / `s` / `c,s` 导出端下拉框（默认 `c,s`），导出 `.bytes` 与生成前后端代码时按端裁剪；
- **可视化表头设计**：目录树、对象/枚举库（先定义后使用）、新建表 / 添加字段弹窗、可视化引用条件构造器；表结构页支持字段拖放 / `↑↓` 重排；
- **配置表与目录管理**：侧栏表行右键菜单支持打开、重命名、移出目录、复制表名、删除表；拖动表行可调整顺序或移动到文件夹。侧栏 `数据库 DATABASE` 标题行右侧有 VSCode 风格的「新建表」/「新建目录」文件加号与文件夹加号图标按钮（带悬停提示）；右键目录可新建子目录 / 重命名 / 删除目录，右键目录树空白处（根目录）可直接新建表或新建目录；空目录持久化到 `tables.proto` 的 `(luban_evo.folders)` 选项，删除目录时表移到上一级而不丢数据。表说明可在表页标题行直接点击内联编辑；
- **表结构页（显式保存的草稿编辑）**：每张表都有独立的表头管理界面（表页 `表结构` 按钮或右键 `表结构…`），可查看字段顺序 / 标签、类型、PK / 自增 / 索引 / 导出端，拖放或 `↑↓` 重排字段，并编辑、删除或添加顶层字段；**所有调整先进入内存草稿，只有点页面右上角 `保存` 才写入 proto 与 SQLite**，`重置` 可丢弃草稿。字段改名 / 类型迁移会保留未受影响的数据（包含主键列），类型变更只重置被改字段；整数自增主键可设置**自增起点**；
- **撤销 / 重做**：行级数据编辑（字段、枚举、引用、列表、新增行、删除行）支持表页标题行按钮与 `Ctrl+Z` / `Ctrl+Shift+Z`（`Ctrl+Y`），最多保留 64 步；
- **安全编辑**：表头变更先编译校验再原子落盘；SQLite 无损同步失败或数据校验不通过时自动回滚。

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

## 可视化编辑器预览

| 主表 + 目录树 | 行详情 + 反向引用 | 对象与枚举库 |
| :--- | :--- | :--- |
| ![主界面](docs/images/ui-table.webp) | ![详情抽屉](docs/images/ui-inspector.webp) | ![对象/枚举库](docs/images/ui-studio.webp) |

| 表管理右键菜单 | 拖放表到文件夹 / 表前后 |
| :--- | :--- |
| ![表右键菜单](docs/images/ui-context-menu.webp) | ![拖放表](docs/images/ui-drag.webp) |

- 表结构页：按当前显示顺序列出表头、字段标签 `#N`、类型、说明、约束与导出端，支持拖放 / `↑↓` 重排、编辑 / 删除 / 添加字段；调整先进入草稿，点 `保存` 才真正写回，另有 `重置` 与 `未保存` 标记；[查看截图](docs/images/ui-table-structure.webp)；
- 左侧目录：多级文件夹展开/收起 / 筛选、定位当前表（折叠其它目录聚焦当前路径）、标题行右侧的「新建表」/「新建目录」图标按钮（悬停提示）、目录右键新建子目录 / 重命名 / 删除目录、目录树空白处右键新建表 / 新建目录；空目录可持久保存；表行支持右键菜单与拖放重排 / 改目录；表页标题行可直接点击编辑表说明；
- 中间多维表格：粘性表头、基本类型/枚举就地编辑、列排序、快速筛选、宽表水平滚动；
- 右侧详情抽屉 / 列表编辑器：引用字段智能选择器（候选项已按条件过滤）、枚举/列表编辑；列表每一项都可点「编辑」修改（`list<object>` 逐字段编辑：引用、枚举、布尔、标量输入均可改），也可按类型追加、删除或替换；反向引用跳转、删除保护；
- 对象/枚举库：自定义值对象与枚举先定义后复用，并显示哪些配置表在使用；
- 新建表 / 添加字段：新建表弹窗可直接配置初始字段（默认带自增主键 `id`，可移除并自定义主键，也支持列表字段），创建后仍可继续「添加字段」；基本类型直接选，枚举/对象/引用复用已定义类型；引用条件可视化构造（`=`、`!=`、`>`、`>=`、`<`、`<=`、`IN`、`NOT IN`，多条件 AND）。

详细使用说明（表管理、编辑、拖放、引用条件、导出、字体与文案约定、已知边界）见 **[docs/ui-guide.md](docs/ui-guide.md)**。

## 项目结构

```
protobuf/        表头与结构定义（唯一真源：luban_evo.proto / game_config.proto / tables.proto）
data/seed.json   可追踪的示例配置数据
src/schema.rs    proto 编译校验、表头对象树、引用解析
src/storage.rs   SQLite 建表/外键/索引、排序、全局搜索、反查
src/exporter.rs  全库校验 + 动态 Protobuf .bytes 导出（可按导出端裁剪）
src/codegen.rs   Rust / TypeScript 强类型结构体与加载器生成
src/proto_writer.rs  可视化编辑器使用的 ProtoWorkspace（表头结构化编辑与原子落盘）
src/ui/          Rust GPUI 可视化编辑器：app / views / dialog / overlays / table_actions / field_form / filter_builder / table_view 等模块
docs/            设计文档、快速上手与 UI 使用指南
memory/          每轮开发沉淀的架构决策、踩坑与待办
examples/        Rust (prost) 与 TypeScript (protobufjs) 消费示例
tests/           端到端与可视化后端测试
```

## 数据流

```mermaid
flowchart LR
    P["protobuf/*.proto<br/>表头与结构体唯一真源"] --> SC["schema check<br/>protox 编译 + 对象树/引用校验"]
    SC --> DB["SQLite (data/config.db)<br/>主表 + repeated 子表 + 外键 + 索引"]
    S["data/seed.json 或 UI / CLI put"] --> DB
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
```

覆盖：proto 表头校验与对象树约束、自增主键与独立主键、外键与引用过滤条件、SQLite 写入/导出/反解码、导出端范围裁剪 `.bytes` 与 TS 类型、全局搜索与列排序、反向引用、`ProtoWorkspace` 往返与原子落盘、表重命名 / 删除的 proto+SQLite 迁移与引用保护、拖放顺序持久化、字段草稿转换、字段合并草稿保存（重排 / 改名 / 删除 / 新增一次迁移）、声明顺序解析等。

## 已知边界

- 表支持改名、删除、拖放排序 / 改目录；配置表的顶层字段可修改 / 删除 / 重排（主键不可删；主键类型 / 主键与自增标记 / 原字段编号不可改），值对象、枚举类型仍不支持改名与删除；仍被引用或唯一的表不能删除；表改名只改表标识，不改行结构名 / 列表字段名。
- 表结构页的字段重排、编辑、删除与添加都先进入内存草稿，必须点 `保存` 才写入 proto 与 SQLite；`重置` 丢弃草稿，草稿不跨应用会话保留。表数据页标题行的 `＋ 添加字段` 仍是单次立即提交入口。
- 目录（包括空目录）保存在 `tables.proto` 文件级选项 `(luban_evo.folders)` 的 `paths` 中。删除目录会同时删除其所有子目录，但其中表会移到上一级目录，表与数据不会被删除；目录的新建 / 重命名 / 删除与表说明内联编辑不改 SQLite 行。
- 自增起点（`FieldMeta.auto_increment_start`）只适用于整数自增主键，是后续新主键的下界；已有行不会被改写，调低起点不会回退 `sqlite_sequence`。
- Undo/Redo 仅覆盖行级数据编辑（字段值 / 新增行 / 删除行），不覆盖表管理、表头、枚举、对象等结构变更（结构保存失败会完整自动回滚）；
- 桌面原生 GUI（Windows / macOS / Linux），暂无 Web 版。

## License

[MIT + NO CLAUDE License (MITNC-1.0)](LICENSE) © 2026 Yigebande

本仓库采用由 MIT 派生、明确排除 Anthropic 的 `MITNC-1.0` 源码可用许可（source-available，非 OSI Open Source）；第三方依赖保留各自许可证。完整条款见 [LICENSE](LICENSE)，许可模板与说明见 [the-shop/mitnc](https://github.com/the-shop/mitnc)。
