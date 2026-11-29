//! LX04 display policy driven only by confirmed PiPup video and local settings.
use crate::device::PushDnd;
use serde::{Deserialize, Serialize};
use std::{
    fs, io,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

const BACKLIGHT: &str = "/sys/class/leds/lcd-backlight/brightness";
const BOOT_ID: &str = "/proc/sys/kernel/random/boot_id";
const VIDEO_BRIGHTNESS: u16 = 100;

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Target {
    Normal,
    ScreenOff,
    Video,
}

pub(crate) fn target(settings: &PushDnd, video: bool, seconds: i64) -> Target {
    if !settings.screen_off && !settings.brighten_video {
        return Target::Normal;
    }
    let Ok(in_window) = settings.in_window_at_unix(seconds) else {
        return Target::Normal;
    };
    if video && settings.push_enabled && settings.brighten_video && !(settings.enabled && in_window)
    {
        Target::Video
    } else if settings.screen_off && in_window {
        Target::ScreenOff
    } else {
        Target::Normal
    }
}

#[derive(Serialize, Deserialize)]
struct BrightnessLease {
    boot: String,
    previous: u16,
    raised: u16,
}

pub(crate) struct Display {
    journal: PathBuf,
    boot: String,
    lease: Option<BrightnessLease>,
    last: Target,
    next: Instant,
}

impl Display {
    pub(crate) fn new(base: &Path) -> Self {
        let journal = base.join("run/popup-brightness.json");
        let boot = fs::read_to_string(BOOT_ID).unwrap_or_default();
        let lease = fs::read(&journal)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<BrightnessLease>(&bytes).ok())
            .filter(|item| !boot.is_empty() && item.boot == boot);
        let mut display = Self {
            journal,
            boot,
            lease,
            last: Target::Normal,
            next: Instant::now(),
        };
        let _ = display.release();
        display
    }

    pub(crate) fn update(&mut self, want: Target) -> io::Result<()> {
        if want == Target::Normal && self.lease.is_none() {
            self.last = want;
            return Ok(());
        }
        let now = Instant::now();
        if want == self.last && now < self.next {
            return Ok(());
        }
        self.next = now + Duration::from_secs(1);
        self.last = want;
        match self.last {
            Target::Normal => self.release(),
            Target::ScreenOff => {
                self.release()?;
                if Self::brightness()? > 0 {
                    Self::key("223")?;
                }
                Ok(())
            }
            Target::Video => {
                let current = Self::brightness()?;
                if current == 0 {
                    return Self::key("224");
                }
                if self
                    .lease
                    .as_ref()
                    .is_some_and(|lease| lease.raised != current)
                {
                    self.release()?;
                }
                if current < VIDEO_BRIGHTNESS && !self.boot.is_empty() {
                    let lease = BrightnessLease {
                        boot: self.boot.clone(),
                        previous: current,
                        raised: VIDEO_BRIGHTNESS,
                    };
                    xiaonexus_platform::atomic_write(
                        &self.journal,
                        &serde_json::to_vec(&lease)?,
                        0o600,
                    )?;
                    self.lease = Some(lease);
                    fs::write(BACKLIGHT, VIDEO_BRIGHTNESS.to_string())?;
                }
                Ok(())
            }
        }
    }

    fn brightness() -> io::Result<u16> {
        fs::read_to_string(BACKLIGHT)?
            .trim()
            .parse::<u16>()
            .ok()
            .filter(|value| *value <= 255)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "LX04 brightness"))
    }

    fn key(code: &str) -> io::Result<()> {
        xiaonexus_platform::bounded_command(
            &mut xiaonexus_platform::android_command("input", &["keyevent", code])?,
            Duration::from_secs(2),
            4096,
        )
        .map(|_| ())
    }

    fn release(&mut self) -> io::Result<()> {
        if let Some(lease) = &self.lease {
            if Self::brightness()? == lease.raised {
                fs::write(BACKLIGHT, lease.previous.to_string())?;
            }
            match fs::remove_file(&self.journal) {
                Ok(()) => {}
                Err(err) if err.kind() == io::ErrorKind::NotFound => {}
                Err(err) => return Err(err),
            }
            self.lease = None;
        }
        Ok(())
    }
}

impl Drop for Display {
    fn drop(&mut self) {
        let _ = self.release();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scheduled_screen_off_respects_dnd_and_permitted_video() {
        let mut cfg = PushDnd {
            screen_off: true,
            brighten_video: true,
            ..PushDnd::default()
        };
        let night = 14 * 3600;
        assert_eq!(target(&cfg, false, night), Target::ScreenOff);
        assert_eq!(target(&cfg, true, night), Target::Video);
        cfg.enabled = true;
        assert_eq!(target(&cfg, true, night), Target::ScreenOff);
        assert_eq!(target(&cfg, true, 0), Target::Video);
        cfg.push_enabled = false;
        assert_eq!(target(&cfg, true, 0), Target::Normal);
    }
}
