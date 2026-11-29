use crate::{
    http::{Request, Response},
    runtime::{Speaker, State},
    xiaomi::{matches_local, Xiaomi},
};
use serde_json::{json, Value};
use std::{
    fs,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, SyncSender},
        Arc,
    },
    thread,
    time::{Duration, Instant},
};
pub struct Setup {
    next: Instant,
    attempt: Option<Attempt>,
    sequence: u64,
}
struct Attempt {
    id: u64,
    session: String,
    cancel: Arc<AtomicBool>,
    deadline: Instant,
    done: bool,
    status: Value,
    otp: SyncSender<String>,
    select: SyncSender<String>,
}
impl Default for Setup {
    fn default() -> Self {
        Self {
            next: Instant::now(),
            attempt: None,
            sequence: 0,
        }
    }
}
pub fn status(state: &State, session: &str) -> Value {
    let setup = state.xiaomi_setup.lock().unwrap();
    let mut value = setup
        .attempt
        .as_ref()
        .filter(|a| a.session == session)
        .map(|a| {
            if !a.done && Instant::now() >= a.deadline {
                json!({"state":"expired"})
            } else {
                a.status.clone()
            }
        })
        .unwrap_or_else(|| json!({"state":""}));
    value["bound"] = json!(state.speaker_ready.load(Ordering::Acquire));
    value["saved"] =
        json!(state.dir.join("admin-xiaomi.json").exists() || !state.config.account.is_empty());
    value["reauthorize"] = json!(state.speaker_needs_auth.load(Ordering::Acquire));
    value
}
pub fn cancel(state: &State, session: &str) {
    let mut setup = state.xiaomi_setup.lock().unwrap();
    if let Some(a) = setup
        .attempt
        .as_mut()
        .filter(|a| a.session == session && !a.done)
    {
        a.cancel.store(true, Ordering::Release);
        a.status = json!({"state":"expired"});
    }
}
fn set_status(state: &State, id: u64, value: Value) {
    if let Some(a) = state
        .xiaomi_setup
        .lock()
        .unwrap()
        .attempt
        .as_mut()
        .filter(|a| a.id == id)
    {
        a.status = value;
    }
}
fn receive(
    rx: &Receiver<String>,
    cancel: &AtomicBool,
    deadline: Instant,
) -> Result<String, String> {
    loop {
        if cancel.load(Ordering::Acquire) || Instant::now() >= deadline {
            return Err("authorization expired".into());
        }
        match rx.recv_timeout(Duration::from_millis(200)) {
            Ok(value) => return Ok(value),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(_) => return Err("authorization expired".into()),
        }
    }
}
pub fn handle(state: &Arc<State>, r: &Request, session: &str) -> Response {
    if r.method != "POST" || !r.protected() {
        return Response::text(403, "请通过安全配置入口操作。");
    }
    let step = r.path.trim_start_matches("/admin/xiaomi/");
    if step == "cancel" {
        cancel(state, session);
        return Response::empty();
    }
    if step == "start" {
        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Input {
            #[serde(rename = "Account", alias = "account")]
            account: String,
            #[serde(rename = "Password", alias = "password")]
            password: String,
        }
        let Ok(input) = serde_json::from_slice::<Input>(&r.body) else {
            return Response::text(400, "请填写小米账号和密码。");
        };
        let account = input.account.trim().to_string();
        if account.is_empty()
            || account.len() > 160
            || input.password.is_empty()
            || input.password.len() > 256
        {
            return Response::text(400, "请填写小米账号和密码。");
        }
        state.admin.lock().unwrap().tested_speaker.clear();
        let mut setup = state.xiaomi_setup.lock().unwrap();
        if Instant::now() < setup.next
            || setup.attempt.as_ref().is_some_and(|a| {
                !a.done && !a.cancel.load(Ordering::Acquire) && Instant::now() < a.deadline
            })
        {
            return Response::text(409, "授权正在进行，或重试过于频繁。");
        }
        setup.sequence = setup.sequence.wrapping_add(1);
        let id = setup.sequence;
        let cancel = Arc::new(AtomicBool::new(false));
        let deadline = Instant::now() + Duration::from_secs(300);
        let (otp_tx, otp_rx) = mpsc::sync_channel(1);
        let (select_tx, select_rx) = mpsc::sync_channel(1);
        setup.next = Instant::now() + Duration::from_secs(15);
        setup.attempt = Some(Attempt {
            id,
            session: session.into(),
            cancel: cancel.clone(),
            deadline,
            done: false,
            status: json!({"state":"working"}),
            otp: otp_tx,
            select: select_tx,
        });
        drop(setup);
        let state = state.clone();
        thread::spawn(move || {
            authorize(
                state,
                id,
                account,
                input.password,
                cancel,
                deadline,
                otp_rx,
                select_rx,
            )
        });
        return Response::empty();
    }
    if matches!(step, "otp" | "select") {
        let Ok(value) = serde_json::from_slice::<String>(&r.body) else {
            return Response::text(400, "请求格式有误。");
        };
        let value = value.trim();
        let mut setup = state.xiaomi_setup.lock().unwrap();
        let Some(a) = setup.attempt.as_mut().filter(|a| {
            a.session == session
                && !a.done
                && !a.cancel.load(Ordering::Acquire)
                && Instant::now() < a.deadline
                && a.status["state"] == step
        }) else {
            return Response::text(409, "请刷新授权状态并检查输入。");
        };
        let valid = if step == "otp" {
            (4..=8).contains(&value.len()) && value.bytes().all(|b| b.is_ascii_digit())
        } else {
            a.status["devices"]
                .as_array()
                .is_some_and(|d| d.iter().any(|d| d["id"] == value))
        };
        if !valid {
            return Response::text(409, "请刷新授权状态并检查输入。");
        }
        let sender = if step == "otp" { &a.otp } else { &a.select };
        if sender.try_send(value.into()).is_err() {
            return Response::text(409, "请求正在处理。");
        }
        a.status = json!({"state":"working"});
        return Response::empty();
    }
    Response::text(404, "not found")
}
#[allow(clippy::too_many_arguments)]
fn authorize(
    state: Arc<State>,
    id: u64,
    account: String,
    password: String,
    cancel: Arc<AtomicBool>,
    deadline: Instant,
    otp: Receiver<String>,
    select: Receiver<String>,
) {
    let folder = match crate::auth::random_hex() {
        Ok(id) => format!("xiaomi-{id}"),
        Err(_) => {
            set_status(&state, id, json!({"state":"save_failed"}));
            return;
        }
    };
    let dir = state.dir.join(&folder);
    let mut saved = false;
    let result = (|| -> Result<(), String> {
        fs::create_dir(&dir).map_err(|_| "save failed")?;
        let mut client = Xiaomi::bootstrap(&dir.join(".mi.token"), &account)?;
        client.login_password(&password, |method| {
            set_status(&state, id, json!({"state":"otp","method":method}));
            receive(&otp, &cancel, deadline)
        })?;
        if cancel.load(Ordering::Acquire) || Instant::now() >= deadline {
            return Err("authorization expired".into());
        }
        let devices = client
            .devices()
            .map_err(|_| "Xiaomi device list unavailable")?;
        let serial =
            xiaonexus_platform::run_android("getprop", &["ro.serialno"]).unwrap_or_default();
        let mac = fs::read_to_string("/sys/class/net/wlan0/address").unwrap_or_default();
        if serial.trim().is_empty() && mac.trim().is_empty() {
            return Err("local_identity_unavailable".into());
        }
        let local: Vec<_> = devices
            .into_iter()
            .filter(|d| matches_local(d, serial.trim(), mac.trim()))
            .collect();
        if local.is_empty() {
            return Err("local_speaker_not_found".into());
        }
        if local.len() != 1 {
            return Err("local_identity_ambiguous".into());
        }
        let device = &local[0];
        let name = if !device.alias.is_empty() {
            &device.alias
        } else if !device.name.is_empty() {
            &device.name
        } else {
            "LX04"
        };
        set_status(
            &state,
            id,
            json!({"state":"select","devices":[{"id":device.did,"name":name}]}),
        );
        let did = receive(&select, &cancel, deadline)?;
        if did != device.did {
            return Err("device_failed".into());
        }
        client
            .renew_cached_sid("xiaomiio")
            .map_err(|_| "Xiaomi speaker service unavailable")?;
        let mut setup = state.xiaomi_setup.lock().unwrap();
        let a = setup
            .attempt
            .as_mut()
            .filter(|a| {
                a.id == id && !a.cancel.load(Ordering::Acquire) && Instant::now() < a.deadline
            })
            .ok_or("authorization expired")?;
        let binding =
            json!({"Account":account,"Password":password,"DID":did,"TokenDirectory":folder});
        xiaonexus_platform::atomic_write(
            &state.dir.join("admin-xiaomi.json"),
            binding.to_string().as_bytes(),
            0o600,
        )
        .map_err(|_| "save failed")?;
        state.preempt();
        *state.speaker.lock().unwrap() = Some(Speaker {
            client,
            did,
            refresh_at: None,
        });
        state.speaker_ready.store(true, Ordering::Release);
        state.speaker_needs_auth.store(false, Ordering::Release);
        a.status = json!({"state":"authorized"});
        a.done = true;
        saved = true;
        Ok(())
    })();
    if let Err(error) = result {
        let (status, code) = if cancel.load(Ordering::Acquire) || Instant::now() >= deadline {
            ("expired", None)
        } else {
            login_failure(&error)
        };
        if status == "rate_limited" {
            state.xiaomi_setup.lock().unwrap().next = Instant::now() + Duration::from_secs(300);
        }
        set_status(&state, id, json!({"state":status,"code":code}));
    }
    if let Some(a) = state
        .xiaomi_setup
        .lock()
        .unwrap()
        .attempt
        .as_mut()
        .filter(|a| a.id == id)
    {
        a.done = true;
    }
    if !saved {
        let _ = fs::remove_dir_all(dir);
    }
}

fn login_failure(error: &str) -> (&str, Option<i64>) {
    if let Some(code) = error
        .strip_prefix("Xiaomi login rejected (code ")
        .and_then(|s| s.strip_suffix(')'))
        .and_then(|s| s.parse().ok())
    {
        return ("login_rejected", Some(code));
    }
    if let Some(code) = error
        .strip_prefix("Xiaomi account service HTTP ")
        .and_then(|s| s.parse().ok())
    {
        return ("account_http_failed", Some(code));
    }
    let status = match error {
        "Xiaomi login rate limited (code 70022)" => "rate_limited",
        "manual verification required" => "manual_verification",
        "Xiaomi verification network request failed" => "login_network_failed",
        "Xiaomi device list unavailable" => "device_list_failed",
        "Xiaomi speaker service unavailable" => "speaker_service_failed",
        "local_identity_unavailable"
        | "local_speaker_not_found"
        | "local_identity_ambiguous"
        | "device_failed" => error,
        "save failed" => "save_failed",
        _ => "login_failed",
    };
    (status, None)
}

#[cfg(test)]
mod tests {
    use super::login_failure;

    #[test]
    fn login_status_distinguishes_safe_codes_without_echoing_errors() {
        assert_eq!(
            login_failure("Xiaomi login rejected (code 70016)"),
            ("login_rejected", Some(70016))
        );
        assert_eq!(
            login_failure("Xiaomi account service HTTP 403"),
            ("account_http_failed", Some(403))
        );
        assert_eq!(
            login_failure("Xiaomi login rate limited (code 70022)"),
            ("rate_limited", None)
        );
        assert_eq!(
            login_failure("Xiaomi verification network request failed"),
            ("login_network_failed", None)
        );
        assert_eq!(
            login_failure("unclassified error contains private detail"),
            ("login_failed", None)
        );
    }
}
