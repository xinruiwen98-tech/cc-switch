# Accio Work Bridge（基于 cc-switch 的特化发行版）

Fork：https://github.com/xinruiwen98-tech/cc-switch
分支：feat/accio-work（已推送，远程 HEAD = 844db92）

## 本轮新增（在上一轮"配置层特化"基础上）

- `src-tauri/src/proxy/adk.rs`：Accio ADK 协议层的 Rust 实现（请求解析、ADK→OpenAI
  消息转换、OpenAI 请求构造、ADK 帧构造、SSE、思维链签名命名空间、模型目录构造），
  含 6 个单元测试。
- `src-tauri/src/proxy/handlers_adk.rs`：`/api/adk/llm/generateContent` 与
  `/api/llm/config/v2` 两个 handler，接入 cc-switch 的 RequestContext →
  forward_with_retry 故障转移链 → 流式 ADK 帧翻译。
- `proxy/server.rs` 路由注册；`proxy/mod.rs` 模块注册。
- 品牌裁剪：Tauri productName/identifier/deep-link scheme，移除上游 updater，
  package.json 名称/版本，index.html 与 en/zh i18n 标题，Accio 品牌图标。

## 验证

- `cargo check`：0 错误（EXIT=0，含 adk.rs 与 handlers_adk.rs）
- `pnpm typecheck`：0 错误
- `pnpm build:renderer`：成功
- `tauri build --debug`：全新编译（先清理 target）后打包**成功**，生成 MSI 与 NSIS
  两种安装包；此前链接阶段的偶发 `STATUS_STACK_BUFFER_OVERRUN` 通过清理 target 解决。

## 产物（均在 src-tauri/target/debug/）

- `bundle/msi/Accio Work Bridge_4.0.51_x64_en-US.msi`（30.7 MB）
- `bundle/nsis/Accio Work Bridge_4.0.51_x64-setup.exe`（20.5 MB）
- 可运行 exe：`Accio Work Bridge.exe`（约 95 MB，另备份于 _plugin_review/accio-work-bridge-prev.exe）。
  注：Cargo `[[bin]]` 名仍是 cc-switch，品牌名 exe 由复制而来。

## 已知缺口

- ADK 流式翻译中的工具调用增量合并、思考签名回传、usage 归因尚未做真机 Accio 验证
  （编译与单元层通过，未用真实 Accio 客户端发消息实测）。
- 版本号仍是上游的 4.0.51（由上游 Cargo.toml 带入），与产品名 "Accio Work Bridge" 不一致。
- UI 仍有大量 "CC Switch" 字样（供应商预设、说明文案），仅品牌标题/图标/产品名裁剪。

## 同步上游

    git fetch upstream && git merge upstream/main
