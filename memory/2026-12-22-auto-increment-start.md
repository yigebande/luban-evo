# 2026-12-22 续：自增主键起点（auto_increment_start）

## 用户诉求

有的表自增主键不是从 1 开始（示例数据的 ItemTable 从 1001、BuffTable 从 3001 等），而且目前没有办法在界面里设置自增起点；需要可配置。

## 设计

- 在 `protobuf/luban_evo.proto` 的 `FieldMeta` 增加 `int64 auto_increment_start = 7;`（FieldMeta 原有 1..6；7 未占用）。缺省 / 0 表示 1。
- 只允许 `integer primary_key + auto_increment` 字段设置；非整数 / 非主键 / 未启用自增 / 值 <1 都在 Schema 校验（`SchemaCatalog::load`）或可编辑模型校验（`validate_fields_basic`）被拒绝。起点选项写在字段的 `luban_evo.field` option 上（不是表 option）。
- `FieldSchema.auto_increment_start: Option<i64>`；`TableSchema.primary_key_auto_increment_start: i64`（无起点时归一为 1）。
- 语义：起点是**后续新主键的下界**，不是重置/回退序列。
  - 下一次自增 id = `max(起点, 表已有最大主键 + 1, 已有 sqlite_sequence + 1)`。
  - 既有行、既有主键一定不改；把起点调低不会回退序列，调高在保存后生效。
  - 空表从 start 开始；`seed` 省略自增 PK 时按起点分配。
- `EditableField` / `FieldDraft` 增加 `auto_increment_start: Option<i64>` / `i64`；`from_editable`、`to_editable_for_scope`、`field_schema_to_editable` 往返，值等于 1 时统一存 `None`（不写 proto 保持最小 diff）；`render_field` 在 `auto_increment` 且值 >1 时输出 `auto_increment_start: N`。
- UI：
  - `FieldForm` 新增 `auto_start_input: Entity<InputState>`（默认 "1"）。`from_existing` 用 `field.auto_increment_start.unwrap_or(1)` 预填。
  - 在字段表单选项区，当 `draft.primary_key && draft.auto_increment && draft.scalar.is_integer() && Scalar` 时显示 `自增起点` 标签 + 96px 输入框。包括已有自增主键的编辑表单（`allow_pk=false` 但 draft.primary_key 仍为 true）。
  - `FieldForm::to_editable` 读输入框文本，`apply_auto_increment_start`：解析 i64、必须 >0；`auto_increment` 为真时值 >1 存 Some，否则 None；非自增时清空。空 / 非整数 / 0 / 负值返回表单错误。
  - 表结构页字段卡：自增主键且起点 >1 时额外显示 `起点 N` 标记。
- 数据库：`create_schema_objects` 在每张表建完主表、索引与 repeated 子表后调用 `ensure_auto_increment_start(conn, table)`：
  - 仅 `primary_key_auto_increment` 时执行；`start = max(configured_start, 1)`；
  - 读取 `MAX(pk)` 与 `sqlite_sequence WHERE name = table` 的现有最大值 `current_seq`；
  - `next_seq = max(current_seq, max_pk, start - 1)`；先 DELETE 该表 sequence 行，必要时 insert `(name,next_seq)`（`sqlite_sequence` 无唯一索引，用 delete+insert 避免重复行）。
  - `init_schema`（`--init --reset` 后、`sync_schema` 走此路径）与 `migrate_table_schema`（字段迁移事务里）自动应用；首次建表后空表从 start 开始，随后显式主键插入数据时 SQLite 自动抬升 sequence 到最大 ROWID。
  - `migrate_table_schema` 会先 DROP/recreate 全表，`create_schema_objects` 设置新起点（start-1），再回灌 rows；结果下一次 = max(start, 已有 max+1)。
  - `rename_table`：rename 主表后，若为自增表，显式 `UPDATE sqlite_sequence SET name=new WHERE name=old`（现代 SQLite 可能已自动更新，则影响 0 行）并调用 `ensure_auto_increment_start(&tx,new_table)`，避免重命名后序列丢失/保留旧名。
- `SchemaCatalog::print_tree`：自增主键表若起点 >1 打印 `PRIMARY AUTO_INCREMENT (start N)`；字段树 tag 为 `AUTO_INCREMENT(start N)`。

## 测试

- 新增 `tests/auto_increment_start_test.rs`（4 个）：
  1. `start_is_applied_to_empty_schema_and_roundtrips_through_proto`：空 DB，ItemTable.id start=5000；proto 写出，reload 解析为 Some(5000)，首次 upsert 生成 5000、下一次 5001。
  2. `start_survives_schema_migration_and_never_rewinds_existing_ids`：seed 5 行；start=5000 经过 `migrate_table_schema` 后行数仍 5；新行 5000、5001；把起点降到 10 再次迁移后新行为 5002（不回退 / 不复用）；调高到 6000 经 `sync_schema` 后新行 6000。
  3. `start_works_with_custom_auto_increment_primary_key_after_seed_import`：ToolTable.tool_id start=10；init 后 import seed（seed 的 Tool 行省略 tool_id）得到 10、11；下一新行 12。
  4. `start_only_allowed_for_enabled_integer_auto_increment_primary_key`：给非主键字段设置起点报错；给主键 id 设置 0 报错；清空起点（None）正常。
- 既有 `tests/visual_backend_test.rs` 的 6 个 `EditableField` 字面量补 `auto_increment_start: None`。
- 日志中的完整测试（`cargo test --target-dir target\agent-target`）：单元 4 + field_management 6 + auto_increment_start 4 + pipeline 3 + table_management 5 + visual_backend 5 = **27 个**全部通过。

## 真实窗口验证（`target/start-ui` 独立沙盒，用 `target/agent-target/debug/luban-evo.exe`）

- 新 UI 打开 ItemTable 表结构页 -> 编辑 `id`（PK · 自增）：弹窗显示 `自增起点` 输入框，初值 `1`；主键类型 chip 仍锁定。
- 改成 `5000` 保存：`game_config.proto` Item.id 行写入 `auto_increment_start: 5000`；表结构页主键标记显示 `起点 5000`；CLI validate 通过；Python 查询 `sqlite_sequence` = 4999、`MAX(id)` = 2002（旧 5 行不变，下一新行为 5000）。
- 另外测试 Int32→String 等前一轮字段功能没有回归（完整测试全绿）。

## 注意事项 / 后续边界

- 起点不是“重置现状”。用户若希望下一次正好从 N 开始，且已有较高主键，不能低于现有最大主键 + 1；当前实现会继续用最大主键 + 1，这是防止主键冲突的正确行为。文档 3.5 已写清。
- 仅在整数自增主键上出现输入框；PK 标记 / 类型 / auto_increment 开关仍不可从编辑表单改。
- 改动起点走与其他字段编辑相同的 `RebuildTable` 迁移（先快照、单事务重建回灌）并在事务中更新 `sqlite_sequence`；外层仍保留 proto/DB 备份回滚。
- 用户正在运行旧 `target\debug\luban-evo.exe` 时不要强行覆盖该路径；保持用 `--target-dir target\agent-target` 构建验证，重启后新版本生效。
