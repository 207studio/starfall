use sf_protocol::SessionEvent;
use sf_runtime::{ConfirmBroker, HumanInputBroker};
use std::collections::HashSet;
use tokio::sync::broadcast::{
    Receiver,
    error::{RecvError, TryRecvError},
};

#[derive(Debug)]
pub enum Notice {
    Progress(Box<SessionEvent>),
    Confirm {
        id: String,
        action: String,
        reason: String,
    },
    Help {
        id: String,
        prompt: String,
    },
}

impl From<SessionEvent> for Notice {
    fn from(event: SessionEvent) -> Self {
        match event {
            SessionEvent::ConfirmationRequired {
                confirmation_id,
                command,
                verdict,
                ..
            } => Self::Confirm {
                id: confirmation_id,
                action: format!("{command:?}"),
                reason: verdict.reason,
            },
            SessionEvent::HumanInputRequired {
                request_id, prompt, ..
            } => Self::Help {
                id: request_id,
                prompt,
            },
            other => Self::Progress(Box::new(other)),
        }
    }
}

pub async fn watch_events(
    mut events: Receiver<SessionEvent>,
    broker: &ConfirmBroker,
    inputs: &HumanInputBroker,
    mut show: impl FnMut(Notice),
) {
    let mut asked = HashSet::new();
    let mut deliver = |notice: Notice| {
        let fresh = match &notice {
            Notice::Confirm { id, .. } | Notice::Help { id, .. } => asked.insert(id.clone()),
            Notice::Progress(_) => true,
        };
        if fresh {
            show(notice);
        }
    };
    loop {
        match events.recv().await {
            Ok(event) => deliver(event.into()),
            Err(RecvError::Lagged(_)) => {
                loop {
                    match events.try_recv() {
                        Ok(event) => deliver(event.into()),
                        Err(TryRecvError::Lagged(_)) => {}
                        Err(TryRecvError::Empty | TryRecvError::Closed) => break,
                    }
                }
                if let Some(pending) = broker.pending() {
                    deliver(Notice::Confirm {
                        id: pending.confirmation_id,
                        action: pending.command,
                        reason: pending.reason,
                    });
                }
                if let Some(pending) = inputs.pending() {
                    deliver(Notice::Help {
                        id: pending.request_id,
                        prompt: pending.prompt,
                    });
                }
            }
            Err(RecvError::Closed) => return,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sf_runtime::PendingHumanInput;
    use tokio::sync::broadcast;

    fn help_event(id: &str) -> SessionEvent {
        SessionEvent::HumanInputRequired {
            request_id: id.into(),
            run_id: "run".into(),
            prompt: "full prompt".into(),
        }
    }

    fn say() -> SessionEvent {
        SessionEvent::Say {
            text: "progress".into(),
        }
    }

    async fn asks(before: Vec<SessionEvent>, after: Vec<SessionEvent>) -> Vec<(String, String)> {
        let broker = ConfirmBroker::new();
        let _confirm = broker.register_with("confirm-1", "click \"Send\"", "irreversible");
        let inputs = HumanInputBroker::new();
        let _help = inputs.register(PendingHumanInput {
            request_id: "help-1".into(),
            run_id: "run".into(),
            prompt: "pending prompt".into(),
        });
        let (sender, receiver) = broadcast::channel(256);
        for event in before
            .into_iter()
            .chain((0..300).map(|_| say()))
            .chain(after)
        {
            sender.send(event).unwrap();
        }
        drop(sender);
        let mut asks = Vec::new();
        watch_events(receiver, &broker, &inputs, |notice| match notice {
            Notice::Confirm { id, action, .. } => asks.push((id, action)),
            Notice::Help { id, prompt } => asks.push((id, prompt)),
            Notice::Progress(_) => {}
        })
        .await;
        asks
    }

    fn pair(id: &str, text: &str) -> (String, String) {
        (id.into(), text.into())
    }

    #[tokio::test]
    async fn prompts_dropped_by_lag_are_recovered_from_the_brokers() {
        assert_eq!(
            asks(vec![help_event("help-1")], vec![]).await,
            [
                pair("confirm-1", "click \"Send\""),
                pair("help-1", "pending prompt")
            ]
        );
    }

    #[tokio::test]
    async fn a_retained_prompt_is_asked_once_with_its_full_text() {
        assert_eq!(
            asks(vec![], vec![help_event("help-1"), help_event("help-1")]).await,
            [
                pair("help-1", "full prompt"),
                pair("confirm-1", "click \"Send\"")
            ]
        );
    }
}
