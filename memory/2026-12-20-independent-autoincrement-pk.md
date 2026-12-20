# 2026-12-20 开发记录：全表独立主键约束与自增主键（`auto_increment`）

## 用户反馈与架构决策

- **核心原则（推广到全项目所有配置表）**：
  1. 在使用表关联时，**禁止使用所关联表的主键（外键字段）作为当前表的主键**；每张表都必须有独立的自有主键。
  2. `ToolTable` 拥有独立的自增主键 `tool_id`（`item_id` 退为指向 `ItemTable.id` 且带 `filter: "kind = Tool"` 的普通外键并自动建索引）。

## 实现变更

1. **Protobuf 扩展与表头定义**
   - `protobuf/luban_evo.proto`：`FieldMeta` 新增 `bool auto_increment = 5`。
   - `protobuf/game_config.proto`：`Tool` 新增 `int32 tool_id = 1 [(luban_evo.field) = { primary_key: true, auto_increment: true }]`，`item_id` 调整为字段 2（普通带过滤外键）；其余 4 张表整数主键也统一标注 `auto_increment: true`。
2. **Schema 全局校验（`src/schema.rs`）**
   - 显式禁止任何带有 `ref` 的字段成为配置表主键（无论是显式标注 `primary_key: true` 还是默认推断主键）。
   - 限制 `auto_increment: true` 只能作用于表根级整数类型主键（拒绝非主键、字符串主键及嵌套值对象字段声明）。
3. **SQLite 自增写入引擎（`src/storage.rs`、`src/main.rs`）**
   - `init_schema` 为 `auto_increment` 主键生成 `INTEGER PRIMARY KEY AUTOINCREMENT`；`ToolTable.item_id` 作为非主键外键自动生成二级索引 `idx_ToolTable_item_id`。
   - `upsert_row` 支持双模式：省略主键（或为 `null`/`0`）时走自增插入并回传 `last_insert_rowid()`；显式提供非零主键时走 `ON CONFLICT DO UPDATE` 原地更新/导入，同时维持 `sqlite_sequence` 单调递增。
4. **验证与同步**
   - 扩展 `tests/pipeline_test.rs`，覆盖自增主键递增、删除不复用、显式主键原地更新、拒绝外键作为主键、拒绝字符串自增主键。
   - 重建 SQLite、重新导出 `.bytes`、重新生成 Rust/TypeScript 代码并跑通前后端消费示例。
   - 同步更新 `docs/design.md` 与 `docs/quickstart.md`。
