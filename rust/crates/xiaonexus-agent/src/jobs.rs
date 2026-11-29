//! Generation ownership prevents a preempted answer from displaying or speaking.
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};
use xiaonexus_protocol::{QueryKind, QueryRequest};
#[derive(Default)]
pub struct Jobs {
    pub generation: u64,
    pub waiting: String,
    pub busy: bool,
    seen: HashMap<String, Instant>,
}
impl Jobs {
    pub fn accept(&mut self, request: &QueryRequest, now: Instant) -> Result<u64, u16> {
        if request.kind == QueryKind::Direct && self.busy {
            return Err(409);
        }
        self.seen
            .retain(|_, at| now.saturating_duration_since(*at) <= Duration::from_secs(600));
        if self.seen.contains_key(&request.dialog_id) {
            return Err(409);
        }
        self.seen.insert(request.dialog_id.clone(), now);
        self.generation = self.generation.wrapping_add(1);
        self.waiting = request.dialog_id.to_ascii_lowercase();
        self.busy = true;
        Ok(self.generation)
    }
    pub fn preempt(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.waiting.clear();
        self.busy = false;
    }
    pub fn finish_waiting(&mut self, generation: u64) {
        if generation == self.generation {
            self.waiting.clear();
        }
    }
    pub fn finish(&mut self, generation: u64) {
        if generation == self.generation {
            self.waiting.clear();
            self.busy = false;
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn request(id: char) -> QueryRequest {
        QueryRequest {
            kind: QueryKind::Refusal,
            dialog_id: id.to_string().repeat(32),
            query: "问题".into(),
            native_answer: None,
        }
    }
    #[test]
    fn stale_completion_cannot_clear_newer_wait() {
        let mut j = Jobs::default();
        let now = Instant::now();
        let a = j.accept(&request('a'), now).unwrap();
        let b = j.accept(&request('b'), now).unwrap();
        j.finish(a);
        assert!(j.busy);
        assert!(!j.waiting.is_empty());
        j.finish(b);
        assert!(!j.busy);
    }
    #[test]
    fn deduplication_and_doorbell_preemption() {
        let mut j = Jobs::default();
        let now = Instant::now();
        let a = j.accept(&request('a'), now).unwrap();
        assert_eq!(j.accept(&request('a'), now), Err(409));
        j.preempt();
        assert_ne!(j.generation, a);
        assert!(j.waiting.is_empty());
        assert!(!j.busy);
    }
}
