use crate::{update, updater::Updater};
use std::{fs, path::Path};
#[derive(serde::Serialize)]
pub struct OldSlot {
    pub version: String,
    pub bytes: u64,
}
pub fn old_slots(u: &Updater) -> Result<Vec<OldSlot>, String> {
    if !u.enabled() || u.status.busy || u.pending() || u.trial_unconfirmed() {
        return Err("请等升级和试运行完成后再清理。".into());
    }
    let current = update::version(&u.installed)?;
    if fs::read_to_string(u.root.join("active"))
        .map_err(|_| "当前版本尚未确认，无法清理。")?
        .trim()
        != u.installed
    {
        return Err("当前版本尚未确认，无法清理。".into());
    }
    let previous = match fs::read_to_string(u.root.join("manual-previous")) {
        Ok(s) => {
            update::version(s.trim())?;
            Some(s.trim().to_string())
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(_) => return Err("无法确认回退版本。".into()),
    };
    fn bytes(path: &Path) -> Result<u64, String> {
        let mut size = 0;
        for entry in fs::read_dir(path).map_err(|_| "无法读取旧版本。")? {
            let entry = entry.map_err(|_| "无法读取旧版本。")?;
            let kind = entry.file_type().map_err(|_| "无法读取旧版本。")?;
            if kind.is_file() {
                size += entry.metadata().map_err(|_| "无法读取旧版本。")?.len();
            } else if kind.is_dir() {
                size += bytes(&entry.path())?;
            }
        }
        Ok(size)
    }
    let mut slots = Vec::new();
    for entry in fs::read_dir(&u.root).map_err(|_| "无法读取旧版本。")? {
        let entry = entry.map_err(|_| "无法读取旧版本。")?;
        let name = entry.file_name().to_string_lossy().to_string();
        let Ok(version) = update::version(&name) else {
            continue;
        };
        if !entry.file_type().map_err(|_| "无法读取旧版本。")?.is_dir()
            || version >= current
            || previous.as_deref() == Some(&name)
        {
            continue;
        }
        slots.push(OldSlot {
            version: name,
            bytes: bytes(&entry.path())?,
        });
    }
    slots.sort_by_key(|s| update::version(&s.version).unwrap());
    Ok(slots)
}
