use super::*;
use crate::{DispatchShield, brain::rebind_confirmed_target};
use std::{fs, path::PathBuf, sync::Mutex};

mod provenance;

struct Script {
    log: PathBuf,
    registry: EngineRegistry,
}

impl Drop for Script {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.log);
    }
}

impl Script {
    fn new(body: &str) -> Result<Self> {
        let log = std::env::temp_dir().join(format!("sf-operator-{}", new_id()));
        fs::File::create_new(&log)?;
        let mut manifest = EngineRegistry::builtin()
            .get("claude-code")
            .unwrap()
            .clone();
        manifest.id = "fake".into();
        manifest.auth_hints.clear();
        manifest.binary = "/bin/sh".into();
        let preamble = r#"
set -eu
log=$1
printf '%s\n' "$$" >> "$log"
receive() {
    IFS= read -r frame
    printf 'turn\n' >> "$log"
}
respond() {
    printf '{"type":"result","result":"%s"}\n' "$1"
}
turn_limit() {
    printf '{"type":"result","status":"error","result":"exceeded max_turns (4)"}\n'
}
"#;
        manifest.args = vec![
            "-c".into(),
            format!("{preamble}\n{body}"),
            "fake".into(),
            log.to_string_lossy().into_owned(),
        ];
        Ok(Self {
            log,
            registry: EngineRegistry::from_manifests(vec![manifest]),
        })
    }

    fn brain(&self, backend: Arc<dyn OsBackend>) -> StarfallBrain {
        let config = BrainConfig {
            confirm_timeout_ms: 50,
            ..Default::default()
        };
        StarfallBrain::with_registry(backend, config, self.registry.clone())
    }

    fn mock_brain(&self) -> (Arc<MockOsBackend>, Arc<StarfallBrain>) {
        let backend = Arc::new(MockOsBackend::new());
        (backend.clone(), Arc::new(self.brain(backend)))
    }

    fn processes_and_turns(&self) -> Result<(usize, usize)> {
        let log = fs::read_to_string(&self.log)?;
        let turns = log.lines().filter(|line| *line == "turn").count();
        Ok((log.lines().count() - turns, turns))
    }
}

fn request(mode: InputMode) -> TaskRunRequest {
    TaskRunRequest {
        engine: Some("fake".into()),
        ..task("Search Directory", mode)
    }
}

async fn asked(events: &mut broadcast::Receiver<SessionEvent>) -> Result<(String, String)> {
    timeout(Duration::from_secs(3), async {
        loop {
            if let SessionEvent::HumanInputRequired {
                request_id, prompt, ..
            } = events.recv().await?
            {
                return Ok((request_id, prompt));
            }
        }
    })
    .await?
}

fn drain(events: &mut broadcast::Receiver<SessionEvent>) -> Vec<SessionEvent> {
    std::iter::from_fn(|| events.try_recv().ok()).collect()
}

#[tokio::test]
async fn ask_user_waits_for_the_person_then_replans_on_a_fresh_screen() -> Result<()> {
    let script = Script::new(
        r#"receive
respond 'ask_user \"GMAIL-LOGIN\"\npress tab'
receive
case "$frame" in
*"The user finished the step you asked for (GMAIL-LOGIN)"*"Elements:"*) respond 'type @e1 \"after\"';;
*) respond 'fail \"stale context\"';;
esac
receive
respond 'done \"ok\"'"#,
    )?;
    let (backend, brain) = script.mock_brain();
    let mut events = brain.subscribe();
    let mut watched = brain.subscribe();
    let mut req = request(InputMode::Background);
    req.max_turns = 2;
    req.max_turns_hard = Some(2);
    let run = timeout(
        Duration::from_secs(10),
        brain.run_task(req, Some(ConfirmBroker::new())),
    );
    let person = async {
        let (id, prompt) = asked(&mut events).await?;
        assert_eq!(prompt, "GMAIL-LOGIN");
        tokio::time::sleep(Duration::from_millis(300)).await;
        let pending = brain.human_inputs().pending().expect("still waiting");
        assert_eq!(pending.request_id, id);
        assert_eq!(script.processes_and_turns()?.1, 1);
        assert!(backend.executed_actions().is_empty());
        assert!(brain.human_inputs().resolve(&id, true));
        Ok::<_, anyhow::Error>(())
    };
    let (status, person) = tokio::join!(run, person);
    person?;
    let status = status??;
    assert_eq!(status.state, RunState::Done, "{status:?}");
    assert_eq!((status.turn, status.commands_executed), (2, 3));
    assert_eq!(
        backend.executed_actions(),
        vec![ActionCommand::TypeRef {
            target_ref: "@e1".into(),
            text: "after".into()
        }]
    );
    assert!(brain.human_inputs().pending().is_none());
    let states: Vec<_> = drain(&mut watched)
        .into_iter()
        .filter_map(|event| match event {
            SessionEvent::StatusChanged { status } => Some(status.state),
            _ => None,
        })
        .collect();
    let waiting = states
        .iter()
        .position(|state| *state == RunState::NeedsHumanInput)
        .expect("waiting status");
    assert_eq!(states[waiting + 1], RunState::Running);
    Ok(())
}

#[tokio::test]
async fn declining_stopping_or_pausing_ends_a_handoff_promptly() -> Result<()> {
    for ending in ["decline", "stop", "pause"] {
        let script = Script::new(
            "receive\nrespond 'ask_user \\\"code\\\"\\npress tab'\nreceive\nexec sleep 60",
        )?;
        let (backend, brain) = script.mock_brain();
        let mut events = brain.subscribe();
        let run = timeout(
            Duration::from_secs(5),
            brain.run_task(request(InputMode::Background), Some(ConfirmBroker::new())),
        );
        let person = async {
            let (id, _) = asked(&mut events).await?;
            match ending {
                "decline" => assert!(brain.human_inputs().resolve(&id, false)),
                "stop" => brain.stop()?,
                _ => brain.pause()?,
            }
            Ok::<_, anyhow::Error>(())
        };
        let (status, person) = tokio::join!(run, person);
        person?;
        let status = status??;
        let (state, reason) = match ending {
            "decline" => (RunState::Stopped, StopReason::UserCancelled),
            "stop" => (RunState::Stopped, StopReason::UserCancelled),
            _ => (RunState::Paused, StopReason::UserPaused),
        };
        assert_eq!(
            (status.state, status.stop_reason),
            (state, Some(reason)),
            "{ending}"
        );
        if ending == "decline" {
            assert!(status.summary.contains("멈췄어요"), "{}", status.summary);
        }
        assert!(brain.human_inputs().pending().is_none(), "{ending}");
        assert!(backend.executed_actions().is_empty(), "{ending}");
        assert_eq!(script.processes_and_turns()?.1, 1, "{ending}");
    }
    Ok(())
}

#[tokio::test]
async fn a_handoff_nobody_can_answer_stops_and_a_dry_run_does_not_wait() -> Result<()> {
    let script = Script::new("receive\nrespond 'ask_user \\\"code\\\"\\ndone \\\"ok\\\"'")?;
    let (_, brain) = script.mock_brain();
    let mut events = brain.subscribe();
    let status = timeout(
        Duration::from_secs(5),
        brain.run_task(request(InputMode::Background), None),
    )
    .await??;
    assert_eq!(status.state, RunState::Stopped, "{status:?}");
    assert_eq!(status.stop_reason, Some(StopReason::ConfirmationDeclined));
    assert!(status.error.unwrap().contains("code"));
    let dry = timeout(
        Duration::from_secs(5),
        brain.run_task(request(InputMode::DryRun), Some(ConfirmBroker::new())),
    )
    .await??;
    assert_eq!(dry.state, RunState::Done, "{dry:?}");
    assert!(
        !drain(&mut events)
            .iter()
            .any(|event| matches!(event, SessionEvent::HumanInputRequired { .. }))
    );
    let act = brain.act(
        ActionCommand::AskUser {
            prompt: "one step".into(),
        },
        InputMode::Drive,
        None,
        Some(ConfirmBroker::new()),
    );
    let person = async {
        let (id, _) = asked(&mut events).await?;
        assert!(brain.human_inputs().resolve(&id, true));
        Ok::<_, anyhow::Error>(())
    };
    let (status, person) = tokio::join!(timeout(Duration::from_secs(5), act), person);
    person?;
    assert_eq!(status??.state, RunState::Done);
    Ok(())
}

#[tokio::test]
async fn pasted_and_typed_text_stays_out_of_events_receipts_and_checkpoints() -> Result<()> {
    const ENTERED: &str = "ENTERED-SENTINEL";
    let script = Script::new(
        r#"receive
respond 'paste_at \"Search\" \"ENTERED-SENTINEL\"\npaste \"ENTERED-SENTINEL\"\ntype @e1 \"ENTERED-SENTINEL\"\nfail \"stop here\"'"#,
    )?;
    let backend = Arc::new(MockOsBackend::new());
    let sink = Arc::new(MemoryReceiptSink::new());
    let brain = script
        .brain(backend.clone())
        .with_receipt_sink(sink.clone());
    let mut events = brain.subscribe();
    let status = brain.run_task(request(InputMode::Background), None).await?;
    assert_eq!(status.commands_executed, 4, "{status:?}");
    assert_eq!(
        backend.executed_actions()[0],
        ActionCommand::PasteRef {
            target_ref: "@e1".into(),
            text: ENTERED.into()
        }
    );
    let events = drain(&mut events);
    assert!(events.iter().any(|event| matches!(
        event,
        SessionEvent::CommandPlanned { command: ActionCommand::Paste { text }, .. } if text == "‹16자›"
    )));
    for event in &events {
        assert!(
            !serde_json::to_string(event)?.contains(ENTERED),
            "{event:?}"
        );
    }
    let checkpoint = brain
        .checkpoint_for(&status.run_id, &Principal::local("local"))
        .expect("checkpoint");
    assert!(!serde_json::to_string(&checkpoint)?.contains(ENTERED));
    assert!(!format!("{:?}{status:?}", sink.receipts()).contains(ENTERED));
    Ok(())
}

#[tokio::test]
async fn pasted_skills_replay_like_typed_ones_and_secrets_are_not_cached() -> Result<()> {
    let script = Script::new(
        r#"receive
respond 'paste_at \"Search\" \"Ada\"\nclick \"Search button\"\ndone \"found\"'"#,
    )?;
    let (backend, brain) = script.mock_brain();
    for _ in 0..2 {
        let status = brain.run_task(request(InputMode::Drive), None).await?;
        assert_eq!(status.state, RunState::Done, "{status:?}");
    }
    assert_eq!(script.processes_and_turns()?.1, 1);
    let pasted = ActionCommand::PasteRef {
        target_ref: "@e1".into(),
        text: "Ada".into(),
    };
    assert_eq!(
        backend
            .executed_actions()
            .iter()
            .filter(|cmd| **cmd == pasted)
            .count(),
        2
    );

    let secret = Script::new(
        r#"receive
respond 'paste_at \"Search\" \"password is hunter2\"\nclick \"Search button\"\ndone \"found\"'"#,
    )?;
    let (_, brain) = secret.mock_brain();
    let status = brain.run_task(request(InputMode::Drive), None).await?;
    assert_eq!(status.state, RunState::Done, "{status:?}");
    assert_eq!(brain.skill_cache().skill_count(), 0);
    Ok(())
}

#[test]
fn a_confirmed_paste_follows_its_field_to_the_new_reference() -> Result<()> {
    let before = MockOsBackend::new().capture_tree(None, 0)?;
    let mut after = before.clone();
    after.nodes[0].ref_id = "@e9".into();
    after.hash = "changed".into();
    let pasted = ActionCommand::PasteRef {
        target_ref: "@e1".into(),
        text: "Ada".into(),
    };
    assert_eq!(
        rebind_confirmed_target(&before, &after, &pasted),
        Ok(ActionCommand::PasteRef {
            target_ref: "@e9".into(),
            text: "Ada".into()
        })
    );
    Ok(())
}

type Journal = Arc<Mutex<Vec<String>>>;

struct JournalShield(Journal);

impl DispatchShield for JournalShield {
    fn raise(&self, points: &[Point]) {
        let points: Vec<_> = points.iter().map(|p| (p.x, p.y)).collect();
        self.0.lock().unwrap().push(format!("raise {points:?}"));
    }
    fn lower(&self) {
        self.0.lock().unwrap().push("lower".into());
    }
}

struct JournalDesktop {
    mock: MockOsBackend,
    journal: Journal,
    broken: std::sync::atomic::AtomicBool,
}

impl OsBackend for JournalDesktop {
    fn window_positions_are_known(&self) -> bool {
        self.mock.window_positions_are_known()
    }
    fn keyboard_focus(&self) -> Result<sf_os::WindowInfo> {
        self.mock.keyboard_focus()
    }
    fn cursor_point(&self) -> Result<sf_protocol::Point> {
        self.mock.cursor_point()
    }
    fn os_name(&self) -> &'static str {
        "mock"
    }
    fn check_permissions(&self, prompt: bool) -> PermissionState {
        self.mock.check_permissions(prompt)
    }
    fn displays(&self) -> Result<Vec<DisplayInfo>> {
        self.mock.displays()
    }
    fn windows(&self, app: Option<&str>) -> Result<Vec<WindowInfo>> {
        self.mock.windows(app)
    }
    fn capture_tree(&self, app: Option<&str>, max: usize) -> Result<UiTreeSnapshot> {
        self.mock.capture_tree(app, max)
    }
    fn capture_screen(&self, id: Option<u32>, excluded: &[String]) -> Result<RawFrame> {
        self.mock.capture_screen(id, excluded)
    }
    fn execute(
        &self,
        cmd: &ActionCommand,
        mode: InputMode,
        tree: Option<&UiTreeSnapshot>,
        app: Option<&str>,
    ) -> Result<ExecOutcome> {
        self.journal
            .lock()
            .unwrap()
            .push(format!("execute {}", cmd.verb()));
        anyhow::ensure!(!self.broken.load(Ordering::SeqCst), "device lost");
        self.mock.execute(cmd, mode, tree, app)
    }
    fn release_all(&self) -> Result<()> {
        self.mock.release_all()
    }
}

#[tokio::test]
async fn the_shield_covers_every_drive_dispatch_with_its_screen_points() -> Result<()> {
    let journal = Journal::default();
    let desktop = Arc::new(JournalDesktop {
        mock: MockOsBackend::new(),
        journal: journal.clone(),
        broken: Default::default(),
    });
    let brain = StarfallBrain::new(desktop.clone(), BrainConfig::default())
        .with_dispatch_shield(Arc::new(JournalShield(journal.clone())));
    let run = async |line: &str, mode| -> Result<Vec<String>> {
        let broker = ConfirmBroker::new();
        let mut events = brain.subscribe();
        let command = sf_engine::parse_line(line).expect(line);
        let act = brain.act(command, mode, None, Some(broker.clone()));
        tokio::pin!(act);
        loop {
            tokio::select! {
                status = &mut act => {
                    status?;
                    return Ok(std::mem::take(&mut *journal.lock().unwrap()));
                }
                event = events.recv() => {
                    if let SessionEvent::ConfirmationRequired { confirmation_id, .. } = event? {
                        broker.confirm(&confirmation_id, true);
                    }
                }
            }
        }
    };
    for (line, raise, verb) in [
        ("click \"Search button\"", "raise [(700, 130)]", "click"),
        ("paste_at \"Search\" \"a\"", "raise [(370, 130)]", "paste"),
        ("type @e1 \"a\"", "raise [(370, 130)]", "type"),
        ("click 90 90", "raise [(90, 90)]", "click"),
        (
            "drag 150 200 400 300",
            "raise [(150, 200), (400, 300)]",
            "drag",
        ),
        ("paste \"a\"", "raise []", "paste"),
        ("press tab", "raise []", "press"),
    ] {
        assert_eq!(
            run(line, InputMode::Drive).await?,
            [raise.to_owned(), format!("execute {verb}"), "lower".into()],
            "{line}"
        );
    }
    assert_eq!(
        run("click 90 90", InputMode::Background).await?,
        ["execute click"]
    );
    assert_eq!(run("wait 1", InputMode::Drive).await?, ["execute wait"]);
    desktop.broken.store(true, Ordering::SeqCst);
    assert_eq!(
        run("press tab", InputMode::Drive).await?,
        ["raise []", "execute press", "lower"]
    );
    Ok(())
}

#[tokio::test]
async fn a_turn_limit_is_retried_then_moved_to_a_fresh_session_without_repeats() -> Result<()> {
    let script = Script::new(
        r#"if [ "$(grep -c '^turn$' "$log" || true)" = "0" ]; then
    receive
    respond 'note \"keep-me\"\ntype @e1 \"once\"'
    receive
    turn_limit
    receive
    case "$frame" in *"Confirmed: note; type @e1"*"no tools are available"*) ;; *) exit 3 ;; esac
    turn_limit
else
    receive
    case "$frame" in *"Search Directory"*"Confirmed: note; type @e1"*"Notes: keep-me"*) ;; *) exit 4 ;; esac
    respond 'type @e1 \"once\"\ndone \"recovered\"'
fi"#,
    )?;
    let (backend, brain) = script.mock_brain();
    let status = timeout(
        Duration::from_secs(10),
        brain.run_task(request(InputMode::Background), None),
    )
    .await??;
    assert_eq!(status.state, RunState::Done, "{status:?}");
    assert_eq!(status.summary, "recovered");
    assert_eq!(script.processes_and_turns()?, (2, 4));
    assert_eq!(backend.executed_actions().len(), 1);
    Ok(())
}

#[tokio::test]
async fn a_persistent_turn_limit_ends_with_a_clear_error() -> Result<()> {
    let script = Script::new("while true; do\n    receive\n    turn_limit\ndone")?;
    let (_, brain) = script.mock_brain();
    let status = timeout(
        Duration::from_secs(10),
        brain.run_task(request(InputMode::Background), None),
    )
    .await??;
    assert_eq!(status.state, RunState::Failed, "{status:?}");
    assert_eq!(status.stop_reason, Some(StopReason::RetryLimitReached));
    assert!(status.error.unwrap().contains("턴 한도"));
    assert_eq!(script.processes_and_turns()?, (2, 3));
    Ok(())
}

async fn send_client_event(socket: &mut DuplexStream, event: Value) -> Result<()> {
    let payload = serde_json::to_vec(&event)?;
    assert!(payload.len() <= 125);
    let mask = [5, 6, 7, 8];
    let mut frame = vec![0x81, 0x80 | payload.len() as u8];
    frame.extend(mask);
    frame.extend(payload.iter().enumerate().map(|(i, b)| b ^ mask[i % 4]));
    socket.write_all(&frame).await?;
    Ok(())
}

#[tokio::test]
async fn only_the_owner_with_approval_rights_can_answer_over_the_websocket() -> Result<()> {
    let script = Script::new(
        "receive\nrespond 'ask_user \\\"sign in\\\"'\nreceive\nrespond 'done \\\"ok\\\"'",
    )?;
    let (_, brain) = script.mock_brain();
    let client = authenticated_client(brain.clone());
    let mut owner = client.websocket(OWNER).await?;
    let mut colleague = client.websocket(OTHER).await?;
    let mut reader = client.websocket(READER).await?;
    client
        .api(
            "run",
            OWNER,
            Some(json!({"task":"Search Directory","engine":"fake","mode":"background"})),
            200,
        )
        .await?;
    let asked = socket_event(&mut owner, "human_input_required").await?;
    assert_eq!(asked["prompt"], "sign in");
    socket_event(&mut colleague, "human_input_required").await?;
    socket_event(&mut reader, "human_input_required").await?;
    let answer =
        json!({"event":"resume_human_input","request_id":asked["request_id"],"completed":true});
    for socket in [&mut reader, &mut colleague] {
        send_client_event(socket, answer.clone()).await?;
        socket_event(socket, "rejected").await?;
        assert!(brain.human_inputs().pending().is_some());
    }
    send_client_event(&mut owner, answer).await?;
    loop {
        let event = socket_event(&mut owner, "status_changed").await?;
        if event["status"]["state"] == "done" {
            break;
        }
    }
    assert!(brain.human_inputs().pending().is_none());
    Ok(())
}
