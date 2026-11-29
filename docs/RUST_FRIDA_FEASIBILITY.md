# Frida Rust 绑定可行性

日期：2026-11-29。目标为 LX04、Android 8.1、ARMv7。

Frida 官方 Rust 绑定可用于构建 Rust 宿主。Frida Core 保留 GumJS、会话和脚本消息能力，官方 16.6.6 已发布 Android ARM 的 Core devkit。当前项目的独立 frida-inject 同样可在本机运行，设备端没有 Python 或 Node.js 运行时。是否降低占用，要在相同 Hook 与同一设备上测量。依据：[官方 Rust 绑定](https://github.com/frida/frida-rust)、[Frida Core](https://github.com/frida/frida-core)、[16.6.6 发布](https://github.com/frida/frida/releases/tag/16.6.6)。

现有语音和 EFS 脚本依赖 Java/ART bridge。采用新版本 Frida 时，17 起的自定义 GumJS 宿主需要随产物打包 Java bridge，脚本能否按原有行为运行应单独回归。RustModule 属于 Frida 的脚本 API，官方实现说明需要可用的 Rust 工具链编译；LX04 的支持及实际收益尚未验收。依据：[Frida 17 的 Runtime Bridges 变更](https://frida.re/news/2025/05/17/frida-17-0-0-released/)、[RustModule API](https://frida.re/docs/javascript-api/#rustmodule)、[官方实现说明](https://frida.re/news/releases/)。

首轮使用 Windows NDK r27c 将 ABI 探针链接到官方 16.6.6 Android ARM Core devkit，并在第二台 LX04 上确认 Core 初始化。完整的 Rust 绑定和 Hook 验证见下文。ARMv7 可执行文件仍链接 Android 系统库。

验证使用相同 Core 版本、相同 Hook 和同一个原厂进程。候选宿主需要通过 Java bridge、消息协议、退出清理和原厂进程稳定性检查。

## 官方绑定实机复测

- 官方 `frida-rust v0.16.0` 配合 16.6.6 ARM Core 可编译。原始封装能打开本机设备，随后在 JS 消息测试中触发 SIGSEGV。
- 隔离副本修正回调上下文的类型转换及无二进制数据时的释放处理。第二台 LX04 上通过 JS 加载、Rust 与 JS 双向传消息、卸载脚本和会话断开。测试未运行 frida-server，原厂进程 PID 未变，探针已清理。
- 第二台 LX04 上，将已安装的 V52.0.23 语音 Hook 原样交给 Rust 宿主。Java/ART 初始化后收到了 `XIAONEXUS_READY`；通过原有 RPC 入口发送 `BLOCK` 后收到 `XIAONEXUS_ROUTE_BLOCKED`。整个过程没有调用试播或启用语音接管，退出后原厂 launcher PID 未变。
- 同一 Rust 宿主加载原样的 EFS 脚本，确认配置标志关闭、两个 Java Hook 就绪，7 秒后脚本报告已清理。结果是 `HITS_0_HOOKS_2`，设备当时没有出现待中断的 EFS 请求。这一轮验证了脚本生命周期，旧故障的定点中断仍以之前观测到 3 次命中的实机记录为准。
- 实验后删除了探针，第二台恢复 V52.0.23 常驻服务和原有 `frida-inject`，语音 Supervisor 再收到 `READY_PASS_ALL`。Go 对照机保留 V52.0.22。

## 同机空闲测量

在第二台 LX04 上使用相同的语音 Hook、同一个原厂进程和 16.6.6 Core。每轮采样间隔约 5 秒，PSS 为每轮两端读数的平均值。Rust 的采样从收到 `BLOCK` 回执后开始。

| 轮次 | frida-inject PSS | Rust 宿主 PSS | frida-inject / Rust CPU tick 增量 |
| --- | ---: | ---: | ---: |
| 1 | 24.89 MiB | 28.36 MiB | 1 / 0 |
| 2 | 24.77 MiB | 28.42 MiB | 1 / 0 |

这两轮用了带 `--export-dynamic` 的 Rust 宿主，平均多使用 3.56 MiB PSS。

## 关闭全量动态符号导出再测

关闭 Rust 探针链接参数 `--export-dynamic` 后，动态符号表从 19,846 项降至 241 项，文件从 36.46 MiB 降至 26.27 MiB。现有 `frida-inject` 为 235 项、26.01 MiB。优化版仍使用同一个官方 Core devkit，已复测自建进程、原有语音 Hook 和 EFS Hook，测试结束后恢复原有运行时。

第二台 LX04 的同一 launcher、同一份语音脚本。每个宿主各冷启动 3 次，交错执行。从宿主启动计时到 READY；随后通过各自的控制接口测量 READY 到 BLOCK 回执。每轮采样两个相隔 5 秒的 PSS 和 CPU tick 读数。

| 指标 | frida-inject | Rust 宿主 |
| --- | ---: | ---: |
| READY 中位数 | 3.50 秒 | 3.61 秒 |
| READY 范围 | 3.48–3.59 秒 | 3.36–3.62 秒 |
| BLOCK 回执中位数 | 7.47 毫秒 | 2.70 毫秒 |
| BLOCK 回执时宿主 CPU tick 中位数 | 159 | 139 |
| 空闲平均 PSS | 24.84 MiB | 24.71 MiB |
| 每轮 5 秒空闲 CPU tick 增量 | 0 | 0 |

Rust 的直接 RPC 路径在本轮少约 5 毫秒。启动和空闲 PSS 接近。测试未进入实际识别、模型回复和播报链路。

## 可继续裁剪的上游组件

Frida 维护者给出的 Linux ARM 裁剪记录表明，移除 V8 对 agent 文件的体积影响最大，其次是 TLS/ICE 和 SQLite。该记录测量的是二进制体积，LX04 的收益要重新测量。 [社区讨论](https://github.com/frida/frida/issues/1760) · [维护者实测](https://gist.github.com/oleavr/d6bd00b47771e834105d8cc42c9767b2)

按 16.6.6 固定的源码选项，可以单独构建 ARM Core devkit，保留 local backend、QuickJS 和 Java bridge，关闭 V8、GumJS Database、ObjC/Swift bridge 和远程相关的 backend。编译器、TLS/ICE、server、portal 和 gadget 也可分别关闭。后续比较同一裁剪版 Core 下的两个宿主，避免把 Core 的收益归到 Rust 绑定。当前 Windows 未启用 WSL，这轮使用官方预编译 devkit，源码功能裁剪尚未构建。 [固定版本 Gum 选项](https://github.com/frida/frida-gum/blob/752bf40177955badb661dd2c803ccdbd8a285ea4/meson.options) · [固定版本 Core 选项](https://github.com/frida/frida-core/blob/ba7d01f23234c20ef58fa87e8cf1ba35ec14d211/meson.options)

Gum 的 `diet` 模式还会改变默认内存分配器，并要求 `b_ndebug=true`。先比较关闭可选功能的版本，再单独试 `diet`，记录宿主与 launcher 的 PSS、READY 时间和长时间运行的稳定性。 [固定版本构建逻辑](https://github.com/frida/frida-gum/blob/752bf40177955badb661dd2c803ccdbd8a285ea4/meson.build)

## V52.0.24 ARMv7 候选宿主

- 候选版本将 Rust 宿主放在各自的版本槽中。现有语音和 EFS 脚本继续运行在 QuickJS。旧槽没有 Rust 宿主时使用原有 `frida-inject`，可沿用版本试运行及回退。
- 第二台 LX04 实测用户空间为 ARMv7，CPU 匹配 Cortex-A35，并报告 NEON。Rust 宿主使用 NDK r27c 的 Android 27 ARMv7 链接器。`target-cpu=cortex-a35` 单独重新构建只缩小约 1.4 KB。`opt-level=z`、ThinLTO 和单代码生成单元合用约缩小 40 KB，两组测试只测量产物大小。候选版采用已验证的通用 ARMv7 参数。 [Android NDK ABI](https://developer.android.com/ndk/guides/abis) · [Cargo 优化配置](https://doc.rust-lang.org/cargo/reference/profiles.html)
- Frida 文档建议对高频 Hook 减少回调和单条消息开销。两份现有 Java 脚本仍依赖 Java/ART，后续应先测回调频率、等待动画和音频路径的 CPU 归属，只优化热点。Frida 官方 Core 已预编译，Rust 的编译选项只作用于宿主。 [Frida 性能说明](https://frida.re/docs/javascript-api/#performance-considerations)

## V52.0.25 ARMv7 裁剪测试

从固定的 Frida 16.6.6 源码构建，保留本机 backend、QuickJS、Java bridge。关闭 V8、GumJS Database、ObjC/Swift bridge、远端 backend、TLS/ICE 及非目标架构兼容组件。Rust 测试宿主继续使用原有绑定和 JavaScript。 [裁剪构建](https://github.com/jarod520/XiaoNexus/actions/runs/46211273348)

第二台 LX04 在同一个原厂进程上交错测试三轮。每轮宿主都收到 READY 和 BLOCK 回执，并通过 stdin 结束而退出。裁剪版也通过自建进程 JavaScript 消息往返。原厂 launcher PID 在这轮未改变。

| 指标 | 完整 Core Rust 宿主 | 裁剪 Core Rust 宿主 |
| --- | ---: | ---: |
| 文件大小 | 27,558,260 B | 9,275,712 B |
| 空闲 PSS 平均 | 24.75 MiB | 8.93 MiB |
| 启动到 READY 中位数 | 3.38 s | 3.13 s |
| BLOCK 回执中位数 | 3.61 ms | 2.14 ms |
| 三轮空闲 CPU tick 合计（每轮约 12 秒） | 2 | 1 |

空闲 CPU 差异接近采样分辨率，无法据这三轮推断长期负载差异。原厂 launcher 的后台 CPU 波动较大，因此稳定性主要由服务进程持续在线、运行日志和重复功能回归验证。

第二台切换到 V52.0.25 后重启 XiaoNexus 服务。裁剪 Core 再次加载 EFS 和语音脚本，收到 EFS 标志关闭与语音 `READY_PASS_ALL`。随后的 10 分钟息屏运行取了 11 个样本。各生产进程及 launcher 的 PID 一致，Frida 宿主 PSS 始终为 9,101 KiB，单核 CPU 平均约 0.15%。这轮观测为息屏空闲，播报和 AI 请求的负载尚无对应差分数据。 [V52.0.25 云端候选包](https://github.com/jarod520/XiaoNexus/actions/runs/46212455883)

[复现实验源码与补丁](../experiments/frida-rust-binding/README.md)
