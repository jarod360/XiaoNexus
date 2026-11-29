#[cfg(test)]
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReceiverHealth {
    pub healthy: bool,
    pub no_global_mute: bool,
}

impl ReceiverHealth {
    pub fn alive(self) -> bool {
        self.healthy && self.no_global_mute
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrialError {
    HealthTimeout,
    InvalidVersion,
    InvalidRoot,
    Io(String),
}

impl From<io::Error> for TrialError {
    fn from(value: io::Error) -> Self {
        Self::Io(value.to_string())
    }
}

#[derive(Debug)]
pub struct SlotControl {
    root: PathBuf,
    trial: Option<String>,
    deadline: Instant,
    ready_since: Option<Instant>,
}

impl SlotControl {
    pub fn new(root: impl Into<PathBuf>, trial: Option<String>, timeout: Duration) -> Self {
        Self {
            root: root.into(),
            trial,
            deadline: Instant::now() + timeout,
            ready_since: None,
        }
    }

    pub fn trial(&self) -> Option<&str> {
        self.trial.as_deref()
    }

    // Match the Go supervisor: require 15 uninterrupted seconds of injector
    // readiness and a live receiver before atomically switching active slot.
    pub fn verify(
        &mut self,
        injector_ready: bool,
        receiver: ReceiverHealth,
        now: Instant,
    ) -> Result<bool, TrialError> {
        let Some(version) = self.trial.as_deref() else {
            return Ok(false);
        };
        if now >= self.deadline {
            return Err(TrialError::HealthTimeout);
        }
        if !injector_ready || !receiver.alive() {
            self.ready_since = None;
            return Ok(false);
        }
        let since = *self.ready_since.get_or_insert(now);
        if now.duration_since(since) < Duration::from_secs(15) {
            return Ok(false);
        }
        commit_slot(&self.root, version)?;
        self.trial = None;
        Ok(true)
    }
}

pub fn valid_slot_version(value: &str) -> bool {
    let Some(rest) = value.strip_prefix('V') else {
        return false;
    };
    let mut parts = rest.split('.');
    let Some(major) = parts.next() else {
        return false;
    };
    let Some(minor) = parts.next() else {
        return false;
    };
    let Some(patch) = parts.next() else {
        return false;
    };
    if parts.next().is_some() {
        return false;
    }
    [major, minor, patch].iter().all(|part| {
        !part.is_empty()
            && part.len() <= 6
            && part.bytes().all(|b| b.is_ascii_digit())
            && (*part == "0" || !part.starts_with('0'))
    })
}

pub fn commit_slot(root: &Path, version: &str) -> Result<(), TrialError> {
    // An empty path resolves relative to the process working directory. Reject it
    // before joining or creating any temporary file, matching the Go guard.
    if root.as_os_str().is_empty() {
        return Err(TrialError::InvalidRoot);
    }
    if !valid_slot_version(version) {
        return Err(TrialError::InvalidVersion);
    }
    xiaonexus_platform::atomic_write(
        &root.join("active"),
        format!("{version}\n").as_bytes(),
        0o600,
    )?;
    Ok(())
}

pub fn audio_dump_state(dump: &str) -> &'static str {
    let (mut players, mut players_done, mut records, mut records_done) =
        (false, false, false, false);
    for raw in dump.lines() {
        let line = raw.trim();
        if line == "players:" && !players_done {
            players = true;
        } else if players && line == "ducked players piids:" {
            players = false;
            players_done = true;
        } else if players && !line.is_empty() {
            let Some(rest) = line.strip_prefix("ID:") else {
                return "audio-format-unknown";
            };
            let Some((_, state)) = rest.split_once(" -- state:") else {
                return "audio-format-unknown";
            };
            let Some((state, _)) = state.split_once(" -- attr:") else {
                return "audio-format-unknown";
            };
            match state {
                "idle" | "paused" | "stopped" | "released" => {}
                "started" => return "audio-playing",
                _ => return "audio-format-unknown",
            }
        } else if line.starts_with("RecordActivityMonitor dump time:") && !records_done {
            records = true;
        } else if records {
            if !line.is_empty() {
                if line.starts_with("session:") {
                    return "audio-recording";
                }
                return "audio-format-unknown";
            }
            records = false;
            records_done = true;
        }
    }
    if players_done && records_done {
        "idle"
    } else {
        "audio-format-unknown"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_release_version_format() {
        for value in ["V0.0.0", "V51.7.7", "V123456.1.2"] {
            assert!(valid_slot_version(value), "{value}");
        }
        for value in ["51.7.7", "V01.2.3", "V1.2", "V1.2.3.4", "V1.x.3"] {
            assert!(!valid_slot_version(value), "{value}");
        }
    }

    #[test]
    fn rejects_empty_root_before_touching_filesystem() {
        assert_eq!(
            commit_slot(Path::new(""), "V51.8.0"),
            Err(TrialError::InvalidRoot)
        );
    }

    #[test]
    fn commits_only_after_continuous_healthy_window() {
        let root = std::env::temp_dir().join(format!("xiaonexus-slot-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("active"), "V51.7.0\n").unwrap();
        let start = Instant::now();
        let mut slot = SlotControl {
            root: root.clone(),
            trial: Some("V51.8.0".into()),
            deadline: start + Duration::from_secs(45),
            ready_since: None,
        };
        let healthy = ReceiverHealth {
            healthy: true,
            no_global_mute: true,
        };
        assert!(!slot.verify(true, healthy, start).unwrap());
        assert!(!slot
            .verify(false, healthy, start + Duration::from_secs(12))
            .unwrap());
        assert!(!slot
            .verify(true, healthy, start + Duration::from_secs(13))
            .unwrap());
        assert!(slot
            .verify(true, healthy, start + Duration::from_secs(28))
            .unwrap());
        assert_eq!(
            fs::read_to_string(root.join("active")).unwrap(),
            "V51.8.0\n"
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn audio_state_does_not_treat_history_as_active_playback() {
        let fixture = "players:\nID:3 -- type:AudioTrack -- state:stopped -- attr:x\n\nducked players piids:\nRecordActivityMonitor dump time: 12:00\n\nplayer piid:3 state:started\n";
        assert_eq!(audio_dump_state(fixture), "idle");
        assert_eq!(
            audio_dump_state(&fixture.replace("state:stopped", "state:started")),
            "audio-playing"
        );
        assert_eq!(
            audio_dump_state(&fixture.replace("12:00\n\n", "12:00\nactive recording\n\n")),
            "audio-format-unknown"
        );
    }
}
