use crate::{
    admin,
    device::PushDnd,
    http::{Request, Response},
    model::{Model, Transport},
    runtime::{State, VERSION},
    updater::Updater,
    AdminRules,
};
use serde_json::{json, Value};
use std::{
    fs,
    sync::{atomic::Ordering, Arc},
    thread,
    time::{Duration, Instant},
};
fn empty() -> Response {
    Response::empty()
}
fn error(message: &str) -> Response {
    Response::text(503, message)
}
fn save_json(state: &State, name: &str, value: &impl serde::Serialize) -> Result<(), String> {
    let bytes = serde_json::to_vec(value).map_err(|_| "invalid configuration")?;
    xiaonexus_platform::atomic_write(&state.dir.join(name), &bytes, 0o600)
        .map_err(|_| "configuration save failed".into())
}
pub fn handle(state: &Arc<State>, r: &Request) -> Response {
    if r.method == "GET" && r.path == "/" {
        let mut response = Response::text(200, "");
        response.body = include_bytes!("../../../../runtime/device-agent/admin.html").to_vec();
        response.headers = vec![("Content-Type".into(), "text/html; charset=utf-8".into())];
        return response;
    }
    if !admin::valid_origin(r) {
        return Response::text(403, "invalid origin or content type");
    }
    let mut a = state.admin.lock().unwrap();
    if r.method == "POST" && r.path == "/admin/login" {
        let previous = a.session.clone();
        let response = a.login(r, &state.dir);
        if response.code == 204 {
            crate::xiaomi_setup::cancel(state, &previous);
        }
        return response;
    }
    if !a.authenticated(r) {
        return Response::text(401, "login required");
    }
    if r.method == "POST" && r.path == "/admin/password" {
        let previous = a.session.clone();
        let response = a.change_password(r, &state.dir);
        if response.code == 204 {
            crate::xiaomi_setup::cancel(state, &previous);
        }
        return response;
    }
    if r.method == "POST" && r.path == "/admin/logout" {
        crate::xiaomi_setup::cancel(state, &a.session);
        a.session.clear();
        return empty();
    }
    if r.method == "GET" && r.path == "/admin/status" {
        let mut update = state.updater.lock().unwrap().status.clone();
        if state.updater.lock().unwrap().pending() && !update.busy {
            update.state = "pending".into();
        }
        return Response::json(
            json!({"version":VERSION,"initial":a.credential.initial,"enabled":state.enabled.load(Ordering::Acquire),"events":a.events,"rules":*state.rules.read().unwrap(),"update":update,"model":state.model.read().unwrap().status(),"xiaomi":crate::xiaomi_setup::status(state,&a.session),"protected":r.protected(),"setup":state.setup.load(Ordering::Acquire),"modelTested":a.tested_model==a.session,"speakerTested":a.tested_speaker==a.session&&state.speaker_ready.load(Ordering::Acquire)}),
        );
    }
    let initial = a.credential.initial;
    let session = a.session.clone();
    drop(a);
    if initial {
        return Response::text(403, "请先修改初始管理密码。");
    }
    if r.path.starts_with("/admin/xiaomi/") {
        return crate::xiaomi_setup::handle(state, r, &session);
    }
    if r.path == "/admin/device/system-update" && matches!(r.method.as_str(), "GET" | "POST") {
        let deadline = Instant::now() + Duration::from_secs(8);
        let run = |name: &str, args: &[&str]| {
            let timeout = deadline.saturating_duration_since(Instant::now());
            if timeout.is_zero() {
                return Err("Android command timed out".into());
            }
            let mut cmd = xiaonexus_platform::android_command(name, args)
                .map_err(|_| "Android command unavailable")?;
            let bytes = xiaonexus_platform::bounded_command(&mut cmd, timeout, 1 << 20)
                .map_err(|_| "Android command failed")?;
            String::from_utf8(bytes).map_err(|_| "Android command output invalid".into())
        };
        let result = if r.method == "POST" {
            #[derive(serde::Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Input {
                blocked: bool,
            }
            let Ok(input) = serde_json::from_slice::<Input>(&r.body) else {
                return Response::text(400, "请选择系统升级设置");
            };
            crate::device::set_system_update(input.blocked, run)
        } else {
            crate::device::system_update_status(run)
        };
        return match result {
            Ok(s) => {
                if r.method == "POST" {
                    state.event(if s.blocked {
                        "system_update_blocked"
                    } else {
                        "system_update_allowed"
                    });
                }
                Response::json(json!(s))
            }
            Err(e) => error(&e),
        };
    }
    if r.path == "/admin/device/push-dnd" && matches!(r.method.as_str(), "GET" | "POST") {
        let mut current = state.dnd.lock().unwrap();
        if r.method == "POST" {
            let Ok(value) = serde_json::from_slice::<PushDnd>(&r.body) else {
                return Response::text(400, "请选择门铃推送设置");
            };
            if let Err(e) = value.validate() {
                return Response::text(400, &e);
            }
            if let Err(e) = crate::runtime::apply_dnd(&value) {
                let _ = crate::runtime::apply_dnd(&current);
                return error(&e);
            }
            if let Err(e) = save_json(state, "push-dnd.json", &value) {
                let _ = crate::runtime::apply_dnd(&current);
                return error(&e);
            }
            *current = value;
            // Remove the old executable after Rust has persisted and applied its replacement.
            let legacy = state
                .dir
                .parent()
                .unwrap()
                .join("service.d/zz-xiaonexus-push-dnd.sh");
            if legacy.exists() {
                let _ = fs::rename(legacy, state.dir.join("legacy-push-dnd.sh.backup"));
            }
            state.event("push_dnd_saved");
        }
        let mut value = json!(*current);
        value["timezone"] = json!("Asia/Shanghai");
        value["active"] = json!(current
            .active_at_unix(chrono::Utc::now().timestamp())
            .unwrap_or(false));
        return Response::json(value);
    }
    if r.method == "POST" && r.path == "/admin/rules" {
        let Ok(rules) = serde_json::from_slice::<AdminRules>(&r.body) else {
            return Response::text(400, "invalid rules");
        };
        if rules.validate().is_err() {
            return Response::text(400, "invalid rules");
        }
        if let Err(e) = save_json(state, "admin-rules.json", &rules) {
            return error(&e);
        }
        *state.rules.write().unwrap() = rules;
        state.event("rules_saved");
        return empty();
    }
    if r.method == "POST" && r.path == "/admin/rules/test" {
        let Ok(body) = serde_json::from_slice::<Value>(&r.body) else {
            return Response::text(400, "invalid test input");
        };
        let Ok(rules) = serde_json::from_value::<AdminRules>(body["rules"].clone()) else {
            return Response::text(400, "invalid test input");
        };
        let Some(reply) = body["reply"].as_str().filter(|s| s.len() <= 1024) else {
            return Response::text(400, "invalid test input");
        };
        if rules.validate().is_err() {
            return Response::text(400, "invalid rules");
        }
        let sample = crate::normalize_admin_reply(reply);
        return Response::json(
            json!({"matched":!sample.is_empty()&&rules.refusals.iter().any(|p|crate::normalize_admin_reply(p)==sample)}),
        );
    }
    if r.method == "POST" && matches!(r.path.as_str(), "/admin/model" | "/admin/model/test") {
        if !r.protected() {
            return Response::text(403, "请使用 HTTPS 或本机安全配置入口。");
        }
        let Ok(mut model) = serde_json::from_slice::<Model>(&r.body) else {
            return Response::text(400, "invalid model");
        };
        let previous = state.model.read().unwrap().clone();
        if model.key.is_empty() && model.endpoint == previous.endpoint {
            model.key = previous.key;
        }
        if !model.valid() {
            return Response::text(400, "invalid model");
        }
        if r.path.ends_with("/test") {
            let Ok(http) = crate::xiaomi::http_client(Duration::from_secs(20)) else {
                return error("model client unavailable");
            };
            let cancelled = || false;
            let mut transport = crate::model::HttpTransport {
                model: &model,
                http,
                deadline: Instant::now() + Duration::from_secs(20),
                cancelled: &cancelled,
            };
            let test = transport.chat(json!({
                "model": model.name,
                "messages": [{"role":"user","content":"只回答一个字：好"}],
                "max_tokens": 64,
                "stream": false,
            }));
            if !test.is_ok_and(|v| {
                v["choices"][0]["message"]["content"]
                    .as_str()
                    .is_some_and(|s| !s.trim().is_empty())
            }) {
                return error("模型连接测试失败。");
            }
            state.admin.lock().unwrap().tested_model = session;
            return empty();
        }
        if let Err(e) = save_json(state, "admin-model.json", &model) {
            return error(&e);
        }
        state.preempt();
        *state.model.write().unwrap() = model;
        state.admin.lock().unwrap().tested_model.clear();
        state.event("model_saved");
        return empty();
    }
    if r.method == "POST" && r.path == "/admin/speaker/test" {
        if !r.protected() {
            return Response::text(403, "请使用 HTTPS 或本机安全配置入口。");
        }
        if state.doorbell_blocked.load(Ordering::Acquire) {
            return error("门铃优先，请稍后试播。");
        }
        if state
            .native_speech("这是 XiaoNexus 的音箱播报测试。", &|| false)
            .is_err()
        {
            return error("音箱播报测试失败。");
        }
        state.admin.lock().unwrap().tested_speaker = session;
        return empty();
    }
    if r.method == "POST" && r.path == "/admin/routing" {
        let Ok(enabled) = serde_json::from_slice::<bool>(&r.body) else {
            return Response::text(400, "invalid routing state");
        };
        if enabled && state.setup.load(Ordering::Acquire) {
            let a = state.admin.lock().unwrap();
            if !r.protected()
                || a.tested_model != session
                || a.tested_speaker != session
                || !state.speaker_ready.load(Ordering::Acquire)
                || !state.model.read().unwrap().valid()
            {
                return Response::text(409, "请先测试模型连接和音箱播报。");
            }
        }
        if xiaonexus_platform::atomic_write(
            &state.dir.join("admin-routing.json"),
            if enabled { b"true" } else { b"false" },
            0o600,
        )
        .is_err()
        {
            return error("save failed");
        }
        if enabled {
            let pending = state.dir.join("setup-pending");
            if pending.exists() && fs::remove_file(pending).is_err() {
                return error("首次配置状态保存失败。");
            }
            state.setup.store(false, Ordering::Release);
        } else {
            state.preempt();
        }
        state.enabled.store(enabled, Ordering::Release);
        state.event(if enabled {
            "routing_enabled"
        } else {
            "routing_disabled"
        });
        return empty();
    }
    if r.path == "/admin/update/old-slots" && matches!(r.method.as_str(), "GET" | "POST") {
        let u = state.updater.lock().unwrap();
        let slots = match crate::old_slots::old_slots(&u) {
            Ok(s) => s,
            Err(e) => return Response::text(409, &e),
        };
        if r.method == "GET" {
            return Response::json(json!(slots));
        }
        let Ok(versions) = serde_json::from_slice::<Vec<String>>(&r.body) else {
            return Response::text(400, "请先读取旧版本列表。");
        };
        if versions.is_empty()
            || versions
                .iter()
                .any(|v| !slots.iter().any(|s| &s.version == v))
        {
            return Response::text(409, "旧版本列表已变化，请重新读取。");
        }
        for version in versions {
            if fs::remove_dir_all(u.root.join(version)).is_err() {
                return error("清理未全部完成，请重新读取剩余旧版本。");
            }
        }
        drop(u);
        state.event("old_updates_removed");
        return empty();
    }
    if r.method == "POST" && r.path.starts_with("/admin/update/") {
        let mode = r.path.trim_start_matches("/admin/update/");
        if !Updater::start(&state.updater, mode, "", None, None) {
            return Response::text(409, "update unavailable or already requested");
        }
        return empty();
    }
    if r.method == "POST" && r.path == "/admin/device/reboot" {
        if !matches!(serde_json::from_slice::<bool>(&r.body), Ok(true)) {
            return Response::text(400, "请先确认重启整台音箱。");
        }
        let mut u = state.updater.lock().unwrap();
        if u.status.busy || u.pending() || u.trial_unconfirmed() {
            return Response::text(409, "有更新或重启正在处理，请稍后再试。");
        }
        u.status.busy = true;
        u.status.state = "rebooting".into();
        drop(u);
        state.preempt();
        state.event("device_reboot_requested");
        let state = state.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_secs(1));
            if xiaonexus_platform::run_android("reboot", &[]).is_err() {
                state.event("device_reboot_failed");
            } else {
                thread::sleep(Duration::from_secs(15));
            }
            state.updater.lock().unwrap().status.busy = false;
        });
        return empty();
    }
    Response::text(404, "not found")
}
pub fn voice_update(state: &Arc<State>, r: &Request) -> Response {
    let Ok(mut mode) = serde_json::from_slice::<String>(&r.body) else {
        return Response::text(400, "invalid update request");
    };
    if !matches!(
        mode.as_str(),
        "check" | "apply" | "version" | "confirm" | "cleanup"
    ) {
        return Response::text(400, "invalid update request");
    }
    let dialog = r.header("x-xiaonexus-dialog").to_ascii_lowercase();
    if !dialog.is_empty() && !xiaonexus_protocol::valid_dialog_id(&dialog) {
        return Response::text(400, "invalid dialog");
    }
    if state.doorbell_blocked.load(Ordering::Acquire) {
        return error("doorbell prioritized");
    }
    let say = {
        let state = state.clone();
        Arc::new(move |text: String| {
            let _ = state.native_speech(&text, &|| state.doorbell_blocked.load(Ordering::Acquire));
        }) as Arc<dyn Fn(String) + Send + Sync>
    };
    if mode == "version" {
        let text = if crate::update::version(VERSION).is_ok() {
            format!(
                "XiaoNexus 当前版本是 {}。",
                VERSION.trim_start_matches('V').replace('.', "点")
            )
        } else {
            "当前运行 Rust 实验版本。".into()
        };
        thread::spawn(move || say(text));
        return empty();
    }
    if state.admin.lock().unwrap().credential.initial {
        return Response::text(403, "change initial password");
    }
    if mode == "cleanup" {
        let u = state.updater.lock().unwrap();
        let result = crate::old_slots::old_slots(&u).and_then(|slots| {
            let count = slots.len();
            for slot in slots {
                fs::remove_dir_all(u.root.join(slot.version))
                    .map_err(|_| "清理未全部完成，请稍后重试。")?;
            }
            Ok(count)
        });
        drop(u);
        let message = match result {
            Ok(0) => "没有可清理的旧版本。",
            Ok(_) => "旧版本已清理。",
            Err(_) => "当前无法清理旧版本，请稍后再试。",
        }
        .to_string();
        thread::spawn(move || say(message));
        return empty();
    }
    let expected = if mode == "confirm" {
        let mut u = state.updater.lock().unwrap();
        let Some(offer) = u
            .offer
            .take()
            .filter(|o| o.dialog == dialog && Instant::now() < o.expires)
        else {
            return Response::text(409, "update confirmation expired");
        };
        mode = "apply".into();
        Some(offer.manifest)
    } else {
        None
    };
    if !Updater::start(&state.updater, &mode, &dialog, expected, Some(say)) {
        return Response::text(409, "update unavailable or already requested");
    }
    empty()
}
