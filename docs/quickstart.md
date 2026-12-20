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
- 拓扑排序、自增主键自动分配（`AUTOINCREMENT` 删除不复用 + 显式主键原地更新）、全链路 SQLite 写入/原地更新（无霰弹枪修改）/外键防误删/导出与反解码一致；
- `Tool.item_id` 过滤条件（`kind = Tool`）与空引用拦截；
- Schema 校验拦截：外键复用为主键、非整数自增主键、嵌套两层引用、循环引用、`map` 容器、直接嵌入独立配置表行类型。
