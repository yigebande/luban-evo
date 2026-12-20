# 2026-12-20 开发记录：表头 Proto 定义、SQLite 存储与 .bytes 导出闭环 Demo

## 本轮完成内容

1. **提炼“无感设计”原则为项目 Skill**
   - 观看了 `videos/无感设计_bilibili_BV1pBUAz9Er1.mp4`，提炼五大无感维度（体力无感、身份无感、思考无感、使用无感、皮肤无感）及 UI 自检清单，沉淀为 `.agents/skills/wugan-design/SKILL.md`，并更新了 `AGENTS.md` 第 1 条。

2. **修复并确立 Protobuf 表头定义方案**
   - 新增 `protobuf/luban_evo.proto`，通过标准 Protobuf Custom Options（`extend google.protobuf.FieldOptions` / `MessageOptions`）定义 `primary_key`、`index`、`ref { table, field, filter }` 与 `desc`。
   - 修复 `protobuf/game_config.proto` 与 `protobuf/tables.proto` 中的示例问题：
     - 修正 `Quality.Unkown` -> `Quality.Unknown` 并将 `Quality` 接入 `Item`；
     - 修正 `tables.proto` 中 `message Tool` 重名冲突为 `message ToolTable`；
     - 解决 `Tool` 表达难题：`item_id` 作为主键并外键引用 `ItemTable.id`（附加过滤条件 `kind = Tool`），`buff_id` 外键引用 `BuffTable.id`；
     - 用值对象 `Reward { item_id, count }` 与 `TaskCondition` 替代直接嵌入 `Item`/`Task`，消除数据冗余与霰弹枪式修改。

3. **实现 `luban-evo` Rust 核心库与 CLI（零外部二进制依赖）**
   - `src/schema.rs`：通过 `protox::Compiler` + `prost-reflect::DescriptorPool::decode` 编译并保留自定义扩展选项；严格校验表头对象树、单层引用（禁止嵌套引用）、DAG 防循环引用、禁止 `map`、禁止嵌入表行类型，并解析 `ref.filter`。
   - `src/storage.rs`：基于 `rusqlite (bundled)` 按拓扑顺序生成主表（嵌套值对象展平列）+ `repeated` 规范化子表 + 原生外键 (`ON DELETE RESTRICT` / `ON DELETE CASCADE`) + B-Tree 索引；支持 `init` / `import` / `put` / `delete` / `list` / `validate`。
   - `src/exporter.rs`：导出前强制全库校验，将 SQLite 数据构建为 `DynamicMessage` 导出标准 Protobuf `*.bytes` 与 `manifest.json`，并提供 `inspect` 解码查看。
   - `src/codegen.rs`：通过 `prost-build::Config::compile_fds` 生成 Rust 结构体与强类型 `GameTables` 加载器（含外键解析辅助方法），同时生成 TypeScript `.d.ts` 与 `protobufjs` 加载器。

4. **端到端验证与文档**
   - 新增 `data/seed.json` 示例数据、`tests/pipeline_test.rs` 集成测试（全部通过）。
   - 新增后端示例 `examples/backend_rust`（Rust + `prost`）与前端示例 `examples/frontend_ts`（TypeScript/Node + `protobufjs`），均成功消费同一份 `.proto` 与导出的 `build/bytes/*.bytes`。
   - 更新 `docs/design.md` 并新增 `docs/quickstart.md`。

## 关键技术踩坑与决策

- **Custom Options 保留问题**：`protox::compile()` 返回的 `prost_types::FileDescriptorSet` 在 prost 反序列化时会丢弃 `FieldOptions` 中的自定义扩展字段。必须改用 `protox::Compiler::encode_file_descriptor_set()` 获取原始字节流，再交给 `prost_reflect::DescriptorPool::decode()` 解析。
- **SQLite 原地更新避免误触外键限制**：`upsert_row` 使用 `INSERT ... ON CONFLICT(pk) DO UPDATE SET ...` 而不是 `INSERT OR REPLACE`，确保修改被引用的主表行（如改道具名）不会触发 `ON DELETE RESTRICT`。
- **Node 端 `protobufjs` 解析 `google/protobuf/descriptor.proto`**：通过 `createRequire(import.meta.url).resolve('protobufjs/google/protobuf/descriptor.proto')` 直接复用 `protobufjs` 内置描述符。

## 后续方向（待用户确认）

- Git 友好的数据文本快照（例如从 SQLite 导出确定性排序的 JSON/JSONL 供 Git diff，再同步回 SQLite）。
- 更多目标语言代码生成（如 C# / Unity、Go、C++）。
- Rust GPUI 视觉交互编辑器（启动前必须激活 `.agents/skills/wugan-design/SKILL.md`）。
