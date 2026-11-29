//! Magisk lifecycle, one-shot EFS recovery, and transactional runtime switching.
use fs2::FileExt;
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    thread,
    time::{Duration, Instant},
};
fn android(name: &str, args: &[&str]) -> Result<String, String> {
    xiaonexus_platform::run_android(name, args).map_err(|_| "Android command failed".into())
}
fn oem() -> Result<u32, String> {
    xiaonexus_supervisor::parse_oem_process_list(&android("ps", &["-A"])?)
}
fn log(base: &Path, event: &str) {
    let path = base.join("diag/resident-status.log");
    if fs::metadata(&path).is_ok_and(|m| m.len() > 1 << 20) {
        let _ = fs::rename(&path, base.join("diag/resident-status.previous.log"));
    }
    if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(
            f,
            "{} {event}",
            chrono::Utc::now()
                .with_timezone(&chrono::FixedOffset::east_opt(28800).unwrap())
                .format("%Y-%m-%dT%H:%M:%S")
        );
    }
}
fn sleep(seconds: u64, stop: &AtomicBool, disabled: &Path) -> bool {
    for _ in 0..seconds * 5 {
        if stop.load(Ordering::Relaxed) || disabled.exists() {
            return false;
        }
        thread::sleep(Duration::from_millis(200));
    }
    true
}
pub fn slot_path(base: &Path, version: &str) -> Option<PathBuf> {
    crate::update::version(version).ok()?;
    let root = base.join("updates").join(version);
    for path in [
        "bin/xiaonexus-agent",
        "bin/xiaonexus-supervisor",
        "frida/lx04_nexus_gate.js",
    ] {
        if !root.join(path).is_file() {
            return None;
        }
    }
    Some(root)
}
fn read_slot(root: &Path, name: &str) -> String {
    fs::read_to_string(root.join(name))
        .unwrap_or_default()
        .trim()
        .to_string()
}
fn existing(name: &str) -> Result<Option<u32>, String> {
    let out = match android("pidof", &[name]) {
        Ok(out) => out,
        Err(_) => return Ok(None),
    };
    let ids: Vec<_> = out.split_whitespace().collect();
    if ids.is_empty() {
        return Ok(None);
    }
    if ids.len() != 1 {
        return Err("multiple runtime processes".into());
    }
    Ok(Some(ids[0].parse().map_err(|_| "invalid runtime PID")?))
}
fn injector_running() -> Result<bool, String> {
    Ok(existing("xiaonexus-frida")?.is_some() || existing("frida-inject")?.is_some())
}
fn injector(base: &Path, runtime: &Path) -> PathBuf {
    let slot = runtime.join("frida/xiaonexus-frida");
    if slot.is_file() {
        slot
    } else {
        base.join("frida/frida-inject")
    }
}
fn stop_agent(runtime: &Path, owned: &mut Option<ChildGuard>) -> Result<(), String> {
    if let Some(pid) = existing("xiaonexus-agent")? {
        if fs::read_link(format!("/proc/{pid}/exe")).map_err(|_| "Agent executable unavailable")?
            != runtime.join("bin/xiaonexus-agent")
        {
            return Err("Agent executable mismatch".into());
        }
        android("kill", &["-TERM", &pid.to_string()])?;
        for _ in 0..100 {
            if let Some(child) = owned.as_mut().filter(|c| c.0.id() == pid) {
                if child
                    .0
                    .try_wait()
                    .map_err(|_| "Agent wait failed")?
                    .is_some()
                {
                    return Ok(());
                }
            } else if !Path::new(&format!("/proc/{pid}")).exists() {
                return Ok(());
            }
            thread::sleep(Duration::from_millis(100));
        }
        return Err("Agent did not stop".into());
    }
    Ok(())
}
struct ChildGuard(Child);
impl Drop for ChildGuard {
    fn drop(&mut self) {
        if self.0.try_wait().ok().flatten().is_some() {
            return;
        }
        #[cfg(unix)]
        unsafe {
            libc::kill(self.0.id() as i32, libc::SIGTERM);
        }
        #[cfg(not(unix))]
        let _ = self.0.kill();
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline {
            if self.0.try_wait().ok().flatten().is_some() {
                return;
            }
            thread::sleep(Duration::from_millis(20));
        }
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
fn spawn_logged(path: &Path, args: &[&str], log: &Path) -> Result<ChildGuard, String> {
    let output = fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(log)
        .map_err(|_| "runtime log unavailable")?;
    let error = output.try_clone().map_err(|_| "runtime log unavailable")?;
    Ok(ChildGuard(
        Command::new(path)
            .args(args)
            .stdin(Stdio::null())
            .stdout(output)
            .stderr(error)
            .spawn()
            .map_err(|_| "runtime process launch failed")?,
    ))
}
fn efs_once(base: &Path, injector: &Path, pid: u32, stop: &AtomicBool) -> Result<(), String> {
    if injector_running()? || existing("xiaonexus-supervisor")?.is_some() {
        return Err("EFS injector busy".into());
    }
    let script = base.join("resident/efs_recover.js");
    let out = xiaonexus_platform::bounded_command(
        &mut Command::new(injector).arg("--version"),
        Duration::from_secs(3),
        100,
    )
    .map_err(|_| "Frida unavailable")?;
    if out.trim_ascii() != b"16.6.6" {
        return Err("Frida version mismatch".into());
    }
    let log_path = base.join("diag/efs-last.log");
    let output = fs::File::create(&log_path).map_err(|_| "EFS log unavailable")?;
    let error = output.try_clone().map_err(|_| "EFS log unavailable")?;
    let child = ChildGuard(
        Command::new(injector)
            .args([
                "-p",
                &pid.to_string(),
                "-s",
                script.to_str().ok_or("invalid EFS path")?,
                "-i",
            ])
            .stdin(Stdio::piped())
            .stdout(output)
            .stderr(error)
            .spawn()
            .map_err(|_| "EFS injector unavailable")?,
    );
    sleep(10, stop, &base.join("disabled"));
    drop(child);
    if oem()? != pid {
        return Err("EFS OEM PID changed".into());
    }
    if !fs::read_to_string(log_path)
        .map_err(|_| "EFS log unavailable")?
        .contains("XIAONEXUS_EFS_FLAGS_FALSE")
    {
        return Err("EFS flags not confirmed".into());
    }
    Ok(())
}
pub fn run(base: &Path) -> Result<(), String> {
    if android("id", &["-u"])?.trim() != "0" {
        return Err("resident requires root".into());
    }
    let disabled = base.join("disabled");
    if disabled.exists() {
        return Ok(());
    }
    for d in ["run", "diag", "updates"] {
        fs::create_dir_all(base.join(d)).map_err(|_| "resident directory unavailable")?;
    }
    let mut options = fs::OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let lock = options
        .open(base.join("run/resident.lock"))
        .map_err(|_| "resident lock unavailable")?;
    lock.try_lock_exclusive()
        .map_err(|_| "resident already running")?;
    let stop = Arc::new(AtomicBool::new(false));
    let signal = stop.clone();
    ctrlc::set_handler(move || signal.store(true, Ordering::Relaxed))
        .map_err(|_| "signal setup failed")?;
    xiaonexus_platform::atomic_write(
        &base.join("run/resident.pid"),
        format!("{}\n", std::process::id()).as_bytes(),
        0o600,
    )
    .map_err(|_| "resident PID save failed")?;
    let slots = base.join("updates");
    std::env::set_var("XIAONEXUS_SLOT_ROOT", &slots);
    log(base, "RESIDENT_START");
    let mut stable_version = read_slot(&slots, "active");
    let mut stable = slot_path(base, &stable_version).unwrap_or_else(|| base.to_path_buf());
    let mut runtime = stable.clone();
    let mut trial = String::new();
    let interrupted = read_slot(&slots, "trial");
    if !interrupted.is_empty() {
        if interrupted != stable_version {
            if read_slot(&slots, "pending") == interrupted {
                let _ = fs::remove_file(slots.join("pending"));
            }
            log(base, "UPDATE_INTERRUPTED_ROLLED_BACK");
        }
        let _ = fs::remove_file(slots.join("trial"));
    }
    log(base, "OEM_BOOT_GRACE_WAIT");
    while !stop.load(Ordering::Relaxed) && !disabled.exists() {
        let uptime = fs::read_to_string("/proc/uptime")
            .unwrap_or_default()
            .split_whitespace()
            .next()
            .unwrap_or("0")
            .parse::<f64>()
            .unwrap_or(0.);
        if uptime >= 90.
            && android("getprop", &["sys.boot_completed"])
                .unwrap_or_default()
                .trim()
                == "1"
        {
            break;
        }
        sleep(3, &stop, &disabled);
    }
    if stop.load(Ordering::Relaxed) || disabled.exists() {
        return Ok(());
    }
    log(base, "OEM_BOOT_GRACE_READY");
    let dnd = crate::runtime::read_dnd(base)?;
    if crate::runtime::apply_dnd(&dnd).is_err() {
        log(base, "PUSH_DND_RESTORE_FAILED");
    }
    let mut failures = 0;
    let mut window = Instant::now();
    let mut last_oem = 0;
    let mut agent: Option<ChildGuard> = None;
    while !stop.load(Ordering::Relaxed) && !disabled.exists() {
        if window.elapsed() > Duration::from_secs(600) {
            window = Instant::now();
            failures = 0;
        }
        if failures >= 4 {
            xiaonexus_platform::atomic_write(&disabled, b"", 0o600)
                .map_err(|_| "circuit breaker unavailable")?;
            log(base, "CIRCUIT_BREAKER_DISABLED");
            break;
        }
        let pid = match oem() {
            Ok(pid) => pid,
            Err(_) => {
                log(base, "OEM_NOT_READY");
                sleep(15, &stop, &disabled);
                continue;
            }
        };
        let injector = injector(base, &runtime);
        if pid != last_oem {
            if injector_running()? || existing("xiaonexus-supervisor")?.is_some() {
                log(base, "EFS_WAIT_INJECTOR_BUSY");
                sleep(15, &stop, &disabled);
                continue;
            }
            log(base, "OEM_STABILITY_WAIT");
            if !sleep(15, &stop, &disabled) || oem().ok() != Some(pid) {
                continue;
            }
            log(base, "EFS_ONCE_START");
            if efs_once(base, &injector, pid, &stop).is_err() {
                failures += 1;
                log(base, "EFS_ONCE_FAILED");
                sleep(15, &stop, &disabled);
                continue;
            }
            last_oem = pid;
            log(base, "EFS_FLAGS_CONFIRMED");
        }
        if agent
            .as_mut()
            .is_some_and(|child| child.0.try_wait().ok().flatten().is_some())
        {
            agent = None;
        }
        let executable = runtime.join("bin/xiaonexus-agent");
        if let Some(pid) = existing("xiaonexus-agent")? {
            if fs::read_link(format!("/proc/{pid}/exe")).ok() != Some(executable.clone()) {
                return Err("Agent executable mismatch".into());
            }
        } else {
            agent = Some(spawn_logged(
                &executable,
                &[],
                &base.join("diag/agent-last.log"),
            )?);
            log(base, "AGENT_LAUNCH_REQUESTED");
            sleep(5, &stop, &disabled);
        }
        if existing("xiaonexus-supervisor")?.is_some() || injector_running()? {
            log(base, "INJECTOR_ALREADY_PRESENT");
            sleep(15, &stop, &disabled);
            continue;
        }
        let output = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(base.join("diag/supervisor-last.log"))
            .map_err(|_| "supervisor log unavailable")?;
        let error = output
            .try_clone()
            .map_err(|_| "supervisor log unavailable")?;
        let mut supervisor = ChildGuard(
            Command::new(runtime.join("bin/xiaonexus-supervisor"))
                .args([
                    "--enable",
                    "--injector",
                    injector.to_str().ok_or("invalid injector path")?,
                    "--script",
                    runtime
                        .join("frida/lx04_nexus_gate.js")
                        .to_str()
                        .ok_or("invalid Hook path")?,
                ])
                .env("XIAONEXUS_TRIAL_SLOT", &trial)
                .stdin(Stdio::null())
                .stdout(output)
                .stderr(error)
                .spawn()
                .map_err(|_| "supervisor launch failed")?,
        );
        log(base, "VOICE_SUPERVISOR_START");
        let code = loop {
            if stop.load(Ordering::Relaxed) || disabled.exists() {
                break 0;
            }
            if let Some(status) = supervisor
                .0
                .try_wait()
                .map_err(|_| "supervisor wait failed")?
            {
                break status.code().unwrap_or(1);
            }
            thread::sleep(Duration::from_millis(200));
        };
        drop(supervisor);
        log(base, "VOICE_SUPERVISOR_EXIT");
        if !trial.is_empty() {
            if read_slot(&slots, "active") == trial {
                stable_version = trial.clone();
                stable = runtime.clone();
            } else {
                log(base, "UPDATE_TRIAL_ROLLED_BACK");
                if stop_agent(&runtime, &mut agent).is_err() {
                    return Err("trial Agent did not stop".into());
                }
                agent = None;
                runtime = stable.clone();
                trial.clear();
                let _ = fs::remove_file(slots.join("trial"));
                continue;
            }
            trial.clear();
            let _ = fs::remove_file(slots.join("trial"));
        }
        if code == 75 && !disabled.exists() {
            let next = read_slot(&slots, "pending");
            if let Some(candidate) = slot_path(base, &next).filter(|_| next != stable_version) {
                if stop_agent(&runtime, &mut agent).is_ok() {
                    agent = None;
                    xiaonexus_platform::atomic_write(
                        &slots.join("trial"),
                        format!("{next}\n").as_bytes(),
                        0o600,
                    )
                    .map_err(|_| "trial record failed")?;
                    fs::remove_file(slots.join("pending"))
                        .map_err(|_| "pending update consumption failed")?;
                    trial = next;
                    runtime = candidate;
                    log(base, "UPDATE_TRIAL_START");
                    continue;
                }
            }
            log(base, "UPDATE_SWITCH_DEFERRED");
            sleep(5, &stop, &disabled);
            continue;
        }
        let tail = fs::read_to_string(base.join("diag/supervisor-last.log")).unwrap_or_default();
        if tail.lines().rev().take(8).any(|s| {
            s.contains("answer receiver unavailable") || s.contains("answer receiver unhealthy")
        }) {
            log(base, "RECEIVER_UNAVAILABLE_RETRY_LATER");
            sleep(30, &stop, &disabled);
            continue;
        }
        failures += 1;
        sleep(15, &stop, &disabled);
    }
    drop(agent);
    let _ = fs::remove_file(base.join("run/resident.pid"));
    log(base, "RESIDENT_STOP");
    drop(lock);
    Ok(())
}
pub fn install(base: &Path) -> Result<(), String> {
    if !base.is_absolute()
        || !base
            .to_string_lossy()
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"/_-".contains(&b))
    {
        return Err("invalid runtime installation path".into());
    }
    if android("id", &["-u"])?.trim() != "0" {
        return Err("resident installation requires root".into());
    }
    for file in [
        "bin/xiaonexus-agent",
        "bin/xiaonexus-supervisor",
        "frida/frida-inject",
        "frida/lx04_nexus_gate.js",
        "resident/efs_recover.js",
    ] {
        if !base.join(file).is_file() {
            return Err("resident package is incomplete".into());
        }
    }
    let service_dir = base
        .parent()
        .ok_or("invalid runtime directory")?
        .join("service.d");
    let backups = base.join("diag");
    fs::create_dir_all(&backups).map_err(|_| "backup directory unavailable")?;
    let value = crate::runtime::read_dnd(base)?;
    xiaonexus_platform::atomic_write(
        &base.join("push-dnd.json"),
        &serde_json::to_vec(&value).map_err(|_| "invalid push settings")?,
        0o600,
    )
    .map_err(|_| "push settings save failed")?;
    for name in [
        "xiaonexus.sh",
        "00-lx04-wireless-adb.sh",
        "zz-xiaonexus-push-dnd.sh",
    ] {
        let path = service_dir.join(name);
        if path.exists() {
            xiaonexus_platform::atomic_write(
                &backups.join(format!("before-rust-{name}")),
                &fs::read(&path).map_err(|_| "service backup failed")?,
                0o600,
            )
            .map_err(|_| "service backup failed")?;
        }
    }
    let exe = fs::read(std::env::current_exe().map_err(|_| "Rust runtime executable unavailable")?)
        .map_err(|_| "Rust runtime executable unavailable")?;
    xiaonexus_platform::atomic_write(&base.join("bin/xiaonexus-resident"), &exe, 0o700)
        .map_err(|_| "resident executable installation failed")?;
    let executable = base.join("bin/xiaonexus-resident");
    let script = format!(
        "#!/system/bin/sh\nexec {} --start-resident\n",
        executable.display()
    );
    xiaonexus_platform::atomic_write(&service_dir.join("xiaonexus.sh"), script.as_bytes(), 0o700)
        .map_err(|_| "Magisk entry installation failed")?;
    for name in ["00-lx04-wireless-adb.sh", "zz-xiaonexus-push-dnd.sh"] {
        let path = service_dir.join(name);
        if path.exists() {
            fs::remove_file(path).map_err(|_| "legacy service cleanup failed")?;
        }
    }
    xiaonexus_platform::atomic_write(
        &base.join("rust-resident-version"),
        crate::runtime::VERSION.as_bytes(),
        0o600,
    )
    .map_err(|_| "resident version save failed")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_traversal_and_incomplete_runtime_slots() {
        let base = std::env::temp_dir().join("xn-no-slot");
        assert!(slot_path(&base, "../outside").is_none());
        assert!(slot_path(&base, "V1.0.0").is_none());
    }
}

pub fn wireless_adb() -> Result<(), String> {
    let deadline = Instant::now() + Duration::from_secs(180);
    while android("getprop", &["sys.boot_completed"])?.trim() != "1" {
        if Instant::now() >= deadline {
            return Err("Android boot timed out".into());
        }
        thread::sleep(Duration::from_secs(2));
    }
    crate::device::enable_wireless_adb(|name, args| android(name, args))
}

pub fn start(base: &Path) -> Result<(), String> {
    if android("id", &["-u"])?.trim() != "0" {
        return Err("resident requires root".into());
    }
    for mode in ["--wireless-adb", "--resident"] {
        let mut command = Command::new(base.join("bin/xiaonexus-resident"));
        command
            .arg(mode)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            unsafe {
                command.pre_exec(|| {
                    if libc::setsid() < 0 {
                        return Err(std::io::Error::last_os_error());
                    }
                    Ok(())
                });
            }
        }
        command
            .spawn()
            .map_err(|_| "resident daemon launch failed")?;
    }
    Ok(())
}
pub fn stop(base: &Path) -> Result<(), String> {
    if android("id", &["-u"])?.trim() != "0" {
        return Err("runtime stop requires root".into());
    }
    xiaonexus_platform::atomic_write(&base.join("disabled"), b"", 0o600)
        .map_err(|_| "kill switch unavailable")?;
    if let Ok(pid) = fs::read_to_string(base.join("run/resident.pid")) {
        if let Ok(pid) = pid.trim().parse::<u32>() {
            let cmdline = fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default();
            if cmdline
                .windows(base.join("resident/resident.sh").to_string_lossy().len())
                .any(|w| {
                    w == base
                        .join("resident/resident.sh")
                        .to_string_lossy()
                        .as_bytes()
                })
            {
                let _ = android("kill", &["-TERM", &pid.to_string()]);
            }
        }
    }
    for name in [
        "xiaonexus-resident",
        "xiaonexus-supervisor",
        "xiaonexus-agent",
        "xiaonexus-frida",
        "frida-inject",
    ] {
        let output = android("pidof", &[name]).unwrap_or_default();
        for pid in output
            .split_whitespace()
            .filter_map(|p| p.parse::<u32>().ok())
        {
            if pid == std::process::id() {
                continue;
            }
            let Ok(exe) = fs::read_link(format!("/proc/{pid}/exe")) else {
                continue;
            };
            if !exe.starts_with(base) {
                return Err("another runtime is using this device".into());
            }
            let _ = android("kill", &["-TERM", &pid.to_string()]);
            let deadline = Instant::now() + Duration::from_secs(10);
            while Path::new(&format!("/proc/{pid}")).exists() {
                if Instant::now() >= deadline {
                    return Err("runtime did not stop gracefully".into());
                }
                thread::sleep(Duration::from_millis(100));
            }
        }
    }
    Ok(())
}
