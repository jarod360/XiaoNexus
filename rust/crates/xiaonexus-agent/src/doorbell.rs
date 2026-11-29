use serde::Deserialize;
use std::{
    io::Read,
    time::{Duration, Instant},
};
#[derive(Default)]
pub struct Doorbell {
    hold_until: Option<Instant>,
    pub video_active: bool,
}
pub fn update_blocked(state: &std::sync::atomic::AtomicBool, blocked: bool) -> bool {
    let was_blocked = state.swap(blocked, std::sync::atomic::Ordering::AcqRel);
    blocked && !was_blocked
}
impl Doorbell {
    pub fn observe(&mut self, body: Result<&[u8], ()>, now: Instant) -> bool {
        self.video_active = false;
        #[derive(Deserialize)]
        struct Popup {
            id: String,
        }
        #[derive(Deserialize)]
        struct State {
            popups: Vec<Popup>,
        }
        let value = body
            .ok()
            .and_then(|b| serde_json::from_slice::<State>(b).ok());
        let Some(value) = value else { return true };
        let active = value.popups.iter().any(|p| p.id == "doorbell-shared-live");
        self.video_active = active;
        if active {
            self.hold_until = Some(now + Duration::from_secs(8));
        }
        active || self.hold_until.is_some_and(|until| now < until)
    }
    pub fn check(&mut self, http: &ureq::Agent) -> bool {
        let response = (|| -> Result<Vec<u8>, ()> {
            let response = http
                .get("http://127.0.0.1:7979/state")
                .timeout(Duration::from_millis(500))
                .call()
                .map_err(|_| ())?;
            let mut bytes = Vec::new();
            response
                .into_reader()
                .take((1 << 20) + 1)
                .read_to_end(&mut bytes)
                .map_err(|_| ())?;
            if bytes.len() > 1 << 20 {
                return Err(());
            }
            Ok(bytes)
        })();
        self.observe(response.as_deref().map_err(|_| ()), Instant::now())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn missing_state_blocks_and_popup_has_eight_second_hold() {
        let mut g = Doorbell::default();
        let now = Instant::now();
        assert!(g.observe(Ok(b"{}"), now));
        assert!(g.observe(Err(()), now));
        assert!(!g.observe(Ok(br#"{"popups":[]}"#), now));
        assert!(g.observe(Ok(br#"{"popups":[{"id":"doorbell-shared-live"}]}"#), now));
        assert!(g.observe(Ok(br#"{"popups":[]}"#), now + Duration::from_secs(7)));
        assert!(!g.observe(Ok(br#"{"popups":[]}"#), now + Duration::from_secs(8)));
    }
}
