use crate::{
    admin::Admin,
    auth,
    device::PushDnd,
    http::{Request, Response},
    jobs::Jobs,
    model::{self, Model},
    updater::Updater,
    xiaomi::Xiaomi,
    AdminRules,
};
use serde::Deserialize;
use serde_json::json;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, RwLock,
    },
    thread,
    time::{Duration, Instant},
};
pub const VERSION: &str = match option_env!("XIAONEXUS_VERSION") {
    Some(v) => v,
    None => "RUST-EXPERIMENTAL",
};
pub const FLAVOR: &str = match option_env!("XIAONEXUS_FLAVOR") {
    Some(v) => v,
    None => "standard",
};
#[derive(Default, Clone, Deserialize)]
#[serde(default)]
pub struct Config {
    pub hardware: String,
    pub account: String,
    pub mi_did: String,
    pub bot: String,
    pub openai_key: String,
    pub openai_backend: String,
    pub prompt: String,
}
pub struct Speaker {
    pub client: Xiaomi,
    pub did: String,
    pub refresh_at: Option<Instant>,
}
pub struct State {
    pub xiaomi_setup: Mutex<crate::xiaomi_setup::Setup>,
    pub dir: PathBuf,
    pub key: String,
    pub admin: Mutex<Admin>,
    pub model: RwLock<Model>,
    pub rules: RwLock<AdminRules>,
    pub enabled: AtomicBool,
    pub setup: AtomicBool,
    pub speaker_ready: AtomicBool,
    pub speaker_needs_auth: AtomicBool,
    pub speaker: Mutex<Option<Speaker>>,
    pub jobs: Mutex<Jobs>,
    pub doorbell_blocked: AtomicBool,
    pub updater: Arc<Mutex<Updater>>,
    pub stop: Arc<AtomicBool>,
    pub prompt: String,
    pub config: Config,
    pub dnd: Mutex<PushDnd>,
}
fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T, String> {
    serde_json::from_slice(&fs::read(path).map_err(|_| "configuration unavailable")?)
        .map_err(|_| "configuration invalid".into())
}
impl State {
    pub fn new(config_path: &Path, token_path: &Path) -> Result<Arc<Self>, String> {
        let dir = token_path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .ok_or("invalid token directory")?
            .to_path_buf();
        fs::create_dir_all(&dir).map_err(|_| "runtime directory unavailable")?;
        let key = auth::control_token(token_path).map_err(|_| "control token unavailable")?;
        let admin = Admin::load(&dir)?;
        let config = if config_path.exists() {
            read_json::<Config>(config_path)?
        } else {
            Config::default()
        };
        let model = if dir.join("admin-model.json").exists() {
            read_json::<Model>(&dir.join("admin-model.json"))?
        } else {
            Model {
                endpoint: if config.openai_backend.is_empty() {
                    "https://api.deepseek.com".into()
                } else {
                    config.openai_backend.clone()
                },
                name: if config.bot.is_empty() || config.bot == "gpt" {
                    "deepseek-flash".into()
                } else {
                    config.bot.clone()
                },
                key: config.openai_key.clone(),
            }
        };
        let rules = read_json::<AdminRules>(&dir.join("admin-rules.json"))
            .ok()
            .filter(|r| r.validate().is_ok())
            .unwrap_or_default();
        let setup = dir.join("setup-pending").exists()
            || (!dir.join("admin-xiaomi.json").exists()
                && (config.account.is_empty() || config.mi_did.is_empty()));
        if setup && !dir.join("setup-pending").exists() {
            xiaonexus_platform::atomic_write(&dir.join("setup-pending"), b"", 0o600)
                .map_err(|_| "setup state save failed")?;
        }
        let enabled = !setup
            && fs::read_to_string(dir.join("admin-routing.json")).unwrap_or_else(|_| "true".into())
                == "true";
        let dnd = read_dnd(&dir)?;
        let prompt = config.prompt.clone();
        let updater = Arc::new(Mutex::new(Updater::new(&dir, VERSION, FLAVOR)));
        Ok(Arc::new(Self {
            xiaomi_setup: Mutex::new(crate::xiaomi_setup::Setup::default()),
            dir,
            key,
            admin: Mutex::new(admin),
            model: RwLock::new(model),
            rules: RwLock::new(rules),
            enabled: AtomicBool::new(enabled),
            setup: AtomicBool::new(setup),
            speaker_ready: AtomicBool::new(false),
            speaker_needs_auth: AtomicBool::new(false),
            speaker: Mutex::new(None),
            jobs: Mutex::new(Jobs::default()),
            doorbell_blocked: AtomicBool::new(FLAVOR == "doorbell"),
            updater,
            stop: Arc::new(AtomicBool::new(false)),
            prompt,
            config,
            dnd: Mutex::new(dnd),
        }))
    }
    pub fn event(&self, name: &str) {
        self.admin.lock().unwrap().event(name);
    }
    pub fn preempt(&self) {
        self.jobs.lock().unwrap().preempt();
    }
    pub fn restore_speaker(self: &Arc<Self>) {
        let state = self.clone();
        thread::spawn(move || {
            #[derive(Deserialize)]
            #[allow(non_snake_case)]
            struct Binding {
                Account: String,
                DID: String,
                TokenDirectory: String,
            }
            let mut account = state.config.account.clone();
            let mut did = state.config.mi_did.clone();
            let mut token = state.dir.join(".mi.token");
            if state.dir.join("admin-xiaomi.json").exists() {
                let Ok(b) = read_json::<Binding>(&state.dir.join("admin-xiaomi.json")) else {
                    return;
                };
                if !b.TokenDirectory.starts_with("xiaomi-")
                    || Path::new(&b.TokenDirectory)
                        .file_name()
                        .and_then(|s| s.to_str())
                        != Some(&b.TokenDirectory)
                {
                    return;
                }
                account = b.Account;
                did = b.DID;
                token = state.dir.join(b.TokenDirectory).join(".mi.token");
            }
            let Ok(mut client) = Xiaomi::load(&token, &account) else {
                return;
            };
            let Ok(devices) = client.devices() else {
                return;
            };
            let serial =
                xiaonexus_platform::run_android("getprop", &["ro.serialno"]).unwrap_or_default();
            let mac = fs::read_to_string("/sys/class/net/wlan0/address").unwrap_or_default();
            let local: Vec<_> = devices
                .iter()
                .filter(|d| crate::xiaomi::matches_local(d, serial.trim(), mac.trim()))
                .collect();
            if local.len() != 1 || local[0].did != did {
                return;
            }
            if !client
                .tokens
                .sids
                .get("xiaomiio")
                .is_some_and(|s| !s.ssecurity.is_empty() && !s.service_token.is_empty())
                && client.renew_cached_sid("xiaomiio").is_err()
            {
                return;
            }
            let mut speaker = state.speaker.lock().unwrap();
            if speaker.is_none() {
                *speaker = Some(Speaker {
                    client,
                    did,
                    refresh_at: None,
                });
                state.speaker_ready.store(true, Ordering::Release);
            }
        });
    }
    pub fn native_speech(&self, text: &str, cancelled: &dyn Fn() -> bool) -> Result<(), String> {
        let mut speaker = self.speaker.lock().unwrap();
        let speaker = speaker.as_mut().ok_or("speaker unavailable")?;
        if cancelled() {
            return Err("speech cancelled".into());
        }
        let result = speaker.client.tts(&speaker.did, text, 5, 1);
        match result {
            Ok(()) => {
                self.speaker_needs_auth.store(false, Ordering::Release);
                Ok(())
            }
            Err(error) => {
                if cancelled()
                    || !error.contains("HTTP 401;")
                    || speaker
                        .refresh_at
                        .is_some_and(|at| at.elapsed() < Duration::from_secs(300))
                {
                    return Err(error);
                }
                speaker.refresh_at = Some(Instant::now());
                eprintln!("MIOT_TTS_AUTH401_CACHED_PASS_REFRESH_ONCE");
                if let Err(error) = speaker.client.renew_cached_sid("xiaomiio") {
                    if error.contains("cached login rejected")
                        || error.contains("verified cached passToken")
                    {
                        self.speaker_needs_auth.store(true, Ordering::Release);
                    }
                    return Err(error);
                }
                if cancelled() {
                    return Err("speech cancelled".into());
                }
                let result = speaker.client.tts(&speaker.did, text, 5, 1);
                self.speaker_needs_auth.store(
                    result.as_ref().is_err_and(|e| e.contains("HTTP 401;")),
                    Ordering::Release,
                );
                result
            }
        }
    }
    pub fn handle(self: &Arc<Self>, r: Request) -> Response {
        if r.path == "/" || r.path.starts_with("/admin/") {
            return crate::management::handle(self, &r);
        }
        if !auth::constant_equal(
            r.header("authorization")
                .strip_prefix("Bearer ")
                .unwrap_or_default(),
            &self.key,
        ) {
            return Response::text(401, "unauthorized");
        }
        if r.method == "GET" && r.path == "/v1/health" {
            let jobs = self.jobs.lock().unwrap();
            let updater = self.updater.lock().unwrap();
            let blocked = self.doorbell_blocked.load(Ordering::Acquire);
            let paused =
                !self.enabled.load(Ordering::Acquire) || self.setup.load(Ordering::Acquire);
            let model_ready = self.model.read().unwrap().valid();
            let speaker_ready = self.speaker_ready.load(Ordering::Acquire)
                && !self.speaker_needs_auth.load(Ordering::Acquire);
            let mode = if paused {
                "routing-paused"
            } else if blocked {
                "doorbell-prioritized-or-state-unavailable"
            } else {
                "pass-all-until-refusal"
            };
            return Response::json(
                json!({"healthy":true,"ready":model_ready&&speaker_ready&&!paused&&!blocked,
                    "routing_blocked":paused||blocked||!model_ready||!speaker_ready,
                    "mode":mode,"no_global_mute":true,"agent_busy":jobs.busy,
                    "waiting_dialog_id":jobs.waiting,"doorbell_blocked":blocked,
                    "update_pending":!updater.status.busy&&updater.pending(),
                    "update_offer":updater.offer_dialog(),"rules":*self.rules.read().unwrap()}),
            );
        }
        if r.method == "POST" && r.path == "/v1/update/voice" {
            return crate::management::voice_update(self, &r);
        }
        if r.path != "/v1/query" || r.method != "POST" {
            return Response::text(404, "not found");
        }
        let Ok(request) = xiaonexus_protocol::decode_query_request(&r.body) else {
            return Response::text(400, "invalid json");
        };
        if request.validate().is_err() {
            return Response::text(400, "invalid request");
        }
        if !self.enabled.load(Ordering::Acquire)
            || self.setup.load(Ordering::Acquire)
            || !self.speaker_ready.load(Ordering::Acquire)
            || self.speaker_needs_auth.load(Ordering::Acquire)
        {
            return Response::text(503, "routing paused");
        }
        if self.doorbell_blocked.load(Ordering::Acquire) {
            return Response::text(503, "doorbell prioritized");
        }
        let model = self.model.read().unwrap().clone();
        if !model.valid() {
            return Response::text(503, "model unavailable");
        }
        let generation = match self.jobs.lock().unwrap().accept(&request, Instant::now()) {
            Ok(g) => g,
            Err(code) => return Response::text(code, "duplicate dialog or answer in progress"),
        };
        self.event("answer_accepted");
        let state = self.clone();
        thread::spawn(move || state.answer(generation, request, model));
        let mut response = Response::json(json!({"accepted":true}));
        response.code = 202;
        response
    }
    fn answer(
        self: Arc<Self>,
        generation: u64,
        request: xiaonexus_protocol::QueryRequest,
        model: Model,
    ) {
        struct Finish(Arc<State>, u64);
        impl Drop for Finish {
            fn drop(&mut self) {
                self.0.jobs.lock().unwrap().finish(self.1);
            }
        }
        let _finish = Finish(self.clone(), generation);
        let deadline = Instant::now() + Duration::from_secs(45);
        let cancelled = || {
            self.stop.load(Ordering::Relaxed)
                || Instant::now() >= deadline
                || self.doorbell_blocked.load(Ordering::Acquire)
                || self.jobs.lock().unwrap().generation != generation
        };
        let Ok(http) = crate::xiaomi::http_client(Duration::from_secs(45)) else {
            return;
        };
        let mut transport = model::HttpTransport {
            model: &model,
            http,
            deadline,
            cancelled: &cancelled,
        };
        let result = model::answer_with(
            &mut transport,
            &model.name,
            &self.prompt,
            &request.answer_query(),
            chrono::Utc::now().with_timezone(&chrono::FixedOffset::east_opt(28800).unwrap()),
        );
        if cancelled() {
            return;
        }
        let text = match result {
            Ok(t) => t,
            Err(_) => {
                self.event("answer_failed");
                "DeepSeek 请求没有成功，请稍后重试。".into()
            }
        };
        if text.trim().is_empty() {
            return;
        }
        self.jobs.lock().unwrap().finish_waiting(generation);
        if cancelled() {
            return;
        }
        let _=xiaonexus_platform::run_android("am",&["start","-n","com.xiaomi.micolauncher/com.xiaomi.micolauncher.skills.baike.view.BaikeTextActivity","--es","KEY_TEXT_TITLE","DeepSeek","--es","KEY_TEXT_CONTENT",&text]);
        if cancelled() {
            return;
        }
        let speech = text
            .replace("**", "")
            .replace(['#', '`'], "")
            .replace('\n', " ");
        if self.native_speech(&speech, &cancelled).is_ok() {
            self.event("tts_accepted");
        } else {
            self.event("tts_rejected");
        }
    }
}
pub fn read_dnd(dir: &Path) -> Result<PushDnd, String> {
    let path = dir.join("push-dnd.json");
    let value = if path.exists() {
        read_json(&path)?
    } else {
        let legacy = dir
            .parent()
            .ok_or("invalid runtime directory")?
            .join("service.d/zz-xiaonexus-push-dnd.sh");
        if legacy.exists() {
            PushDnd::from_legacy_script(
                &fs::read_to_string(legacy).map_err(|_| "quiet hours unavailable")?,
            )?
        } else {
            PushDnd::default()
        }
    };
    value.validate()?;
    Ok(value)
}
pub fn apply_dnd(value: &PushDnd) -> Result<(), String> {
    let mut command = xiaonexus_platform::android_command("iptables-restore", &["--noflush"])
        .map_err(|_| "firewall unavailable")?;
    xiaonexus_platform::bounded_command_input(
        &mut command,
        Duration::from_secs(8),
        16384,
        Some(value.iptables_rules()?.into_bytes()),
    )
    .map_err(|_| "quiet hours rules failed")?;
    let args = [
        "-C",
        "INPUT",
        "-p",
        "tcp",
        "!",
        "-s",
        "127.0.0.1/32",
        "--dport",
        "7979",
        "-j",
        "NEXUS_PUSH_DND",
    ];
    if xiaonexus_platform::run_android("iptables", &args).is_err() {
        let mut insert = args;
        insert[0] = "-I";
        let mut all = insert.to_vec();
        all.insert(2, "1");
        xiaonexus_platform::run_android("iptables", &all).map_err(|_| "quiet hours jump failed")?;
    }
    Ok(())
}
pub fn same_lan(r: &Request) -> bool {
    let (std::net::IpAddr::V4(local), std::net::IpAddr::V4(peer)) = (r.local.ip(), r.peer.ip())
    else {
        return false;
    };
    if !local.is_private() || !peer.is_private() {
        return false;
    }
    if_addrs::get_if_addrs().is_ok_and(|ifs|ifs.iter().any(|i|matches!(i.addr,if_addrs::IfAddr::V4(ref a)if a.ip==local&&(u32::from(a.netmask)&u32::from(local))==(u32::from(a.netmask)&u32::from(peer)))))
}
pub fn entry() -> Result<(), String> {
    let mut config = PathBuf::from("/data/adb/xiaonexus/config.json");
    let mut token = PathBuf::from("/data/adb/xiaonexus/control.token");
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--wireless-adb" => return crate::resident::wireless_adb(),
            "--start-resident" => return crate::resident::start(Path::new("/data/adb/xiaonexus")),
            "--stop-runtime" => return crate::resident::stop(Path::new("/data/adb/xiaonexus")),
            "--resident" => return crate::resident::run(Path::new("/data/adb/xiaonexus")),
            "--install-resident" => {
                return crate::resident::install(Path::new("/data/adb/xiaonexus"))
            }
            "--config" => config = PathBuf::from(args.next().ok_or("missing config path")?),
            "--token" => token = PathBuf::from(args.next().ok_or("missing token path")?),
            "--version" => {
                println!("{VERSION}");
                return Ok(());
            }
            _ => return Err("unknown Agent option".into()),
        }
    }
    let state = State::new(&config, &token)?;
    let signal = state.stop.clone();
    ctrlc::set_handler(move || signal.store(true, Ordering::Relaxed))
        .map_err(|_| "signal setup failed")?;
    let handler = {
        let state = state.clone();
        Arc::new(move |r| state.handle(r)) as crate::http::Handler
    };
    let loopback =
        crate::http::listen("127.0.0.1:18765", handler.clone(), None, state.stop.clone())
            .map_err(|_| "loopback listen failed")?;
    let tls_path = state.dir.join("admin-tls.crt");
    let key_path = state.dir.join("admin-tls.key");
    let mut tls = None;
    let mut lan_allowed = true;
    if tls_path.exists() || key_path.exists() {
        let load = (|| -> Result<Arc<rustls::ServerConfig>, String> {
            let _ = rustls::crypto::ring::default_provider().install_default();
            let certs = rustls_pemfile::certs(&mut std::io::BufReader::new(
                fs::File::open(tls_path).map_err(|_| "certificate unavailable")?,
            ))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| "certificate invalid")?;
            let key = rustls_pemfile::private_key(&mut std::io::BufReader::new(
                fs::File::open(key_path).map_err(|_| "private key unavailable")?,
            ))
            .map_err(|_| "private key invalid")?
            .ok_or("private key absent")?;
            Ok(Arc::new(
                rustls::ServerConfig::builder()
                    .with_no_client_auth()
                    .with_single_cert(certs, key)
                    .map_err(|_| "TLS configuration invalid")?,
            ))
        })();
        match load {
            Ok(config) => tls = Some(config),
            Err(_) => {
                lan_allowed = false;
                eprintln!("LAN HTTPS certificate unavailable");
            }
        }
    }
    if lan_allowed {
        let lan_handler = {
            let state = state.clone();
            Arc::new(move |r: Request| {
                if !same_lan(&r) || r.header("host") != r.local.to_string() {
                    return Response::text(403, "local network access only");
                }
                if r.path != "/" && !r.path.starts_with("/admin/") {
                    return Response::text(404, "not found");
                }
                state.handle(r)
            }) as crate::http::Handler
        };
        let https = tls.is_some();
        if crate::http::listen("0.0.0.0:8765", lan_handler, tls, state.stop.clone()).is_err() {
            eprintln!("LAN management listener unavailable");
        }
        if https {
            let redirect = Arc::new(move |r: Request| {
                if !same_lan(&r)
                    || !(r.header("host") == r.local.ip().to_string()
                        || r.header("host") == format!("{}:8765", r.local.ip()))
                {
                    return Response::text(403, "local network access only");
                }
                if !matches!(r.method.as_str(), "GET" | "HEAD") {
                    return Response::text(405, "method not allowed");
                }
                let mut response = Response::text(302, "");
                response
                    .headers
                    .push(("Location".into(), format!("https://{}:8765/", r.local.ip())));
                response
            }) as crate::http::Handler;
            let _ = crate::http::listen("0.0.0.0:80", redirect, None, state.stop.clone());
        }
    }
    state.restore_speaker();
    let display_worker = {
        let state = state.clone();
        thread::spawn(move || {
            let http = ureq::AgentBuilder::new()
                .timeout(Duration::from_millis(500))
                .redirects(0)
                .build();
            let mut guard = crate::doorbell::Doorbell::default();
            let mut display = crate::display::Display::new(&state.dir);
            let mut warned = false;
            while !state.stop.load(Ordering::Relaxed) {
                if FLAVOR == "doorbell" {
                    let blocked = guard.check(&http);
                    if crate::doorbell::update_blocked(&state.doorbell_blocked, blocked) {
                        state.preempt();
                        state.event("doorbell_blocked");
                    }
                }
                let target = crate::display::target(
                    &state.dnd.lock().unwrap(),
                    guard.video_active,
                    chrono::Utc::now().timestamp(),
                );
                if display.update(target).is_err() && !warned {
                    eprintln!("XiaoNexus LX04 display control failed");
                    warned = true;
                }
                thread::sleep(Duration::from_millis(if FLAVOR == "doorbell" {
                    250
                } else {
                    1000
                }));
            }
        })
    };
    eprintln!("XiaoNexus answer receiver ready on 127.0.0.1");
    while !state.stop.load(Ordering::Relaxed) {
        thread::sleep(Duration::from_millis(100));
    }
    state.preempt();
    let _ = display_worker.join();
    let _ = loopback.join();
    Ok(())
}
