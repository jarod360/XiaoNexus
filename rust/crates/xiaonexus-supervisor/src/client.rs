use crate::router::RouteAction;
use serde::{Deserialize, Serialize};
use std::time::Duration;
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct Rules {
    pub refusals: Vec<String>,
    pub expansions: Vec<String>,
    pub direct: Vec<String>,
}
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct ReceiverStatus {
    pub rules: Rules,
    pub agent_busy: bool,
    pub doorbell_blocked: bool,
    pub update_pending: bool,
    pub update_offer: String,
    pub waiting_dialog_id: String,
    pub healthy: bool,
    pub ready: bool,
    pub routing_blocked: bool,
    pub no_global_mute: bool,
}
impl ReceiverStatus {
    pub fn alive(&self) -> bool {
        self.healthy && self.no_global_mute
    }
    pub fn route_ready(&self) -> bool {
        self.alive() && self.ready && !self.routing_blocked
    }
}
pub struct Client {
    key: String,
    http: ureq::Agent,
}
impl Client {
    pub fn new(key: String) -> Self {
        Self {
            key,
            http: ureq::AgentBuilder::new()
                .timeout(Duration::from_secs(3))
                .redirects(0)
                .build(),
        }
    }
    pub fn status(&self) -> ReceiverStatus {
        let result = (|| -> Result<ReceiverStatus, Box<dyn std::error::Error>> {
            let response = self
                .http
                .get("http://127.0.0.1:18765/v1/health")
                .set("Authorization", &format!("Bearer {}", self.key))
                .timeout(Duration::from_millis(900))
                .call()?;
            use std::io::Read;
            let mut data = Vec::new();
            response.into_reader().take(16385).read_to_end(&mut data)?;
            if data.len() > 16384 {
                return Err("health response oversized".into());
            }
            Ok(serde_json::from_slice(&data)?)
        })();
        result.unwrap_or_default()
    }
    pub fn submit(&self, a: &RouteAction) -> bool {
        use xiaonexus_protocol::{QueryKind, QueryRequest};
        let kind = match a.kind {
            "refusal" => QueryKind::Refusal,
            "expand" => QueryKind::Expand,
            "direct" => QueryKind::Direct,
            _ => return false,
        };
        let request = QueryRequest {
            kind,
            dialog_id: a.id.clone(),
            query: a.query.clone(),
            native_answer: if a.kind == "expand" {
                Some(a.answer.clone())
            } else {
                None
            },
        };
        request.validate().is_ok()
            && self
                .http
                .post("http://127.0.0.1:18765/v1/query")
                .set("Authorization", &format!("Bearer {}", self.key))
                .send_json(request)
                .is_ok_and(|r| r.status() == 202)
    }
    pub fn voice_update(&self, mode: &str, id: &str) {
        let accepted = self
            .http
            .post("http://127.0.0.1:18765/v1/update/voice")
            .set("Authorization", &format!("Bearer {}", self.key))
            .set("X-XiaoNexus-Dialog", id)
            .timeout(Duration::from_millis(900))
            .send_json(mode)
            .is_ok_and(|r| r.status() == 204);
        eprintln!(
            "XIAONEXUS_VOICE_UPDATE_{}",
            if accepted { "ACCEPTED" } else { "REJECTED" }
        );
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn partial_health_fails_open() {
        let s: ReceiverStatus = serde_json::from_str("{}").unwrap();
        assert!(!s.route_ready());
        let mut s = ReceiverStatus {
            healthy: true,
            no_global_mute: true,
            ready: true,
            ..Default::default()
        };
        assert!(s.route_ready());
        s.routing_blocked = true;
        assert!(!s.route_ready());
    }
}
