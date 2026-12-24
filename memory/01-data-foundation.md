# 01 · 数据基础：Schema、SQLite、导出与主键

> 职责：说明数据从 `.proto` 定义到 SQLite 存储，再到 `.bytes` / 强类型代码的稳定契约。界面如何使用这些能力见其余模块文档。

## 代码地图

| 位置 | 职责 |
| :--- | :--- |
| `protobuf/luban_evo.proto` | 自定义选项：字段主键、索引、引用、自增、自增起点、导出端，以及表/目录元数据 |
| `protobuf/game_config.proto`、`protobuf/tables.proto` | 业务结构、表包装消息与真实配置定义，是唯一真源 |
| `src/schema.rs` | `protox` 编译、反射解析、对象树/引用/枚举校验、目录与展示顺序 |
| `src/storage.rs` | SQLite 建表、稀疏行位置、主键分配、CRUD、索引、外键、查询、对账与迁移 |
| `src/exporter.rs` | 全库校验、按导出端裁剪的 Protobuf `DynamicMessage` 导出与 `inspect` |
| `src/codegen.rs` | 生成 Rust（`prost`）和 TypeScript（`protobufjs`）类型及加载器 |
| `data/seed.json`、`examples/` | 可追踪的种子数据与前后端消费示例 |

## 表头即 Schema

每张配置表在 `tables.proto` 中是一个顶层包装 `message`，必须且只能包含一个 `repeated <行消息>` 字段。行消息及字段附带 `(luban_evo.field)` / `(luban_evo.table)` 等标准 Protobuf Custom Options；同一份 `.proto` 同时承担表头、数据约束和前后端结构体源定义。

字段选项的最终含义：

- `FieldMeta.primary_key`：表行根级的唯一自有主键；未显式标注时由 Schema 规则推断。
- `FieldMeta.auto_increment`：仅整数类型主键可用；字符串主键、非主键和嵌套值对象字段均不允许。
- `FieldMeta.auto_increment_start`：仅启用了自增的整数主键可配置；有效值大于 0，省略等价于 1，UI 编辑值等于 1 时不写入以保持最小 diff。
- `FieldMeta.index`：创建普通二级索引；引用字段自动需要索引。
- `FieldMeta.ref = { table, field, filter }`：外键目标必须是目标表的自有标量主键，引用最多一层，禁止空引用、嵌套引用、循环与自引用。`filter` 为可选 AND 条件。
- `FieldMeta.export`：`c`（仅前端）、`s`（仅后端）、`c,s`（默认，两端）；作用于 `.bytes` 导出范围及代码生成裁剪，对象子字段也可配置。
- `TableMeta.desc/folder/order`：表说明、目录路径和侧栏展示顺序；`order` 是 `optional int32`，未设置时按声明顺序追加。
- `FileOptions (luban_evo.folders)`：在 `tables.proto` 中持久化目录全集，使空目录也能跨会话存在。

全项目强约束由 `SchemaCatalog::load` 统一执行：

1. 每张配置表有且只有一个独立主键；任何 `ref` 字段都不能充当本表主键。
2. 引用深度最多 1；配置表之间的依赖必须是 DAG，建表、导入与导出按拓扑顺序处理。
3. 禁止 `map`、禁止把配置表行类型直接嵌入其他表；值对象必须是纯对象树，禁止循环，值对象内部不能再声明列表。
4. 枚举必须能表达默认值 0；写入、迁移与导出会校验枚举合法性。嵌套枚举在所属消息的父作用域共享枚举值命名空间。
5. 引用过滤条件在 Schema 加载时预解析，只允许目标表顶层基本类型或枚举列及合法运算符/字面量。

## 主键与稀疏自增

每张表都拥有独立主键。`ToolTable` 是典型例子：`tool_id` 是自有自增主键，`item_id` 只是带 `kind = Tool` 过滤的普通外键，不再复用 `item_id` 作为主键。

应用层分配自增主键的规则已成为最终语义：

1. 空表从 `max(auto_increment_start, 1)` 开始。
2. 非空表从 `max(配置起点, 当前最小已有主键)` 起逐值检查，返回第一个未占用整数。
3. 因此不再要求严格 `max + 1`：`1001–1003` 与 `2001–2002` 并存时下一次为 `1004`；删除中间键可被回收，删除最小键后下界随之上移；人工插入 `1500` 不改变搜索方向。
4. 显式提供非零主键仍用于导入、恢复和原地更新；重复主键由唯一约束拒绝。
5. SQLite 列仍声明为 `INTEGER PRIMARY KEY AUTOINCREMENT`，`sqlite_sequence` 仅作为兼容元数据保留；应用分配不再依赖 `last_insert_rowid()` 或该表决定下一个 ID。

验收入口：`tests/auto_increment_start_test.rs`、`tests/sparse_grid_test.rs`、`tests/pipeline_test.rs`。

## SQLite 映射与读写

- 主表一行对应一个真实配置行；嵌套值对象递归展平为 `field__sub` 列，`repeated` 字段规范化为 `<Table>__<field>` 子表，并通过 `_parent_id` / `_seq` 保持归属与顺序。
- 主表额外拥有内部列 `_luban_order INTEGER NOT NULL` 记录稀疏行位置。它不进入行 JSON、Protobuf、manifest 或任何业务导出；空槽只存在于 UI 视图，不是数据库伪行。
- 显式索引、外键及 `_luban_meta` 均由 Schema 生成。建对象时必须先有列再建索引；更新的正确写法是 `INSERT ... ON CONFLICT(pk) DO UPDATE`，不能用会触发删除语义的 `INSERT OR REPLACE`。
- 写入、删除、导入后执行全库校验：SQLite 外键、非空引用、引用过滤条件、枚举合法性等。批量读取只加载当前表需要的目标显示名；`repeated` 子表按父键批量加载，带过滤查询按命中的父主键分块参数化读取。
- 普通查询按 `_luban_order, pk` 返回；显式列排序按所选列与主键。引用候选在 Rust 中按预解析条件过滤，不再逐行逐条件查询 SQLite。

## 导出与代码生成

- `export` 前强制全库校验，只导出真实行；按 `ExportScope` 过滤表字段并生成标准 `.bytes` 与带 `target` 的 `manifest.json`。`inspect` 可反向解码检查。
- `codegen --lang rust|ts` 生成强类型结构体、加载器及外键解析辅助；导出端裁剪同时作用于二进制字段和生成类型。
- 当前支持 Rust 与 TypeScript 两种目标。仓库已有 Rust `prost` 与 TypeScript `protobufjs` 消费示例。
- `.proto` 由运行时 `protox` 动态读取。`build.rs` 只监听自身，修改 `protobuf/` 不会触发 Rust 重编；CLI 与 UI 启动时的 SQLite 对账见 [02-schema-evolution.md](./02-schema-evolution.md)。

## 反射实现中的固定前提

- 自定义选项必须通过 `protox::Compiler::encode_file_descriptor_set()` 取得原始 descriptor 字节，再交 `prost_reflect::DescriptorPool::decode()`；普通 `prost_types::FileDescriptorSet` 反序列化会丢掉扩展字段。
- `MessageDescriptor::fields()` 按字段编号返回，不代表 `.proto` 声明顺序。`SchemaCatalog` 从 `descriptor_proto().field` 重建声明顺序，字段重排才能跨重启保留。
- `TableMeta.order` 必须保持 `optional`：普通 proto3 标量无法区分“未设置”和“显式 0”。

## 当前边界

- 尚未实现 SQLite 与确定性文本快照（JSON/JSONL）之间的双向 Git 友好同步；当前可追踪源仍是 proto 与 `seed.json`，实际库为 SQLite。
- 代码生成仅 Rust / TypeScript，导出物为 Protobuf 二进制；界面为原生桌面应用，无 Web 版。
- 单次写入会做全库验证，结构迁移会重建全库；这是当前优先保证正确性的取舍，性能优化时应保留校验与回滚语义。

## 验证索引

`tests/pipeline_test.rs`（端到端与非法 Schema）、`tests/visual_backend_test.rs`（导出裁剪、搜索/反查、候选、repeated 批加载）、`tests/auto_increment_start_test.rs`（起点与稀疏分配）、`tests/sparse_grid_test.rs`（内部行序、空槽、导出隔离）。
