use frida::{DeviceManager, Frida, Message, ScriptHandler, ScriptOption, ScriptRuntime};
use serde_json::{json, Value};
use std::{
    error::Error,
    fs,
    io::{self, BufRead, Read, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, RecvTimeoutError, SyncSender},
        Arc,
    },
    thread,
    time::Duration,
};

const CORE_VERSION: &str = "16.6.6";
const BASE: &str = "/data/adb/xiaonexus";
const OEM: &[u8] = b"com.xiaomi.micolauncher";
const INPUT_LIMIT: u64 = 4_096;

enum Event {
    Input(String),
    Output(String),
    Stop,
    ScriptError,
}

struct Output {
    tx: SyncSender<Event>,
    overflow: Arc<AtomicBool>,
}

impl ScriptHandler for Output {
    fn on_message(&mut self, message: &Message, _: Option<Vec<u8>>) {
        let event = match message {
            Message::Error(_) => Event::ScriptError,
            Message::Other(message) => {
                let Some(raw) = message.get("data").and_then(Value::as_str) else {
                    return;
                };
                let Ok(value) = serde_json::from_str::<Value>(raw) else {
                    return;
                };
                if value["payload"][0].as_str() != Some("frida:stdout") {
                    return;
                }
                let Some(output) = value["payload"][1].as_str() else {
                    return;
                };
                Event::Output(output.into())
            }
            _ => return,
        };
        if self.tx.try_send(event).is_err() {
            self.overflow.store(true, Ordering::Release);
        }
    }
}

fn read_commands(tx: SyncSender<Event>) {
    let mut stdin = io::stdin().lock();
    let mut line = String::new();
    loop {
        line.clear();
        match stdin.by_ref().take(INPUT_LIMIT + 1).read_line(&mut line) {
            Ok(0) | Err(_) => break,
            Ok(n) if n as u64 > INPUT_LIMIT => break,
            Ok(_) => {}
        }
        if tx.send(Event::Input(line.trim_end().to_string())).is_err() {
            return;
        }
    }
    let _ = tx.send(Event::Stop);
}

fn launcher_matches(pid: u32) -> Result<bool, Box<dyn Error>> {
    let cmdline = fs::read(format!("/proc/{pid}/cmdline"))?;
    Ok(cmdline.split(|&byte| byte == 0).next() == Some(OEM))
}

fn hook_path(path: &str) -> Option<PathBuf> {
    let base = Path::new(BASE);
    let path = Path::new(path);
    let relative = path.strip_prefix(base).ok()?;
    let parts: Vec<_> = relative
        .components()
        .map(|part| part.as_os_str().to_str())
        .collect();
    match parts.as_slice() {
        [Some("resident"), Some("efs_recover.js")]
        | [Some("frida"), Some("lx04_nexus_gate.js")] => {}
        [Some("updates"), Some(version), Some("frida"), Some("lx04_nexus_gate.js")]
            if version.starts_with('V')
                && version[1..].split('.').count() == 3
                && version[1..]
                    .split('.')
                    .all(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())) => {}
        _ => return None,
    }
    Some(path.into())
}

fn run(pid: u32, path: &Path, ui: &Frida) -> Result<(), Box<dyn Error>> {
    let source = fs::read_to_string(path)?;
    let manager = DeviceManager::obtain(ui);
    let device = manager.get_local_device()?;
    if !launcher_matches(pid)? {
        return Err("LX04 launcher PID mismatch".into());
    }
    let session = device.attach(pid)?;
    let mut options = ScriptOption::new().set_runtime(ScriptRuntime::QJS);
    let mut script = session.create_script(&source, &mut options)?;
    let (tx, rx) = mpsc::sync_channel(128);
    let stopping = Arc::new(AtomicBool::new(false));
    let overflow = Arc::new(AtomicBool::new(false));
    script.handle_message(Output {
        tx: tx.clone(),
        overflow: overflow.clone(),
    })?;
    let signal = stopping.clone();
    let wake = tx.clone();
    ctrlc::set_handler(move || {
        signal.store(true, Ordering::Release);
        let _ = wake.try_send(Event::Stop);
    })?;
    thread::spawn(move || read_commands(tx));

    let result = (|| -> Result<(), Box<dyn Error>> {
        script.load()?;
        let mut stdout = io::stdout().lock();
        while !stopping.load(Ordering::Acquire) && !session.is_detached() {
            if overflow.load(Ordering::Acquire) {
                return Err("Frida event queue full".into());
            }
            match rx.recv_timeout(Duration::from_millis(500)) {
                Ok(Event::Input(command)) => {
                    let packet = json!(["frida:rpc", 0, "call", "onFridaStdin", [command]]);
                    script.post(packet.to_string(), None)?;
                }
                Ok(Event::Output(output)) => {
                    stdout.write_all(output.as_bytes())?;
                    stdout.flush()?;
                }
                Ok(Event::ScriptError) => return Err("LX04 Hook script error".into()),
                Ok(Event::Stop) | Err(RecvTimeoutError::Disconnected) => return Ok(()),
                Err(RecvTimeoutError::Timeout) => {}
            }
        }
        Ok(())
    })();
    if !session.is_detached() {
        let unloaded = script.unload();
        drop(script);
        let detached = session.detach();
        result?;
        unloaded?;
        detached?;
    } else {
        result?;
    }
    Ok(())
}

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let ui = unsafe { Frida::obtain() };
    if Frida::version() != CORE_VERSION {
        return Err("Frida Core version mismatch".into());
    }
    match args.as_slice() {
        [version] if version == "--version" => {
            println!("{CORE_VERSION}");
            Ok(())
        }
        [p, pid, s, script, i] if p == "-p" && s == "-s" && i == "-i" => {
            let path = hook_path(script).ok_or("unsupported LX04 Hook path")?;
            run(pid.parse()?, &path, &ui)
        }
        _ => Err("expected --version or LX04 runtime arguments".into()),
    }
}
