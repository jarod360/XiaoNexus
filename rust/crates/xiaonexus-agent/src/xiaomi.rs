//! Xiaomi cached credentials and the existing MIoT RC4 wire contract.
//! Protocol derived from the pinned MIT miservice implementation; see NOTICE.
use crate::token_store::{FileTokenStore, SidToken, XiaomiTokens};
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use rand::RngCore;
use rc4::{consts::U32, KeyInit, Rc4, StreamCipher};
use serde_json::{json, Value};
use sha1::Sha1;
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, io::Read, path::Path, sync::Arc, time::Duration};
pub type XiaomiResult<T> = Result<T, String>;
#[derive(Clone, serde::Deserialize)]
#[serde(default)]
pub struct Device {
    #[serde(rename = "deviceID")]
    pub device_id: String,
    #[serde(rename = "miotDID")]
    pub did: String,
    #[serde(rename = "serialNumber")]
    pub serial: String,
    pub hardware: String,
    pub mac: String,
    pub name: String,
    pub alias: String,
}
impl Default for Device {
    fn default() -> Self {
        Self {
            device_id: String::new(),
            did: String::new(),
            serial: String::new(),
            hardware: String::new(),
            mac: String::new(),
            name: String::new(),
            alias: String::new(),
        }
    }
}
pub fn matches_local(device: &Device, serial: &str, mac: &str) -> bool {
    if !device.hardware.eq_ignore_ascii_case("LX04")
        || device.did.is_empty()
        || device.device_id.is_empty()
    {
        return false;
    }
    if !serial.is_empty() && device.serial.trim().eq_ignore_ascii_case(serial) {
        return true;
    }
    let norm = |m: &str| {
        m.chars()
            .filter(|c| *c != ':' && *c != '-')
            .flat_map(char::to_lowercase)
            .collect::<String>()
    };
    let expected = norm(mac);
    expected.len() == 12
        && expected.bytes().all(|b| b.is_ascii_hexdigit())
        && expected == norm(device.mac.trim())
}

pub fn http_client(timeout: Duration) -> XiaomiResult<ureq::Agent> {
    http_client_redirects(timeout, 5)
}
pub fn http_client_redirects(timeout: Duration, redirects: u32) -> XiaomiResult<ureq::Agent> {
    http_client_configured(timeout, redirects, |builder| builder)
}
pub(crate) fn http_client_configured(
    timeout: Duration,
    redirects: u32,
    configure: impl FnOnce(ureq::AgentBuilder) -> ureq::AgentBuilder,
) -> XiaomiResult<ureq::Agent> {
    let _ = rustls::crypto::ring::default_provider().install_default();
    let mut roots = rustls::RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    for dir in [
        "/system/etc/security/cacerts",
        "/data/misc/keychain/certs-added",
    ] {
        if let Ok(entries) = std::fs::read_dir(dir) {
            for entry in entries.flatten() {
                if let Ok(bytes) = std::fs::read(entry.path()) {
                    let mut reader = std::io::Cursor::new(bytes);
                    for cert in rustls_pemfile::certs(&mut reader).flatten() {
                        let _ = roots.add(cert);
                    }
                }
            }
        }
    }
    let tls = rustls::ClientConfig::builder()
        .with_root_certificates(roots)
        .with_no_client_auth();
    Ok(configure(
        ureq::AgentBuilder::new()
            .timeout(timeout)
            .redirects(redirects)
            .tls_config(Arc::new(tls)),
    )
    .build())
}
fn read_bounded(response: ureq::Response, max: u64) -> XiaomiResult<Vec<u8>> {
    let mut data = Vec::new();
    response
        .into_reader()
        .take(max + 1)
        .read_to_end(&mut data)
        .map_err(|_| "response read failed")?;
    if data.len() as u64 > max {
        return Err("response exceeds limit".into());
    }
    Ok(data)
}
fn nonce_key(security: &str, nonce: &str) -> XiaomiResult<[u8; 32]> {
    let mut sha = Sha256::new();
    sha.update(
        B64.decode(security)
            .map_err(|_| "invalid Xiaomi security")?,
    );
    sha.update(B64.decode(nonce).map_err(|_| "invalid Xiaomi nonce")?);
    Ok(sha.finalize().into())
}
fn sha1(parts: &[&str]) -> String {
    B64.encode(Sha1::digest(parts.join("&").as_bytes()))
}
pub fn rc4_chunks(key: &[u8; 32], chunks: &[&[u8]]) -> Vec<Vec<u8>> {
    let mut cipher = Rc4::<U32>::new(key.into());
    let mut discard = [0; 1024];
    cipher.apply_keystream(&mut discard);
    chunks
        .iter()
        .map(|part| {
            let mut data = part.to_vec();
            cipher.apply_keystream(&mut data);
            data
        })
        .collect()
}
pub fn encode_action(
    path: &str,
    params: Value,
    security: &str,
    nonce: &str,
) -> XiaomiResult<BTreeMap<String, String>> {
    // serde_json's sorted object keys preserve Go encoding/json map order.
    let payload = serde_json::to_vec(&json!({"params":params,"datasource":2}))
        .map_err(|_| "invalid action")?;
    let key = nonce_key(security, nonce)?;
    let signed = B64.encode(key);
    let hash = sha1(&[
        "POST",
        path,
        &format!("data={}", String::from_utf8_lossy(&payload)),
        &signed,
    ]);
    let chunks = rc4_chunks(&key, &[&payload, hash.as_bytes()]);
    let data = B64.encode(&chunks[0]);
    let encrypted_hash = B64.encode(&chunks[1]);
    let signature = sha1(&[
        "POST",
        path,
        &format!("data={data}"),
        &format!("rc4_hash__={encrypted_hash}"),
        &signed,
    ]);
    Ok([
        ("data", data),
        ("rc4_hash__", encrypted_hash),
        ("signature", signature),
        ("_nonce", nonce.into()),
        ("ssecurity", security.into()),
    ]
    .into_iter()
    .map(|(k, v)| (k.into(), v))
    .collect())
}
pub fn decode_action(
    security: &str,
    nonce: &str,
    encoded: &[u8],
    zipped: bool,
) -> XiaomiResult<Value> {
    let text = std::str::from_utf8(encoded)
        .map_err(|_| "RC4 reply is not base64")?
        .trim();
    let ciphertext = B64.decode(text).map_err(|_| "RC4 reply is not base64")?;
    let mut chunks = rc4_chunks(&nonce_key(security, nonce)?, &[&ciphertext]);
    let mut data = chunks.remove(0);
    if zipped {
        let mut decoded = Vec::new();
        flate2::read::GzDecoder::new(data.as_slice())
            .take((1 << 20) + 1)
            .read_to_end(&mut decoded)
            .map_err(|_| "RC4 reply invalid gzip")?;
        data = decoded;
    }
    if data.len() > 1 << 20 {
        return Err("RC4 reply exceeds size limit".into());
    }
    let value: Value = serde_json::from_slice(&data).map_err(|_| "RC4 reply invalid JSON")?;
    if !value.is_object() {
        return Err("RC4 reply invalid JSON".into());
    }
    Ok(value)
}

pub struct Xiaomi {
    pub tokens: XiaomiTokens,
    pub(crate) store: FileTokenStore,
    pub(crate) http: ureq::Agent,
}
impl Xiaomi {
    pub fn devices(&mut self) -> XiaomiResult<Vec<Device>> {
        if !self
            .tokens
            .sids
            .get("micoapi")
            .is_some_and(|s| !s.ssecurity.is_empty() && !s.service_token.is_empty())
        {
            self.renew_cached_sid("micoapi")?;
        }
        let sid = &self.tokens.sids["micoapi"];
        let cookie = format!(
            "userId={}; serviceToken={}",
            self.tokens.user_id, sid.service_token
        );
        let response=self.http.get("https://api2.mina.mi.com/admin/v2/device_list").query("master","0").query("requestId",&format!("app_ios_{}",crate::auth::random_hex().map_err(|_|"request identity unavailable")?)).set("Cookie",&cookie).set("User-Agent","MiHome/6.0.103 (com.xiaomi.mihome; build:6.0.103.1; iOS 14.4.0) Alamofire/6.0.103 MICO/iOSApp/appStore/6.0.103").call().map_err(|_|"Xiaomi speaker list unavailable")?;
        let value: Value = serde_json::from_slice(&read_bounded(response, 1 << 20)?)
            .map_err(|_| "invalid Xiaomi speaker list")?;
        if value["code"].as_i64() != Some(0) {
            return Err("Xiaomi speaker list rejected".into());
        }
        serde_json::from_value(value["data"].clone())
            .map_err(|_| "invalid Xiaomi speaker list".into())
    }
    pub fn load(path: &Path, account: &str) -> XiaomiResult<Self> {
        let store = FileTokenStore::new(path);
        let tokens = store
            .load()
            .map_err(|_| "Xiaomi token file unavailable")?
            .ok_or("Xiaomi account is not configured")?;
        if tokens.user_name != account || tokens.pass_token.is_empty() {
            return Err("verified cached passToken required".into());
        }
        Ok(Self {
            tokens,
            store,
            http: http_client(Duration::from_secs(30))?,
        })
    }
    pub fn renew_cached_sid(&mut self, sid: &str) -> XiaomiResult<()> {
        if !matches!(sid, "xiaomiio" | "micoapi" | "mina") {
            return Err("invalid Xiaomi service".into());
        }
        let cookie = format!(
            "sdkVersion=3.9; deviceId={}; userId={}; passToken={}",
            self.tokens.device_id, self.tokens.user_id, self.tokens.pass_token
        );
        let response = self
            .http
            .get(&format!(
                "https://account.xiaomi.com/pass/serviceLogin?sid={sid}&_json=true"
            ))
            .set("Cookie", &cookie)
            .set("User-Agent", "MICO/AndroidApp/@SHIP.TO.2A2FE0D7@/2.4.40")
            .call()
            .map_err(|_| "cached Xiaomi login failed; no password fallback")?;
        let data = read_bounded(response, 1 << 20)?;
        let text = std::str::from_utf8(&data)
            .map_err(|_| "invalid Xiaomi login response")?
            .trim_start_matches("&&&START&&&");
        let value: Value =
            serde_json::from_str(text).map_err(|_| "invalid Xiaomi login response")?;
        if value["code"].as_i64() != Some(0) {
            return Err(format!(
                "Xiaomi cached login rejected (code {})",
                value["code"].as_i64().unwrap_or(-1)
            ));
        }
        if value["notificationUrl"]
            .as_str()
            .is_some_and(|s| !s.is_empty())
        {
            return Err("Xiaomi verification required".into());
        }
        self.finalize_login(&value, sid)
    }
    pub(crate) fn finalize_login(&mut self, value: &Value, sid: &str) -> XiaomiResult<()> {
        let security = value["ssecurity"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or("missing Xiaomi security")?;
        let location = value["location"]
            .as_str()
            .ok_or("missing Xiaomi token location")?;
        let mut url = url::Url::parse(location).map_err(|_| "invalid Xiaomi token location")?;
        if url.scheme() != "https"
            || !url.host_str().is_some_and(|h| {
                h == "xiaomi.com"
                    || h.ends_with(".xiaomi.com")
                    || h == "mi.com"
                    || h.ends_with(".mi.com")
            })
        {
            return Err("invalid Xiaomi token host".into());
        }
        let nonce = value["nonce"].as_i64().ok_or("missing Xiaomi nonce")?;
        let sign = B64.encode(Sha1::digest(format!("nonce={nonce}&{security}").as_bytes()));
        url.query_pairs_mut().append_pair("clientSign", &sign);
        let response = self
            .http
            .get(url.as_str())
            .call()
            .map_err(|_| "Xiaomi service token request failed")?;
        let service = response
            .all("set-cookie")
            .iter()
            .filter_map(|c| c.split(';').next())
            .find_map(|c| c.strip_prefix("serviceToken="))
            .filter(|s| !s.is_empty())
            .ok_or("Xiaomi service token was not returned")?
            .to_string();
        let uid = value["userId"]
            .as_i64()
            .filter(|n| *n > 0)
            .ok_or("missing Xiaomi identity")?;
        let mut next = self.tokens.clone();
        next.user_id = uid.to_string();
        next.c_user_id = value["cUserId"].as_str().unwrap_or_default().into();
        if let Some(pass) = value["passToken"].as_str().filter(|p| !p.is_empty()) {
            next.pass_token = pass.into();
        }
        next.sids.insert(
            sid.into(),
            SidToken {
                ssecurity: security.into(),
                service_token: service,
            },
        );
        self.store
            .save(Some(&next))
            .map_err(|_| "Xiaomi token save failed")?;
        self.tokens = next;
        Ok(())
    }
    pub fn tts(&self, did: &str, text: &str, siid: u32, aiid: u32) -> XiaomiResult<()> {
        let sid = self
            .tokens
            .sids
            .get("xiaomiio")
            .filter(|s| !s.ssecurity.is_empty() && !s.service_token.is_empty())
            .ok_or("xiaomiio credential incomplete")?;
        let mut nonce = [0; 12];
        rand::rngs::OsRng
            .try_fill_bytes(&mut nonce)
            .map_err(|_| "nonce unavailable")?;
        let nonce = B64.encode(nonce);
        let values = encode_action(
            "/miotspec/action",
            json!({"did":did,"siid":siid,"aiid":aiid,"in":[text]}),
            &sid.ssecurity,
            &nonce,
        )?;
        let cookie=format!("countryCode=CN; locale=zh_CN; timezone=GMT+08:00; timezone_id=Asia/Shanghai; userId={}; cUserId={}; PassportDeviceId={}; serviceToken={}; yetAnotherServiceToken={}",self.tokens.user_id,self.tokens.c_user_id,self.tokens.device_id,sid.service_token,sid.service_token);
        let fields: Vec<_> = values
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        let response = self
            .http
            .post("https://api.io.mi.com/app/miotspec/action")
            .set("Cookie", &cookie)
            .set("User-Agent", "MICO/AndroidApp/@SHIP.TO.2A2FE0D7@/2.4.40")
            .set("x-xiaomi-protocal-flag-cli", "PROTOCAL-HTTP2")
            .set("miot-accept-encoding", "GZIP")
            .set("miot-encrypt-algorithm", "ENCRYPT-RC4")
            .send_form(&fields)
            .map_err(|e| match e {
                ureq::Error::Status(code, _) => {
                    format!("MIoT RC4 HTTP {code}; no automatic login or retry")
                }
                _ => "MIoT request failed".into(),
            })?;
        let zipped = response
            .header("miot-content-encoding")
            .is_some_and(|v| v.eq_ignore_ascii_case("GZIP"));
        let bytes = read_bounded(response, 1 << 20)?;
        let value = decode_action(&sid.ssecurity, &nonce, &bytes, zipped)?;
        if value["code"].as_i64() != Some(0) || value["result"]["code"].as_i64() != Some(0) {
            return Err("MIoT action rejected".into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rc4_discard_and_sequential_chunks_match_single_stream() {
        let key = [3; 32];
        let parts = rc4_chunks(&key, &[b"first", b"second"]);
        let single = rc4_chunks(&key, &[b"firstsecond"]);
        assert_eq!(
            [parts[0].as_slice(), parts[1].as_slice()].concat(),
            single[0]
        );
    }
    #[test]
    fn rc4_reply_round_trip_and_bounded_gzip() {
        let security = B64.encode(b"test security phrase 123");
        let nonce = B64.encode(b"0123456789ab");
        let key = nonce_key(&security, &nonce).unwrap();
        let data = br#"{"code":0,"result":{"code":0}}"#;
        let cipher = rc4_chunks(&key, &[data]);
        let value =
            decode_action(&security, &nonce, B64.encode(&cipher[0]).as_bytes(), false).unwrap();
        assert_eq!(value["result"]["code"], 0);
        use std::io::Write;
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        gz.write_all(&vec![b'x'; (1 << 20) + 1]).unwrap();
        let zip = gz.finish().unwrap();
        let encrypted = rc4_chunks(&key, &[&zip]);
        assert!(decode_action(
            &security,
            &nonce,
            B64.encode(&encrypted[0]).as_bytes(),
            true
        )
        .is_err());
    }
}
