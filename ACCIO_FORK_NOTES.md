# cc-switch fork：Accio Work 特化（feat/accio-work）

本分支基于 farion1231/cc-switch（MIT）新增 Accio Work 作为第 20 个受管应用。
Fork：https://github.com/xinruiwen98-tech/cc-switch

## 已实现

- 后端 `AppType::Accio`：`AppSpec` 为 additive / 非 localProxy / 非 routeMode；
  `display_name` = "Accio Work"；`FromStr` 支持 accio / accio-work / accio_work 别名。
- 新增 `src-tauri/src/accio_config.rs`：把 CC Switch 的供应商投影到独立桥的
  `%APPDATA%\accio-magpie-bridge\config.json`（gateway + models），支持目录覆盖
  （`ACCIO_BRIDGE_CONFIG_DIR` 或设置页 `accioConfigDir`）。
- 后端全部 AppType 穷举分支已补齐（McpApps/SkillApps/VisibleApps/各命令与 DAO）。
- 前端 `AppId` 加入 "accio"，`APP_SPECS`、图标、应用配置、i18n（en/zh）、测速表、
  测试 mock 均已补对应条目。

## 验证

- `cargo check`：0 错误（EXIT=0）
- `pnpm typecheck`：0 错误
- `pnpm build:renderer`：构建成功

## 尚未实现（重要）

- **ADK 协议层尚未用 Rust 重写**：cc-switch 代理只懂 Gemini 原生
  `/v1beta/models/*:generateContent`，而 Accio 用私有 ADK 信封
  `POST /api/adk/llm/generateContent`（snake_case、token 在 body、
  SSE 帧需 `turnComplete`/`usageMetadata`）。当前特化只完成供应商配置管理；
  真正的模型转发仍由已交付的独立应用 `magpie-accio-bridge` / `accio-magpie-bridge`
  承担。要在 cc-switch 内闭环，需把其 ADK 协议层移植为 Rust 并接入 proxy。
- 未做真机 exe 打包 / 运行验证（已验证编译层）。

## 同步上游

    git fetch upstream
    git merge upstream/main   # 或 rebase

上游新增 AppType 时，cargo check 与 pnpm typecheck 会以穷举错误的形式指出
所有需要补 Accio 的位置，按本分支的模式加 arm 即可。
