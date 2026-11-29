# Rust 迁移进度与后续目标

更新日期：2026-11-29  
分支：`rust-full-runtime`  
实验版本：`V52.0.23`，目标设备为 LX04 / Android 8.1 / ARMv7（API 27）。

## 已迁移与本地验证

| 子系统 | Rust 实现 | 已验证 |
| --- | --- | --- |
| Agent | 请求验证、会话与密码、配置兼容、DeepSeek、联网搜索、小米登录与二次验证、MIoT TTS | Rust 工作区 55 项测试通过。真实小米授权、播报和 DeepSeek 仍须业务验收。 |
| Supervisor | 原厂进程识别、Frida 管道、语音路由、健康检查、升级试运行确认 | 路由测试及 103 项 Frida 回归通过。第二台设备冷启动后收到 Frida READY。 |
| Resident | 开机启动、无线 ADB、EFS 单次修复、进程监控与试运行回退 | 第二台 LX04 重启后，已核对无线 ADB、EFS 修复、Agent 与 Supervisor 自动启动。 |
| 管理 | Web HTTPS、原厂 OTA 设置、门铃总开关与北京时间勿扰 | 第二台验证首次改密、同源校验、门铃关闭时的端口 7979 规则、跨午夜勿扰重启恢复、原厂 OTA 状态读取。 |
| 发布工具 | Windows ADB 安装器、Rust 打包和 Ed25519 签名工具 | 本地已生成 Standard、Doorbell 两种 ARMv7 包，Windows 安装器通过无线 ADB 装好 Doorbell 包。 |
 
Frida 16.6.6、语音 Hook 和 EFS Hook 沿用已有实现。Magisk 开机入口只启动 Rust 常驻程序。Android 系统工具与外部 PiPup 接收器继续提供设备接口。历史 Go 实现留作行为基准和回退参考。

第二台安装与重启后，EFS Hook 记录三次定点中断。随后 10 秒采样中，原厂进程 PID 未变，EFS 线程增加 2 个 CPU tick 和 2 次写入。勿扰验证后恢复为门铃开启、定时勿扰关闭，保留 22:00–08:00 默认时段。

在第二台用本机测试接收器验证了门铃空闲、弹窗阻塞、结束后保护 8 秒和接收器断开后的恢复。两台 LX04 的 PiPup 都显示了无声视频，测试接收器已移除。来访语音及 Home Assistant 到手机和电视的并发推送仍需联调。

本地验证命令：

```text
cargo fmt --manifest-path rust/Cargo.toml --all -- --check
cargo test --manifest-path rust/Cargo.toml --locked --workspace
node tests/test_gate.js
node tests/test_native_wait.js
```

## 后续开发目标

1. 在第二台 LX04 完成小米账号与本机绑定、DeepSeek 试答、真实语音接管和 PiPup 音视频验收。分别验证门铃关闭、勿扰时段内与时段外，以及手机和电视的接收。
2. 用签名候选包验证在线检查、下载、试运行确认和异常回退。实机验证通过后再将 Rust 云构建接入正式发布渠道。
3. 检查冷启动、长期运行、网络抖动和原厂进程重启后的恢复。确认原厂语音可用，EFS 日志没有重新泛滥，诊断日志不会无界增长。
4. 补齐新手部署教程中的 Rust 安装和回退步骤。低层 Root/ADB 准备步骤继续维护在现有教程中。

[迁移核对历史](RUST_MIGRATION_AUDIT.md)

[Go 和 Rust 实机资源及静音视频对比](RUST_LX04_BENCHMARK.md) · [Frida Rust 绑定可行性与验收目标](RUST_FRIDA_FEASIBILITY.md)

经补丁修复的官方 Frida Rust 绑定通过隔离脚本、原有语音 Hook 的 READY 与 BLOCK 流程、EFS Hook 清理，以及 launcher 稳定性验证。关闭全量动态符号导出后，Rust 宿主同机空闲 PSS 为 24.71 MiB，现有注入器为 24.84 MiB。两者冷启动约 3.5 秒。V52.0.24 候选版使用 Rust 宿主，后续可比较裁剪版 Core 和实际语音延迟。

管理页改用桌面双列和手机单列，门铃推送与系统升级设置相邻，首次改密显示在设备概览之后。系统升级按钮简写为「保存」。使用本机 Edge 对模拟接口验证了登录、首次改密表单、门铃勿扰和系统升级设置的提交，以及窄屏布局。

第二台 LX04 通过无线 ADB 安装 V52.0.24 Doorbell，经空闲试运行后确认活动版本已切换。实机进程从版本槽运行 `xiaonexus-frida`，通过管理页登录、版本读取、门铃勿扰和系统升级状态检查。重启 XiaoNexus 服务后，EFS 再次返回标志关闭和 Hook 就绪，语音 Supervisor 返回 `READY_PASS_ALL`。原厂 launcher PID 未变，Rust Frida 宿主的当次空闲 PSS 为 24.70 MiB。安装器对大文件 ADB 上传采用更长时限，重试通过。

Home Mate 可作为独立语音入口的候选。其 Android Universal APK 包含 ARMv7 离线唤醒组件，可与局域网的 Full `hm-core` 配合，后者负责多轮对话、Home Assistant 与模型回退。LX04 需要先实测原厂小爱与 Android 网关的麦克风共用、原厂播报回声、门铃优先级和长时间内存占用。可先验收只读的 Home Assistant 状态查询，再验收独立唤醒及续听窗口。 [Home Mate](https://github.com/yes999zc/home-mate) · [Android 网关](https://github.com/yes999zc/home-mate-gateway-android)

## V52.0.25 裁剪 Core 和夜间显示

候选包采用源码裁剪的 ARMv7 Frida Core，保留 QuickJS 简化宿主和 Java Hook 支持。第二台同机三个对照轮次，完整 Core 与裁剪 Core 的 Rust 宿主空闲 PSS 分别为 24.75 和 8.93 MiB。绑定消息回执、现有语音脚本 READY、BLOCK 和退出清理均通过。 [构建与指标](RUST_FRIDA_FEASIBILITY.md)

门铃设置新增「时段内息屏」与「门铃视频时亮屏并提亮」，现有配置默认关闭这两项。同一时段可以仅息屏并保持门铃推送，也可以独立关闭门铃视频和播报。视频提亮只跟随已确认的门铃弹窗，关闭后恢复此前的背光或回到定时息屏。

第二台实机用无音轨视频验证了屏幕 OFF 和背光 0、许可视频唤醒并显示、视频关闭后返回息屏，以及低亮度 8 临时升至至少 100 再恢复。测试期间保留原厂勿扰设置，手机和电视推送设置无需参与。

2026-11-29，两台 LX04 的活动版本均已切换为 V52.0.25，均从版本槽运行裁剪 Core 的 Rust Frida 宿主。第二台重启服务后重新加载语音和 EFS Hook，完成了 10 分钟息屏观察。11 次采样背光均为 0，launcher 与常驻进程 PID 一致。Frida 宿主 PSS 保持 9,101 KiB，约 8.89 MiB，CPU 平均约为单核的 0.15%。

原 Go 设备使用云端 Doorbell 候选包迁移，试运行已提交。已对照迁移前备份核对管理密码文件、控制令牌及门铃推送设置，语音路由健康且就绪，HTTPS 管理页可访问。V52.0.22 版本槽与迁移前设备备份可用于回退。试装通过 ADB 执行，V52.0.25 当前是 Rust 分支候选。 [V52.0.25 云端构建](https://github.com/jarod520/XiaoNexus/actions/runs/46212455883)

V52.0.26 修复 Rust Frida 宿主未转交拒答接管事件的回归。语音脚本把结构化事件放入宿主现有的 stdout 消息，Supervisor 仍按原格式校验。等待提示改为「请稍候……」。两台运行中的 V52.0.25 均已回补脚本，保留回补前副本。用户在常用设备用月球环形山问题实测，确认等待提示和 DeepSeek 播报都已恢复。
