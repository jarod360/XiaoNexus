use crate::{http::Request, runtime::State};
use serde_json::{json, Value};
use std::{collections::BTreeMap, fs, sync::atomic::Ordering};
#[test]
fn doorbell_status_unblocks_and_preempts_only_on_transition() {
    use std::sync::atomic::AtomicBool;
    let blocked = AtomicBool::new(true);
    assert!(!crate::doorbell::update_blocked(&blocked, false));
    assert!(!blocked.load(Ordering::Acquire));
    assert!(crate::doorbell::update_blocked(&blocked, true));
    assert!(!crate::doorbell::update_blocked(&blocked, true));
}
fn fixture() -> Value {
    serde_json::from_str(include_str!("../tests/fixtures/crypto.json")).unwrap()
}
fn request(method: &str, path: &str, body: Value, cookie: &str) -> Request {
    Request {
        method: method.into(),
        path: path.into(),
        headers: BTreeMap::from([
            ("host".into(), "127.0.0.1:18765".into()),
            ("origin".into(), "http://127.0.0.1:18765".into()),
            ("content-type".into(), "application/json".into()),
            ("cookie".into(), cookie.into()),
        ]),
        body: body.to_string().into_bytes(),
        local: "127.0.0.1:18765".parse().unwrap(),
        peer: "127.0.0.1:12345".parse().unwrap(),
        tls: false,
    }
}
#[test]
fn miot_payload_matches_independent_reference() {
    let f = fixture();
    let actual = crate::xiaomi::encode_action(
        "/miotspec/action",
        f["params"].clone(),
        f["security"].as_str().unwrap(),
        f["nonce"].as_str().unwrap(),
    )
    .unwrap();
    assert_eq!(serde_json::to_value(actual).unwrap(), f["form"]);
}
#[test]
fn management_login_status_logout_preserve_credentials_and_csrf() {
    let dir = std::env::temp_dir().join(format!(
        "xn-management-{}",
        crate::auth::random_hex().unwrap()
    ));
    fs::create_dir_all(&dir).unwrap();
    let f = fixture();
    fs::write(dir.join("admin-password.json"), f["credential"].to_string()).unwrap();
    fs::write(
        dir.join("config.json"),
        json!({"hardware":"LX04","account":"fixture-account","mi_did":"fixture-did"}).to_string(),
    )
    .unwrap();
    fs::write(dir.join("admin-model.json"),json!({"endpoint":"https://example.invalid","name":"fixture","key":"fixture-key-must-never-appear"}).to_string()).unwrap();
    let state = State::new(&dir.join("config.json"), &dir.join("control.token")).unwrap();
    let mut login = request(
        "POST",
        "/admin/login",
        json!({"password":f["password"]}),
        "",
    );
    login
        .headers
        .insert("origin".into(), "https://other.invalid".into());
    assert_eq!(state.handle(login).code, 403);
    let login = state.handle(request(
        "POST",
        "/admin/login",
        json!({"password":f["password"]}),
        "",
    ));
    assert_eq!(login.code, 204);
    let cookie = login
        .headers
        .iter()
        .find(|(k, _)| k == "Set-Cookie")
        .unwrap()
        .1
        .split(';')
        .next()
        .unwrap();
    let status = state.handle(request("GET", "/admin/status", Value::Null, cookie));
    assert_eq!(status.code, 200);
    let text = String::from_utf8(status.body).unwrap();
    assert!(!text.contains("fixture-key-must-never-appear"));
    assert!(!text.contains(f["password"].as_str().unwrap()));
    let value: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(value["model"]["keySet"], true);
    assert_eq!(value["xiaomi"]["bound"], false);
    let mut query = request(
        "POST",
        "/v1/query",
        json!({"kind":"refusal","dialog_id":"a".repeat(32),"query":"问题"}),
        "",
    );
    query
        .headers
        .insert("authorization".into(), format!("Bearer {}", state.key));
    assert_eq!(state.handle(query).code, 503);
    assert_eq!(
        state
            .handle(request("POST", "/admin/logout", json!({}), cookie))
            .code,
        204
    );
    assert_eq!(
        state
            .handle(request("GET", "/admin/status", Value::Null, cookie))
            .code,
        401
    );
    state.stop.store(true, Ordering::Relaxed);
    drop(state);
    fs::remove_dir_all(dir).unwrap();
}
