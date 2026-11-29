# XiaoNexus · 小爱智枢

XiaoNexus 为小米带屏音箱 LX04 提供 DeepSeek 接续。照常喊「小爱同学」，原厂继续负责语音识别、音乐、设备控制和日常服务。遇到已匹配的明确拒答，XiaoNexus 会显示「请稍候……」，随后用原厂页面展示答案，并由小爱播报。

**V52.0.26 起，XiaoNexus 主线已全面完成 Rust 重构。** 音箱端 Agent、Supervisor、开机常驻、管理与 OTA 服务，以及 Windows 安装器、打包、签名工具均由 Rust 实现。Frida 使用 Rust 宿主和裁剪过的 ARMv7 Core，保留 Frida C/Gum 引擎与 QuickJS 中的 JavaScript Hook。原厂 APK 和 PiPup 继续提供各自的设备能力。

[下载 Rust 正式版](https://github.com/jarod520/XiaoNexus/releases/latest) · [部署前先获取 Root ADB 步骤](docs/部署前先获取RootAdb步骤.md) · [安装与升级](docs/DEPLOYMENT.md) · [架构](docs/ARCHITECTURE.md) · [实机性能](#实机性能)

## 已实现的功能

| 功能 | 在 LX04 上的体验 |
| --- | --- |
| 拒答接续 | 关联同一轮原厂对话，符合接管条件时替换对应拒答，显示「请稍候……」并接上 DeepSeek 答案。 |
| 完善上轮回答 | 说「完善一下刚才的回答」，把能关联的上一轮知识问答交给 DeepSeek 重新整理。 |
| 原厂显示与播报 | 使用原厂等待动画、回答页面和小米 TTS，接续任务结束后释放状态。 |
| Web 管理 | 设置管理密码，绑定本机小米账号，配置 DeepSeek、试播、启停接管、编辑规则和查看状态。配置可从安装器提供的本机入口或已设证书的 HTTPS 页面完成。 |
| 门铃优先与勿扰 | Doorbell 版在 PiPup 门铃视频播放时暂停 AI 接管。可统一开关小爱端的门铃视频和来访语音，按北京时间设置跨午夜勿扰；手机和电视继续推送。 |
| 夜间显示 | 可独立开启定时息屏，允许播放的门铃视频可临时亮屏并提亮，结束后恢复先前状态。 |
| 原厂系统升级屏蔽 | 在管理页设置屏蔽小爱原厂系统升级，重启后沿用设置。 |
| XiaoNexus 在线升级 | 支持网页或语音检查、升级和清理旧版本。安装包经 Ed25519 签名校验，设备空闲后试运行，启动验证失败时回退。 |

项目在音箱本机处理事件、接管和管理，日常使用无需电脑常开。大模型推理和小米语音服务仍按各自的配置联网。

## 实机性能

以下两组对照是 LX04 上的分项测量。PSS 是按比例计入共享页面的进程内存，CPU 以单核满载为 100%。

| 测试项目 | 迁移或裁剪前 | Rust 实测 |
| --- | ---: | ---: |
| Agent、Supervisor、Resident 空闲 PSS | Go 30.61 MiB | 5.47 MiB（约低 82%） |
| 同三个进程的空闲 CPU | Go 4.45% | 1.91% |
| 同三个进程在静音视频播放期间的 CPU | Go 4.61% | 2.03% |
| Frida Rust 宿主文件大小 | 完整 Core 27.56 MB | 裁剪 Core 9.28 MB |
| Frida Rust 宿主空闲 PSS | 完整 Core 24.75 MiB | 裁剪 Core 8.93 MiB |
| Frida Rust 宿主启动到 Hook 就绪的中位数 | 完整 Core 3.38 秒 | 裁剪 Core 3.13 秒 |

Go 和 Rust 的进程对照使用 V52.0.22 和 V52.0.23，Frida 版本相同。Core 裁剪对照使用同一台 LX04 和同一份 Hook，交错测三轮。启动时间是 Hook 就绪时间，门铃和模型的端到端延迟需分别测量。[运行时对照](docs/RUST_LX04_BENCHMARK.md) · [Frida 裁剪实测](docs/RUST_FRIDA_FEASIBILITY.md#v52025-armv7-裁剪测试)

在正式版 **V52.0.26** 上，两台 LX04 各采样约 20.6 秒。Agent、Supervisor、Resident 和 Frida 四个进程合计空闲 PSS 为 **14.15–14.89 MiB**，合计 CPU 为 **单核的 2.19–2.34%**。这组采样只统计上述进程。

## 实机演示

https://github.com/user-attachments/assets/011178e0-f7f2-49d0-a0fc-03673a98d745

## 安装与首次使用

1. 准备已开启 root ADB 的 **LX04 / Android 8.1 / ARMv7** 和 Android Platform Tools。首次试装可先阅读 [部署前先获取 Root ADB 步骤](docs/部署前先获取RootAdb步骤.md)。
2. 下载并完整解压 [官方 Release](https://github.com/jarod520/XiaoNexus/releases/latest)。带 PiPup 门铃联动的设备选 **Doorbell**，其余选 **Standard**。安装包已包含 Frida。
3. 在解压目录打开 PowerShell。把 ADB 路径和设备序列号换成自己的，也可使用已连接的 `设备IP:5555`。

   ~~~powershell
   .\XiaoNexus-Install.exe install --adb 'D:\LX04\platform-tools\adb.exe' --device '<ADB 序列号>'
   ~~~

4. 打开安装器显示的本机管理页，首次登录后修改密码。按引导绑定本机小米账号，配置并测试 DeepSeek，听到试播后启用 AI 接管。
5. 已安装的设备可在管理页依次选择「检查更新」「下载并校验」「空闲时安装」，或对小爱说「检查更新」「立即升级」「当前版本」或「清理旧版本」。[详细部署说明](docs/DEPLOYMENT.md)

## 开发与发布

官方 `main` 发布 Rust 版。维护者同步更新 `VERSION` 和 `rust/VERSION` 后，GitHub Actions 构建 Standard 和 Doorbell 两种 ARMv7 安装包，运行 Rust 与 Hook 测试，再在受保护的发布环境中签名。设备从官方 Releases 获取签名更新。`jarod360/XiaoNexus` 同步源码。[构建变体](docs/BUILD_VARIANTS.md) · [云端发布](https://github.com/jarod520/XiaoNexus/actions/workflows/publish-lx04.yml)

Home Mate 在开发分支试验，目标是可配置的独立唤醒词、连续追问、Home Assistant 状态查询和 DeepSeek 备用问答。[Home Mate 开发进度](https://github.com/jarod520/XiaoNexus/blob/feature/home-mate/docs/HOME_MATE_INTEGRATION.md)

## 开源与致谢

XiaoNexus 借鉴了 XiaoSeek LX04 及社区项目的协议和基础研究。感谢 XiaoSeek LX04、axcom/xiaobot、axcom/ninego、MiService、Frida、mtkclient、Magisk 及各位贡献者。[XiaoSeek LX04](https://github.com/jarod360/xiaoai-deepseek-lx04) · [第三方代码与许可](THIRD_PARTY.md) · [署名](NOTICE)

项目新增代码适用仓库默认许可，第三方实现及原厂内容遵循各自许可。本项目与小米和 DeepSeek 无官方关联。[项目许可证](LICENSE)
