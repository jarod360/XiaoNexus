# LX04 Frida Rust 绑定验证

使用上游 `frida-rust v0.16.0` 和官方 `Frida Core 16.6.6 android-arm` devkit。默认模式操作探针自身创建的测试进程。

1. 取得上游 v0.16.0 源码并放到 `vendor/frida-rust`。在该目录应用 `frida-v0.16.0.patch`。
2. 解压官方 Android ARM Core devkit。为 bindgen 提供 devkit 头文件和 libclang，并配置 Android NDK r27c 的 API 27 ARMv7 linker。链接 `libfrida-core.a`、Android 系统库及 NDK 的 ARM compiler-rt builtins。Windows 下为 bindgen 提供正斜线分隔的路径。省略 `--export-dynamic`，让链接器保留实际引用的符号。
3. 交叉构建 `armv7-linux-androideabi` 后仅在 Rust 测试机运行。探针应打印 Core 版本、本机设备可用、测试脚本就绪和消息往返成功，正常退出。

未修改的官方封装在同一设备的消息测试中触发 SIGSEGV。隔离补丁修正了回调上下文类型，并在有二进制数据时才释放其引用。复测覆盖 JS 加载、消息往返、脚本卸载、会话断开及测试进程清理。

`xiaonexus-frida` 是由同一 Cargo 项目构建的运行时宿主。云端候选构建使用 `--bin xiaonexus-frida`，打包后由 Rust Resident 根据当前版本槽选择。生产模式使用 stdin 传递现有控制命令，语音 Hook 的 stdout 事件由 Supervisor 处理。Rust 分支沿用试运行窗口。

两种 Java 脚本验证模式专用于已安装 `V52.0.23` 的 Rust 测试机。先用设备上的 Agent 执行 `--stop-runtime` 并确认现有注入器退出，随后每次只运行一个模式。测试结束后删除 `/data/adb/xiaonexus/disabled` 并执行 Agent 的 `--start-resident` 恢复运行，同时检查 Supervisor 日志中的 `READY_PASS_ALL`。语音和 EFS 两个模式都要求 launcher PID 前后一致。

| 模式 | 预期回执 |
| --- | --- |
| `--voice-gate` | `VOICE_GATE_READY`、`VOICE_GATE_BLOCK_ACK`、`VOICE_GATE_DETACHED_LAUNCHER_STABLE` |
| `--efs` | `EFS_FLAGS_FALSE_READY_RESULT_HITS_<次数>_HOOKS_<数量>`、`EFS_DETACHED_LAUNCHER_STABLE` |

[实机结论和后续测试范围](../../docs/RUST_FRIDA_FEASIBILITY.md)
