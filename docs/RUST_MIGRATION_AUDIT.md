# XiaoNexus Rust Runtime Migration Audit

> 这是迁移前的核对记录。当前实现、验证进展和后续目标见 [Rust 迁移进度](RUST_MIGRATION_PROGRESS.md)。

## Scope and invariants

This branch migrates the on-device Go runtime to Rust. The official Frida 16.6.6 ARM injector and `runtime/frida/lx04_nexus_gate.js` are immutable inputs for this effort. Preserve the existing loopback HTTP contract, Frida stdin/stdout command protocol, logcat event interpretation, routing/fail-open behavior, update-slot safety, admin behavior, and Xiaomi device behavior. Keep the Go implementation on `main` as the A/B baseline.

Target device: Xiaomi LX04, Android 8.1, ARMv7 (armeabi-v7a).

## Verified repository/build facts

- The repository uses git submodule `legacy/XiaoSeek`, pinned by `scripts/prepare-legacy-variants.py` to commit `5c05b9ad090f21265a440160345ed54d95e24783`.
- The submodule URL is `https://github.com/jarod360/xiaoai-deepseek-lx04.git`.
- `prepare-legacy-variants.py` copies the pinned submodule into disposable `.build/legacy-agent-src`, then overlays the maintained XiaoNexus sources.
- The script copies `runtime/device-agent/*` into `client/cmd/xiaonexus-agent`, and `runtime/device-supervisor/*` into `client/cmd/xiaonexus-supervisor`.
- It injects `runtime/auth/cached_sid.go` and `runtime/auth/xiaomi_cached_auth.go` into the legacy `miservice` and `xiaobot` packages, and applies a guarded cached-SID-only login patch to `miservice/account.go`.
- `scripts/build-variants.sh` currently tests Go agent, supervisor and miservice packages, then cross-compiles both executables with `GOOS=linux GOARCH=arm GOARM=7 CGO_ENABLED=0`.
- The release workflow currently runs only on `jarod360/XiaoNexus` main. This experimental branch must not publish or overwrite production releases.

## Runtime executables and boundaries

### Agent (current Go source: runtime/device-agent)

Files copied into the agent command: `main.go`, `admin.go`, `admin.html`, `admin_rules.go`, `admin_xiaomi.go`, `update.go`, `update_verify.go`.

Observed responsibilities:
- Loopback HTTP receiver at `127.0.0.1:18765`: authenticated `POST /v1/query`, `GET /v1/health`, authenticated voice-update endpoint.
- Random 32-byte bearer token persisted as 64 lowercase hex characters with owner-only permissions.
- Strict JSON validation, dialog de-duplication, bounded answer execution, cancellation/generation tracking.
- DeepSeek/OpenAI-compatible chat and bounded web search, answer policy and Chinese speech formatting.
- Xiaomi account/device binding, cached SID refresh without password fallback, MIoT TTS.
- Local admin HTTP/TLS management, rules, credentials, event log, update staging, signature verification, slot cleanup and reboot controls.
- Doorbell priority checks and answer preemption.

### Supervisor (current Go source: runtime/device-supervisor)

Files copied into the supervisor command: `main.go`, `main_test.go`, `admin_rules_test.go`, `update_slot.go`, `update_slot_test.go`, `resident_recovery_test.go`.

Observed responsibilities:
- Singleton lock using nonblocking `flock`; validates the bearer token and script path.
- Requires `frida-inject --version` to equal exactly `16.6.6`.
- Finds exactly one zygote-owned `com.xiaomi.micolauncher` process from `/system/bin/ps -A`.
- Launches `frida-inject -p PID -s SCRIPT -i`; consumes stdout as Frida events and writes commands to stdin.
- Launches `logcat -v raw -T 1 MICO.cap:I *:S`; parses OEM ASR/knowledge events.
- Maintains router/dialog association, readiness and fail-open states; controls BLOCK/UNBLOCK/WAITBEGIN/WAITEND/DIRECT/UPDATE_OFFER and ARM-family commands.
- Calls Agent loopback endpoints, tracks answer receiver health, and validates update trial slots before committing.
- On stop, PID change, stream failure or JS exception, it exits fail-open; caller owns process restart policy.

## Legacy module dependency facts

Pinned module is `xiaobot`, Go 1.24.0. Its go.mod declares broad dependencies including Goja/Goja NodeJS, req/v3, zap, websocket, MP4/audio codecs, QUIC, uTLS and crypto/network packages. This is the full legacy module dependency set, not proof that every dependency is required by the XiaoNexus agent. Port only the transitive behavior actually used by the overlaid agent/supervisor.

The overlaid agent imports:
- `xiaobot`
- `xiaobot/deepseekweb`
- `xiaobot/jarvis/openai`
- `xiaobot/runtimeenv`
- `xiaobot/voiceanswer`

The Xiaomi setup overlay additionally imports `xiaobot/miservice`. Root `xiaobot` symbols used by the overlay include configuration loading, timezone setup, hardware command dictionary parsing, Xiaomi client creation, speaker binding and cached SID refresh. These must be mapped to actual source-level call graphs before deciding what to port; do not port unrelated legacy web UI, music, scheduler or JS-engine features merely because they live in the same Go module.

## Frida-RS reuse assessment

Frida-RS is a KernelSU module/supervisor for managing `frida-server`. XiaoNexus uses interactive `frida-inject` with stdin/stdout, plus concurrent logcat routing and a dialog state machine. Therefore Frida-RS is an architectural reference only; it is not a drop-in replacement and its server lifecycle loop cannot replace the XiaoNexus supervisor. Do not copy its source; its repository does not declare a standalone project license.

## Migration design

- Rust workspace will separate shared wire protocol, Agent, and Supervisor.
- Keep Frida executable and JavaScript outside Rust crates as pinned runtime assets.
- Preserve all externally observable paths, JSON fields, HTTP status codes, authentication, limits, and command strings.
- Use small, explicit modules; avoid adding async runtimes or UI frameworks unless required by measured feature needs.
- Keep legacy Go sources and their build path available for baseline comparison.
- The new build must produce ARMv7 Android/Linux binaries and must never trigger device deployment automatically.

## Validation gates

1. Protocol parity: request validation, health JSON, auth, duplicate handling and HTTP status behavior.
2. Agent parity: DeepSeek request/search limits, Xiaomi binding, TTS, admin authentication/rules, update signatures and rollback.
3. Supervisor parity: process selection, exact Frida version, pipes, logcat parsing, routing state machine, fail-open and slot trial.
4. Build parity: reproducible ARMv7 outputs; Frida and Hook SHA-256 unchanged.
5. Device A/B: test both boxes, then swap Go/Rust builds between devices to separate device variance from implementation variance. Compare task success, end-to-end latency, CPU, RSS/PSS, uptime, restart recovery, and native Xiaomi functions.

## Current status

- [x] Confirmed branch and pinned legacy submodule commit.
- [x] Confirmed Go build overlay and actual source copy paths.
- [x] Confirmed current Agent HTTP request and health contract from source.
- [x] Confirmed Frida injection and logcat process model.
- [ ] Complete full Go call-graph/dependency map and license inventory.
- [x] Implement shared query protocol validation, Agent rule validation, Supervisor OEM/Frida parsing, dialog router/expansion logic, and update-slot/audio-state helpers (source ports with unit tests; CI execution pending).
- [ ] Port Agent business and admin features.
- [ ] Port Supervisor state machine, including router/dialog state, concurrent Frida/logcat lifecycle and fail-open controls.
- [ ] Add isolated Rust ARMv7 build workflow.
- [ ] Run all automated parity tests and two-device A/B.

## First Rust implementation slice

Added `rust/crates/xiaonexus-protocol`:
- Rust request types match the Go `/v1/query` JSON fields and lowercase kinds.
- Validation mirrors the Go dialog ID (31–32 hex chars), query (1–600 Unicode scalar values), and previous-answer (maximum 1,600) constraints.
- Expansion prompt retains the original query and previous OEM answer.
- Unit tests cover refusal/direct acceptance, missing expansion context, invalid IDs, length limits and prompt construction.

Added initial `rust/crates/xiaonexus-supervisor` parser module:
- Parses final `SpeechRecognizer.RecognizeResult` and only the OEM `Template.General` card whose skill icon is `智能问答`.
- Parses Frida `gate_accepted`, ARM acknowledgements and ARM reason messages.
- Reproduces zygote-owned OEM PID selection and the exact `frida-inject -p PID -s SCRIPT -i` argument vector.
- Unit tests cover these protocol boundaries.

The Agent and Supervisor executable entrypoints intentionally exit with code 78 and print that they are not deployable. This prevents an incomplete Rust scaffold from being mistaken for a working replacement. The new workflow is isolated from the existing Go release workflow and is intended to run workspace tests plus Android API 27 ARMv7 smoke builds. No workflow result has yet been verified; source additions are not treated as passing tests.

## Open-source reuse check (GitHub)

- `johnlepikhin/miio-proto` is a Rust MIIO **LAN UDP device protocol** crate (MIT/Apache-2.0). Its README and source show UDP handshake plus AES-CBC packet transport; it does not implement Xiaomi cloud account login, cached SID/passToken renewal, MiCloud device discovery, MIoT cloud commands or the LX04 native TTS path. It is therefore not a substitute for XiaoNexus's `miservice` / Xiaomi cloud behavior. Its implementation also depends on Tokio full, so importing it would add an unnecessary runtime for the current cloud API scope.
- No complete Rust implementation was found in the GitHub code search that covers the specific Xiaomi account + MiCloud + MIoT TTS features used by this LX04 Agent. These interfaces will need a behavior-preserving Rust port with captured fixtures; no new unsupported protocol assumptions should be introduced.
- The DeepSeek/OpenAI-compatible portion is ordinary HTTPS JSON/SSE and can be implemented directly with a small Rust HTTP client and serde rather than importing a broad chatbot framework.
- The Frida-RS project remains a reference only: its `frida-server` service model is incompatible with XiaoNexus's interactive `frida-inject` pipe protocol.

## Current implementation boundary

The Rust workspace currently contains real, limited source ports for the shared query contract, admin rule validation, OEM/Frida message parsing, OEM PID selection, Frida argument construction, audio-state inspection, dialog correlation/expansion state machine, and update-slot trial commit. The two binary entrypoints remain deliberate non-deployable stubs (exit 78). The original Go programs are untouched and still define the production behavior.

GitHub commit/check inspection currently returns zero check runs for the latest branch commits. The local execution environment also has no `rustc` or `cargo`, so no successful Rust compilation or test run is claimed. The workflow file exists, but its successful execution must be observed before treating these ports as validated.

The latest source slice adds a Rust router port for the existing five-minute dialog retention, 12-second gate deadline, 60-second short-expansion context, five-minute explicit expansion context, 64-dialog cap, duplicate gating, and OEM knowledge-card correlation. This is still a source-level port only; the state machine has not yet been wired into the live process supervisor or run against the Go test corpus.


## 2026-11-27 validation follow-up

- A source-level review found a malformed literal `\n` sequence in the Rust update-slot unit test; this would have prevented Rust parsing. Fixed in commit `de6611c7acefa1535d93fe9b70809dd48c0fd19d`.
- The fix triggered GitHub Actions run [#17](https://github.com/jarod520/XiaoNexus/actions/runs/46053318995). At the time of this update, checkout succeeded and the stable Rust toolchain setup was still in progress; workspace tests and Android ARMv7 build had not yet started. No passing result is claimed.
- The current Rust binaries remain deliberate exit-78 placeholders. The next migration work must port the actual Agent service, Xiaomi account/session + MIoT speaker binding/TTS, DeepSeek/OpenAI-compatible request path, admin/config/update verification, and then connect the Supervisor's Frida injector and logcat event loop. The Frida 16.6.6 runtime and Hook JS remain excluded from migration.
- The legacy XiaoSeek submodule is pinned to `5c05b9ad090f21265a440160345ed54d95e24783`; the XiaoNexus Go runtime imports its `client/miservice`, `client/voiceanswer`, `client/deepseekweb`, `client/jarvis/openai`, and `client/runtimeenv` packages. These package call paths—not the whole unrelated upstream client—define the migration surface.

## 2026-11-28 verification and migration progress

### Branch and CI evidence

- Reviewed branch `rust-full-runtime`; source head before this documentation update: `426055b5002a57c51046fa0dd96de10deb9bcf59`.
- Rechecked workflow run [#17](https://github.com/jarod520/XiaoNexus/actions/runs/46053318995), head `de6611c7acefa1535d93fe9b70809dd48c0fd19d`: **failed**. Rust stable setup and workspace compilation completed; 11/12 Supervisor tests passed, while `rejects_compound_native_commands_and_stale_context` failed. Protocol tests (4/4) and Agent tests (3/3) passed. The failure prevented the NDK setup and Android ARMv7 build steps from running. This is not a successful workspace test or Android build.
- The failing Rust assertion expects `expand_unavailable` for a short expansion phrase after 61 seconds. The pinned Go source `runtime/device-supervisor/main.go` sets the short-expansion condition false after 60 seconds and then returns the ordinary `arm` action. The Go regression `TestBriefExpansionRequiresRecentKnowledge` only asserts that stale context does not produce `arm_expand`. **Required correction: align the Rust test expectation with Go (ordinary `arm`), not change the router behavior to satisfy the incorrect assertion.** This correction has not yet been applied or tested.
- The current workflow still has a `push` trigger for `rust/**` and the workflow file. To honor the agreed single manual CI run after local validation, do not push Rust source or workflow changes during development. Documentation-only changes under `docs/` do not match that workflow's configured path filter.

### Source-level findings

- The existing Rust router source implements the same short-context cutoff (60 seconds), explicit-context retention (up to five minutes), 12-second gate deadline and 64-dialog cap as the inspected Go implementation. This is source comparison only; it is not a runtime parity result.
- `xiaonexus-agent/src/token_store.rs` currently imports `std::os::unix::fs::{OpenOptionsExt, PermissionsExt}` unconditionally. This is valid for the intended Linux/Android runtime, but prevents compiling the crate natively on Windows. Decide and document the host test strategy before claiming Windows-native test support; a Linux/WSL host test or narrowly scoped platform abstraction is required. The Android ARMv7 target remains Linux-based.
- The token store's atomic temp-file/rename and mode-0600 behavior is only asserted by source tests; those tests have not been run successfully on this branch.
- The Agent and Supervisor binaries remain exit-78 placeholders. No deployable Rust runtime, complete Xiaomi cloud/MIoT/TTS port, AI request path, admin/update parity, or live Frida/logcat supervisor lifecycle has been completed.
- The current build scripts still stage the pinned `legacy/XiaoSeek` Go module and invoke Go tests/builds. Removing that submodule before the Rust replacement build, packaging and device acceptance are complete would break the existing build path.

### Progress ledger

| Area | Status | Evidence / next gate |
| --- | --- | --- |
| Shared protocol, rule validation, OEM/Frida parsers, router helpers, update-slot/audio helpers | Source port present; CI partially exercised | Fix the stale short-expand test; rerun all workspace tests locally |
| Xiaomi token persistence | Initial source only | Platform strategy, Go-format compatibility fixtures, permissions and atomic-write tests |
| Xiaomi account / OTP / cached SID / cloud MIoT / MiGPT codec | Not ported | Port behavior from pinned Go source and verify with captured fixtures |
| LX04 device initialization / speaker binding / TTS / playback | Not ported | Port actual `xiaobot` call graph used by `admin_xiaomi.go` |
| DeepSeek/OpenAI-compatible API and SSE | Not ported | Port request/stream/error/timeout behavior and tests |
| Agent HTTP/admin/update/doorbell integration | Not ported | Replace exit-78 stub and achieve protocol/admin/update parity |
| Supervisor process lifecycle and fail-open state machine | Partial helpers only | Wire injector stdin/stdout, logcat, health, signals, locking and slot rollback |
| ARMv7 build/package/install/update/rollback | Not implemented in Rust | Replace Go staging/build pipeline only after runtime parity |
| Two-device A/B and device acceptance | Not started for Rust | Same scenario matrix on both LX04 devices, then swap builds |

### Immediate next steps

1. Correct the stale short-expand Rust test to expect `arm`, preserving the Go implementation's 60-second behavior.
2. Resolve the host-platform decision for token-store tests; keep Android/Linux file-permission semantics explicit.
3. Continue the Xiaomi port in dependency order: token model/serialization fixtures → account login/OTP/cached SID → cloud MIoT and MiGPT codec → XiaoMi speaker binding/TTS.
4. Port the small AI HTTP/SSE path, then integrate Agent HTTP/admin/update behavior.
5. Wire the Supervisor runtime and only then replace the Go packaging path.
6. Run local format, workspace tests and Android ARMv7 build from the configured development machine. After every local gate passes, manually dispatch one CI run. Do not deploy until two-device A/B acceptance passes.

### Additional contract checks (2026-11-28)

- Compared the Rust `XiaomiTokens` / `SidToken` serde field names with the pinned Go `miservice/token_store.go` JSON tags. The persisted keys match: `user_name`, `device_id`, `user_id`, optional `c_user_id`, `pass_token`, `sids`, and per-SID `ssecurity` / `service_token`. This is a source-level schema match; round-trip tests have not yet run.
- The Go Agent query handler explicitly wraps the request body with `http.MaxBytesReader(..., 8192)` and rejects unknown JSON fields. Rust currently declares `MAX_REQUEST_BYTES = 8192`, but no Rust HTTP request handler exists and the constant is not yet enforced. The eventual Rust endpoint must enforce the byte cap before/while deserializing and reject unknown fields to preserve the Go contract.
- The pinned Go token store creates a same-directory temporary file, chmods it to 0600, syncs it and renames it. Rust's current implementation follows the same core persistence shape and additionally syncs the parent directory; this remains unverified by executed tests.

### Update-slot and Go parity review (2026-11-28)

- Compared Rust `update_slot.rs` with the pinned Go `runtime/device-supervisor/update_slot.go`. Version syntax, 15-second uninterrupted readiness window, 45-second deadline behavior, same-directory temp write, file sync, rename and directory sync are structurally aligned.
- **New high-priority defect:** Go `commitSlot` rejects an empty root before touching disk (`root == ""`). Rust `commit_slot` validates only the version. With an empty root, `root.join(".active-...")` and `root.join("active")` resolve relative to the process working directory; the rename can replace a working-directory `active` file before `File::open(root)` fails. Fix must reject an empty root before creating any file and add a regression test proving no cwd file is created or changed.
- The Rust slot temp-file allocation retries on an `AlreadyExists` error kind, which is preferable to Go's random temp-name allocation for deterministic tests; however, it must preserve the empty-root guard and verify failure cleanup.
- The audio dump parser mirrors the inspected Go state logic and the existing fixture cases, including ignoring historical player entries and detecting current recording sessions. This is static comparison only; no Rust tests have run.
- Rust `parse_oem_process_list`, `parse_arm_result`, `parse_arm_reason` and `parse_gate` match the inspected Go contracts on PID ancestry, 31/32-character dialog IDs, strict ACK values, uppercase diagnostic grammar and gate message type. The process scanner, Frida process lifecycle, logcat stream, BLOCK/UNBLOCK control and event loop are not yet ported; helper parity does not mean Supervisor runtime parity.
- The router's stale short-expand implementation matches Go: after the 60-second short-context window it falls back to ordinary `arm`. The current Rust test expecting `expand_unavailable` is the mismatch and remains uncorrected.
- Request DTO validation matches the Go rune-count limits and native-answer requirements at source level. The Rust endpoint still needs the Go decoder contract: 8192-byte body cap, unknown-field rejection and rejection of trailing JSON values.

### New immediate regression gates

1. `commit_slot("", "V51.8.0")` must fail before touching the current directory.
2. A pre-existing current-directory `active` file must remain byte-for-byte unchanged after the empty-root failure.
3. A valid non-empty slot root must still commit atomically after the 15-second healthy window.
4. A stale brief expansion at 61 seconds must return ordinary `arm`, and must not produce `arm_expand`.
5. A 31-character dialog ID must continue to pass OEM parsing, ARM ACK, gate correlation and routing without padding or aliasing.


### Additional router and token-store contract review (2026-11-28)

- Re-read the pinned Go supervisor router and current Rust `router.rs`. For a brief expansion utterance after 60 seconds, both implementations clear the `expand` flag and return ordinary `arm`. The Rust regression test still expects `expand_unavailable`; this is a test expectation defect, not a router implementation defect. Correct the assertion to `arm` and retain a separate assertion that the stale utterance never emits `arm_expand`.
- Compared the pinned Go `client/miservice/token_store.go` with Rust `xiaonexus-agent/src/token_store.rs`. JSON field names and SID field names match. However, Go's `encoding/json` leaves omitted struct fields at their zero values, while Rust currently requires `user_name`, `device_id`, `user_id` and `pass_token` to be present because they lack `#[serde(default)]`. Older or partial token files accepted by Go can therefore fail Rust deserialization. Add a sparse/legacy JSON fixture and default the corresponding fields if compatibility is required.
- The Go token store returns a not-exist error from `LoadToken()`; Rust returns `Ok(None)`. This is a legitimate API redesign only if every caller explicitly handles the semantic difference. Preserve it in the Rust API contract and test missing-file behavior.
- Rust `FileTokenStore::save(Some(...))` calls `create_dir_all(self.path.parent())`. For a bare relative filename, `Path::parent()` can be an empty path rather than `None`; this path needs a regression test and normalization to `.` before directory creation/open/sync. Current production default token paths are absolute, but relative CLI configuration paths must not be assumed impossible.
- Rust's Unix-only `OpenOptionsExt` / `PermissionsExt` imports are consistent with Android/Linux deployment, but native Windows compilation is not supported by this module as written. Select Linux/WSL for host tests or add a narrow platform abstraction; do not claim native Windows workspace tests.
- No runtime source was modified in this review. Findings are static; no Rust formatting, compilation, unit tests or Android build were run.


## Cloud source changes awaiting local validation (2026-11-28)

The following changes were made directly on `rust-full-runtime`; they are source edits plus regression tests, **not verified test results**:

- `xiaonexus-supervisor/src/update_slot.rs`: added an early empty-root rejection (`TrialError::InvalidRoot`) before any path join or filesystem operation, plus a regression test for the rejection.
- `xiaonexus-supervisor/src/router.rs`: corrected the stale brief-expansion test at 61 seconds to expect ordinary `arm`, matching the pinned Go behavior.
- `xiaonexus-agent/src/token_store.rs`: added serde defaults for Go-compatible omitted token fields; normalized an empty relative parent path to `.`; added sparse legacy JSON and bare-relative-filename tests. The Rust API intentionally continues to return `Ok(None)` for a missing token file, unlike Go's not-exist error; callers must handle this explicit API difference.
- `xiaonexus-protocol/src/lib.rs`: added strict query decoding with the 8192-byte cap, unknown-field rejection and trailing-JSON rejection tests. The future HTTP handler must call `decode_query_request`; merely defining the decoder does not wire it into a live server.

Local validation required before accepting this batch:
`cargo fmt --all -- --check`, `cargo test --workspace`, and the Android ARMv7 build. No Actions workflow was triggered and no device deployment was performed.


### Follow-up correction: nested SID defaults (2026-11-28)

- Extended the sparse legacy-token fixture to include a SID entry with omitted `ssecurity` and `service_token`, and added serde defaults to both `SidToken` fields. This matches Go's zero-value behavior for omitted nested struct fields.
- This is part of the same cloud source batch and remains pending local Cargo execution.

