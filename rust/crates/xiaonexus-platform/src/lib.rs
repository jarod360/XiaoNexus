//! Android operations and durable private files shared by the Rust runtime.
#[cfg(unix)]
use std::fs::File;
use std::fs::{self, OpenOptions};
use std::io::{self, Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant};

static NEXT_FILE: AtomicU64 = AtomicU64::new(0);

pub fn private_options(mode: u32) -> OpenOptions {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(mode);
    }
    #[cfg(not(unix))]
    let _ = mode;
    options
}

pub fn sync_directory(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    File::open(path)?.sync_all()?;
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

pub fn atomic_write(path: &Path, bytes: &[u8], mode: u32) -> io::Result<()> {
    if path.as_os_str().is_empty() || path.file_name().is_none() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid file path",
        ));
    }
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(parent)?;
    for _ in 0..32 {
        let id = NEXT_FILE.fetch_add(1, Ordering::Relaxed);
        let temp = parent.join(format!(".xn-{}-{id}", std::process::id()));
        let mut file = match private_options(mode).open(&temp) {
            Ok(file) => file,
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        };
        let result = (|| {
            file.write_all(bytes)?;
            file.sync_all()?;
            drop(file);
            fs::rename(&temp, path)?;
            sync_directory(parent)
        })();
        if result.is_err() {
            let _ = fs::remove_file(&temp);
        }
        return result;
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "temporary file allocation failed",
    ))
}

/// Commands are argv, never shell concatenation. Android 8.1 pm/am need sh.
pub fn android_command(name: &str, args: &[&str]) -> io::Result<Command> {
    if name.is_empty()
        || !name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid Android command",
        ));
    }
    let path = format!("/system/bin/{name}");
    let mut command = if matches!(name, "pm" | "am") {
        let mut command = Command::new("/system/bin/sh");
        command.arg(path);
        command
    } else {
        Command::new(path)
    };
    command.args(args);
    Ok(command)
}

/// Drain both streams while waiting; cap captured output and kill timed-out children.
pub fn bounded_command(
    command: &mut Command,
    timeout: Duration,
    limit: usize,
) -> io::Result<Vec<u8>> {
    bounded_command_input(command, timeout, limit, None)
}

pub fn bounded_command_input(
    command: &mut Command,
    timeout: Duration,
    limit: usize,
    input: Option<Vec<u8>>,
) -> io::Result<Vec<u8>> {
    let mut child = command
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    if let Some(input) = input {
        let mut stdin = child.stdin.take().unwrap();
        thread::spawn(move || {
            let _ = stdin.write_all(&input);
        });
    }
    fn drain<R: Read + Send + 'static>(
        mut stream: R,
        limit: usize,
    ) -> thread::JoinHandle<io::Result<Vec<u8>>> {
        thread::spawn(move || {
            let mut result = Vec::new();
            let mut buffer = [0; 4096];
            loop {
                let count = stream.read(&mut buffer)?;
                if count == 0 {
                    break;
                }
                let keep = count.min(limit.saturating_sub(result.len()));
                result.extend_from_slice(&buffer[..keep]);
            }
            Ok(result)
        })
    }
    let stdout = drain(child.stdout.take().unwrap(), limit);
    let stderr = drain(child.stderr.take().unwrap(), limit);
    let deadline = Instant::now() + timeout;
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            // Descendant inherited pipes must not block timeout delivery.
            return Err(io::Error::new(io::ErrorKind::TimedOut, "command timed out"));
        }
        thread::sleep(Duration::from_millis(20));
    };
    while !stdout.is_finished() || !stderr.is_finished() {
        if Instant::now() >= deadline {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "command output timed out",
            ));
        }
        thread::sleep(Duration::from_millis(10));
    }
    let output = stdout
        .join()
        .map_err(|_| io::Error::other("command reader failed"))??;
    let _errors = stderr
        .join()
        .map_err(|_| io::Error::other("command reader failed"))??;
    if !status.success() {
        return Err(io::Error::other("Android command failed"));
    }
    Ok(output)
}

pub fn run_android(name: &str, args: &[&str]) -> io::Result<String> {
    let bytes = bounded_command(
        &mut android_command(name, args)?,
        Duration::from_secs(8),
        1024 * 1024,
    )?;
    String::from_utf8(bytes)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "invalid command output"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn replacement_is_atomic_and_private() {
        let root = std::env::temp_dir().join(format!("xn-atomic-{}", std::process::id()));
        let path = root.join("state");
        atomic_write(&path, b"old", 0o600).unwrap();
        atomic_write(&path, b"new", 0o600).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"new");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn rejects_empty_path_and_shell_command() {
        assert_eq!(
            atomic_write(Path::new(""), b"", 0o600).unwrap_err().kind(),
            io::ErrorKind::InvalidInput
        );
        assert!(android_command("pm;reboot", &[]).is_err());
        let command = android_command("pm", &["path", "com.xiaomi.mico.romupdate"]).unwrap();
        assert_eq!(command.get_program(), "/system/bin/sh");
        assert_eq!(command.get_args().next().unwrap(), "/system/bin/pm");
    }
}
