use super::*;
use crate::{
    BrowserAction, LatchStore, MemoryLatchStore, MockBrowserExecutor, ProfileStep, StepReceipt,
    parse_profile_steps,
    server::{ResumeInput, RunInput},
};
use axum::{Router, extract::WebSocketUpgrade, routing::get};

const DEPLOY: &str = "배포 시작";
const CLICK: &str = "receive\nrespond 'click @e1'\nreceive\nrespond 'done \\\"ok\\\"'";
const ASK_THEN_CLICK: &str = "receive\nrespond 'ask_user \\\"sign in\\\"'\nreceive\nrespond 'click @e1'\nreceive\nrespond 'done \\\"ok\\\"'";
const ASK: &str = "receive\nrespond 'ask_user \\\"sign in\\\"'\nreceive\nrespond 'done \\\"ok\\\"'";

fn deploy_backend() -> Arc<sf_os::ScenarioBackend> {
    let cfg = sf_os::ScenarioConfig {
        app_name: "Safari".into(),
        window_title: "Release".into(),
        ..Default::default()
    };
    Arc::new(sf_os::ScenarioBackend::new(
        cfg,
        vec![UiNode {
            ref_id: "@e1".into(),
            role: UiRole::Button,
            name: DEPLOY.into(),
            value: None,
            bounds: Rect::new(100, 100, 120, 40),
            enabled: true,
            focused: false,
            secure: false,
            actions: vec!["AXPress".into()],
            children_count: 0,
            parent: None,
            depth: 0,
        }],
    ))
}

fn person(workspace: &str, subject: &str, can_approve: bool) -> Principal {
    Principal {
        workspace_id: workspace.into(),
        subject: subject.into(),
        can_read: true,
        can_write: true,
        can_approve,
    }
}

fn bot() -> Principal {
    person("workspace", "bot", false)
}

fn supervisor() -> Principal {
    person("workspace", "alice", true)
}

fn input(task: &str) -> RunInput {
    RunInput {
        task: task.into(),
        engine: Some("fake".into()),
        mode: Some(InputMode::Background),
        ..Default::default()
    }
}

fn region() -> Rect {
    Rect::new(90, 90, 140, 60)
}

async fn start(state: &RuntimeState, owner: Principal, input: RunInput) -> Result<TaskRunStatus> {
    state
        .start_run(owner, None, input)
        .await
        .map_err(|(code, body)| anyhow::anyhow!("{code}: {}", body.0))
}

async fn wait_for(
    state: &RuntimeState,
    wanted: impl Fn(&TaskRunStatus) -> bool,
) -> Result<TaskRunStatus> {
    Ok(timeout(Duration::from_secs(5), async {
        loop {
            if let Some(status) = state.latest_status().filter(|status| wanted(status)) {
                return status;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await?)
}

async fn finish(state: &RuntimeState) -> Result<TaskRunStatus> {
    wait_for(state, |status| {
        !matches!(
            status.state,
            RunState::Running | RunState::NeedsConfirmation | RunState::NeedsHumanInput
        )
    })
    .await
}

async fn question(state: &RuntimeState) -> Result<String> {
    wait_for(state, |status| status.state == RunState::NeedsHumanInput).await?;
    Ok(state.pending_human_input().unwrap().request_id)
}

fn assert_outcome(status: &TaskRunStatus, clicks: usize, allowed: bool, case: &str) {
    if allowed {
        assert_eq!(status.state, RunState::Done, "{case}: {status:?}");
    } else {
        assert_eq!(
            status.stop_reason,
            Some(StopReason::ConfirmationDeclined),
            "{case}: {status:?}"
        );
    }
    assert_eq!(clicks, usize::from(allowed), "{case}");
}

#[tokio::test]
async fn only_the_clean_human_instruction_can_waive_a_confirmation() -> Result<()> {
    let old_deploy = "지난 대화: 배포 시작 눌러 줘\n현재 지시: 화면을 살펴봐";
    let old_check = "지난 대화: 상태만 확인해 줘\n현재 지시: 배포 시작 눌러 줘";
    for (brief, instruction, bot_authored, allowed) in [
        (old_deploy, None, false, true),
        (old_deploy, Some("화면을 살펴봐"), false, false),
        (old_check, None, false, true),
        (old_check, Some("배포 시작 눌러 줘"), false, true),
        (old_check, Some("배포 시작 눌러 줘"), true, false),
    ] {
        let script = Script::new(CLICK)?;
        let backend = deploy_backend();
        let state = RuntimeState::new(script.brain(backend.clone()));
        let run = RunInput {
            user_instruction: instruction.map(str::to_owned),
            bot_authored,
            ..input(brief)
        };
        start(&state, bot(), run).await?;
        let status = finish(&state).await?;
        assert_outcome(
            &status,
            backend.executed_actions().len(),
            allowed,
            &format!("{instruction:?} bot={bot_authored}"),
        );
    }
    Ok(())
}

#[test]
fn run_input_provenance_is_optional_on_the_wire() -> Result<()> {
    let legacy: RunInput = serde_json::from_value(json!({"task":"open"}))?;
    assert_eq!(legacy.user_instruction, None);
    assert!(!legacy.bot_authored);
    assert_eq!(legacy.human_message_at_ms, None);
    Ok(())
}

#[test]
fn profiles_parse_ask_user_and_ignore_blank_reasons() {
    for profile in [StepProfile::Browser, StepProfile::Shell] {
        assert_eq!(
            parse_profile_steps(
                profile,
                "ask_user \"Solve the CAPTCHA\"\nask_user \" \"\nask_user"
            ),
            [ProfileStep::AskUser {
                prompt: "Solve the CAPTCHA".into()
            }]
        );
    }
}

#[tokio::test]
async fn a_workspace_supervisor_answers_a_bot_owned_browser_handoff() -> Result<()> {
    let script = Script::new(
        "receive\nrespond 'ask_user \\\"Solve the CAPTCHA\\\"\\nclick \\\".stale\\\"'\nreceive\nrespond 'read \\\"h1\\\"\\ndone \\\"ok\\\"'",
    )?;
    let browser = Arc::new(MockBrowserExecutor::new([StepReceipt::success("Welcome")]));
    let brain = script
        .brain(Arc::new(MockOsBackend::new()))
        .with_browser_executor(browser.clone());
    let state = RuntimeState::new(brain);
    let run = RunInput {
        step_profile: Some(StepProfile::Browser),
        ..input("Open the site")
    };
    start(&state, bot(), run).await?;
    let id = question(&state).await?;
    assert!(browser.calls().is_empty());
    assert!(!state.resume_human_input(&supervisor(), &id, true));
    for refused in [
        bot(),
        person("workspace", "viewer", false),
        person("elsewhere", "alice", true),
    ] {
        assert!(!state.resume_human_input_controlled(&refused, true, &id, true));
    }
    assert!(state.resume_human_input_controlled(&supervisor(), true, &id, true));
    let status = finish(&state).await?;
    assert_eq!(status.state, RunState::Done, "{status:?}");
    assert_eq!(
        browser.calls(),
        [BrowserAction::Read {
            selector: "h1".into()
        }]
    );
    Ok(())
}

#[tokio::test]
async fn declining_a_browser_handoff_stops_the_run() -> Result<()> {
    let script = Script::new(ASK)?;
    let brain = script
        .brain(Arc::new(MockOsBackend::new()))
        .with_browser_executor(Arc::new(MockBrowserExecutor::new([])));
    let state = RuntimeState::new(brain);
    let run = RunInput {
        step_profile: Some(StepProfile::Browser),
        ..input("Open the site")
    };
    start(&state, bot(), run).await?;
    let id = question(&state).await?;
    assert!(state.resume_human_input_controlled(&supervisor(), true, &id, false));
    let status = finish(&state).await?;
    assert_eq!(status.state, RunState::Stopped, "{status:?}");
    assert_eq!(status.stop_reason, Some(StopReason::UserCancelled));
    Ok(())
}

#[tokio::test]
async fn resuming_a_checkpoint_keeps_the_original_provenance() -> Result<()> {
    let body = r#"receive
case "$frame" in
*"Resuming from checkpoint"*) respond 'click @e1'; receive; respond 'done \"ok\"';;
*) respond 'note \"look\"';;
esac"#;
    for (bot_authored, direct, allowed) in [
        (false, false, true),
        (true, false, false),
        (true, true, false),
    ] {
        let script = Script::new(body)?;
        let backend = deploy_backend();
        let state = RuntimeState::new(script.brain(backend.clone()));
        let brief = "지난 대화: 상태만 확인해 줘";
        let run = RunInput {
            user_instruction: Some("여기 눌러 줘".into()),
            bot_authored,
            annotated_targets: vec![DEPLOY.into()],
            annotated_regions: vec![region()],
            max_turns: Some(1),
            ..input(brief)
        };
        start(&state, bot(), run).await?;
        let stopped = finish(&state).await?;
        assert_eq!(stopped.resumable, Some(true), "{stopped:?}");
        let cp = state.latest_checkpoint(&bot()).unwrap();
        if direct {
            let run = RunInput {
                resume_run_id: Some(cp.run_id),
                max_turns: Some(4),
                ..input(brief)
            };
            start(&state, bot(), run).await?;
        } else {
            state
                .resume_run_from(supervisor(), bot(), cp, ResumeInput::default())
                .await
                .map_err(|(code, body)| anyhow::anyhow!("{code}: {}", body.0))?;
        }
        let status = finish(&state).await?;
        assert_outcome(
            &status,
            backend.executed_actions().len(),
            allowed,
            &format!("bot={bot_authored} direct={direct}"),
        );
    }
    Ok(())
}

#[tokio::test]
async fn steering_with_annotations_updates_the_running_intent() -> Result<()> {
    for (regions, bot_authored, allowed) in [
        (vec![region()], false, true),
        (Vec::new(), false, false),
        (vec![region()], true, false),
    ] {
        let script = Script::new(ASK_THEN_CLICK)?;
        let backend = deploy_backend();
        let state = RuntimeState::new(script.brain(backend.clone()));
        let run = RunInput {
            user_instruction: Some("화면을 살펴봐".into()),
            bot_authored,
            ..input("화면을 살펴봐")
        };
        let run_id = start(&state, bot(), run).await?.run_id;
        let id = question(&state).await?;
        assert!(!state.steer_with_intent("stale", "여기 눌러 줘", Vec::new(), regions.clone()));
        let case = format!("{regions:?} bot={bot_authored}");
        let steered = if regions.is_empty() {
            state.steer(&run_id, "여기 눌러 줘")
        } else {
            state.steer_with_intent(&run_id, "여기 눌러 줘", Vec::new(), regions)
        };
        assert!(steered);
        assert!(state.resume_human_input_controlled(&supervisor(), true, &id, true));
        let status = finish(&state).await?;
        assert_outcome(&status, backend.executed_actions().len(), allowed, &case);
    }
    Ok(())
}

#[tokio::test]
async fn auto_refuses_the_demo_engine_when_fallback_is_off() -> Result<()> {
    let demo = EngineRegistry::builtin().get("demo").unwrap().clone();
    let brain = |allow_demo_fallback| {
        StarfallBrain::with_registry(
            Arc::new(MockOsBackend::new()),
            BrainConfig {
                allow_demo_fallback,
                ..Default::default()
            },
            EngineRegistry::from_manifests(vec![demo.clone()]),
        )
    };
    let run = |engine: Option<&str>| TaskRunRequest {
        engine: engine.map(str::to_owned),
        ..task("Search Directory", InputMode::DryRun)
    };
    assert!(BrainConfig::default().allow_demo_fallback);
    for engine in [None, Some("auto")] {
        let refused = brain(false).run_task(run(engine), None).await.unwrap_err();
        assert_eq!(refused.to_string(), "engine_not_ready");
        assert_eq!(
            brain(true).run_task(run(engine), None).await?.engine,
            "demo"
        );
    }
    let explicit = brain(false).run_task(run(Some("demo")), None).await?;
    assert_eq!(explicit.engine, "demo");
    Ok(())
}

#[tokio::test]
async fn only_a_newer_human_message_clears_an_ended_takeover() -> Result<()> {
    for (sent_at, bot_authored, cleared) in [
        (None, false, false),
        (Some(99), false, false),
        (Some(101), true, false),
        (Some(101), false, true),
    ] {
        let latch = Arc::new(MemoryLatchStore::new());
        latch.pause("bot", "latch01", 50)?;
        assert!(latch.end("bot", 100)?);
        let script = Script::new("receive\nrespond 'done \\\"ok\\\"'")?;
        let state = RuntimeState::new(
            script
                .brain(Arc::new(MockOsBackend::new()))
                .with_latch_store(latch, "bot"),
        );
        let run = RunInput {
            human_message_at_ms: sent_at,
            bot_authored,
            ..input("Search Directory")
        };
        let started = start(&state, bot(), run).await;
        assert_eq!(started.is_ok(), cleared, "{sent_at:?} bot={bot_authored}");
        if let Err(error) = started {
            assert!(
                error.to_string().contains("human_takeover_ended"),
                "{error}"
            );
        }
    }
    Ok(())
}

fn supervised(state: Arc<RuntimeState>, caller: Principal, allow_supervisor: bool) -> Client {
    Client::start(Router::new().route(
        "/v2/starfall/ws",
        get(move |upgrade: WebSocketUpgrade| async move {
            state.upgrade_ws_controlled(caller, allow_supervisor, |_| true, upgrade)
        }),
    ))
}

#[tokio::test]
async fn reconnecting_and_lagging_supervisors_recover_the_pending_handoff() -> Result<()> {
    let script = Script::new(ASK)?;
    let (_, brain) = script.mock_brain();
    let state = Arc::new(RuntimeState::new(brain.clone()));
    let run_id = start(&state, bot(), input("Search Directory"))
        .await?
        .run_id;
    let id = question(&state).await?;

    let watcher = supervised(state.clone(), supervisor(), false);
    let mut watcher = watcher.websocket("").await?;
    let first = timeout(Duration::from_secs(3), read_event(&mut watcher)).await??;
    assert_eq!(first["event"], "human_input_required");

    let client = supervised(state.clone(), supervisor(), true);
    let mut socket = client.websocket("").await?;
    for round in ["connect", "lag"] {
        let status = timeout(Duration::from_secs(3), read_event(&mut socket)).await??;
        assert_eq!(status["event"], "status_changed", "{round}: {status}");
        assert_eq!(status["status"]["run_id"], run_id.as_str());
        assert_eq!(status["status"]["state"], "needs_human_input");
        let card = timeout(Duration::from_secs(3), read_event(&mut socket)).await??;
        assert_eq!(card["event"], "human_input_required", "{round}: {card}");
        assert_eq!(card["request_id"], id.as_str());
        if round == "connect" {
            tokio::time::sleep(Duration::from_millis(20)).await;
            for _ in 0..300 {
                brain.emit_for(None, SessionEvent::Say { text: "x".into() });
            }
        }
    }
    send_client_event(
        &mut socket,
        json!({"event":"resume_human_input","request_id":id,"completed":true}),
    )
    .await?;
    socket_event(&mut socket, "command_executed").await?;
    while socket_event(&mut socket, "status_changed").await?["status"]["state"] != "done" {}
    Ok(())
}

#[tokio::test]
async fn a_supervisor_can_confirm_a_pending_card_after_connecting_late() -> Result<()> {
    let script = Script::new(CLICK)?;
    let backend = deploy_backend();
    let brain = StarfallBrain::with_registry(
        backend.clone(),
        BrainConfig {
            confirm_timeout_ms: 5_000,
            ..Default::default()
        },
        script.registry.clone(),
    );
    let state = Arc::new(RuntimeState::new(brain));
    start(&state, bot(), input("화면을 살펴봐")).await?;
    wait_for(&state, |status| status.state == RunState::NeedsConfirmation).await?;
    tokio::time::sleep(Duration::from_millis(20)).await;
    let client = supervised(state.clone(), supervisor(), true);
    let mut socket = client.websocket("").await?;
    let card = socket_event(&mut socket, "confirmation_required").await?;
    assert_eq!(card["verdict"]["action"], "confirm");
    let remaining = card["timeout_ms"].as_u64().unwrap();
    assert!((1..5_000).contains(&remaining), "{remaining}");
    assert!(backend.executed_actions().is_empty());
    send_confirmation(&mut socket, &card["confirmation_id"]).await?;
    let status = finish(&state).await?;
    assert_outcome(&status, backend.executed_actions().len(), true, "confirmed");
    Ok(())
}
