//! Root Android controls. No shell interpolation or global log suppression.
use serde::{Deserialize, Serialize};

pub const ROM_UPDATE_PACKAGE: &str = "com.xiaomi.mico.romupdate";
pub type DeviceResult<T> = Result<T, String>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SystemUpdateStatus {
    pub blocked: bool,
}

pub fn system_update_status(
    mut run: impl FnMut(&str, &[&str]) -> DeviceResult<String>,
) -> DeviceResult<SystemUpdateStatus> {
    if !run("pm", &["path", ROM_UPDATE_PACKAGE])?
        .trim()
        .starts_with("package:")
    {
        return Err("无法读取系统升级组件".into());
    }
    let output = run(
        "pm",
        &["list", "packages", "-d", "--user", "0", ROM_UPDATE_PACKAGE],
    )?;
    Ok(SystemUpdateStatus {
        blocked: output
            .lines()
            .any(|line| line.trim() == format!("package:{ROM_UPDATE_PACKAGE}")),
    })
}

pub fn set_system_update(
    blocked: bool,
    mut run: impl FnMut(&str, &[&str]) -> DeviceResult<String>,
) -> DeviceResult<SystemUpdateStatus> {
    system_update_status(&mut run)?;
    run(
        "pm",
        &[
            if blocked { "disable-user" } else { "enable" },
            "--user",
            "0",
            ROM_UPDATE_PACKAGE,
        ],
    )?;
    if blocked {
        run("am", &["force-stop", "--user", "0", ROM_UPDATE_PACKAGE])?;
    }
    let status = system_update_status(&mut run)?;
    if status.blocked != blocked {
        return Err("系统升级设置未生效，请检查 root 权限".into());
    }
    Ok(status)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PushDnd {
    #[serde(default = "default_push_enabled")]
    pub push_enabled: bool,
    pub enabled: bool,
    pub start: String,
    pub end: String,
    #[serde(default)]
    pub screen_off: bool,
    #[serde(default)]
    pub brighten_video: bool,
}
impl Default for PushDnd {
    fn default() -> Self {
        Self {
            push_enabled: true,
            enabled: false,
            start: "22:00".into(),
            end: "08:00".into(),
            screen_off: false,
            brighten_video: false,
        }
    }
}
pub fn minute_of_day(value: &str) -> DeviceResult<u16> {
    let b = value.as_bytes();
    if b.len() != 5 || b[2] != b':' || ![b[0], b[1], b[3], b[4]].iter().all(u8::is_ascii_digit) {
        return Err("请用 HH:MM 设置时间".into());
    }
    let hour = (b[0] - b'0') as u16 * 10 + (b[1] - b'0') as u16;
    let minute = (b[3] - b'0') as u16 * 10 + (b[4] - b'0') as u16;
    if hour > 23 || minute > 59 {
        return Err("请用 HH:MM 设置时间".into());
    }
    Ok(hour * 60 + minute)
}
impl PushDnd {
    pub fn validate(&self) -> DeviceResult<()> {
        if minute_of_day(&self.start)? == minute_of_day(&self.end)? {
            return Err("起止时间需要不同".into());
        }
        Ok(())
    }
    pub fn active_at_unix(&self, seconds: i64) -> DeviceResult<bool> {
        let in_window = self.in_window_at_unix(seconds)?;
        Ok(self.enabled && in_window)
    }
    pub fn in_window_at_unix(&self, seconds: i64) -> DeviceResult<bool> {
        self.validate()?;
        let minute = ((seconds + 28800).rem_euclid(86400) / 60) as u16;
        let start = minute_of_day(&self.start)?;
        let end = minute_of_day(&self.end)?;
        Ok(if start < end {
            minute >= start && minute < end
        } else {
            minute >= start || minute < end
        })
    }
    /// Same UTC kernel rules as the Go baseline; localhost and other devices are excluded by the INPUT jump.
    pub fn iptables_rules(&self) -> DeviceResult<String> {
        self.validate()?;
        let mut rules = "*filter\n:NEXUS_PUSH_DND - [0:0]\n-F NEXUS_PUSH_DND\n".to_string();
        if !self.push_enabled {
            rules.push_str("-A NEXUS_PUSH_DND -p tcp -j REJECT --reject-with tcp-reset\n");
        } else if self.enabled {
            let start = (i32::from(minute_of_day(&self.start)?) - 480).rem_euclid(1440) * 60;
            let end = ((i32::from(minute_of_day(&self.end)?) - 480).rem_euclid(1440) * 60 - 1)
                .rem_euclid(86400);
            let stamp = |s: i32| format!("{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60);
            let mut add = |a, b| {
                rules.push_str(&format!("-A NEXUS_PUSH_DND -p tcp -m time --timestart {} --timestop {} -j REJECT --reject-with tcp-reset\n",stamp(a),stamp(b)))
            };
            if start <= end {
                add(start, end);
            } else {
                add(start, 86399);
                add(0, end);
            }
        }
        rules.push_str("COMMIT\n");
        Ok(rules)
    }
    pub fn from_legacy_script(script: &str) -> DeviceResult<Self> {
        let json = script
            .lines()
            .nth(1)
            .and_then(|line| line.strip_prefix("# XIAONEXUS_PUSH_DND "))
            .ok_or("勿扰配置无法读取")?;
        let value: Self = serde_json::from_str(json).map_err(|_| "勿扰配置无法读取")?;
        value.validate()?;
        Ok(value)
    }
}
fn default_push_enabled() -> bool {
    true
}

pub fn enable_wireless_adb(
    mut run: impl FnMut(&str, &[&str]) -> DeviceResult<String>,
) -> DeviceResult<()> {
    if run("getprop", &["sys.boot_completed"])?.trim() != "1" {
        return Err("Android boot incomplete".into());
    }
    if run("getprop", &["ro.adb.secure"])?.trim() != "1" {
        return Err("authenticated ADB required".into());
    }
    if run("getprop", &["service.adb.tcp.port"])?.trim() == "5555"
        && run("getprop", &["persist.adb.tcp.port"])?.trim() == "5555"
    {
        return Ok(());
    }
    run("setprop", &["persist.adb.tcp.port", "5555"])?;
    run("setprop", &["service.adb.tcp.port", "5555"])?;
    run("stop", &["adbd"])?;
    run("start", &["adbd"])?;
    if run("getprop", &["service.adb.tcp.port"])?.trim() != "5555" {
        return Err("wireless ADB port was not applied".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn disabled_doorbell_blocks_outside_the_schedule() {
        let value = PushDnd {
            push_enabled: false,
            ..PushDnd::default()
        };
        let rules = value.iptables_rules().unwrap();
        assert!(rules.contains("-A NEXUS_PUSH_DND -p tcp -j REJECT"));
        assert!(!rules.contains("--timestart"));
        let old = PushDnd::from_legacy_script(
            "#!/system/bin/sh\n# XIAONEXUS_PUSH_DND {\"enabled\":true,\"start\":\"22:00\",\"end\":\"08:00\"}\n"
        ).unwrap();
        assert!(old.push_enabled);
        assert!(old.enabled);
    }
    #[test]
    fn utc_rules_and_half_open_beijing_schedule() {
        let d = PushDnd {
            enabled: true,
            ..Default::default()
        };
        assert!(d.active_at_unix(14 * 3600).unwrap()); // 22:00 Beijing
        assert!(!d.active_at_unix(0).unwrap()); // 08:00 Beijing
        let rules = d.iptables_rules().unwrap();
        assert!(rules.contains("--timestart 14:00:00 --timestop 23:59:59"));
        assert_eq!(rules.matches("-A NEXUS_PUSH_DND").count(), 1);
        let d = PushDnd {
            push_enabled: true,
            enabled: true,
            start: "08:00".into(),
            end: "22:00".into(),
            ..Default::default()
        };
        assert!(d.active_at_unix(0).unwrap());
        assert!(!d.active_at_unix(14 * 3600).unwrap());
        assert!(d.iptables_rules().unwrap().contains("--timestop 13:59:59"));
    }
    #[test]
    fn legacy_config_round_trip_and_validation() {
        let d = PushDnd::default();
        let text = format!(
            "#!/system/bin/sh\n# XIAONEXUS_PUSH_DND {}\n",
            serde_json::to_string(&d).unwrap()
        );
        assert_eq!(PushDnd::from_legacy_script(&text).unwrap(), d);
        assert!(!d.iptables_rules().unwrap().contains("-A NEXUS_PUSH_DND"));
        for t in ["9:00", "24:00", "00:60", "00:0x", "00:00;reboot"] {
            assert!(minute_of_day(t).is_err());
        }
        assert!(PushDnd {
            start: "08:00".into(),
            end: "08:00".into(),
            ..d
        }
        .validate()
        .is_err());
    }
    #[test]
    fn ota_requires_exact_package_and_verified_readback() {
        let mut disabled = false;
        let mut stopped = false;
        let state = set_system_update(true, |name, args| {
            if name == "am" {
                stopped = true;
            }
            if args[0] == "disable-user" {
                disabled = true;
            }
            Ok(if args[0] == "path" {
                "package:/system/rom.apk".into()
            } else if args[0] == "list" && disabled {
                format!("package:{ROM_UPDATE_PACKAGE}\n")
            } else {
                String::new()
            })
        })
        .unwrap();
        assert!(state.blocked && stopped);
        assert!(
            !system_update_status(|_, args| Ok(if args[0] == "path" {
                "package:/rom.apk".into()
            } else {
                format!("package:{ROM_UPDATE_PACKAGE}.fake")
            }))
            .unwrap()
            .blocked
        );
    }
    #[test]
    fn wireless_adb_preserves_authentication() {
        let mut changed = false;
        assert!(enable_wireless_adb(|name, args| {
            if name == "setprop" {
                changed = true;
            }
            Ok(if args[0] == "sys.boot_completed" {
                "1"
            } else {
                "0"
            }
            .into())
        })
        .is_err());
        assert!(!changed);
        assert!(enable_wireless_adb(|name, args| Ok(if name == "getprop" {
            if args[0] == "service.adb.tcp.port" {
                "5555"
            } else {
                "1"
            }
        } else {
            ""
        }
        .into()))
        .is_ok());
    }
}
