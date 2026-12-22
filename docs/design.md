# luban-evo 游戏配置系统设计

## 1. 核心理念：存储、结构与交互彻底解耦

`luban-evo` 将游戏配置的三个职责彻底分离，从根源消除传统 Excel 方案的痛点：

| 层级 | 载体 | 职责 | 解决的痛点 |
| :--- | :--- | :--- | :--- |
| **表头定义层（Schema）** | `protobuf/*.proto` | 声明表结构、字段类型、枚举、主键、索引、外键引用；同时直接作为前后端的结构体定义唯一真源（SSOT） | 消除表头合并单元格与前后端结构体重复维护；天然 Git Diff 友好 |
| **内容存储层（Storage）** | `SQLite`（及可追踪的 JSON 种子） | 存储配置表行内容、维护 B-Tree 索引与外键约束、支持 SQL 条件检索与反查 | 解决“无索引搜索困难”与“无外键导致霰弹枪式修改” |
| **运行时交付层（Export）** | 标准 Protobuf `*.bytes` | 校验通过后按表导出紧凑二进制文件，前后端直接用各自语言的 Protobuf 库加载 | 跨语言零粘合代码、体积小、反序列化快 |
| **视觉交互层（UI）** | **Rust GPUI**（`gpui-kit 1.0` / `gpui 0.3.0` / `gpui-component`，`src/ui/`）；界面参考 DBX 的紧凑数据库客户端 | 面向策划与程序的无感交互编辑体验（遵循 `wugan-design` skill）：目录树、多维表格、对象/枚举库、引用条件构造器 | 彻底摆脱 Excel 视觉与数据耦合；编辑前即校验，失败自动回滚 |

---

## 2. 表头对象树与 Protobuf 映射约定

每一张配置表在 [tables.proto](../protobuf/tables.proto) 中定义为一个顶层 `message`（例如 `ItemTable`），且**有且仅有一个 `repeated <RowMessage>` 字段**。

每张表的行消息（Row Message）都是一棵**有向无环对象树**，对应 5 类节点：

| 对象树节点类型 | Protobuf 表达方式 | 约束说明 | SQLite 映射方式 |
| :--- | :--- | :--- | :--- |
| **基本变量类型**（叶子） | `int32` / `int64` / `uint32` / `uint64` / `float` / `double` / `bool` / `string` / `bytes` | 不可嵌套；主键必须为独立的非外键标量（整数主键可启用 `auto_increment: true`） | 主表同名标量列（自增主键映射为 `INTEGER PRIMARY KEY AUTOINCREMENT`） |
| **自定义枚举类型**（叶子） | `enum Quality { ... }` / 嵌套 `enum ItemEnum { ... }` | 不可嵌套；写入与校验阶段严格检查枚举合法性 | `INTEGER` 列（读写 JSON 支持枚举名或数值） |
| **对其他表头的引用**（特殊叶子） | 标量字段 + `[(luban_evo.field).ref = { table, field, filter }]` | **引用层数最大为 1 层**；不可空引用；不可嵌套引用；不可循环引用；**不可作为当前表主键**；支持过滤条件 | 带 `REFERENCES` 外键约束与自动索引的标量列 |
| **其他 object**（树节点） | 嵌套值对象 `message`（如 `TaskCondition`、`Reward`） | 只能是纯值对象，**禁止直接嵌入其他配置表的行类型**，禁止循环嵌套 | 以 `字段__子字段` 展平为主表列，保留查询与外键能力 |
| **容器\<其他 object\>**（树节点） | `repeated <T>`（如 `repeated Reward`、`repeated int32`） | 当前仅支持 `list`（`repeated`），明确拒绝 `map` | 规范化子表 `<Table>__<field>(_parent_id, _seq, ...)`，保留顺序并执行外键约束 |

---

## 3. 原示例问题剖析与解决方案

在早期 `protobuf/` 示例中存在三个典型设计难题，本方案已逐一解决：

1. **如何在 `.proto` 中描述 `Tool` 关联 `Item` 中的 `Tool` 类道具并关联 `Buff`？**
   - 通过 [luban_evo.proto](../protobuf/luban_evo.proto) 定义标准 Protobuf Custom Options（`extend google.protobuf.FieldOptions`），在保持 100% 标准 Proto3 语法的前提下表达独立自增主键与外键约束：
     ```protobuf
     message Tool {
         int32 tool_id = 1 [(luban_evo.field) = {
             primary_key: true,
             auto_increment: true
         }];
         int32 item_id = 2 [(luban_evo.field) = {
             ref: { table: "ItemTable", field: "id", filter: "kind = Tool" }
         }];
         int32 durability = 3;
         int32 buff_id = 4 [(luban_evo.field) = {
             ref: { table: "BuffTable", field: "id" }
         }];
     }
     ```
   - 效果：`Tool` 拥有独立的自增主键 `tool_id`（不复用被引用表 `ItemTable` 的主键），写入时省略 `tool_id` 即可由 SQLite `AUTOINCREMENT` 自动分配递增 ID；`item_id` 作为普通外键引用 `ItemTable.id`，且 `luban-evo` 强制校验目标 `Item` 必须满足 `kind = Tool`（若指向 `Consumable` 道具或空引用 `0`，写入与导出都会立即报错拦截）。
2. **`Task.rewards` / `Activity.tasks` 直接嵌入整条 `Item` / `Task` 导致数据冗余与霰弹枪修改**
   - 改为 `Reward { int32 item_id [(ref -> ItemTable.id)]; int32 count; }` 和 `repeated int32 task_ids [(ref -> TaskTable.id)]`。
   - 修改 `ItemTable` 中的道具名称、品质、描述时，所有引用它的 `ToolTable`、`TaskTable`、`ActivityTable` 均无需修改。
3. **`tables.proto` 中的 `message Tool` 与 `game_config.proto` 同包重名 + `Quality.Unkown` 拼写错误**
   - 已修正为 `message ToolTable { repeated Tool tools = 1; }` 与 `Quality.Unknown = 0`。

---

## 4. 强约束校验清单

`luban-evo` 在两个阶段执行强校验：

### 4.1 Schema 编译期校验（`schema check`）
- `tables.proto` 中每个表消息必须且仅有一个 `repeated <Message>` 字段。
- **独立主键原则（全局约束）**：每张表必须拥有独立的自有主键，**禁止将外键引用（`ref`）字段声明为当前表主键**；`auto_increment: true` 仅允许标注在整数类型主键上（非主键、字符串字段、嵌套值对象字段均禁止开启）。
- 禁止使用 `map<K, V>` 容器。
- 禁止将独立配置表行类型直接嵌入另一张表（必须改用 `ref`）。
- 禁止值对象循环嵌套。
- **单层引用限制**：`ref` 指向的目标字段必须是目标表的自有主键且**自身不能也是 `ref`**（防止两层及以上嵌套引用）。
- **无环依赖（DAG）**：对全部配置表执行拓扑排序，检测到任何自引用或循环引用立即报错；同时该拓扑序用于 SQLite 建表与批量导入顺序。
- **过滤条件预解析**：提前校验 `filter` 中的列名与枚举/标量字面量是否合法。

### 4.2 数据写入与导出期校验（`import` / `put` / `validate` / `export`）
- 开启 SQLite `PRAGMA foreign_keys = ON`，主表与 `repeated` 子表全部受原生外键与 `ON DELETE RESTRICT` 保护。
- 禁止空引用（`NULL`、整数 `0`、空字符串）。
- 校验全部 `ref.filter` 条件（如 `Tool.item_id` 对应道具的 `kind` 必须为 `Tool`）。
- 校验全部枚举列值是否落在合法枚举定义范围内。

---

## 5. 端到端数据流

```mermaid
flowchart LR
    P["protobuf/*.proto<br/>表头与结构体唯一真源"] --> SC["luban-evo schema check<br/>protox 编译 + 对象树/引用校验"]
    SC --> DB["SQLite (data/config.db)<br/>主表 + repeated 子表 + 外键 + 索引"]
    S["data/seed.json 或 CLI put"] --> DB
    DB --> EXP["luban-evo export<br/>全库校验 + DynamicMessage 编码"]
    EXP --> BYTES["build/bytes/*.bytes<br/>标准 Protobuf 二进制"]
    P --> CG["luban-evo codegen<br/>生成前后端代码与加载器"]
    CG --> BE["Backend (Rust / prost)"]
    CG --> FE["Frontend (TypeScript / protobufjs)"]
    BYTES --> BE
    BYTES --> FE
```

---

## 6. 可视化编辑器（Rust GPUI 实现，参考 DBX 风格）

入口：`luban-evo ui [--table <TableName>]`；启动参数 `--proto-dir / --tables-proto / --db` 与 CLI 其他命令一致。
详细操作见 [ui-guide.md](ui-guide.md)。

视觉技术栈：**Rust GPUI**。依赖 `gpui-kit 1.0`（底层 `gpui 0.3.0` + `gpui-component`），采用保留模式视图（`Entity<V>` + `Render`）与 GPUI 输入实体（`InputState`）。默认是白色紧凑工作台：纯白画布 + 近白侧栏、高密度 typed 单元格网格、右侧属性抽屉，蓝色只做强调；中文正文 **Noto Sans SC**，英文代码 / 标识符 **Consolas**。可会话内切到暗色。

### 6.1 模块划分（`src/ui/`）

| 模块 | 职责 |
| :--- | :--- |
| `mod.rs` | 模块入口、`EditorConfig`、`run_editor`：`gpui_kit::application().with_assets(...).run(...)`，`gpui_kit::init` + `components::sync_gpui_theme` + `gpui_kit::open_window` 创建窗口并注入常驻 `InputState` |
| `components.rs` | 低栈帧基础组件：轻量 `Button` 构造器（drop-in 替代 `gpui_component::Button`，渲染 `Stateful<Div>` + 本地白色 / 深色调色板）、`ui_btn` / `ui_chip` / `pill`、`icon_button`（22px 方形悬停提示图标按钮）+ `TextTooltip`、`modal_backdrop` / `modal_card` / `overlay_header`；字体常量 `UI_FONT` / `CODE_FONT`；`sync_gpui_theme` 将 gpui-component 的 Input / Focus Ring / Scrollbar 主题同步到本地 Palette |
| `app.rs` | 根视图 `LubanEvoApp`（`Render`）：状态、重载/排序/筛选/全局搜索、原子保存 `persist_workspace`；行级 UndoStack（撤销/重做、Ctrl+Z / Ctrl+Shift+Z / Ctrl+Y）；顶栏、左侧库树/连接卡、状态栏、GPUI 事件订阅、Ctrl+K/Esc 快捷键 |
| `views.rs` | 主面板：DBX 风格数据表格（typed 表头、导出端按钮、行选中、内联 Input 编辑、横向/纵向滚动、空态）、`撤销/重做` 与 `表结构` 按钮、表标题行可点击的表说明内联编辑、右侧属性抽屉（字段卡、枚举/引用/列表操作、反向引用、删除保护）、对象/枚举库（字段 / 枚举项带 `1..N` 序号标号）；独立 `render_table_structure` 表结构页（顺序徽标、`#N` 字段标签、类型、约束、拖放 / `↑↓` 重排、编辑 / 删除 / 添加、未保存 / 重置 / 保存） |
| `table_actions.rs` | 配置表管理：侧栏右键菜单 `TableContextMenu`、拖放载荷 `TableDragPayload` / 预览 `TableDragPreview` / 落点 `TableDropHover`、拖放完成后的顺序与目录持久化入口 |
| `folder_actions.rs` | 侧栏目录行 / 根目录空白处右键菜单 `FolderContextMenu { folder: Option<String>, x, y }`（目录：新建子目录 / 重命名 / 删除目录；根目录：新建表 / 新建目录）+ `open_folder_context_menu` / `open_root_context_menu` / `render_folder_context_menu`；目录操作对话框的入口位于 `dialog.rs` |
| `overlays.rs` | GPUI 浮层：`Ctrl+K` 全局搜索（结果仅 #ID 与 name）、枚举选择器、按条件过滤的引用候选、导出端菜单、标量值编辑、列表编辑（列表增删 / 编辑项的入口 + 按类型添加；对象项摘要会解析引用名称）；`Overlay::ListItem` 承载列表项编辑 |
| `item_editor.rs` | 列表项编辑器 `ListItemEditorState`：把某一项（`list<object>` 的字段树或标量/枚举/引用根值）拆成 `ItemLeafEditor` 叶子（Scalar / Bool / Enum / Ref，支持嵌套对象展平）；引用候选用 `query_ref_candidates` 预取并按条件过滤；保存 / 取消返回父 `ListEditorState` 草稿，不改动其它未保存项 |
| `dialog.rs` | GPUI 弹窗与表单：`FieldForm`（独立 `Entity` 视图：类型/枚举/对象/引用 chips、导出端、条件列表；`allow_pk` / `allow_list` 控制主键与列表可选范围；`from_existing` 预填已有字段并锁定主键身份 / 类型）、`ClauseEditor` 条件构造器，新建表（可在弹窗里直接配置初始字段与主键）、目录新建 / 重命名 / 删除确认、表重命名、表删除确认、新增非自增主键行、添加字段、编辑字段、删除字段确认、添加对象字段、枚举编辑、新建值对象 |
| `field_form.rs` | 与 UI 框架无关的字段草稿模型 `FieldDraft`/`FieldTypeChoice`：`normalize` / `normalize_excluding`（引用自动避开源表）、`to_editable_for_scope(allow_pk, allow_list, catalog)` 中文校验、类型描述与默认标量 |
| `filter_builder.rs` | 与 UI 框架无关的引用条件草稿模型 `FilterDraft`/`FilterClauseDraft` 与表达式生成 |
| `table_view.rs` | 与 UI 框架无关的网格视图模型：对象展平列、列定义/可排序判断、单元格显示（#id 名称 / 列表摘要 + 引用名称解析）、JSON 路径、标量解析、`UndoStack`/`UndoEntry` 数据模型、单元测试 |

### 6.2 关键数据流

```mermaid
flowchart LR
    UI["GPUI 视图<br/>views / overlays / dialog / FieldForm"] --> WS["ProtoWorkspace 草稿"]
    WS --> STG["validate_and_save<br/>暂存目录编译校验"]
    STG --> SYNC["SQLite 迁移<br/>sync_schema / rename_table / drop_table / migrate_table_schema"]
    SYNC --> VAL["validate_all<br/>外键/条件/枚举/空引用"]
    VAL --> OK["提交：catalog/workspace 更新<br/>目录/行数/详情状态刷新"]
    STG -. 任一步失败 .-> RB["回滚 .proto 与 SQLite 备份<br/>保留弹窗错误提示"]
    UI --> DB["ConfigDb：upsert_row / delete_row<br/>query_rows_sorted / global_search / find_backlinks"]
```

### 6.3 关键约定与安全边界

- **导出端（`FieldMeta.export`）**：取值 `c` / `s` / `c,s`，缺省 `c,s`；表头第二行下拉直接写回 proto；`export --scope` / `codegen --scope` 按端裁剪字段（主键永远保留）。
- **表头索引可搜索**：全局搜索对整数主键走等值 + 文本前缀匹配，对 `name` 走 `LIKE` 索引友好匹配；命中按「主键精确 > 主键模糊/名称」排序；结果只显示主键 ID 与 name（表名只出现在悬停提示）。
- **排序**：仅基本类型（非 bytes）与枚举列可排；枚举按整数编号排序以保持 `Unknown < White < ...` 的语义顺序；引用/列表列不参与排序。
- **结构编辑边界**：配置表本身支持重命名、删除、拖放排序与改目录；每个表有独立表结构页，可重排、修改、删除 **顶层字段**（主键不可删除，主键类型、主键标记、自增标记与字段编号不可改）。值对象、枚举类型仍不支持删除 / 改名（值对象可追加字段、枚举项可增改）。表重命名会同步更新引用目标、SQLite 主表 / repeated 子表 / 外键 / 索引与元数据；仍被其他表或值对象引用、或为最后一张表时禁止删除。字段改名保留数据，字段类型变更只重置该字段为新类型默认值；引用过滤表达式不会自动随字段改名，若仍使用旧字段名会被完整 Schema 校验拦截并回滚。
- **表结构草稿（显式保存）**：`ui/schema_editor.rs` 定义 `TableSchemaDraft { original_fields, fields, error }`，`LubanEvoApp.schema_drafts: BTreeMap<表名, 草稿>`（多表草稿可并存）。进入表结构页用 `TableSchemaDraft::from_workspace` 建立底稿；字段编辑 / 删除 / 添加弹窗（`AddFieldState.draft_mode` 等）只改 `draft.fields`，拖放 `SchemaFieldDragPayload` / `SchemaFieldDrop` 与 `↑↓` 都调用 `move_field(from, insert_at)`，不会调用持久化。`未保存` 由 `fields != original_fields` 得出；`重置` 用 `original_fields` 还原；`sync_schema_drafts` 在 `after_schema_changed` 中按「底稿未变保留草稿，底稿变化 / 表不存在则重建 / 丢弃」同步，保存成功后草稿回到最新已保存底稿，保存失败后草稿与错误保留。`返回数据` 仅切页面不清草稿；草稿仅当前会话内存，不跨应用重启保留。
- **一次提交整个表头**：`ProtoWorkspace::replace_table_fields(table_name, new_fields)` 校验基本字段约束、必须且只能有一个主键、主键必须保留原编号 / 类型 / 自增身份，允许其他字段改名 / 类型 / 选项 / 删除 / 新增 / 重排；主键改名同步改写所有 `Ref` / `ListRef` 的 `target_field`。表结构页 `保存` 调用它后走 `WorkspaceDbMigration::RebuildTable`（一次 `migrate_table_schema` 事务）。字段编号 `number` 在重排 / 改名时不变；新增字段编号 = 草稿最大编号 + 1。`SchemaCatalog::load` 的 `parse_message_fields` 改为按 `MessageDescriptor::descriptor_proto().field` 的原始声明顺序解析字段（prost-reflect `fields()` 按 tag 排序），使重排后在下次重启 / 重新加载后仍保持顺序，数据网格列顺序也跟随。`TableSchemaDraft::move_field` 有单元测试覆盖插入位置换算与无效位置；`tests/field_management_test.rs` 覆盖合并草稿保存与主键 / 重名守卫。
- **表展示顺序**：`luban_evo.proto` 的 `TableMeta` 增加 `optional int32 order = 3`。侧栏展示按 `(order.unwrap_or(MAX), 声明序号)` 排序，和 SQLite 建表所需的拓扑排序 `catalog.tables` 相互独立；拖放后 `ProtoWorkspace::move_table` 将归一化的 0..N-1 写回 `tables.proto`，未设置 order 的旧表按声明顺序。
- **表说明与目录元数据**：表页标题行的说明文字点击变 Input，Enter / 失焦调用 `update_table_meta(table, 现有folder, 新说明)` 并 `persist_workspace(..., false)`（只写 proto，不迁移 SQLite）。目录树元数据在 `luban_evo.proto` 新增 `FolderMeta { repeated string paths = 1; }` 与 `extend google.protobuf.FileOptions { FolderMeta folders = 50002; }`；`SchemaCatalog::folders` 是 `tables.proto` 文件选项 `(luban_evo.folders).paths` 与所有表 `folder`（含祖先链）的并集（BTreeSet 排序归一），供侧栏显示空目录。`ProtoWorkspace` 另有 `folders: Vec<String>` 并随 `render_tables_proto` 写回文件级 option。`create_folder(parent, name)` 支持相对路径 `/` 建多级并校验空名 / `.` / `..` / 控制字符；`rename_folder(old_path, new_name)` 仅改最后一段、将 `folders` 和所有 `tables[].folder` 的旧前缀替换为新前缀（表顺序与数据不变）；`delete_folder(path)` 删除该路径及所有子路径，树内表移动到被删目录的上一级（顶层到根 / 未分组），返回移动数量，数据不删除。目录和表说明的保存走 `persist_workspace(..., false)`，不触发数据库迁移；新增表 / 移动表也会把 `folder` 登记到 `folders`。
- **VSCode 风格侧栏入口**：`数据库 DATABASE` 标题行右侧、已连接点后放置两个 `components::icon_button`，内部用 `gpui_kit::component::Icon` 渲染 `gpui_kit::assets::IconName::FilePlus` / `FolderPlus`（颜色 `p.text2`，15px），悬停 `.tooltip` 显示 `新建表` / `新建目录`；图标资源来自 `gpui_kit::assets::AllAssets`（`run_editor` 的 `.with_assets` 由默认 `Assets` 换成完整图标集）。原先两枚大文本按钮行已删除，给侧栏目录树腾出纵向空间。`sidebar-scroll` 列表容器添加 `.on_aux_click` → `open_root_context_menu`；目录行与表行各自的 `.on_aux_click` 调用 `cx.stop_propagation()`，避免子项菜单被根目录菜单覆盖。
- **原子性**：`persist_workspace_with_migration` 先暂存校验，成功才写真实 proto；然后按 `WorkspaceDbMigration` 分支执行 `Sync` / `RenameTable` / `DropTable` / `RebuildTable` 或 `None`。数据库迁移或全库校验失败时恢复 `.proto` 文本与 SQLite 文件，再恢复 workspace/catalog 并重载界面，所有弹窗保留并显示错误。SQLite 重命名主表 + 子表、删除旧显式索引并按 Schema 重建、刷新 `_luban_meta.tables` 都在一个事务里完成。
- **字段迁移（`migrate_table_schema`）**：先按旧 Schema 用 `query_rows_conn` 读取每张表的完整 JSON 数据快照；再临时关闭 `PRAGMA foreign_keys`，在单个事务里按旧/新 Schema 的差异重建全部表、子表与索引，保留存储形态兼容字段的旧值（改名按字段编号匹配）、只对不兼容类型字段填新类型默认值，再按拓扑顺序回灌并 `validate_all_tx` 校验。失败自动回滚且恢复 `PRAGMA foreign_keys = ON`；外层还保留文件级回滚。测试覆盖字段改名、主键改名（含跨表引用）、类型变更、删除字段（含 repeated 子表）与失败回滚。
- **自增起点（`FieldMeta.auto_increment_start = 7`）**：仅允许 `integer primary_key + auto_increment`；缺省 / 0 等价于 1。`SchemaCatalog` 解析为 `FieldSchema.auto_increment_start: Option<i64>` 与 `TableSchema.primary_key_auto_increment_start`；`create_schema_objects` 在每次建表后调用 `ensure_auto_increment_start`，通过 `sqlite_sequence` 把序号下界设为 `max(当前 seq, 表内最大主键, start - 1)`，既有数据不会回退。`sync_schema` / `init_schema(reset)` / `migrate_table_schema` 都自动应用；`rename_table` 也同步 `sqlite_sequence.name`。UI 在 `FieldForm` 中选择整数自增时（以及编辑已有自增主键时）显示 `自增起点` 输入框，`FieldDraft::from_editable` / `to_editable` 与 `render_field` 负责往返，`auto_increment_start = 1` 不写出。修改起点不需要重置该列或其他列的数据。
- **对象与枚举先定义后使用**：新建表时的枚举/对象字段只能从库里已定义的类型选择；基本类型无需先定义，可直接在表头字段中选择。新增字段到已有值对象会通过 `sync_schema` 无损扩展所有使用该对象的表。
- **行级 Undo/Redo**：`UndoStack` 保存最多 64 条行快照（`Update` / `Insert` / `Delete`）；撤销/重做直接对 SQLite 执行反向或正向写入并走全库校验，失败时把条目放回原栈并提示。切换表、修改表头 / 枚举 / 对象后清空历史，避免旧行快照与新 Schema 不匹配。
- **Windows debug 栈溢出防护**：`gpui_component::Button` 在大型 `match`/渲染函数中会累积很深的 debug 栈帧，1 MB 的 Windows 主线程栈在列表编辑器浮层会溢出。现在所有按钮改用 `components::Button` 轻量 `Stateful<Div>`（实测仅此改动即可在 1 MB 栈下打开列表编辑器），同时 `build.rs` 在 MSVC 下加 `/STACK:8388608` 作为额外保险。
- **列表项编辑的事务边界**：列表编辑器与列表项编辑器都只操作 `ListEditorState.items` 的草稿；`保存此项` 只把结果写回 items 并返回列表，最后的 `保存列表` 才调用 `commit_cell_value` 走整行 SQLite 校验与 Undo 记录。因此取消某一项不会丢失其它已改项，只有最后写库失败才会回滚整次列表更新。
