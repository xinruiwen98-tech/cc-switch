# Accio Work Bridge（基于 cc-switch 的特化发行版）

Fork：https://github.com/xinruiwen98-tech/cc-switch
分支：feat/accio-work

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
- `tauri build --debug`：应用本体编译成功并生成 exe；启动验证通过
  （进程 `Accio Work Bridge` 正常起来）。安装包（MSI/NSIS）打包失败：
  WiX 工具下载超时；release 构建另遇到 rustc STATUS_STACK_BUFFER_OVERRUN。

## 产物

- 可运行 exe：`src-tauri/target/debug/Accio Work Bridge.exe`（约 95 MB）。
  注：文件名由 Cargo `[[bin]]` 名决定，仍是 cc-switch.exe，已复制为品牌名。

## 已知缺口

- ADK 流式翻译中的工具调用增量合并、思考签名回传、usage 归因尚未做真机 Accio 验证
  （编译与单元层通过，未用真实 Accio 客户端发消息实测）。
- 安装包未生成；如需 MSI/NSIS，需先解决 WiX 下载与 release 编译器崩溃。
- UI 仍有大量 "CC Switch" 字样（供应商预设、说明文案），仅品牌标题/图标/产品名裁剪。

## 同步上游

    git fetch upstream && git merge upstream/main
