# 项目约定、许可证与验证隔离

> 职责：记录跨功能的长期约定。具体模块行为见 [README.md](./README.md) 索引。

## 设计与文档

- 视觉交互层开发必须先激活并遵循项目 skill [`.agents/skills/wugan-design/SKILL.md`](../.agents/skills/wugan-design/SKILL.md)。最终界面取向是本地、就近、克制的操作：导出端/枚举/类型菜单在触发控件旁出现，文案只留名称、当前状态、错误与必要确认；操作教程放 `docs/ui-guide.md`。
- `docs/` 面向用户和开发者，是详细真源：`README.md` 是入口与功能速览，`docs/ui-guide.md` 是完整使用说明，`docs/design.md` 是架构/约束，`docs/quickstart.md` 是运行步骤。`memory/` 只保存维护者需要的最终决策、稳定不变量、代码定位与已知边界，不复制全部界面教程。
- 发生冲突时以当前代码和测试所表达的行为为准，再核对用户文档；memory 落后于实现就更新对应模块文档，不能反过来把旧记忆当需求。

## 许可证

- 仓库采用 **MIT + NO CLAUDE License (MITNC-1.0)**，SPDX 标识 `LicenseRef-MITNC-1.0`，版权人为 `Yigebande`。`LICENSE` 保存上游模板，仅替换版权行；`Cargo.toml` 使用 `license-file = "LICENSE"`（与 `license` 字段互斥），README 的 License 指向仓库 LICENSE 与上游说明。
- 它是 MIT 派生并排除特定方的 **source-available** 许可，不是 OSI 认可的 Open Source；第三方依赖仍保留各自许可证，依赖锁文件中的 `"license": "MIT"` 不应改动。
- 许可证是授权与保留条款，不能从技术上阻止公开仓库被访问、爬取或索引；若目标是限制访问，需要把仓库设为 private。不要把“公开但附 MITNC”描述成技术防护，也不要把 MITNC 写成“MIT Non-Commercial”。

## 验证数据必须隔离

- UI 默认直接写 `--proto-dir`、`--tables-proto` 与 `--db` 指向的真实文件。交互验收、截图和破坏性测试一律先复制一份 `protobuf/`、SQLite 与必要种子到临时目录/`target/` 沙盒，再启动副本；不要用测试数据改仓库的真实 `data/config.db`、`data/seed.json` 或 `protobuf/*.proto`。
- 全局参数位于子命令之前，例如 `luban-evo --proto-dir <sandbox>/protobuf --tables-proto tables.proto --db <sandbox>/config.db ui`；随后的 CLI `list/validate` 也必须指向同一沙盒。
- 用户可能正运行 `target/debug/luban-evo.exe` 或自行改 proto/draft。构建测试若遇到目标 exe 被占用，用独立的 `--target-dir`，不要终止用户进程；不要撤销、覆盖或暂存不属于本轮的 proto、`draft/` 等改动。
- 自动化测试使用显式临时目录与独立数据库；对 proto 中可被用户调整的元数据（如字段 export/desc），测试应按当前 catalog 或结构定位断言，不写死会随配置变化的文本。

## 提交与记忆维护

- 提交只包含本轮相关文件，沿用项目 Conventional Commit 风格（`feat:`、`fix:`、`test:`、`docs:`、`chore:` 等）；工作区中的用户改动保持未暂存。
- 每次功能开发结束更新对应模块记忆；若出现可复用的新坑，先判断是否只是单点实现细节，只有跨功能、易复发或会造成数据/交互破坏的模式才进入 [`COMMON-ISSUES.md`](./COMMON-ISSUES.md)。
- 当前目录只保留“现在仍然成立”的结论，不建立按日期累积的流水账。被后续实现替代的方案不保留中间演化；需要追溯时可看 git 历史。
- 常规提交前验证：`cargo fmt --all -- --check`、`cargo clippy --all-targets -- -D warnings`、`cargo test`。只改文档时至少检查链接、Markdown 与 `git diff --check`，并确认未混入无关工作区内容。
