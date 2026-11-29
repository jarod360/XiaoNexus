# XiaoNexus Rust LX04

`rust-full-runtime` 提供 Android 8.1 ARMv7 实验版。功能状态与实机验收见 [Rust 迁移进度](../docs/RUST_MIGRATION_PROGRESS.md)。

工作区包含 Agent、Supervisor、共享协议、平台工具以及负责安装、打包和签名的主机工具。Frida 注入器及 Hook 脚本沿用原实现。

```text
cargo fmt --all -- --check
cargo test --locked --workspace
```

分支工作流编译 Windows 安装器、运行回归测试并产出 Standard 和 Doorbell 测试包。测试包的版本号在 `rust/VERSION`，正式升级仍使用主分支的发布流程。
