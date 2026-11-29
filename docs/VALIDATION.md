# 实机验证：只保留决定当前进度的证据

> 2026-11-29 Rust 实机进度与后续验收见 [Rust 迁移进度](RUST_MIGRATION_PROGRESS.md)。下文早期记录保留当时的测试状态。

**设备：小米 LX04，Android 8.1 / ARMv7。实机版本：V51.2 Doorbell；仓库 V51.3 的额外改动不等于设备已经更新。** 总体进度与后续入口见 [CURRENT_STATE.md](CURRENT_STATE.md)。

## 已通过

| 节点 | 可支持的结论 |
| --- | --- |
| 旧方案量化证明（v50.2） | 一轮手工授权：拒答 PCM **142/142** 包丢弃（162,432 B）；独立 DeepSeek PCM **973/973** 包放行（1,119,744 B）；EOF/Owner 完成、错误 0；“请稍后”与全屏滚动由用户亲测 |
| V51.2 文件与认证 | 新旧安装隔离；Frida 16.6.6 ARM32 可执行且本地/设备 SHA256 相同；旧 `disabled` 退出与音频恢复流程验证；新 `/v1/health` 授权返回 `ready=true`、`no_global_mute=true` |
| 新 Frida 观察模式 | 无 `--enable` 的 15 秒与 60 秒测试均 READY；正常退出、无新的 Supervisor/inject 进程残留、OEM PID 不变；用户确认时间/天气/音量正常 |
| **V51.2 自动拒答接管** | 一轮真实 `--enable`：用户确认“请稍后”、DeepSeek 自动接管、声音和全屏文字均正常；原厂主进程未重启，Frida 测试退出无残留；新 Agent 累计日志 `mode=refusal` 命中 1 次 |

**证据限制：** V51.2 尚未获得与 v50.2 同等的逐包 PCM/EOF 计数；`mode=refusal` 为日志文件累计 grep 次数，不是严格按该轮 dialogId 关联。单轮成功不等于八种话术或长期稳定全部通过。

## 未通过或尚未验收

- **上一轮回答完善：** 测试结束 `EXPAND_TTS_LOG_COUNT=0`，尽管出现“请稍后”。第一轮原厂回答被用户中途唤醒打断；“请稍后”可能来自普通 refusal，并不构成 expand 成功证据。
- **唤醒与 ASR 体验：** 随后用户观察到唤醒迟缓、多次无反应及语音输入不完整。根因未明，不能仅凭发生在 Frida 实验后就判定 Frida 导致。
- **待做：** 门铃弹窗实际抢占、连续对话、明确完整的知识卡片关联、八种拒答覆盖、OEM 重启/Frida 断链处理、长时稳定和开机/回滚验收。

## 资源与故障基线（2026-11-04）

空闲、无新 Frida-inject 附加的 10 秒 `/proc` 采样：原厂主进程 **584 ticks** / RSS **148,800 kB** / 99 线程；新 Agent **22 ticks** / RSS **18,536 kB**；旧 frida-server **0 ticks**。另一轮 10 秒线程采样：原厂 `efs-base` **300 ticks**、`HeapTaskDaemon` **44 ticks**。

较早 **300 秒** 的 `dumpsys cpuinfo` 窗口：`logd` **207%**、`MiVpmService` **100%**、`micolauncher` **47%**、`xiaonexus-agent` **1.5%**；Load 15.64/15.29/14.76。**不同窗口不可混合推断因果。** 原始 6000 行日志关键字统计未见 ANR/Crash/内存错误，未在特定音频 E/W 标签中发现匹配项；不等于没有语音异常。

原始数据只保存在 `D:\Codex\XiaoNexus\V51.2\diagnostics`，不上传原始对话日志。下一轮先排查 `logd`、`MiVpmService`、`efs-base` 是否持续高负载，再用三组受控附加测 Frida 的增量成本。操作顺序见 [CURRENT_STATE.md](CURRENT_STATE.md)。

## 从历史失败保留的一条设计约束

历史 v50.1 仅识别部分拒答全文，导致一条真实拒答未被接管；之后从原厂日志识别并固定八条全文。必须坚持 **来源为 Recognize + 同 dialogId + 完整拒答文本 + PCM Owner 条件**；不使用“我还不会”等模糊前缀。八条原文与具体 Hook 详见 [ARCHITECTURE.md](ARCHITECTURE.md)。更早 v48/v49 的逐条实验流水保留在 Git 历史和 `experiments/v50.2/`，不再作为当前主文档重复维护。

---

## Rust full-runtime migration validation status (2026-11-28)

This section is separate from the historical Go/V51.x device evidence above. It does not imply that a Rust build has been installed on an LX04.

- Branch: `rust-full-runtime`; reviewed source head before this doc update: `426055b5002a57c51046fa0dd96de10deb9bcf59`.
- Last observed Rust workflow: [run #17](https://github.com/jarod520/XiaoNexus/actions/runs/46053318995), **failure**. Workspace compilation succeeded, but 1 of 12 Supervisor tests failed. Protocol tests passed 4/4 and Agent tests passed 3/3. Android NDK setup/build was skipped because the workspace test step failed.
- Confirmed mismatch: Rust stale-short-expand test expects `expand_unavailable`; the Go implementation returns `arm` after the 60-second short-context window. Fix the test expectation to preserve Go behavior; do not weaken or change the runtime logic merely to make the test green.
- Host portability issue: the Rust token store unconditionally imports Unix-only filesystem extension traits. Native Windows tests will not compile until the implementation is cfg-gated or tests are run on Linux/WSL. Android ARMv7 itself is a Linux target.
- Rust Agent and Supervisor entrypoints are still deliberate exit-78 stubs. No Rust device install, two-device A/B, or full runtime parity has passed.
- Automatic push CI is still enabled for `rust/**` and the Rust workflow file. Development source pushes are therefore paused; the workflow should be switched to manual-only at the final controlled validation point, followed by one explicit manual run.

**Current gate:** static source comparison and documentation audit only. Local Rust format/test/build has not been run in this execution environment. Do not interpret this section as a passing test report.

### Additional source-level verification (2026-11-28)

- Go/Rust update-slot comparison found an empty-root safety mismatch: Go rejects an empty slot root before writing; Rust currently does not. This was a high-priority source defect. The cloud patch now rejects an empty root before any filesystem operation and adds a regression test; local test execution is still required before acceptance.
- Audio dump parsing, OEM PID ancestry, Frida argument construction and machine diagnostic parsing were compared against Go source. The inspected helper logic is structurally aligned, but the actual process/event-loop runtime is still absent in Rust.
- No additional Rust tests or builds were executed in this environment. The only executable test evidence remains the historical Actions #17 result described above; no new CI run was triggered.


### Router / token-store follow-up (2026-11-28)

本轮仍为源码静态对照，未运行编译或测试。

- [x] 已修正 Rust stale brief-expand 测试：61 秒时预期普通 `arm`，与 Go 一致；仍需本地执行测试确认。
- [x] 已为 Token JSON 顶层字段及 SID 子字段增加 serde 默认值，并加入稀疏旧格式 fixture；仍需本地执行测试确认。
- [x] 已明确 Rust API 对缺失文件返回 `Ok(None)`，与 Go not-exist error 不同；后续调用方必须显式按 Rust 契约处理。
- [x] 已将裸相对文件名的空 parent path 规范化为 `.`，并加入保存/读取/删除测试；仍需本地执行测试确认。
- [ ] 主机测试使用 Linux/WSL，或实现最小平台隔离。当前 TokenStore 无条件引用 Unix 文件权限扩展，不能直接声称支持 Windows 原生编译。
- [ ] TokenStore 仍待本地测试；当前仅完成源码层兼容修正，不标记为验证完成。

**本轮结论：** Rust token JSON 键名与 Go 对齐，但缺失字段反序列化行为、缺失文件 API 语义和裸相对路径处理仍有差异/风险。没有修改运行时代码，没有触发 Actions。


### Cloud code batch awaiting local validation (2026-11-28)

本批代码已直接提交到 `rust-full-runtime`，但没有在云端执行 Cargo，也没有触发 Actions。以下均为“已修改、待本地验证”，不是“测试通过”。

| 文件 | 改动 | 本地验证重点 |
| --- | --- | --- |
| `xiaonexus-supervisor/src/update_slot.rs` | 空 slot root 在任何文件操作前返回 `InvalidRoot` | 空 root 拒绝；有效目录仍能原子提交 |
| `xiaonexus-supervisor/src/router.rs` | 61 秒过期简短扩展预期改为 `arm` | stale brief expand 不产生 `arm_expand` |
| `xiaonexus-agent/src/token_store.rs` | Go 旧 JSON 顶层及 SID 子字段缺失时默认零值；裸相对文件名 parent 规范化为 `.` | 稀疏嵌套 JSON、相对路径保存/读取/删除、0600 权限、原有 round-trip |
| `xiaonexus-protocol/src/lib.rs` | 新增 `decode_query_request`：8192 字节上限、拒绝未知字段和尾随 JSON | 正常请求、8193 字节、未知字段、两个连续 JSON 值 |

注意：`decode_query_request` 已实现，但当前 Rust Agent 仍是 exit-78 stub；后续真实 HTTP Handler 必须实际调用它，不能把 decoder 的存在当成端点已完成。

本地请在 Linux/WSL Rust 环境执行：

```sh
cd /mnt/d/Codex/XiaoNexus/rust
cargo fmt --all -- --check
cargo test --workspace
```

Android ARMv7 构建仍需按仓库现有 workflow 的 NDK/target 配置执行；先不要手动触发 Actions。将本地完整输出反馈后再处理失败项。

