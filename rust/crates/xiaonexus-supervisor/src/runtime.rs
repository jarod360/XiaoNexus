use crate::{
    client::{Client, ReceiverStatus},
    router::{canon, RouteAction, Router},
    update_slot::{audio_dump_state, ReceiverHealth, SlotControl},
    *,
};
use std::{
    collections::HashMap,
    fs,
    io::{BufRead, BufReader, Read, Write},
    path::PathBuf,
    process::{Child, ChildStdin, Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, SyncSender},
        Arc,
    },
    thread,
    time::{Duration, Instant},
};

pub fn voice_update_mode(text: &str) -> &'static str {
    match canon(text).as_str() {
        "检查更新" | "小纽检查更新" => "check",
        "立即升级" | "小纽立即升级" => "apply",
        "当前版本" => "version",
        "清理旧版本" => "cleanup",
        _ => "",
    }
}
pub fn direct_query(text: &str, prefixes: &[String]) -> String {
    let text = text.trim();
    for prefix in prefixes {
        if prefix.is_empty() {
            continue;
        }
        let Some(head) = text.get(..prefix.len()) else {
            continue;
        };
        if head.to_lowercase() != prefix.to_lowercase() {
            continue;
        }
        let q = text[prefix.len()..]
            .trim_start_matches(|c: char| c.is_whitespace() || ":：,，".contains(c));
        if (1..=600).contains(&q.chars().count()) {
            return q.into();
        }
    }
    String::new()
}
fn oem_pid() -> Result<u32, String> {
    parse_oem_process_list(
        &xiaonexus_platform::run_android("ps", &["-A"])
            .map_err(|_| "OEM process list unavailable")?,
    )
}
struct ManagedChild(Child, bool);
impl Drop for ManagedChild {
    fn drop(&mut self) {
        if self.1 {
            let deadline = Instant::now() + Duration::from_millis(750);
            while Instant::now() < deadline {
                if self.0.try_wait().ok().flatten().is_some() {
                    return;
                }
                thread::sleep(Duration::from_millis(20));
            }
        }
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
enum Event {
    Inject(String),
    Oem(OemInstruction),
    Fatal,
}
fn scan(reader: impl Read + Send + 'static, tx: SyncSender<Event>, is_log: bool) {
    thread::spawn(move || {
        let mut reader = BufReader::new(reader);
        loop {
            let mut line = Vec::new();
            let count = reader
                .by_ref()
                .take(1024 * 1024 + 1)
                .read_until(b'\n', &mut line);
            if !matches!(count,Ok(n)if n>0) || line.len() > 1024 * 1024 {
                break;
            }
            let Ok(line) = String::from_utf8(line) else {
                continue;
            };
            let line = line.trim_end_matches(['\r', '\n']);
            let event = if is_log {
                parse_oem(line).map(Event::Oem)
            } else {
                Some(Event::Inject(line.into()))
            };
            if let Some(event) = event {
                if tx.send(event).is_err() {
                    return;
                }
            }
        }
        let _ = tx.send(Event::Fatal);
    });
}
struct Control {
    input: ChildStdin,
    enabled: bool,
    blocked: bool,
    waiting: String,
}
impl Control {
    fn send(&mut self, value: &str) -> Result<(), String> {
        writeln!(self.input, "{value}")
            .and_then(|_| self.input.flush())
            .map_err(|_| "Frida control write failed".into())
    }
    fn stop_wait(&mut self) -> Result<(), String> {
        if !self.waiting.is_empty() {
            let id = std::mem::take(&mut self.waiting);
            self.send(&format!("WAITEND {id}"))?;
        }
        Ok(())
    }
    fn block(&mut self, value: bool) -> Result<(), String> {
        if self.enabled && self.blocked != value {
            self.send(if value { "BLOCK" } else { "UNBLOCK" })?;
            self.blocked = value;
            if value {
                self.stop_wait()?;
            }
            eprintln!(
                "XIAONEXUS_ROUTING_{}",
                if value { "BLOCKED_PASS_ALL" } else { "RESUMED" }
            );
        }
        Ok(())
    }
    fn block_now(&mut self) -> Result<(), String> {
        if self.enabled {
            self.send("BLOCK")?;
            self.blocked = true;
            self.stop_wait()?;
        }
        Ok(())
    }
}
impl Drop for Control {
    fn drop(&mut self) {
        let _ = self.block_now();
    }
}
fn refresh(
    c: &mut Control,
    client: &Client,
    slots: &mut SlotControl,
    ready: bool,
    direct: &mut bool,
    offer: &mut String,
) -> Result<ReceiverStatus, String> {
    let s = client.status();
    let trial = slots.trial().is_some();
    slots
        .verify(
            ready,
            ReceiverHealth {
                healthy: s.healthy,
                no_global_mute: s.no_global_mute,
            },
            Instant::now(),
        )
        .map_err(|_| "update trial health verification failed")?;
    if trial && slots.trial().is_none() {
        eprintln!("XIAONEXUS_UPDATE_TRIAL_COMMITTED");
    }
    c.block(slots.trial().is_some() || !s.route_ready())?;
    if !s.agent_busy {
        c.send(&format!(
            "DIRECT {}",
            serde_json::to_string(&s.rules.direct).map_err(|_| "invalid direct rules")?
        ))?;
        *direct = true;
        if s.update_offer != *offer && valid_dialog_id(&s.update_offer) {
            c.send(&format!("UPDATE_OFFER {}", s.update_offer))?;
            *offer = s.update_offer.clone();
        }
    } else if *direct {
        c.send("DIRECT null")?;
        *direct = false;
    }
    if !c.waiting.is_empty() && s.waiting_dialog_id != c.waiting {
        c.stop_wait()?;
    }
    Ok(s)
}
fn try_direct(
    id: &str,
    claims: &mut HashMap<String, Instant>,
    r: &mut Router,
    client: &Client,
    c: &Control,
) {
    let Some(at) = claims.get(id).copied() else {
        return;
    };
    let Some(d) = r.dialogs.get_mut(id) else {
        return;
    };
    claims.remove(id);
    if d.routed
        || at.elapsed() > Duration::from_secs(3)
        || d.at.elapsed() > Duration::from_secs(3)
        || c.blocked
    {
        return;
    }
    let s = client.status();
    if !s.route_ready() || s.agent_busy || !voice_update_mode(&d.query).is_empty() {
        return;
    }
    let q = direct_query(&d.query, &s.rules.direct);
    if q.is_empty() {
        return;
    }
    d.routed = true;
    if client.submit(&RouteAction {
        kind: "direct",
        id: id.into(),
        query: q,
        answer: String::new(),
    }) {
        eprintln!("XIAONEXUS_DIRECT_ACCEPTED");
    }
}
pub fn run(
    injector: &str,
    script: &str,
    enabled: bool,
    client: &Client,
    stop: Arc<AtomicBool>,
) -> Result<i32, String> {
    let deadline = Instant::now() + Duration::from_secs(25);
    while !client.status().alive() {
        if stop.load(Ordering::Relaxed) {
            return Ok(0);
        }
        if Instant::now() >= deadline {
            return Err("answer receiver unavailable; no injection".into());
        }
        thread::sleep(Duration::from_secs(1));
    }
    let pid = oem_pid()?;
    let mut inject = ManagedChild(
        Command::new(injector)
            .args(frida_inject_args(pid, script))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| "Frida launch failed")?,
        injector.ends_with("/xiaonexus-frida"),
    );
    let mut c = Control {
        input: inject.0.stdin.take().unwrap(),
        enabled,
        blocked: true,
        waiting: String::new(),
    };
    let mut logcat = ManagedChild(
        Command::new("/system/bin/logcat")
            .args(["-v", "raw", "-T", "1", "MICO.cap:I", "*:S"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| "logcat launch failed")?,
        false,
    );
    let (tx, rx) = mpsc::sync_channel(256);
    scan(inject.0.stdout.take().unwrap(), tx.clone(), false);
    scan(logcat.0.stdout.take().unwrap(), tx, true);
    let mut r = Router::default();
    let mut ready = false;
    let mut activity = Instant::now();
    let mut claims = HashMap::new();
    let mut direct = false;
    let mut offer = String::new();
    let mut reason_last = String::new();
    let mut buffered = None;
    let root = std::env::var("XIAONEXUS_SLOT_ROOT").unwrap_or_default();
    let trial = std::env::var("XIAONEXUS_TRIAL_SLOT")
        .ok()
        .filter(|s| !s.is_empty());
    let mut slots = SlotControl::new(PathBuf::from(&root), trial, Duration::from_secs(45));
    let mut tick = Instant::now() + Duration::from_secs(1);
    while !stop.load(Ordering::Relaxed) {
        if Instant::now() >= tick {
            tick = Instant::now() + Duration::from_secs(1);
            claims.retain(|_, at: &mut Instant| at.elapsed() <= Duration::from_secs(3));
            if oem_pid()? != pid {
                return Err("OEM PID changed; detach and fail-open".into());
            }
            if enabled && (ready || slots.trial().is_some()) {
                let s = refresh(&mut c, client, &mut slots, ready, &mut direct, &mut offer)?;
                if !root.is_empty()
                    && slots.trial().is_none()
                    && ready
                    && s.alive()
                    && s.update_pending
                {
                    if buffered.is_none() {
                        buffered = rx.try_recv().ok();
                    }
                    let reason = if s.doorbell_blocked {
                        "doorbell"
                    } else if s.agent_busy || !c.waiting.is_empty() {
                        "answer-busy"
                    } else if activity.elapsed() < Duration::from_secs(60) || buffered.is_some() {
                        "recent-voice-activity"
                    } else {
                        let dump = xiaonexus_platform::run_android("dumpsys", &["audio"])
                            .unwrap_or_default();
                        let state = audio_dump_state(&dump);
                        if state == "idle" {
                            let now = client.status();
                            buffered = rx.try_recv().ok();
                            if now.alive()
                                && now.update_pending
                                && !now.agent_busy
                                && !now.doorbell_blocked
                                && buffered.is_none()
                            {
                                c.block_now()?;
                                return Ok(75);
                            }
                            "receiver-state-changed"
                        } else {
                            state
                        }
                    };
                    if reason != reason_last {
                        eprintln!("XIAONEXUS_UPDATE_WAIT reason={reason}");
                        reason_last = reason.into();
                    }
                } else {
                    reason_last.clear();
                }
            }
        }
        let event = if let Some(e) = buffered.take() {
            e
        } else {
            match rx.recv_timeout(tick.saturating_duration_since(Instant::now())) {
                Ok(e) => e,
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(_) => return Err("event streams ended".into()),
            }
        };
        match event {
            Event::Fatal => return Err("Frida or logcat stream ended; fail-open".into()),
            Event::Inject(line) => {
                if line == "XIAONEXUS_RECOGNIZE_ACTIVITY" {
                    activity = Instant::now();
                    continue;
                }
                if let Some(v) = line.strip_prefix("XIAONEXUS_MANAGEMENT:") {
                    if let Some((mode, id)) = v.split_once(':') {
                        if enabled
                            && ready
                            && !c.blocked
                            && valid_dialog_id(id)
                            && matches!(mode, "check" | "apply" | "version" | "cleanup")
                            && (mode != "cleanup" || slots.trial().is_none())
                        {
                            client.voice_update(mode, id);
                        }
                    }
                    continue;
                }
                if let Some(id) = line.strip_prefix("XIAONEXUS_UPDATE_CONFIRM:") {
                    if enabled && ready && !c.blocked && id == offer && valid_dialog_id(id) {
                        client.voice_update("confirm", id);
                    }
                    continue;
                }
                if let Some(id) = line.strip_prefix("XIAONEXUS_DIRECT:") {
                    if enabled && ready && valid_dialog_id(id) && claims.len() < 16 {
                        let id = id.to_ascii_lowercase();
                        claims.insert(id.clone(), Instant::now());
                        try_direct(&id, &mut claims, &mut r, client, &c);
                    }
                    continue;
                }
                if let Some(note) = line.strip_prefix("XIAONEXUS_GATE_NOTE:") {
                    if (1..=100).contains(&note.len())
                        && note
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"_. :-".contains(&b))
                    {
                        eprintln!("{line}");
                    }
                    continue;
                }
                if line.starts_with("XIAONEXUS_NATIVE_WAIT_")
                    && line.len() < 120
                    && line.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                {
                    eprintln!("{line}");
                    continue;
                }
                if let Some(ack) = parse_arm_result(&line) {
                    let mode = if r.dialogs.get(&ack.dialog_id).is_some_and(|d| d.expand) {
                        "EXPAND"
                    } else {
                        "REFUSAL"
                    };
                    let state = if ack.accepted { "ACCEPTED" } else { "REJECTED" };
                    eprintln!(
                        "XIAONEXUS_ARM_{mode}_{state} dialog8={}",
                        &ack.dialog_id[..8]
                    );
                    continue;
                }
                if let Some(reason) = parse_arm_reason(&line) {
                    eprintln!("XIAONEXUS_ARM_REASON:{reason}");
                    continue;
                }
                if line == "XIAONEXUS_READY" {
                    ready = true;
                    eprintln!("XiaoNexus injector READY_PASS_ALL");
                    if enabled {
                        refresh(&mut c, client, &mut slots, ready, &mut direct, &mut offer)?;
                    }
                    continue;
                }
                if serde_json::from_str::<serde_json::Value>(&line)
                    .ok()
                    .is_some_and(|m| m["type"] == "error")
                {
                    return Err("Frida JavaScript exception".into());
                }
                if let Some(id) = parse_gate(&line) {
                    if !enabled {
                        continue;
                    }
                    if c.blocked || !client.status().route_ready() {
                        c.block_now()?;
                        continue;
                    }
                    let a = r.gate(&id, Instant::now());
                    if a.kind.is_empty() {
                        c.block_now()?;
                        eprintln!("XIAONEXUS_GATE_UNMATCHED");
                        continue;
                    }
                    if !client.submit(&a) {
                        c.block_now()?;
                        eprintln!("XIAONEXUS_RECEIVER_SUBMIT_FAILED_PASS_ALL");
                        continue;
                    }
                    c.stop_wait()?;
                    c.send(&format!("WAITBEGIN {}", a.id))?;
                    c.waiting = a.id;
                }
            }
            Event::Oem(event) => {
                let mut s = ReceiverStatus::default();
                let management = event.kind == "asr" && !voice_update_mode(&event.text).is_empty();
                if event.kind == "asr" {
                    activity = Instant::now();
                    eprintln!("XIAONEXUS_FINAL_ASR_SEEN dialog8={}", &event.dialog_id[..8]);
                }
                if event.kind == "asr" && !management && ready && enabled && !c.blocked {
                    let now = client.status();
                    if !now.route_ready() {
                        c.block_now()?;
                    } else {
                        s = now;
                    }
                }
                r.expansions = s.rules.expansions.clone();
                let a = r.feed(event.kind, &event.dialog_id, &event.text, Instant::now());
                if management || a.kind.is_empty() || !ready || !enabled {
                    continue;
                }
                if event.kind == "asr" {
                    if canon(&event.text) == "测试续听" {
                        continue;
                    }
                    if !direct_query(&event.text, &s.rules.direct).is_empty() {
                        try_direct(&event.dialog_id, &mut claims, &mut r, client, &c);
                        continue;
                    }
                }
                if matches!(a.kind, "arm" | "arm_expand") {
                    if c.blocked {
                        continue;
                    }
                    if !s.route_ready() {
                        c.block_now()?;
                        continue;
                    }
                    c.send(&format!(
                        "REFUSALS {}",
                        serde_json::to_string(&s.rules.refusals)
                            .map_err(|_| "invalid refusal rules")?
                    ))?;
                    c.send(&format!(
                        "{} {}",
                        if a.kind == "arm_expand" {
                            "ARMEXP"
                        } else {
                            "ARM"
                        },
                        a.id
                    ))?;
                }
                if a.kind == "expand_unavailable" {
                    eprintln!("XIAONEXUS_EXPAND_CONTEXT_MISSING");
                }
            }
        }
    }
    Ok(0)
}
pub fn entry() -> Result<i32, String> {
    use fs2::FileExt;
    let mut injector = "/data/adb/xiaonexus/frida/frida-inject".to_string();
    let mut script = "/data/adb/xiaonexus/frida/lx04_nexus_gate.js".to_string();
    let mut token = "/data/adb/xiaonexus/control.token".to_string();
    let mut enabled = false;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--enable" => enabled = true,
            "--injector" => injector = args.next().ok_or("missing injector")?,
            "--script" => script = args.next().ok_or("missing script")?,
            "--token" => token = args.next().ok_or("missing token")?,
            _ => return Err("unknown supervisor option".into()),
        }
    }
    let key = fs::read_to_string(&token)
        .map_err(|_| "receiver token absent; fail-open")?
        .trim()
        .to_string();
    if key.len() != 64
        || !key
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err("invalid receiver token".into());
    }
    let mut options = fs::OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let lock = options
        .open(PathBuf::from(&token).with_file_name("supervisor.lock"))
        .map_err(|_| "supervisor lock unavailable")?;
    lock.try_lock_exclusive()
        .map_err(|_| "another XiaoNexus supervisor owns the lock")?;
    if !std::path::Path::new(&script).is_file() {
        return Err("Frida script unavailable".into());
    }
    let out = xiaonexus_platform::bounded_command(
        &mut Command::new(&injector).arg("--version"),
        Duration::from_secs(3),
        100,
    )
    .map_err(|_| "Frida unavailable")?;
    if out.trim_ascii() != b"16.6.6" {
        return Err("requires a Frida Core 16.6.6 Android ARM host".into());
    }
    let stop = Arc::new(AtomicBool::new(false));
    let signal = stop.clone();
    ctrlc::set_handler(move || signal.store(true, Ordering::Relaxed))
        .map_err(|_| "signal setup failed")?;
    let result = run(&injector, &script, enabled, &Client::new(key), stop);
    drop(lock);
    result
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn direct_and_management_grammar() {
        assert_eq!(voice_update_mode("小纽，检查更新！"), "check");
        assert_eq!(voice_update_mode("检查更新并关灯"), "");
        assert_eq!(direct_query("小纽：什么是光", &["小纽".into()]), "什么是光");
        assert_eq!(direct_query("小爱", &["longprefix".into()]), "");
    }
}
