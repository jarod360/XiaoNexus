use crate::{
    auth::{constant_equal, random_hex, Credential},
    http::{Request, Response},
};
use serde_json::{json, Value};
use std::{
    collections::VecDeque,
    path::Path,
    time::{Duration, Instant},
};
pub const DEFAULT_PASSWORD: &str = "XiaoNexus-LX04";
pub struct Admin {
    pub credential: Credential,
    pub session: String,
    expires: Instant,
    next_login: Instant,
    pub events: VecDeque<Value>,
    pub tested_model: String,
    pub tested_speaker: String,
}
impl Admin {
    pub fn load(dir: &Path) -> Result<Self, String> {
        let path = dir.join("admin-password.json");
        let credential = if path.exists() {
            Credential::load(&path).map_err(|_| "invalid admin credential")?
        } else {
            let initial = std::fs::read_to_string(dir.join("initial-password")).ok();
            let password = initial
                .as_deref()
                .map(str::trim)
                .unwrap_or(DEFAULT_PASSWORD);
            if initial.is_some() && !(20..=128).contains(&password.len()) {
                return Err("invalid initial password file".into());
            }
            let credential =
                Credential::create(password, true).map_err(|_| "credential generation failed")?;
            credential
                .save(&path)
                .map_err(|_| "credential save failed")?;
            credential
        };
        Ok(Self {
            credential,
            session: String::new(),
            expires: Instant::now(),
            next_login: Instant::now(),
            events: VecDeque::new(),
            tested_model: String::new(),
            tested_speaker: String::new(),
        })
    }
    pub fn event(&mut self, event: &str) {
        self.events.push_back(json!({"time":chrono::Utc::now().with_timezone(&chrono::FixedOffset::east_opt(28800).unwrap()).to_rfc3339(),"event":event}));
        while self.events.len() > 80 {
            self.events.pop_front();
        }
    }
    pub fn authenticated(&self, r: &Request) -> bool {
        if self.session.is_empty() || Instant::now() >= self.expires {
            return false;
        }
        r.header("cookie")
            .split(';')
            .filter_map(|p| p.trim().split_once('='))
            .any(|(k, v)| k == "xiaonexus_admin" && constant_equal(v, &self.session))
    }
    pub fn login(&mut self, r: &Request, dir: &Path) -> Response {
        if self.credential.initial && !r.protected() && dir.join("initial-password").exists() {
            return Response::text(403, "请使用安装器提供的安全配置入口。");
        }
        if Instant::now() < self.next_login {
            return Response::text(429, "try again shortly");
        }
        let Ok(body) = serde_json::from_slice::<Value>(&r.body) else {
            return Response::text(400, "invalid password");
        };
        let Some(password) = body["password"].as_str().filter(|s| s.len() <= 256) else {
            return Response::text(400, "invalid password");
        };
        if body.as_object().is_none_or(|b| b.len() != 1) {
            return Response::text(400, "invalid password");
        }
        self.next_login = Instant::now() + Duration::from_secs(2);
        if !self.credential.verify(password) {
            return Response::text(401, "invalid password");
        }
        let Ok(secret) = random_hex() else {
            return Response::text(500, "login failed");
        };
        self.session = secret;
        self.expires = Instant::now() + Duration::from_secs(7200);
        self.tested_model.clear();
        self.tested_speaker.clear();
        self.event("login");
        let mut response = Response::empty();
        response.headers.push((
            "Set-Cookie".into(),
            format!(
                "xiaonexus_admin={}; Path=/admin/; Max-Age=7200; HttpOnly; SameSite=Strict{}",
                self.session,
                if r.tls { "; Secure" } else { "" }
            ),
        ));
        response
    }
    pub fn change_password(&mut self, r: &Request, dir: &Path) -> Response {
        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Change {
            #[serde(default)]
            current: String,
            password: String,
            confirm: String,
        }
        let Ok(body) = serde_json::from_slice::<Change>(&r.body) else {
            return Response::text(400, "改密请求格式错误，请刷新管理页后重试。");
        };
        if let Err(error) = validate_password(
            &body.password,
            &body.confirm,
            &body.current,
            self.credential.initial,
        ) {
            return Response::text(400, error);
        }
        if !self.credential.initial && !self.credential.verify(&body.current) {
            return Response::text(403, "当前密码不正确。");
        }
        let Ok(credential) = Credential::create(&body.password, false) else {
            return Response::text(500, "save failed");
        };
        if credential.save(&dir.join("admin-password.json")).is_err() {
            return Response::text(500, "save failed");
        }
        self.credential = credential;
        self.session.clear();
        let _ = std::fs::remove_file(dir.join("initial-password"));
        self.event("password_changed");
        Response::empty()
    }
}
pub fn valid_origin(r: &Request) -> bool {
    r.method != "POST"
        || (r.header("content-type") == "application/json"
            && r.header("origin")
                == format!(
                    "{}://{}",
                    if r.tls { "https" } else { "http" },
                    r.header("host")
                ))
}
pub fn validate_password<'a>(
    password: &str,
    confirm: &str,
    current: &str,
    initial: bool,
) -> Result<(), &'a str> {
    if !initial && (current.is_empty() || current.len() > 256) {
        return Err("请填写当前密码。");
    }
    if password.chars().count() < 8 {
        return Err("新密码至少需要 8 个字符。");
    }
    if password.len() > 256 {
        return Err("新密码不能超过 256 字节。");
    }
    if password.trim() != password {
        return Err("新密码的开头和末尾不能有空白。");
    }
    if password == DEFAULT_PASSWORD {
        return Err("新密码不能设为出厂初始密码。");
    }
    if password != confirm {
        return Err("两次输入的新密码不一致。");
    }
    if !initial && password == current {
        return Err("新密码需要与当前密码不同。");
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn password_validation_matches_existing_management_contract() {
        assert!(validate_password("测试密码12345", "测试密码12345", "old-password", false).is_ok());
        for (p, c, old, initial) in [
            ("short", "short", "", true),
            (DEFAULT_PASSWORD, DEFAULT_PASSWORD, "", true),
            (" password ", " password ", "", true),
            ("new-password", "different", "old-password", false),
            ("old-password", "old-password", "old-password", false),
        ] {
            assert!(validate_password(p, c, old, initial).is_err());
        }
    }
}
