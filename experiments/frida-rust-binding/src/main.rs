use frida::{DeviceManager, Frida, Message, ScriptHandler, ScriptOption};
use std::fs;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Sender};
use std::time::Duration;

struct Fixture(Child);
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct Handler(Sender<String>);
impl ScriptHandler for Handler {
    fn on_message(&mut self, message: &Message, _: Option<Vec<u8>>) {
        if let Message::Other(payload) = message {
            if let Some(raw) = payload.get("data").and_then(|v| v.as_str()) {
                if let Ok(value) = serde_json::from_str::<serde_json::Value>(raw) {
                    if let Some(text) = value["payload"]["probe"].as_str() {
                        let _ = self.0.send(text.to_owned());
                    }
                }
            }
        }
    }
}

struct HookHandler(Sender<String>);
impl ScriptHandler for HookHandler {
    fn on_message(&mut self, message: &Message, _: Option<Vec<u8>>) {
        if let Message::Error(_) = message {
            let _ = self.0.send("script error".into());
        }
        let Message::Other(message) = message else {
            return;
        };
        let Some(raw) = message.get("data").and_then(|value| value.as_str()) else {
            return;
        };
        let Ok(value) = serde_json::from_str::<serde_json::Value>(raw) else {
            return;
        };
        if value["payload"][0].as_str() != Some("frida:stdout") {
            return;
        }
        let Some(event) = value["payload"][1].as_str().map(str::trim) else {
            return;
        };
        if matches!(
            event,
            "XIAONEXUS_READY"
                | "XIAONEXUS_ROUTE_BLOCKED"
                | "XIAONEXUS_EFS_FLAGS_FALSE"
                | "XIAONEXUS_EFS_READY"
        ) || event.starts_with("XIAONEXUS_EFS_RESULT_HITS_")
        {
            let _ = self.0.send(event.into());
        }
    }
}

fn check_hook(efs: bool) -> Result<(), Box<dyn std::error::Error>> {
    let base = Path::new("/data/adb/xiaonexus");
    assert!(
        base.join("disabled").is_file(),
        "normal runtime must be stopped"
    );
    assert_eq!(
        fs::read_to_string(base.join("updates/active"))?.trim(),
        "V52.0.23"
    );
    let hook_path = if efs {
        "resident/efs_recover.js"
    } else {
        "updates/V52.0.23/frida/lx04_nexus_gate.js"
    };
    let source = fs::read_to_string(base.join(hook_path))?;
    let ui = unsafe { Frida::obtain() };
    assert_eq!(Frida::version(), "16.6.6");
    let manager = DeviceManager::obtain(&ui);
    let device = manager.get_local_device()?;
    let injector = Command::new("/system/bin/toybox")
        .args(["pidof", "frida-inject"])
        .output()?;
    assert!(!injector.status.success() && injector.stdout.is_empty());
    let launcher = Command::new("/system/bin/toybox")
        .args(["pidof", "com.xiaomi.micolauncher"])
        .output()?;
    assert!(launcher.status.success());
    let pid = std::str::from_utf8(&launcher.stdout)?
        .trim()
        .parse::<u32>()?;
    verify_launcher(pid)?;
    let session = device.attach(pid)?;
    let mut options = ScriptOption::new();
    let mut script = session.create_script(&source, &mut options)?;
    let (tx, rx) = mpsc::channel();
    script.handle_message(HookHandler(tx))?;
    let result = (|| -> Result<(), Box<dyn std::error::Error>> {
        script.load()?;
        if efs {
            if rx.recv_timeout(Duration::from_secs(8))? != "XIAONEXUS_EFS_FLAGS_FALSE"
                || rx.recv_timeout(Duration::from_secs(4))? != "XIAONEXUS_EFS_READY"
            {
                return Err("EFS Hook did not confirm flags and Java hook readiness".into());
            }
            let event = rx.recv_timeout(Duration::from_secs(10))?;
            let (hits, hooks) = event
                .strip_prefix("XIAONEXUS_EFS_RESULT_HITS_")
                .and_then(|result| result.split_once("_HOOKS_"))
                .ok_or("EFS Hook did not confirm removal of temporary hooks")?;
            let hits = hits.parse::<u8>()?;
            let hooks = hooks.parse::<u8>()?;
            if hits > 9 || !(1..=2).contains(&hooks) {
                return Err("unexpected EFS Hook counters".into());
            }
            println!("EFS_FLAGS_FALSE_READY_RESULT_HITS_{hits}_HOOKS_{hooks}");
            return Ok(());
        }
        if rx.recv_timeout(Duration::from_secs(8))? != "XIAONEXUS_READY" {
            return Err("voice hook reported a script error before READY".into());
        }
        println!("VOICE_GATE_READY");
        script.post(r#"["frida:rpc",42,"call","onFridaStdin",["BLOCK"]]"#, None)?;
        if rx.recv_timeout(Duration::from_secs(4))? != "XIAONEXUS_ROUTE_BLOCKED" {
            return Err("voice hook did not acknowledge BLOCK".into());
        }
        println!("VOICE_GATE_BLOCK_ACK");
        std::thread::sleep(Duration::from_secs(10));
        Ok(())
    })();
    let unloaded = script.unload();
    drop(script);
    let detached = session.detach();
    unloaded?;
    detached?;
    assert!(session.is_detached());
    result?;
    verify_launcher(pid)?;
    println!(
        "{}_DETACHED_LAUNCHER_STABLE",
        if efs { "EFS" } else { "VOICE_GATE" }
    );
    Ok(())
}

fn verify_launcher(pid: u32) -> Result<(), Box<dyn std::error::Error>> {
    let cmdline = fs::read(format!("/proc/{pid}/cmdline"))?;
    if cmdline.split(|&byte| byte == 0).next() != Some(b"com.xiaomi.micolauncher".as_slice()) {
        return Err("launcher process identity changed".into());
    }
    Ok(())
}

fn check() -> Result<(), Box<dyn std::error::Error>> {
    let ui = unsafe { Frida::obtain() };
    assert_eq!(Frida::version(), "16.6.6");
    let manager = DeviceManager::obtain(&ui);
    let device = manager.get_local_device()?;
    assert_eq!(device.get_id(), "local");
    println!("CORE_16_6_6_LOCAL_OK");
    let mut fixture = Fixture(
        Command::new(std::env::current_exe()?)
            .arg("--fixture")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?,
    );
    std::thread::sleep(Duration::from_millis(300));
    assert!(fixture.0.try_wait()?.is_none());
    // The only attach target is the fixture created by this process.
    let session = device.attach(fixture.0.id())?;
    println!("FIXTURE_ATTACHED");
    let mut options = ScriptOption::new();
    let mut script = session.create_script(
        r#"recv('verify', message => send({probe: message.payload}));
           send({probe: 'ready'});"#,
        &mut options,
    )?;
    let (tx, rx) = mpsc::channel();
    script.handle_message(Handler(tx))?;
    script.load()?;
    assert_eq!(rx.recv_timeout(Duration::from_secs(4))?, "ready");
    println!("JS_READY_RECEIVED");
    script.post(r#"{"type":"verify","payload":"round-trip"}"#, None)?;
    assert_eq!(rx.recv_timeout(Duration::from_secs(4))?, "round-trip");
    script.unload()?;
    drop(script);
    session.detach()?;
    assert!(session.is_detached());
    assert!(fixture.0.try_wait()?.is_none());
    println!("JAVASCRIPT_ROUND_TRIP_AND_CLEAN_DETACH_OK");
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    match std::env::args().nth(1).as_deref() {
        Some("--fixture") => {
            std::thread::sleep(Duration::from_secs(25));
            Ok(())
        }
        Some("--voice-gate") => check_hook(false),
        Some("--efs") => check_hook(true),
        None => check(),
        _ => Err("unknown probe mode".into()),
    }
}
