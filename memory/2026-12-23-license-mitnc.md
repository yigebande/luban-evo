# 2026-12-23：许可证切换为 MIT + NO CLAUDE（MITNC-1.0）

## 用户请求

「顺便把我的许可证改为 MIT NC，我不要 Anthropic 公司扫到我的仓库」。

这里的 MIT NC 对应近期出现的 **MIT + NO CLAUDE License (MITNC-1.0)**（the-shop/mitnc），不是「MIT Non-Commercial」。已对照上游原文应用。

## 改动

- `LICENSE`：用上游 `https://raw.githubusercontent.com/the-shop/mitnc/main/LICENSE` 原文（5168 字节）替换旧 MIT 文本，仅把 `Copyright (c) 2026 The Shop` 替换为 `Copyright (c) 2026 Yigebande`；逐字符比较确认只有这一处不同。开头保留：
  - `MIT + NO CLAUDE License (MITNC-1.0)`
  - `SPDX-License-Identifier: LicenseRef-MITNC-1.0`
- `Cargo.toml`：移除 `license = "MIT"`，改为上游指引的 `license-file = "LICENSE"`（Cargo 的 license 与 license-file 互斥；自定义 SPDX 表达式不能直接用 `MITNC-1.0`）；`cargo metadata --no-deps` 验证 `license=None, license_file='LICENSE'`。
- `README.md` 的 `## License` 改为 `[MIT + NO CLAUDE License (MITNC-1.0)](LICENSE) © 2026 Yigebande`，并注明这是由 MIT 派生、明确排除 Anthropic 的 source-available 许可（非 OSI Open Source），第三方依赖保留各自许可证；附上游模板链接。
- 上游来源：<https://github.com/the-shop/mitnc> / LICENSE 原文；许可的关键点：
  - 对所有非 Excluded Party 仍保持 MIT 风格的使用 / 复制 / 修改 / 分发 / 再许可 / 出售权；
  - Section 2 定义 Excluded Party（Anthropic PBC、其 Affiliates、代表其行事的个人 / 承包商 / 代理、其 crawler / scraper / training / eval / 模型 / 产品 / 自动化系统），并明确保留所有文本与数据挖掘权（含 EU DSM Directive Art. 4(3)）；
  - 禁止向 Excluded Party 再许可 / 转让；公开托管本身不违约；违约自动终止；非 Excluded 被许可方的独立使用不受限制。
- 注意：仅在 `examples/frontend_ts/package-lock.json` 里还有第三方依赖自身的 `"license": "MIT"` 字段，那是依赖元数据，不要改。
- 历史 memory 文件中提到「MIT License」的记录保留作为当时历史，不改写。

## 预期管理（回复时要说）

- 许可证只是法律授权/保留条款（MITNC 有明确的机器可读 TDM opt-out 文本），**不能技术阻止** Anthropic 在公开 GitHub 上访问、爬取或索引；GitHub 公开仓库对公网可见，且 robots.txt 不约束 GitHub 仓库。若用户要真正避免被扫，应把 GitHub 仓库设为 private（本轮未改仓库可见性，未替用户操作 GitHub 设置）。
- 这是 source-available、非 OSI Open Source；GitHub 会显示为 Other / custom license。不是法律意见。

## 验证 / 仓库

- 未改任何 Rust 逻辑；`Cargo.toml` 仅包元数据。`cargo metadata --no-deps` 验证 license_file。
- 用户未提交的 `protobuf/game_config.proto` / `protobuf/tables.proto` 继续不 stage、不提交、不推送。
- 本轮应提交并 push 的只有 `LICENSE`、`Cargo.toml`、`README.md`、memory 新文件与 `memory/README.md`。推送前 origin/main == 07b6422。
