use crate::update::{self, Manifest};
use serde::Serialize;
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};
const RELEASE_ROOT: &str = "https://github.com/jarod520/XiaoNexus/releases/";
#[derive(Clone, Default, Serialize)]
pub struct Status {
    pub busy: bool,
    pub state: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub version: String,
}
#[derive(Clone)]
pub struct Offer {
    pub dialog: String,
    pub manifest: Manifest,
    pub expires: Instant,
}
pub struct Updater {
    pub root: PathBuf,
    pub installed: String,
    pub flavor: String,
    pub status: Status,
    pub offer: Option<Offer>,
}
impl Updater {
    pub fn new(dir: &Path, installed: &str, flavor: &str) -> Self {
        Self {
            root: dir.join("updates"),
            installed: installed.into(),
            flavor: flavor.into(),
            status: Status::default(),
            offer: None,
        }
    }
    pub fn enabled(&self) -> bool {
        std::env::var_os("XIAONEXUS_SLOT_ROOT").is_some_and(|s| Path::new(&s) == self.root)
    }
    pub fn pending(&self) -> bool {
        self.root.join("pending").exists()
    }
    pub fn trial_unconfirmed(&self) -> bool {
        match fs::read_to_string(self.root.join("trial")) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
            Ok(t) => {
                t.trim() != self.installed
                    || fs::read_to_string(self.root.join("active"))
                        .map_or(true, |a| a.trim() != self.installed)
            }
            _ => true,
        }
    }
    pub fn offer_dialog(&self) -> String {
        self.offer
            .as_ref()
            .filter(|o| Instant::now() < o.expires)
            .map(|o| o.dialog.clone())
            .unwrap_or_default()
    }
    pub fn start(
        shared: &Arc<Mutex<Self>>,
        mode: &str,
        dialog: &str,
        expected: Option<Manifest>,
        announce: Option<Arc<dyn Fn(String) + Send + Sync>>,
    ) -> bool {
        if !matches!(mode, "check" | "stage" | "apply") {
            return false;
        }
        let (root, current, flavor, enabled) = {
            let mut u = shared.lock().unwrap();
            if u.status.busy || u.pending() || (mode == "apply" && !u.enabled()) {
                return false;
            }
            u.status = Status {
                busy: true,
                state: "checking".into(),
                version: String::new(),
            };
            u.offer = None;
            (
                u.root.clone(),
                u.installed.clone(),
                u.flavor.clone(),
                u.enabled(),
            )
        };
        let shared = shared.clone();
        let mode = mode.to_string();
        let dialog = dialog.to_string();
        thread::spawn(move || {
            let result = (|| -> Result<(Manifest, bool), String> {
                let http = crate::xiaomi::http_client_redirects(Duration::from_secs(180), 0)?;
                let m = find_update(&http, &current, &flavor)?;
                if expected.as_ref().is_some_and(|e| e != &m) {
                    return Err("available update changed after confirmation".into());
                }
                if mode != "check" {
                    if mode == "apply" {
                        if let Some(say) = &announce {
                            say("正在更新，请勿断电。".into());
                        }
                    }
                    stage_update(&http, &root, &m)?;
                    if mode == "apply" {
                        xiaonexus_platform::atomic_write(
                            &root.join("pending"),
                            format!("{}\n", m.version).as_bytes(),
                            0o600,
                        )
                        .map_err(|_| "update scheduling failed")?;
                    }
                }
                Ok((m, mode == "check" && !dialog.is_empty() && enabled))
            })();
            let mut u = shared.lock().unwrap();
            let mut message = "发现新版本。要安装，请说立即升级。";
            match result {
                Ok((m, offer)) => {
                    u.status = Status {
                        busy: false,
                        state: match mode.as_str() {
                            "check" => "available",
                            "stage" => "staged",
                            _ => "pending",
                        }
                        .into(),
                        version: m.version.clone(),
                    };
                    if offer {
                        u.offer = Some(Offer {
                            dialog,
                            manifest: m,
                            expires: Instant::now() + Duration::from_secs(15),
                        });
                        return;
                    }
                    if mode == "apply" {
                        message = "更新已准备好。音箱空闲后会自动安装，请勿断电。";
                    }
                }
                Err(error) => {
                    let no_newer = error == "update must be newer than installed version";
                    let space = error == "insufficient update space";
                    u.status = Status {
                        state: if space {
                            "insufficient_space"
                        } else {
                            "unavailable"
                        }
                        .into(),
                        ..Default::default()
                    };
                    message = if no_newer {
                        "当前没有可用的新版本。"
                    } else if space {
                        "存储空间不足。请说清理旧版本，腾出空间后再升级。"
                    } else {
                        "更新未能准备完成，请稍后再试。"
                    };
                }
            }
            drop(u);
            if let Some(say) = announce {
                say(message.into());
            }
        });
        true
    }
}
pub fn allowed_release_url(url: &url::Url) -> bool {
    if url.scheme() != "https"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port().is_some()
    {
        return false;
    }
    match url.host_str() {
        Some("github.com") => url.path().starts_with("/jarod520/XiaoNexus/releases/"),
        Some("release-assets.githubusercontent.com" | "objects.githubusercontent.com") => true,
        _ => false,
    }
}
fn asset(http: &ureq::Agent, uri: &str) -> Result<ureq::Response, String> {
    let mut url = url::Url::parse(uri).map_err(|_| "invalid release URL")?;
    for _ in 0..5 {
        if !allowed_release_url(&url) {
            return Err("invalid update redirect".into());
        }
        let response = http
            .get(url.as_str())
            .call()
            .map_err(|_| "release asset unavailable")?;
        if response.status() == 200 {
            return Ok(response);
        }
        if !matches!(response.status(), 301 | 302 | 303 | 307 | 308) {
            return Err("release asset unavailable".into());
        }
        url = url
            .join(
                response
                    .header("location")
                    .ok_or("missing release redirect")?,
            )
            .map_err(|_| "invalid update redirect")?;
    }
    Err("too many update redirects".into())
}
fn small_asset(http: &ureq::Agent, uri: &str, max: u64) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    asset(http, uri)?
        .into_reader()
        .take(max + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "release metadata unavailable")?;
    if bytes.len() as u64 > max {
        return Err("release metadata too large".into());
    }
    Ok(bytes)
}
pub fn find_update(http: &ureq::Agent, current: &str, flavor: &str) -> Result<Manifest, String> {
    if !matches!(flavor, "standard" | "doorbell") {
        return Err("invalid release flavor".into());
    }
    let root = format!("{RELEASE_ROOT}latest/download/lx04-{flavor}.json");
    let raw = small_asset(http, &root, 4096)?;
    let sig = small_asset(http, &format!("{root}.sig"), 64)?;
    update::verify_manifest(
        &raw,
        &sig,
        &update::unhex(update::RELEASE_KEY)?,
        current,
        flavor,
    )
}
pub fn stage_update(http: &ureq::Agent, root: &Path, m: &Manifest) -> Result<(), String> {
    fs::create_dir_all(root).map_err(|_| "update directory unavailable")?;
    if fs2::available_space(root).map_err(|_| "update space unavailable")?
        < m.size + update::MAX_UNPACKED + (16 << 20)
    {
        return Err("insufficient update space".into());
    }
    let target = root.join(&m.version);
    let metadata = serde_json::to_vec(m).map_err(|_| "invalid update manifest")?;
    if target.exists() {
        if fs::read(target.join("verified-manifest.json"))
            .ok()
            .as_deref()
            == Some(metadata.as_slice())
        {
            return Ok(());
        }
        return Err("update slot already exists".into());
    }
    let stage = root.join(format!(
        ".stage-{}",
        crate::auth::random_hex().map_err(|_| "update allocation failed")?
    ));
    fs::create_dir(&stage).map_err(|_| "update allocation failed")?;
    let result = (|| -> Result<(), String> {
        let archive_path = stage.join("archive.tar.gz");
        let mut archive = xiaonexus_platform::private_options(0o600)
            .open(&archive_path)
            .map_err(|_| "update archive allocation failed")?;
        let uri = format!(
            "{RELEASE_ROOT}download/{}/XiaoNexus-{}-LX04-{}-armv7.tar.gz",
            m.version, m.version, m.flavor
        );
        update::save_verified_archive(asset(http, &uri)?.into_reader(), &mut archive, m)?;
        archive
            .sync_all()
            .map_err(|_| "update archive sync failed")?;
        drop(archive);
        update::extract_update(
            &stage,
            fs::File::open(&archive_path).map_err(|_| "update archive unavailable")?,
        )?;
        fs::remove_file(&archive_path).map_err(|_| "update archive cleanup failed")?;
        xiaonexus_platform::atomic_write(&stage.join("verified-manifest.json"), &metadata, 0o600)
            .map_err(|_| "update metadata save failed")?;
        fs::rename(&stage, &target).map_err(|_| "update publication failed")?;
        xiaonexus_platform::sync_directory(root).map_err(|_| "update directory sync failed")?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_dir_all(&stage);
    }
    result
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn release_redirects_are_pinned_to_primary_repository() {
        for u in [
            "https://github.com/jarod520/XiaoNexus/releases/latest/download/a",
            "https://release-assets.githubusercontent.com/a",
        ] {
            assert!(allowed_release_url(&url::Url::parse(u).unwrap()));
        }
        for u in [
            "http://github.com/jarod520/XiaoNexus/releases/a",
            "https://github.com/jarod360/XiaoNexus/releases/a",
            "https://example.com/a",
            "https://user:pass@github.com/jarod520/XiaoNexus/releases/a",
        ] {
            assert!(!allowed_release_url(&url::Url::parse(u).unwrap()));
        }
    }
}
