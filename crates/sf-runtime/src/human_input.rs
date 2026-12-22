use sf_protocol::SessionEvent;
use std::sync::{Arc, Mutex};
use tokio::sync::oneshot;

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PendingHumanInput {
    pub request_id: String,
    pub run_id: String,
    pub prompt: String,
}

struct Waiting {
    meta: PendingHumanInput,
    reply: oneshot::Sender<bool>,
}

#[derive(Clone, Default)]
pub struct HumanInputBroker(Arc<Mutex<Option<Waiting>>>);

impl HumanInputBroker {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(&self, meta: PendingHumanInput) -> oneshot::Receiver<bool> {
        let (reply, receiver) = oneshot::channel();
        *self.0.lock().unwrap() = Some(Waiting { meta, reply });
        receiver
    }

    pub fn pending(&self) -> Option<PendingHumanInput> {
        self.0.lock().unwrap().as_ref().map(|w| w.meta.clone())
    }

    pub(crate) fn pending_event(&self, run_id: &str) -> Option<SessionEvent> {
        self.pending()
            .filter(|pending| pending.run_id == run_id)
            .map(|pending| SessionEvent::HumanInputRequired {
                request_id: pending.request_id,
                run_id: pending.run_id,
                prompt: pending.prompt,
            })
    }

    pub fn resolve(&self, request_id: &str, completed: bool) -> bool {
        self.0
            .lock()
            .unwrap()
            .take_if(|waiting| waiting.meta.request_id == request_id)
            .is_some_and(|waiting| waiting.reply.send(completed).is_ok())
    }

    pub fn cancel_all(&self) {
        self.0.lock().unwrap().take();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pending(id: &str) -> PendingHumanInput {
        PendingHumanInput {
            request_id: id.into(),
            run_id: "run".into(),
            prompt: "Gmail 2FA".into(),
        }
    }

    #[test]
    fn only_the_matching_request_resolves_and_only_once() {
        let broker = HumanInputBroker::new();
        let mut reply = broker.register(pending("a"));
        assert!(!broker.resolve("b", true));
        assert_eq!(broker.pending(), Some(pending("a")));
        assert!(broker.resolve("a", true));
        assert_eq!(reply.try_recv(), Ok(true));
        assert!(!broker.resolve("a", true));
        assert_eq!(broker.pending(), None);
    }

    #[test]
    fn cancelling_closes_the_waiting_receiver() {
        let broker = HumanInputBroker::new();
        let mut reply = broker.register(pending("a"));
        broker.cancel_all();
        assert_eq!(reply.try_recv(), Err(oneshot::error::TryRecvError::Closed));
    }
}
