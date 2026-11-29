# LX04 Rust 构建变体

| 变体 | 使用场景 |
| --- | --- |
| Standard | 没有使用 PiPup 门铃联动的 LX04 |
| Doorbell | 使用 PiPup 门铃联动的 LX04。Agent 在指定门铃弹窗播放和随后 8 秒内暂停 AI 接管。 |

两种包由同一 Rust 工作区交叉编译，包括 Windows 安装器、Android ARMv7 Agent、Supervisor、常驻入口和 Frida。

将两个 VERSION 文件更新为同一版本后提交到官方仓库 main。工作流编译 ARMv7 并运行 Rust 和 Hook 测试，通过后以 Ed25519 签名并公开两个厂型相同、变体不同的安装包及其更新清单。
