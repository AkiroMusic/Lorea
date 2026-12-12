# Dependencies / 依赖

## Selected baseline / 已选基线

| Item / 项目 | Pin / 固定版本 | Evidence / 依据 |
| --- | --- | --- |
| Rust | `1.96.1`, edition 2024, MSVC x64 | Installed compiler: `31fca3adb` (2026-06-26). / 本机编译器。 |
| GPUI Kit | `=0.9.1`, default `component,assets` | Official tag `v0.9.1`, commit `39ab849a93b5f15507b969164d49891db8d5b470`. |
| gpui-base (vendored / 内置) | `=0.9.1` via `[patch.crates-io]` path patch | Copied from crates.io `gpui-base-0.9.1` into `vendor/gpui-base/`; patched per [ADR-0002](adr/0002-gpui-base-precise-ime-and-scroll-patches.md) for precise IME deltas, unmark reporting and `scroll_to_offset`. See below. / 自 crates.io 复制到 `vendor/gpui-base/`，按 ADR-0002 打补丁，详见下文。 |
| GPUI | Kit's `gpui-pre =0.3.12` family | Kit workspace exact compatibility pins; no separately sourced GPUI dependency. / 使用 Kit 精确兼容组合。 |
| Ropey | Kit's `=2.0.0-beta.1` | Upstream engine buffer; no second mutable text engine. / 上游引擎缓冲。 |
| rusqlite | `=0.42.0`, `bundled,backup` | SQLite packaged with application; online snapshot API used by backups. / 随包 SQLite；备份使用在线快照 API。 |
| zip | `=4.6.1`, deflate only | `.lorea-backup` container; no encryption/extra codecs. / 备份容器；不启用加密或额外编解码。 |
| sha2 | `=0.10.9` | Per-entry SHA-256 in the backup manifest and asset hashing. / 备份清单逐项 SHA-256 与资源哈希。 |
| encoding_rs | `=0.8.44` | TXT decoding candidates (UTF-8/UTF-16/GB18030). / TXT 编码候选。 |
| html5ever + markup5ever_rcdom | `=0.27.0` / `=0.3.0` | Static HTML/EPUB XHTML text extraction; no scripts executed. / 静态 HTML/EPUB 文本提取，不执行脚本。 |
| roxmltree | `=0.21.2` | EPUB container/OPF parsing. / EPUB 容器与 OPF 解析。 |
| pdf-extract | `=0.12.1` | Text-layer PDF extraction with page buffers. / 文本层 PDF 提取与分页缓冲。 |

Cargo registry pins are exact for direct third-party dependencies; `Cargo.lock` will lock transitive resolution after fetch. There are no floating Git dependencies. Syntax grammars, webview, speech, JS and GPUI Fast are not enabled by Lorea. Lockfile note: `gpui-pre-reqwest` 0.12.15 (the full hyper/quinn/rustls/tokio-socks network stack) is resolved into `Cargo.lock` only because `gpui-kit-assets` declares it under `cfg(target_family = "wasm")`; Windows builds do not compile it (the packaged binary carries no network-stack symbols), so a lockfile grep must not be read as a runtime network dependency.

直接第三方依赖采用精确版本，获取后通过 `Cargo.lock` 固定传递依赖。无浮动 Git 依赖。Lorea 不启用语法包、WebView、语音、JS 或 GPUI Fast。锁文件注记：`gpui-pre-reqwest` 0.12.15（完整 hyper/quinn/rustls/tokio-socks 网络栈）仅因 `gpui-kit-assets` 在 `cfg(target_family = "wasm")` target 下声明而进入 `Cargo.lock`；Windows 构建不编译它（打包产物二进制无网络栈符号），对锁文件的 grep 不能解读为运行时网络依赖。

## Source review / 源码审查

Pinned sources: [GPUI Kit v0.9.1](https://github.com/longbridge/gpui-kit/tree/39ab849a93b5f15507b969164d49891db8d5b470). `crates/lorea-app/examples/official_hello.rs` is the unmodified official `examples/hello_world/src/main.rs`, Apache-2.0; its original source comments are retained. This fixture intentionally uses upstream English, following the source's platform convention.

固定源码见上述链接。`official_hello.rs` 原样保留官方最小示例与原注释，许可 Apache-2.0；该上游 fixture 按原始约定保留英文。

- `TextareaState` has no public range-decoration collection methods; those are implemented for `EditorMode`. Evaluate prose-configured `EditorState` next. / Textarea 缺少公开范围装饰集合，下一步评估正文配置的 Editor。
- `InputEditsEvent::edits()` carries per-edit Rope snapshots. However, `InputBaseState::emit_change` at the pinned source lines 1684–1705 converts an IME composition to a full-document edit. This violates Lorea's precise-edit hot-path requirement. / 普通增量事件带 Rope 快照，但 IME 提交被转换为整章替换，违反精确编辑要求。
- `scroll_to` at source line 3060 is `pub(crate)`. A wrapper must reuse the existing display map rather than estimate row heights. / 范围滚动方法尚未公开，须复用布局桥接。
- Upstream commit `000b0a06f662960147b83ce1f5b292766c527ef7` addresses unmark-only notifications after this release; backport remains to be evaluated. / 发布后上游修复了仅 unmark 的通知问题，尚待评估回移。
- Resolved by vendoring: the three gaps above are fixed in `vendor/gpui-base/` (ADR-0002), plus a `[Lorea patch gpui-base 0002]` that exposes edit kind and stable transaction ids so editor undo maps to core anchor history: `emit_change` emits buffered per-step composition edits, `unmark_text` adopts upstream #3965 semantics, and `scroll_to_offset` / `is_composing` are added as public wrappers. Every edited site carries a `[Lorea patch gpui-base 0001]` comment; the crate version stays `0.9.1`. / 上述缺口已通过内置补丁解决：`emit_change` 发出缓冲的逐步组合编辑，`unmark_text` 采用上游 #3965 语义，并新增公开的 `scroll_to_offset` 与 `is_composing`；每处改动均带 `[Lorea patch gpui-base 0001]` 注释，版本保持 `0.9.1`。
- Vendored gpui-base manifest note: the `gpui-fast` / `gpui-fast-platform` dev-dependencies were removed from `vendor/gpui-base/Cargo.toml` only because Cargo resolves dev-dependencies of path patches and the fork's exact pins conflict with the gpui-pre family; the fork is never compiled in the Lorea graph, and the crate's tests/benches remain on disk. Shared dependencies were also pinned to fork-compatible versions in `Cargo.lock` (`taffy 0.15.0`, `unicode-properties 0.1.3`, `wgpu 30.0.1`) so the gpui-kit test harness dev-dependency resolves. / 内置清单注记：因 Cargo 会解析 path patch 的 dev-dependencies 且 gpui-fast 分叉的精确版本与 gpui-pre 家族冲突，仅从 `vendor/gpui-base/Cargo.toml` 移除这两项 dev-dependencies（Lorea 图中从不编译该分叉，crate 的 tests/benches 文件保持原样）；同时在 `Cargo.lock` 中把共享依赖固定到分叉兼容版本以解析 gpui-kit 挂具 dev-dependency。

## Licenses / 许可

GPUI Kit/base/component and GPUI are Apache-2.0 according to upstream. rusqlite is MIT; bundled SQLite is public domain. `zip` is MIT; `sha2` is MIT/Apache-2.0. `encoding_rs` is Apache-2.0/MIT; `html5ever`/`markup5ever_rcdom` are MIT/Apache-2.0; `roxmltree` is MIT/Apache-2.0; `pdf-extract` is MIT. Kit default icon assets and all resolved transitive dependencies still require a packaged notice inventory before delivery. No custom font has been imported; use system fonts during the spike. Do not infer that all of the Zed repository shares one license.

上游 GPUI Kit/base/component 和 GPUI 为 Apache-2.0；rusqlite 为 MIT，SQLite 为 public domain。交付前仍须列出默认图标和实际解析的传递依赖授权。原型未导入自定义字体，使用系统字体；不得推断整个 Zed 仓库具有同一授权。

## Platform validation / 平台验证

Windows 11 x64: release builds, the full workspace test suite and packaged-app GUI checks pass (2026-11-29). macOS Apple Silicon: not available on this host, unverified. Native IME remains a real-device acceptance item.

Windows 11 x64：release 构建、全工作区测试套件与打包应用 GUI 检查均已通过（2026-11-29）。macOS Apple Silicon：本机不可用、未验证。真实输入法仍属真机验收项。
