//! Interactive password/OTP bootstrap only; the running speaker uses cached SID renewal.
use crate::{
    token_store::{FileTokenStore, XiaomiTokens},
    update::hex,
    xiaomi::{http_client_configured, Xiaomi, XiaomiResult},
};
use rand::{distributions::Alphanumeric, Rng};
use serde_json::Value;
use sha2::Digest;
use std::{io::Read, path::Path, time::Duration};
const UA:&str="Mozilla/5.0 (iPhone; CPU iPhone OS 18_7 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Mobile/15E148 iOS/26.3.1 MiHome/11.3.203 MICO/AndroidApp/@SHIP.TO.2A2FE0D7@/2.4.40";
pub fn account_url(raw: &str) -> XiaomiResult<url::Url> {
    let base = url::Url::parse("https://account.xiaomi.com/").unwrap();
    let u = base
        .join(raw)
        .map_err(|_| "invalid Xiaomi verification URL")?;
    if u.scheme() != "https"
        || u.host_str() != Some("account.xiaomi.com")
        || u.port().is_some()
        || !u.username().is_empty()
        || u.password().is_some()
    {
        return Err("unexpected Xiaomi verification host".into());
    }
    Ok(u)
}
fn account_request(
    http: &ureq::Agent,
    raw: &str,
    form: Option<&[(&str, &str)]>,
    _cookie: &str,
    decode: bool,
) -> XiaomiResult<(Value, url::Url)> {
    let u = account_url(raw)?;
    let response = if let Some(form) = form {
        http.post(u.as_str()).set("User-Agent", UA).send_form(form)
    } else {
        http.get(u.as_str()).set("User-Agent", UA).call()
    };
    let response = match response {
        Ok(r) => r,
        Err(ureq::Error::Status(_, r)) if !decode => r,
        Err(ureq::Error::Status(status, _)) => {
            return Err(format!("Xiaomi account service HTTP {status}"));
        }
        _ => return Err("Xiaomi verification network request failed".into()),
    };
    let final_url =
        url::Url::parse(response.get_url()).map_err(|_| "invalid verification continuation")?;
    let mut data = Vec::new();
    response
        .into_reader()
        .take((2 << 20) + 1)
        .read_to_end(&mut data)
        .map_err(|_| "Xiaomi verification response failed")?;
    if data.len() > 2 << 20 {
        return Err("Xiaomi verification response too large".into());
    }
    let result = if decode {
        let text = std::str::from_utf8(&data)
            .map_err(|_| "invalid Xiaomi response")?
            .trim_start_matches("&&&START&&&");
        serde_json::from_str(text).map_err(|_| "Xiaomi verification response is not JSON")?
    } else {
        Value::Null
    };
    Ok((result, final_url))
}
fn otp_request(
    http: &ureq::Agent,
    raw: &str,
    form: Option<&[(&str, &str)]>,
    cookie: &str,
    decode: bool,
) -> XiaomiResult<(Value, url::Url)> {
    let (value, url) = account_request(http, raw, form, cookie, decode)?;
    if decode {
        let listing = account_url(raw)?.path() == "/identity/list"
            && matches!(value["flag"].as_i64(), Some(4 | 8));
        if !listing && value["code"].as_i64().is_some_and(|n| n != 0) {
            return Err("Xiaomi verification rejected".into());
        }
    }
    Ok((value, url))
}
fn verify_otp(
    http: &ureq::Agent,
    sid: &str,
    notification: &str,
    cookie: &str,
    otp: &mut impl FnMut(&str) -> XiaomiResult<String>,
) -> XiaomiResult<Value> {
    let ntf = account_url(notification)?;
    otp_request(http, ntf.as_str(), None, cookie, false)?;
    let context = ntf
        .query_pairs()
        .find(|(k, _)| k == "context")
        .map(|(_, v)| v.to_string())
        .unwrap_or_default();
    let mut list = account_url("/identity/list")?;
    list.query_pairs_mut().extend_pairs([
        ("sid", sid),
        ("supportedMask", "0"),
        ("_locale", "zh_CN"),
        ("context", &context),
    ]);
    let (methods, _) = otp_request(http, list.as_str(), None, cookie, true)?;
    let flag = match methods["flag"].as_i64().unwrap_or(0) {
        0 => 4,
        n => n,
    };
    let method = match flag {
        4 => "Phone",
        8 => "Email",
        _ => return Err("Xiaomi verification method is unsupported".into()),
    };
    otp_request(
        http,
        &format!("/identity/auth/verify{method}?_flag={flag}&_json=true"),
        None,
        cookie,
        true,
    )?;
    if method == "Phone" {
        otp_request(
            http,
            "/identity/auth/sendPhoneTicket",
            Some(&[("retry", "0"), ("icode", ""), ("_json", "true")]),
            cookie,
            true,
        )?;
    }
    let code = otp(method)?;
    let flag = flag.to_string();
    let (verified, _) = otp_request(
        http,
        &format!("/identity/auth/verify{method}"),
        Some(&[
            ("_flag", &flag),
            ("ticket", code.trim()),
            ("trust", "false"),
            ("_json", "true"),
        ]),
        cookie,
        true,
    )?;
    let location = verified["location"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or("Xiaomi verification continuation missing")?;
    let (_, final_url) = otp_request(http, location, None, cookie, false)?;
    if let Some((_, confirm)) = final_url.query_pairs().find(|(k, _)| k == "confirmUrl") {
        otp_request(http, &confirm, None, cookie, false)?;
    }
    let (response, _) = account_request(
        http,
        &format!("/pass/serviceLogin?sid={sid}&_json=true"),
        None,
        cookie,
        true,
    )?;
    if response["code"].as_i64() != Some(0)
        || response["notificationUrl"]
            .as_str()
            .is_some_and(|s| !s.is_empty())
    {
        return Err("Xiaomi login did not resume after verification".into());
    }
    Ok(response)
}
impl Xiaomi {
    pub fn bootstrap(path: &Path, username: &str) -> XiaomiResult<Self> {
        let store = FileTokenStore::new(path);
        let id: String = rand::thread_rng()
            .sample_iter(&Alphanumeric)
            .take(16)
            .map(char::from)
            .collect();
        let id = id.to_uppercase();
        let seed = ureq::AgentBuilder::new().build();
        let mut cookies = (*seed.cookie_store()).clone();
        let url = account_url("/")?;
        for cookie in [
            "sdkVersion=3.9; Path=/; Secure".to_string(),
            format!("deviceId={id}; Path=/; Secure"),
        ] {
            cookies
                .parse(&cookie, &url)
                .map_err(|_| "invalid Xiaomi bootstrap cookie")?;
        }
        Ok(Self {
            tokens: XiaomiTokens {
                user_name: username.into(),
                device_id: id,
                ..Default::default()
            },
            store,
            http: http_client_configured(Duration::from_secs(30), 5, |builder| {
                builder.cookie_store(cookies)
            })?,
        })
    }
    pub fn login_password(
        &mut self,
        password: &str,
        mut otp: impl FnMut(&str) -> XiaomiResult<String>,
    ) -> XiaomiResult<()> {
        let sid = "micoapi";
        let cookie = format!("sdkVersion=3.9; deviceId={}", self.tokens.device_id);
        let (mut response, _) = account_request(
            &self.http,
            "/pass/serviceLogin?sid=micoapi&_json=true",
            None,
            &cookie,
            true,
        )?;
        if response["code"].as_i64() == Some(70022) {
            return Err("Xiaomi login rate limited (code 70022)".into());
        }
        if response["code"].as_i64() != Some(0) {
            let hash = hex(&md5::Md5::digest(password.as_bytes())).to_uppercase();
            let get = |k: &str| response[k].as_str().unwrap_or_default();
            let form = [
                ("_json", "true"),
                ("qs", get("qs")),
                ("sid", get("sid")),
                ("_sign", get("_sign")),
                ("callback", get("callback")),
                ("user", self.tokens.user_name.as_str()),
                ("hash", hash.as_str()),
            ];
            response = account_request(
                &self.http,
                "/pass/serviceLoginAuth2",
                Some(&form),
                &cookie,
                true,
            )?
            .0;
            if response["code"].as_i64() == Some(70022) {
                return Err("Xiaomi login rate limited (code 70022)".into());
            }
            if response["code"].as_i64() != Some(0) {
                if response["captchaUrl"]
                    .as_str()
                    .is_some_and(|s| !s.is_empty())
                    || response["notificationUrl"]
                        .as_str()
                        .is_some_and(|s| !s.is_empty())
                {
                    return Err("manual verification required".into());
                }
                return Err(format!(
                    "Xiaomi login rejected (code {})",
                    response["code"].as_i64().unwrap_or(-1)
                ));
            }
        }
        if let Some(notification) = response["notificationUrl"]
            .as_str()
            .filter(|s| !s.is_empty())
        {
            response = verify_otp(&self.http, sid, notification, &cookie, &mut otp)?;
        }
        self.finalize_login(&response, sid)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn verification_stays_on_account_host() {
        assert!(account_url("/identity/list").is_ok());
        for u in [
            "http://account.xiaomi.com/",
            "https://evil.example/",
            "https://user@account.xiaomi.com/",
            "https://account.xiaomi.com:444/",
        ] {
            assert!(account_url(u).is_err());
        }
    }
}
