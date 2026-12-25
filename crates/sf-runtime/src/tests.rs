#[cfg(unix)]
use crate::AuditPhase;
use crate::{
    BrainConfig, ConfirmBroker, HostAuthPolicy, MemoryReceiptSink, Principal, RuntimeState,
    StarfallBrain, mcp, mounted_router, mounted_routes, run_benchmarks, starfall_router,
    starfall_routes,
};
use anyhow::Result;
use serde_json::{Value, json};
#[cfg(unix)]
use sf_engine::EngineRegistry;
use sf_os::{ExecOutcome, MockOsBackend, OsBackend, RawFrame, WindowInfo};
use sf_protocol::*;
use std::{
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt, DuplexStream},
    sync::{broadcast, mpsc},
    time::timeout,
};

fn task(task: &str, mode: InputMode) -> TaskRunRequest {
    TaskRunRequest {
        task: task.into(),
        mode,
        engine: Some("demo".into()),
        model: None,
        target_app: Some("Directory".into()),
        max_turns: 8,
        max_turns_hard: None,
        max_context_tokens: None,
        stagnation_limit: None,
        resume_run_id: None,
        computer_id: None,
        step_profile: None,
        ..Default::default()
    }
}

fn setup(ms: u64) -> (Arc<MockOsBackend>, Arc<StarfallBrain>) {
    let backend = Arc::new(MockOsBackend::new());
    let brain = StarfallBrain::new(
        backend.clone(),
        BrainConfig {
            confirm_timeout_ms: ms,
            ..Default::default()
        },
    );
    (backend, Arc::new(brain))
}

#[tokio::test]
async fn demo_directory_in_dry_run_and_background() -> Result<()> {
    for mode in [InputMode::DryRun, InputMode::Background] {
        let (backend, brain) = setup(100);
        let mut events = brain.subscribe();
        let status = brain
            .run_task(task("Find Jev in Directory", mode), None)
            .await?;
        assert_eq!(
            (status.state, status.turn, status.commands_executed),
            (RunState::Done, 3, 3)
        );
        assert_eq!(status.tokens_used + status.tokens_saved, 4200);
        let mut counts = (0, 0, 0);
        let mut channels = Vec::new();
        while let Ok(event) = events.try_recv() {
            match event {
                SessionEvent::Perception { tier, .. } => {
                    assert_eq!(tier, PerceptionTier::SemanticDiff);
                    counts.0 += 1;
                }
                SessionEvent::CommandExecuted {
                    ok,
                    via,
                    telemetry,
                    seq,
                    ..
                } => {
                    assert!(ok);
                    assert_eq!(seq, telemetry.seq);
                    assert_eq!(via, telemetry.via);
                    counts.1 += telemetry.tokens_used;
                    counts.2 += telemetry.tokens_saved;
                    channels.push(via);
                }
                _ => {}
            }
        }
        assert_eq!(counts, (3, status.tokens_used, status.tokens_saved));
        if mode == InputMode::DryRun {
            assert_eq!(channels, ["dry_run"; 3]);
            assert!(backend.executed_actions().is_empty());
        } else {
            assert_eq!(channels, ["AXValue", "AXPress", "local"]);
            assert_eq!(backend.executed_actions().len(), 2);
            assert_eq!(
                backend.capture_tree(None, 0)?.nodes[3].value.as_deref(),
                Some("Results for Jev")
            );
        }
    }
    Ok(())
}

#[derive(Default)]
struct PrivateDesktop {
    mock: MockOsBackend,
    captures: AtomicUsize,
    releases: AtomicUsize,
}

const SECRET: &str = "sensitive-password-987";

impl OsBackend for PrivateDesktop {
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
        "private"
    }
    fn check_permissions(&self, prompt: bool) -> PermissionState {
        assert!(!prompt);
        self.mock.check_permissions(false)
    }
    fn displays(&self) -> Result<Vec<DisplayInfo>> {
        self.mock.displays()
    }
    fn windows(&self, app: Option<&str>) -> Result<Vec<WindowInfo>> {
        self.mock.windows(app)
    }
    fn capture_tree(&self, app: Option<&str>, max_nodes: usize) -> Result<UiTreeSnapshot> {
        let mut tree = self.mock.capture_tree(app, max_nodes)?;
        tree.nodes[2].value = Some(SECRET.into());
        tree.nodes[2].focused = true;
        if app == Some("Contacts") {
            tree.nodes.retain(|n| n.secure);
        }
        Ok(tree)
    }
    fn capture_screen(&self, id: Option<u32>, excluded: &[String]) -> Result<RawFrame> {
        assert_eq!(excluded, ["private.bundle"]);
        let n = self.captures.fetch_add(1, Ordering::Relaxed);
        let mut frame = self.mock.capture_screen(id, excluded)?;
        for row in 170..210 {
            let offset = row * frame.bytes_per_row + 120 * 4;
            frame.bgra[offset..offset + 500 * 4].fill(if n == 0 { 0 } else { 255 });
        }
        Ok(frame)
    }
    fn execute(
        &self,
        cmd: &ActionCommand,
        mode: InputMode,
        tree: Option<&UiTreeSnapshot>,
        app: Option<&str>,
    ) -> Result<ExecOutcome> {
        self.mock.execute(cmd, mode, tree, app)
    }
    fn release_all(&self) -> Result<()> {
        self.releases.fetch_add(1, Ordering::Relaxed);
        self.mock.release_all()
    }
}

#[tokio::test]
async fn private_values_and_pixels_never_reach_observations_or_events() -> Result<()> {
    let backend = Arc::new(PrivateDesktop::default());
    let brain = StarfallBrain::new(
        backend.clone(),
        BrainConfig {
            exclude_bundle_ids: vec!["private.bundle".into()],
            ..Default::default()
        },
    );
    let mut events = brain.subscribe();
    let observation = brain.observe(None, false)?;
    assert!(!serde_json::to_string(&observation)?.contains(SECRET));
    assert!(observation.0.nodes[2].value.is_none());
    let status = brain
        .run_task(
            task(&format!("type \"{SECRET}\""), InputMode::Background),
            None,
        )
        .await?;
    assert_eq!(status.state, RunState::Failed);
    assert!(!serde_json::to_string(&status)?.contains(SECRET));
    assert!(backend.mock.executed_actions().is_empty());
    assert_eq!(backend.releases.load(Ordering::Relaxed), 1);
    assert_eq!(backend.captures.load(Ordering::Relaxed), 0);
    while let Ok(event) = events.try_recv() {
        assert!(!serde_json::to_string(&event)?.contains(SECRET));
    }
    let (_, first, _) = brain.observe(Some("Contacts"), false)?;
    assert_eq!(first.tier, PerceptionTier::FullKeyframe);
    let (_, forced, _) = brain.observe(None, true)?;
    assert_eq!(forced.tile_jpeg_b64, first.tile_jpeg_b64);
    assert!(forced.dirty_rects.is_empty());
    assert_eq!(backend.captures.load(Ordering::Relaxed), 2);
    let mut invalid = task("click @e2", InputMode::Drive);
    invalid.engine = Some("unknown".into());
    assert!(brain.run_task(invalid, None).await.is_err());
    assert_eq!(backend.releases.load(Ordering::Relaxed), 1);
    Ok(())
}

async fn confirmation(events: &mut broadcast::Receiver<SessionEvent>) -> Result<String> {
    timeout(Duration::from_secs(2), async {
        loop {
            if let SessionEvent::ConfirmationRequired {
                confirmation_id, ..
            } = events.recv().await?
            {
                return Ok(confirmation_id);
            }
        }
    })
    .await?
}

#[tokio::test]
async fn approvals_are_bound_to_one_command_and_holds_are_released() -> Result<()> {
    for allow in [true, false] {
        let (backend, brain) = setup(1500);
        let broker = ConfirmBroker::new();
        let mut events = brain.subscribe();
        let execution = brain.run_task(
            task("press cmd+q", InputMode::Background),
            Some(broker.clone()),
        );
        let decision = async {
            let id = confirmation(&mut events).await?;
            broker.confirm("unrelated", !allow);
            broker.confirm(&id, allow);
            Ok::<_, anyhow::Error>(())
        };
        let (status, _) = tokio::try_join!(execution, decision)?;
        assert_eq!(
            status.state,
            if allow {
                RunState::Done
            } else {
                RunState::Stopped
            }
        );
        let history = backend.executed_actions();
        if allow {
            assert!(matches!(history.as_slice(), [ActionCommand::Press { .. }]));
        } else {
            assert!(history.is_empty());
        }
        assert_eq!(backend.held_inputs(), (vec![], None));
    }
    let (backend, brain) = setup(1500);
    let status = brain
        .run_task(task("hold shift", InputMode::Background), None)
        .await?;
    assert_eq!(status.state, RunState::Done);
    assert!(matches!(
        backend.executed_actions().as_slice(),
        [ActionCommand::Hold { .. }, ActionCommand::Release { .. }]
    ));
    assert_eq!(backend.held_inputs(), (vec![], None));
    Ok(())
}

#[tokio::test]
async fn dry_run_simulates_confirmation_and_live_modes_fail_closed() -> Result<()> {
    let (backend, brain) = setup(5);
    let mut events = brain.subscribe();
    let status = brain
        .run_task(task("press cmd+q", InputMode::DryRun), None)
        .await?;
    assert_eq!(status.state, RunState::Done);
    let mut logged = false;
    while let Ok(event) = events.try_recv() {
        assert!(!matches!(event, SessionEvent::ConfirmationRequired { .. }));
        if let SessionEvent::SafetyChecked { verdict, .. } = event {
            logged |= verdict.action == SafetyAction::Confirm;
        }
    }
    assert!(logged);
    for mode in [InputMode::Background, InputMode::Drive] {
        let missing = brain.run_task(task("press cmd+q", mode), None).await?;
        assert_eq!(missing.state, RunState::Stopped);
        assert!(missing.error.unwrap().contains("Approval required"));
        let expired = brain
            .run_task(task("press cmd+q", mode), Some(ConfirmBroker::new()))
            .await?;
        assert_eq!(expired.state, RunState::Stopped);
    }
    assert!(backend.executed_actions().is_empty());
    Ok(())
}

#[tokio::test]
async fn manual_stop_cancels_pending_input_and_run_is_exclusive() -> Result<()> {
    let (backend, brain) = setup(60_000);
    let mut events = brain.subscribe();
    let execution = brain.run_task(
        task("press cmd+q", InputMode::Drive),
        Some(ConfirmBroker::new()),
    );
    let interrupt = async {
        confirmation(&mut events).await?;
        assert!(
            brain
                .run_task(task("click @e1", InputMode::Drive), None)
                .await
                .is_err()
        );
        brain.stop()
    };
    let (status, _) = timeout(Duration::from_secs(3), async {
        tokio::try_join!(execution, interrupt)
    })
    .await??;
    assert_eq!(status.state, RunState::Stopped);
    assert!(backend.executed_actions().is_empty());
    let mut req = task("Find Jev", InputMode::Background);
    req.max_turns = 1;
    let status = brain.run_task(req, None).await?;
    assert_eq!(
        (status.state, status.turn, status.commands_executed),
        (RunState::Stopped, 1, 1)
    );
    backend.set_occluder(true);
    let failed = brain
        .run_task(task("click @e2", InputMode::Drive), None)
        .await?;
    assert_eq!(failed.state, RunState::Failed);
    assert!(failed.error.unwrap().contains("occluded"));
    Ok(())
}

#[test]
fn benchmarks_materialize_work_and_enforce_the_frame_budget() -> Result<()> {
    let report = run_benchmarks()?;
    assert_eq!(report.workflow_steps, 10);
    let ledger = &report.estimated_tokens;
    assert_eq!(ledger.freefall_baseline_tokens, 14000);
    assert_eq!(ledger.skydive_1fps_tokens, 12000);
    assert_eq!(ledger.skydive_5fps_tokens, 48000);
    assert!((1..14000).contains(&ledger.starfall_tokens));
    assert!(
        report.semantic_per_step.median_us > 0.0 && report.change_gate_per_frame.median_us > 0.0
    );
    assert!(report.parser_safety_ref_per_command.median_us > 0.0);
    assert!(report.dirty_jpeg_bytes < report.full_jpeg_bytes);
    assert!(report.dirty_estimated_tokens < report.full_estimated_tokens);
    assert!((1..=2).contains(&report.first_run_clicks.starfall_doctor));
    println!("{}", serde_json::to_string(&report)?);
    Ok(())
}

struct MemoryListener(mpsc::Receiver<DuplexStream>);

impl axum::serve::Listener for MemoryListener {
    type Io = DuplexStream;
    type Addr = ();
    async fn accept(&mut self) -> (Self::Io, ()) {
        match self.0.recv().await {
            Some(connection) => (connection, ()),
            None => std::future::pending().await,
        }
    }
    fn local_addr(&self) -> std::io::Result<()> {
        Ok(())
    }
}

struct Client {
    connections: mpsc::Sender<DuplexStream>,
    server: tokio::task::JoinHandle<()>,
}

impl Drop for Client {
    fn drop(&mut self) {
        self.server.abort();
    }
}

impl Client {
    fn start(app: axum::Router) -> Self {
        let (connections, rx) = mpsc::channel(4);
        let server =
            tokio::spawn(async move { axum::serve(MemoryListener(rx), app).await.unwrap() });
        Self {
            connections,
            server,
        }
    }

    async fn connect(&self, request: String) -> Result<DuplexStream> {
        let (mut client, server) = tokio::io::duplex(32768);
        self.connections.send(server).await?;
        client.write_all(request.as_bytes()).await?;
        Ok(client)
    }

    async fn request(&self, path: &str, body: Option<Value>) -> Result<Value> {
        self.api(path, "", body, 200).await
    }

    async fn http(
        &self,
        path: &str,
        headers: &str,
        body: Option<Value>,
        status: u16,
    ) -> Result<(String, String)> {
        let method = if body.is_some() { "POST" } else { "GET" };
        let body = body.map(|v| v.to_string()).unwrap_or_default();
        let mut stream = self.connect(format!(
            "{method} {path} HTTP/1.1\r\n{headers}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()
        )).await?;
        let mut response = String::new();
        stream.read_to_string(&mut response).await?;
        assert!(
            response.starts_with(&format!("HTTP/1.1 {status} ")),
            "{response}"
        );
        let (head, body) = response.split_once("\r\n\r\n").unwrap();
        Ok((head.to_ascii_lowercase(), body.into()))
    }

    async fn api(
        &self,
        path: &str,
        headers: &str,
        body: Option<Value>,
        status: u16,
    ) -> Result<Value> {
        let (head, body) = self
            .http(
                &format!("/v2/starfall/{path}"),
                &format!("Host: localhost\r\n{headers}"),
                body,
                status,
            )
            .await?;
        assert!(head.contains("content-type: application/json"), "{head}");
        assert!(head.contains("cache-control: private, no-cache"), "{head}");
        if status == 401 {
            assert!(head.contains("www-authenticate: bearer"));
        }
        Ok(serde_json::from_str(&body)?)
    }

    async fn websocket(&self, headers: &str) -> Result<DuplexStream> {
        let mut socket = self.connect(format!("GET /v2/starfall/ws HTTP/1.1\r\nHost: localhost\r\n{headers}Origin: http://localhost\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n")).await?;
        let mut head = Vec::new();
        while !head.ends_with(b"\r\n\r\n") {
            head.push(socket.read_u8().await?);
        }
        assert!(head.starts_with(b"HTTP/1.1 101"));
        Ok(socket)
    }
}

async fn read_event(socket: &mut DuplexStream) -> Result<Value> {
    assert_eq!(socket.read_u8().await?, 0x81);
    let size = match socket.read_u8().await? {
        126 => usize::from(socket.read_u16().await?),
        n @ 0..=125 => usize::from(n),
        _ => anyhow::bail!("Unexpected frame size"),
    };
    let mut buf = vec![0; size];
    socket.read_exact(&mut buf).await?;
    Ok(serde_json::from_slice(&buf)?)
}

#[tokio::test]
async fn axum_ui_http_and_websocket_contract() -> Result<()> {
    let (backend, brain) = setup(5000);
    let state = Arc::new(RuntimeState::new(brain.clone()));
    let client = Client::start(starfall_router(state));
    timeout(Duration::from_secs(5), async {
        assert_eq!(client.request("health", None).await?["ok"], true);
        let doctor: DoctorReport = serde_json::from_value(client.request("doctor", None).await?)?;
        assert!(doctor.permissions.tier0_ax_ready);
        assert!(doctor.engines.iter().any(|e| e.id == "demo"));
        assert_eq!(
            doctor.first_run_clicks_required,
            if doctor.recommended_engine.as_deref() == Some("demo") {
                2
            } else {
                1
            }
        );
        let obs = client.request("observe?target_app=Contacts", None).await?;
        assert_eq!(obs["snapshot"]["node_count"], 4);
        assert_eq!(obs["packet"]["tier"], "semantic_diff");
        assert_eq!(
            client
                .request("mode", Some(json!({"mode":"background"})))
                .await?["mode"],
            "background"
        );
        let mut socket = client.websocket("").await?;
        let start = client
            .request("run", Some(json!({"task":"press cmd+q","engine":"demo"})))
            .await?;
        assert_eq!(start["mode"], "background");
        assert_eq!(start["state"], "running");
        let mut confirmed = false;
        loop {
            let event = read_event(&mut socket).await?;
            if event["event"] == "confirmation_required" {
                assert_eq!(event["verdict"]["action"], "confirm");
                assert!(backend.executed_actions().is_empty());
                send_confirmation(&mut socket, &event["confirmation_id"]).await?;
                confirmed = true;
            }
            if event["status"]["state"] == "done" {
                assert_eq!(event["status"]["run_id"], start["run_id"]);
                break;
            }
        }
        assert!(confirmed);
        assert_eq!(backend.executed_actions().len(), 1);
        let next = client
            .request(
                "run",
                Some(json!({"task":"press cmd+q","mode":"drive","engine":"demo"})),
            )
            .await?;
        assert_eq!(next["mode"], "drive");
        while read_event(&mut socket).await?["event"] != "confirmation_required" {}
        assert_eq!(client.request("stop", Some(json!({}))).await?["ok"], true);
        while read_event(&mut socket).await?["event"] != "killed" {}
        assert!(brain.killswitch.is_tripped());
        assert_eq!(backend.executed_actions().len(), 1);
        Ok::<_, anyhow::Error>(())
    })
    .await?
}

#[tokio::test]
async fn mcp_json_rpc_round_trip_all_tools_and_errors() -> Result<()> {
    let (backend, brain) = setup(100);
    let state = RuntimeState::new(brain);
    let request = |method: &str, params: Value| {
        mcp::handle_request(
            &state,
            json!({"jsonrpc":"2.0","id":"request","method":method,"params":params}),
        )
    };
    let init = request("initialize", json!({"protocolVersion":"2025-03-26"}))
        .await
        .unwrap();
    assert_eq!(init["id"], "request");
    assert_eq!(init["result"]["protocolVersion"], "2025-03-26");
    assert!(init["result"]["capabilities"]["tools"].is_object());
    assert!(
        mcp::handle_line(
            &state,
            r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#
        )
        .await
        .is_none()
    );
    let list = request("tools/list", json!({})).await.unwrap();
    let tools = list["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 6);
    for (name, args, key, expected) in [
        ("starfall_doctor", json!({}), "os", json!("mock")),
        (
            "starfall_observe",
            json!({}),
            "snapshot",
            json!("Directory"),
        ),
        (
            "starfall_set_mode",
            json!({"mode":"background"}),
            "mode",
            json!("background"),
        ),
        (
            "starfall_act",
            json!({"command":{"op":"click_ref","target_ref":"@e2"}}),
            "state",
            json!("done"),
        ),
        (
            "starfall_run",
            json!({"task":"Find Jev","engine":"demo"}),
            "state",
            json!("done"),
        ),
        ("starfall_stop", json!({}), "ok", json!(true)),
    ] {
        assert!(
            tools
                .iter()
                .any(|t| t["name"] == name && t["inputSchema"]["type"] == "object")
        );
        let response = request("tools/call", json!({"name":name,"arguments":args}))
            .await
            .unwrap();
        let result = &response["result"];
        assert_eq!(result["isError"], false, "{response}");
        let payload: Value = serde_json::from_str(result["content"][0]["text"].as_str().unwrap())?;
        assert_eq!(payload, result["structuredContent"]);
        if key == "snapshot" {
            assert_eq!(payload[key]["app_name"], expected);
        } else {
            assert_eq!(payload[key], expected);
        }
    }
    assert_eq!(backend.executed_actions().len(), 3);
    for cmd in [
        json!({"op":"type_ref","target_ref":"@e3","text":SECRET}),
        json!({"op":"press","keys":["cmd","q"]}),
    ] {
        let response = request(
            "tools/call",
            json!({"name":"starfall_act","arguments":{"command":cmd}}),
        )
        .await
        .unwrap();
        assert_eq!(response["result"]["isError"], true);
        assert!(!response.to_string().contains(SECRET));
    }
    assert_eq!(backend.executed_actions().len(), 3);
    assert_eq!(
        request("missing", json!({})).await.unwrap()["error"]["code"],
        -32601
    );
    assert_eq!(
        mcp::handle_line(&state, "{").await.unwrap()["error"]["code"],
        -32700
    );
    Ok(())
}

#[tokio::test]
async fn app_router_serves_ui_and_falls_back_to_the_index() -> Result<()> {
    let (_, brain) = setup(100);
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packages/ui");
    let dist = root.join("dist");
    let mut temp_ui = None;
    let dir = if dist.join("index.html").is_file() {
        dist
    } else if root.join("index.html").is_file() {
        root
    } else {
        let scratch = std::env::temp_dir().join(format!("sf-ui-test-{}", std::process::id()));
        std::fs::create_dir_all(&scratch)?;
        std::fs::write(
            scratch.join("index.html"),
            "<!doctype html><html><body>starfall-ui</body></html>",
        )?;
        temp_ui = Some(scratch.clone());
        scratch
    };
    let app = crate::build_app_router(Arc::new(RuntimeState::new(brain)), Some(&dir));
    let client = Client::start(app);
    let expected = std::fs::read_to_string(dir.join("index.html"))?;
    for path in ["/", "/index.html", "/ui/nested/route"] {
        let mut socket = client
            .connect(format!(
                "GET {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n"
            ))
            .await?;
        let mut response = String::new();
        socket.read_to_string(&mut response).await?;
        assert!(response.starts_with("HTTP/1.1 200"), "{response}");
        assert_eq!(response.split_once("\r\n\r\n").unwrap().1, expected);
    }
    assert_eq!(client.request("health", None).await?["ok"], true);
    if let Some(scratch) = temp_ui {
        let _ = std::fs::remove_dir_all(scratch);
    }
    Ok(())
}

#[tokio::test]
async fn cancellation_drops_the_run_and_releases_the_backend() -> Result<()> {
    let backend = Arc::new(PrivateDesktop::default());
    let brain = Arc::new(StarfallBrain::new(backend.clone(), BrainConfig::default()));
    let mut events = brain.subscribe();
    let worker = brain.clone();
    let handle = tokio::spawn(async move {
        worker
            .run_task(
                task("press cmd+q", InputMode::Background),
                Some(ConfirmBroker::new()),
            )
            .await
    });
    confirmation(&mut events).await?;
    handle.abort();
    assert!(handle.await.unwrap_err().is_cancelled());
    assert_eq!(backend.releases.load(Ordering::Relaxed), 1);
    let status = brain
        .run_task(task("click @e2", InputMode::DryRun), None)
        .await?;
    assert_eq!(status.state, RunState::Done);
    assert_eq!(backend.releases.load(Ordering::Relaxed), 2);
    Ok(())
}

async fn send_confirmation(socket: &mut DuplexStream, id: &Value) -> Result<()> {
    let reply = serde_json::to_vec(&json!({"event":"confirm","confirmation_id":id,"allow":true}))?;
    assert!(reply.len() <= 125);
    let mask = [1, 2, 3, 4];
    let mut frame = vec![0x81, 0x80 | reply.len() as u8];
    frame.extend(mask);
    frame.extend(reply.iter().enumerate().map(|(i, b)| b ^ mask[i % 4]));
    socket.write_all(&frame).await?;
    Ok(())
}

async fn socket_event(socket: &mut DuplexStream, event: &str) -> Result<Value> {
    timeout(Duration::from_secs(3), async {
        loop {
            let frame = read_event(socket).await?;
            if frame["event"] == event {
                return Ok(frame);
            }
        }
    })
    .await?
}

#[tokio::test]
async fn nested_routes_keep_unknown_api_paths_out_of_the_spa() -> Result<()> {
    let (_, brain) = setup(100);
    let client = Client::start(
        axum::Router::new()
            .nest(
                "/v2/starfall",
                starfall_routes(Arc::new(RuntimeState::new(brain))),
            )
            .fallback(|| async { axum::response::Html("<main>SPA</main>") }),
    );
    let (headers, body) = client.http("/", "Host: localhost\r\n", None, 200).await?;
    assert!(headers.contains("text/html"));
    assert_eq!(body, "<main>SPA</main>");
    assert_eq!(
        client.api("unknown", "", None, 404).await?["error"],
        "Not found"
    );
    client
        .http("/v2/starfall/doctor", "Host: example.org\r\n", None, 403)
        .await?;
    for host in ["127.0.0.1:3000", "[::1]:8080"] {
        client
            .http(
                "/v2/starfall/doctor",
                &format!("Host: {host}\r\n"),
                None,
                200,
            )
            .await?;
    }
    Ok(())
}

const OWNER: &str = "Authorization: Bearer owner\r\n";
const OTHER: &str = "Authorization: Bearer other\r\n";
const READER: &str = "Cookie: flags=1; cst_session=reader; theme=light\r\n";

fn authenticated_policy() -> HostAuthPolicy {
    HostAuthPolicy::authenticated(
        "workspace",
        [
            ("owner", "alice", true, true),
            ("other", "bob", true, true),
            ("reader", "alice", false, false),
        ]
        .map(|(token, subject, can_write, can_approve)| {
            (
                token.to_string(),
                Principal {
                    workspace_id: "workspace".into(),
                    subject: subject.into(),
                    can_read: true,
                    can_write,
                    can_approve,
                },
            )
        })
        .into(),
    )
    .with_session_cookie("cst_session")
}

fn authenticated_client(brain: impl Into<Arc<StarfallBrain>>) -> Client {
    Client::start(mounted_router(
        Arc::new(RuntimeState::new(brain)),
        Arc::new(authenticated_policy()),
    ))
}

#[tokio::test]
async fn mounted_access_checks_origin_cookie_bearer_and_capabilities() -> Result<()> {
    let (_, brain) = setup(100);
    let client = authenticated_client(brain);
    for path in ["doctor", "observe", "ws"] {
        client.api(path, "", None, 401).await?;
    }
    client
        .api(
            "doctor",
            &format!("{READER}Authorization: Bearer unknown\r\n"),
            None,
            401,
        )
        .await?;
    client
        .api(
            "doctor",
            &format!("{OWNER}Origin: https://other\r\n"),
            None,
            403,
        )
        .await?;
    client
        .api(
            "doctor",
            &format!("{READER}Origin: https://localhost\r\n"),
            None,
            200,
        )
        .await?;
    client.api("observe", READER, None, 200).await?;
    for path in ["mode", "run", "stop"] {
        client.api(path, READER, Some(json!({})), 403).await?;
    }
    Ok(())
}

#[tokio::test]
async fn only_authorized_owner_can_confirm_or_stop_and_keys_are_scoped() -> Result<()> {
    let backend = Arc::new(MockOsBackend::new());
    let sink = Arc::new(MemoryReceiptSink::new());
    let brain =
        StarfallBrain::new(backend.clone(), BrainConfig::default()).with_receipt_sink(sink.clone());
    let client = authenticated_client(brain);
    let mut reader = client.websocket(READER).await?;
    let mut other = client.websocket(OTHER).await?;
    let mut owner = client.websocket(OWNER).await?;
    let request = || Some(json!({"task":"press cmd+q","engine":"demo","mode":"background"}));
    let key = format!("{OWNER}Idempotency-Key: one\r\n");
    let (a, b) = tokio::try_join!(
        client.api("run", &key, request(), 200),
        client.api("run", &key, request(), 200)
    )?;
    assert_eq!(a["run_id"], b["run_id"]);
    let pending = socket_event(&mut owner, "confirmation_required").await?;
    let id = &pending["confirmation_id"];
    for socket in [&mut reader, &mut other] {
        assert_eq!(
            socket_event(socket, "confirmation_required").await?["confirmation_id"],
            *id
        );
        send_confirmation(socket, id).await?;
        assert_eq!(
            socket_event(socket, "rejected").await?,
            json!({"event":"rejected","reason":"Permission denied"})
        );
    }
    for conflicting in [
        format!("{OTHER}Idempotency-Key: one\r\n"),
        format!("{OWNER}Idempotency-Key: two\r\n"),
        OWNER.into(),
    ] {
        client.api("run", &conflicting, request(), 409).await?;
    }
    client.api("stop", OTHER, Some(json!({})), 403).await?;
    assert_eq!(
        client.api("run", &key, request(), 200).await?["state"],
        "needs_confirmation"
    );
    assert!(backend.executed_actions().is_empty());
    send_confirmation(&mut owner, id).await?;
    send_confirmation(&mut owner, id).await?;
    while socket_event(&mut owner, "status_changed").await?["status"]["state"] != "done" {}
    let recent = client.api("run", &key, request(), 200).await?;
    assert_eq!(recent["run_id"], a["run_id"]);
    assert_eq!(recent["state"], "done");
    assert_eq!(backend.executed_actions().len(), 1);
    assert_eq!(sink.receipts().len(), 4);
    assert!(
        sink.receipts()
            .iter()
            .all(|r| r.subject == "alice" && r.workspace_id == "workspace")
    );
    let next_key = format!("{OTHER}Idempotency-Key: one\r\n");
    let next = client.api("run", &next_key, request(), 200).await?;
    assert_ne!(next["run_id"], a["run_id"]);
    client.api("run", &key, request(), 409).await?;
    client.api("stop", OTHER, Some(json!({})), 200).await?;
    assert_eq!(
        client.api("run", &next_key, request(), 200).await?["state"],
        "stopped"
    );
    Ok(())
}

#[tokio::test]
async fn mounted_routes_enforce_auth_json_404_and_ws_reauthorization() -> Result<()> {
    use std::sync::atomic::AtomicBool;

    struct Revocable {
        policy: HostAuthPolicy,
        revoked: AtomicBool,
    }

    impl crate::HostAuthorizer for Revocable {
        fn authorize(
            &self,
            headers: &axum::http::HeaderMap,
            host: Option<&str>,
            operation: crate::Operation,
        ) -> Result<Principal, crate::AuthError> {
            if operation == crate::Operation::Decide && self.revoked.load(Ordering::SeqCst) {
                return Err(crate::AuthError::Forbidden);
            }
            self.policy.authorize(headers, host, operation)
        }
    }

    let (backend, brain) = setup(5000);
    let policy = Arc::new(Revocable {
        policy: authenticated_policy(),
        revoked: AtomicBool::new(false),
    });
    let state = Arc::new(RuntimeState::new(brain));
    let client = Client::start(
        axum::Router::new()
            .nest(
                "/v2/starfall",
                mounted_routes(state.clone(), policy.clone()),
            )
            .fallback(|| async { axum::response::Html("<main>SPA</main>") }),
    );
    assert_eq!(client.request("health", None).await?["ok"], true);
    client.api("observe", "", None, 401).await?;
    client.api("run", READER, Some(json!({})), 403).await?;
    client.api("ws", "", None, 401).await?;
    assert_eq!(
        client.api("unknown", "", None, 404).await?,
        json!({"error":"Not found"})
    );
    let mut owner = client.websocket(OWNER).await?;
    client
        .api(
            "run",
            OWNER,
            Some(json!({"task":"press cmd+q","engine":"demo","mode":"background"})),
            200,
        )
        .await?;
    let pending = socket_event(&mut owner, "confirmation_required").await?;
    assert_eq!(state.active_cli_processes(), 0);
    policy.revoked.store(true, Ordering::SeqCst);
    send_confirmation(&mut owner, &pending["confirmation_id"]).await?;
    assert_eq!(
        socket_event(&mut owner, "rejected").await?["reason"],
        "Permission denied"
    );
    assert!(backend.executed_actions().is_empty());
    policy.revoked.store(false, Ordering::SeqCst);
    send_confirmation(&mut owner, &pending["confirmation_id"]).await?;
    while socket_event(&mut owner, "status_changed").await?["status"]["state"] != "done" {}
    assert_eq!(backend.executed_actions().len(), 1);
    Ok(())
}

#[tokio::test]
async fn confirmations_are_single_use_and_cancelled_waiters_are_closed() -> Result<()> {
    let broker = ConfirmBroker::new();
    let first = broker.register("first");
    broker.confirm("first", false);
    broker.confirm("first", true);
    assert!(!first.await?);
    let second = broker.register("second");
    broker.confirm("first", true);
    broker.cancel_all();
    assert!(second.await.is_err());
    Ok(())
}

#[cfg(unix)]
mod provider {
    use super::*;
    use std::{fs, path::PathBuf, process::Command};

    struct FakeCli {
        log: PathBuf,
        backend: Arc<MockOsBackend>,
        brain: Arc<StarfallBrain>,
        sink: Arc<MemoryReceiptSink>,
    }

    impl Drop for FakeCli {
        fn drop(&mut self) {
            let _ = fs::remove_file(&self.log);
        }
    }

    impl FakeCli {
        fn build_registry(script: &str) -> Result<(PathBuf, EngineRegistry)> {
            let log = std::env::temp_dir().join(format!("sf-runtime-{}", new_id()));
            fs::File::create_new(&log)?;
            let builtins = EngineRegistry::builtin();
            let mut manifest = builtins.get("claude-code").unwrap().clone();
            manifest.id = "fake".into();
            manifest.auth_hints.clear();
            manifest.supports_image = true;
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
"#;
            manifest.args = vec![
                "-c".into(),
                format!("{preamble}\n{script}"),
                "fake".into(),
                log.to_string_lossy().into_owned(),
            ];
            let registry = EngineRegistry::from_manifests(vec![
                manifest,
                builtins.get("demo").unwrap().clone(),
            ]);
            Ok((log, registry))
        }

        fn new(script: &str) -> Result<Self> {
            let (log, registry) = Self::build_registry(script)?;
            let backend = Arc::new(MockOsBackend::new());
            let sink = Arc::new(MemoryReceiptSink::new());
            let brain =
                StarfallBrain::with_registry(backend.clone(), BrainConfig::default(), registry)
                    .with_receipt_sink(sink.clone());
            Ok(Self {
                log,
                backend,
                sink,
                brain: Arc::new(brain),
            })
        }

        fn with_backend(
            script: &str,
            backend: Arc<dyn OsBackend>,
        ) -> Result<(PathBuf, Arc<StarfallBrain>)> {
            let (log, registry) = Self::build_registry(script)?;
            let sink = Arc::new(MemoryReceiptSink::new());
            let brain = StarfallBrain::with_registry(backend, BrainConfig::default(), registry)
                .with_receipt_sink(sink);
            Ok((log, Arc::new(brain)))
        }

        async fn run(&self) -> Result<TaskRunStatus> {
            let mut req = task("Search Directory", InputMode::Background);
            req.engine = Some("fake".into());
            timeout(Duration::from_secs(5), self.brain.run_task(req, None)).await?
        }

        async fn run_req(&self, mut req: TaskRunRequest) -> Result<TaskRunStatus> {
            req.engine = Some("fake".into());
            timeout(Duration::from_secs(5), self.brain.run_task(req, None)).await?
        }

        fn counts(&self) -> Result<(usize, usize)> {
            let log = fs::read_to_string(&self.log)?;
            let turns = log.lines().filter(|line| *line == "turn").count();
            Ok((log.lines().count() - turns, turns))
        }

        async fn wait_for_turn(&self, turn: usize) -> Result<()> {
            timeout(Duration::from_secs(2), async {
                while self.counts()? != (1, turn) {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
                Ok(())
            })
            .await?
        }

        fn assert_reaped(&self) -> Result<()> {
            let pid = fs::read_to_string(&self.log)?
                .lines()
                .next()
                .unwrap()
                .parse::<u32>()?;
            let probe = Command::new("/bin/kill")
                .args(["-0", &pid.to_string()])
                .env("LC_ALL", "C")
                .output()?;
            assert!(!probe.status.success());
            assert!(
                String::from_utf8_lossy(&probe.stderr).contains("No such process"),
                "{probe:?}"
            );
            Ok(())
        }
    }

    #[tokio::test]
    async fn active_cli_processes_tracks_a_turn_through_completion() -> Result<()> {
        let fake = FakeCli::new(
            r#"receive; while [ -s "$log" ]; do sleep 0.01; done; respond 'done \"finished\"'"#,
        )?;
        let state = RuntimeState::new(fake.brain.clone());
        assert_eq!(state.active_cli_processes(), 0);
        let observe = async {
            fake.wait_for_turn(1).await?;
            assert_eq!(state.active_cli_processes(), 1);
            assert_eq!(fake.brain.active_cli_processes(), 1);
            fs::write(&fake.log, "")?;
            Ok::<_, anyhow::Error>(())
        };
        let (status, ()) = tokio::try_join!(fake.run(), observe)?;
        assert_eq!(status.state, RunState::Done);
        assert_eq!(state.active_cli_processes(), 0);
        Ok(())
    }

    #[tokio::test]
    async fn dropping_runtime_stops_and_reaps_a_blocked_run() -> Result<()> {
        let fake = FakeCli::new("receive; exec sleep 60")?;
        let state = Arc::new(RuntimeState::new(fake.brain.clone()));
        let client = Client::start(starfall_router(state));
        client
            .request("run", Some(json!({"task":"blocked","engine":"fake"})))
            .await?;
        fake.wait_for_turn(1).await?;
        assert_eq!(fake.brain.active_cli_processes(), 1);
        drop(client);
        timeout(Duration::from_secs(2), async {
            while fake.brain.active_cli_processes() != 0 {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await?;
        assert!(fake.brain.killswitch.is_tripped());
        fake.assert_reaped()
    }

    #[tokio::test]
    async fn shutdown_reaps_blocked_child_releases_keys_and_closes_confirmations() -> Result<()> {
        let fake = FakeCli::new(r#"receive; respond 'hold shift'; receive; exec sleep 60"#)?;
        let state = Arc::new(RuntimeState::new(fake.brain.clone()));
        let client = Client::start(starfall_router(state.clone()));
        client
            .request(
                "run",
                Some(json!({"task":"blocked","engine":"fake","mode":"background"})),
            )
            .await?;
        fake.wait_for_turn(2).await?;
        assert_eq!(state.active_cli_processes(), 1);
        assert_eq!(fake.backend.held_inputs().0, ["shift"]);
        let mut waiting = state.confirmations.register("pending");
        timeout(Duration::from_secs(3), state.shutdown()).await??;
        assert!(fake.brain.killswitch.is_tripped());
        assert_eq!(state.active_cli_processes(), 0);
        fake.assert_reaped()?;
        assert_eq!(fake.backend.held_inputs(), (vec![], None));
        assert_eq!(
            waiting.try_recv(),
            Err(tokio::sync::oneshot::error::TryRecvError::Closed)
        );
        client
            .api("run", "", Some(json!({"task":"late","engine":"fake"})), 503)
            .await?;
        let mut idle = state.confirmations.register("idle");
        state.shutdown().await?;
        assert_eq!(
            idle.try_recv(),
            Err(tokio::sync::oneshot::error::TryRecvError::Closed)
        );
        Ok(())
    }

    #[tokio::test]
    async fn malformed_output_repairs_once_without_replaying_actions() -> Result<()> {
        let fake = FakeCli::new(
            r#"
receive
respond 'click @e2'
receive
respond 'invalid prose'
receive
case "$frame" in
    *"Previous response had no valid action lines. Reply with action lines only."*) respond 'click @e2\ndone \"repaired\"' ;;
    *) exit 1 ;;
esac
"#,
        )?;
        let status = fake.run().await?;
        assert_eq!(status.state, RunState::Done, "{status:?}");
        assert_eq!(status.summary, "repaired");
        assert_eq!(fake.counts()?, (1, 3));
        assert_eq!(fake.backend.executed_actions().len(), 1);
        let receipts = fake.sink.receipts();
        assert_eq!(receipts.len(), 4);
        assert_eq!(receipts[2].turn_id, "turn-2");
        assert_eq!(receipts[2].attempt_id, "attempt-2");
        Ok(())
    }

    #[tokio::test]
    async fn crash_respawns_with_fresh_ax_and_confirmed_history() -> Result<()> {
        let fake = FakeCli::new(
            r#"
receive
case "$frame" in
    *"Confirmed: type @e1"*"Jev"*) respond 'type @e1 \"Jev\"\nclick @e2\ndone \"recovered\"' ;;
    *) respond 'type @e1 \"Jev\"'
       receive
       exit 17 ;;
esac
"#,
        )?;
        let status = fake.run().await?;
        assert_eq!(status.state, RunState::Done, "{status:?}");
        assert_eq!(fake.counts()?, (2, 3));
        assert!(matches!(
            fake.backend.executed_actions().as_slice(),
            [
                ActionCommand::TypeRef { .. },
                ActionCommand::ClickRef { .. }
            ]
        ));
        assert_eq!(
            fake.backend.capture_tree(None, 0)?.nodes[3]
                .value
                .as_deref(),
            Some("Results for Jev")
        );
        let receipts = fake.sink.receipts();
        assert_eq!(receipts[0].attempt_id, "attempt-1");
        assert_eq!(receipts[2].attempt_id, "attempt-2");
        assert_ne!(receipts[0].target_hash, receipts[2].target_hash);
        Ok(())
    }

    #[tokio::test]
    async fn retry_budgets_and_non_retryable_error_diagnostics() -> Result<()> {
        for (script, expected, message) in [
            (
                "receive; respond prose; receive; respond prose; receive; respond prose",
                (1, 2),
                "no commands",
            ),
            ("receive; exit 17", (2, 2), "closed stdout"),
            (
                "receive; printf 'Authentication failed token=sensitive-password-987\\n' >&2; exit 1",
                (1, 1),
                "Authentication failed token=[REDACTED]",
            ),
            (
                r#"receive; printf '%s\n' '{"type":"error","message":"Protocol failure Bearer sensitive-password-987"}'"#,
                (1, 1),
                "Protocol failure Bearer [REDACTED]",
            ),
        ] {
            let fake = FakeCli::new(script)?;
            let mut events = fake.brain.subscribe();
            let status = fake.run().await?;
            assert_eq!(status.state, RunState::Failed);
            assert_eq!(fake.brain.active_cli_processes(), 0);
            let error = status.error.unwrap();
            assert!(!error.contains(SECRET));
            assert!(error.contains(message), "{error}");
            assert_eq!(fake.counts()?, expected);
            assert!(fake.sink.receipts().is_empty());
            while let Ok(event) = events.try_recv() {
                assert!(!serde_json::to_string(&event)?.contains(SECRET));
            }
        }
        Ok(())
    }

    #[tokio::test]
    async fn receipts_pair_each_dispatch_without_text_or_jpeg() -> Result<()> {
        let fake = FakeCli::new(
            r#"
receive
respond 'type @e1 \"sensitive-password-987\"\ninspect 2 2 4 4'
receive
case "$frame" in
    *"image/jpeg"*) respond 'done \"sensitive-password-987\"' ;;
    *) exit 19 ;;
esac
"#,
        )?;
        let status = fake.run().await?;
        assert_eq!(status.state, RunState::Done, "{status:?}");
        let receipts = fake.sink.receipts();
        assert_eq!(receipts.len(), 6);
        for (index, [intent, result]) in receipts.as_chunks::<2>().0.iter().enumerate() {
            assert_eq!(intent.phase, AuditPhase::Intent);
            assert_eq!(result.phase, AuditPhase::Result);
            assert_eq!(intent.command_verb, ["type", "inspect", "done"][index]);
            assert_eq!(intent.seq, index as u64 + 1);
            assert_eq!(intent.seq, result.seq);
            assert_eq!(intent.run_id, status.run_id);
            assert_eq!(intent.turn_id, result.turn_id);
            assert_eq!(intent.attempt_id, result.attempt_id);
            assert_eq!(intent.target_hash, result.target_hash);
            assert_eq!(intent.target_hash.len(), 64);
            assert!(result.ok && !result.via.is_empty());
            assert!(intent.timestamp_ms > 0 && result.timestamp_ms >= intent.timestamp_ms);
        }
        let wire = serde_json::to_string(&receipts)?;
        for private in [SECRET, "tile_jpeg_b64", "image/jpeg", "/9j/"] {
            assert!(!wire.contains(private));
        }
        Ok(())
    }

    #[tokio::test]
    async fn stop_reaps_blocked_child_clears_confirmations_and_releases_keys() -> Result<()> {
        for pending in [true, false] {
            let fake = FakeCli::new(if pending {
                r#"receive; respond 'hold shift\npress cmd+q'; exec sleep 60"#
            } else {
                r#"receive; respond 'hold shift'; receive; exec sleep 60"#
            })?;
            let state = Arc::new(RuntimeState::new(fake.brain.clone()));
            let client = Client::start(starfall_router(state.clone()));
            let mut events = fake.brain.subscribe();
            let mut socket = client.websocket("").await?;
            client
                .request(
                    "run",
                    Some(json!({"task":"blocked","engine":"fake","mode":"background"})),
                )
                .await?;
            let stale = if pending {
                confirmation(&mut events).await?
            } else {
                fake.wait_for_turn(2).await?;
                "unused".to_owned()
            };
            let waiting = (!pending).then(|| state.confirmations.register("pending"));
            assert_eq!(fake.backend.held_inputs().0, ["shift"]);
            timeout(
                Duration::from_secs(3),
                client.request("stop", Some(json!({}))),
            )
            .await??;
            if let Some(mut waiting) = waiting {
                assert_eq!(
                    waiting.try_recv(),
                    Err(tokio::sync::oneshot::error::TryRecvError::Closed)
                );
            }
            fake.assert_reaped()?;
            assert_eq!(fake.backend.held_inputs(), (vec![], None));
            assert!(matches!(
                fake.backend.executed_actions().as_slice(),
                [ActionCommand::Hold { .. }, ActionCommand::Release { .. }]
            ));
            client
                .request(
                    "run",
                    Some(json!({"task":"press cmd+q","engine":"demo","mode":"background"})),
                )
                .await?;
            let current = confirmation(&mut events).await?;
            assert_ne!(stale, current);
            state.confirmations.confirm(&stale, true);
            state.confirmations.confirm(&current, false);
            while socket_event(&mut socket, "status_changed").await?["status"]["summary"]
                != "Confirmation declined or expired"
            {}
            assert_eq!(fake.backend.executed_actions().len(), 2);
        }
        Ok(())
    }

    #[tokio::test]
    async fn adaptive_budget_extends_on_progress_and_stops_at_hard_cap() -> Result<()> {
        let fake = FakeCli::new(
            r#"
for i in 1 2 3 4; do
    receive
    respond "type @e1 \\\"step-$i\\\""
done
receive
respond 'done \"deep done\"'
"#,
        )?;
        let mut events = fake.brain.subscribe();
        let mut req = task(
            "open app then verify step; compare state",
            InputMode::Background,
        );
        req.max_turns = 2;
        req.max_turns_hard = Some(6);
        let status = fake.run_req(req).await?;
        assert_eq!(status.state, RunState::Done, "{status:?}");
        assert_eq!(status.turn, 5);
        assert_eq!(status.stop_reason, Some(StopReason::Completed));
        assert!(status.extensions_used.unwrap_or(0) >= 1);
        assert_eq!(status.turn_budget, Some(6));
        assert_eq!(status.resumable, Some(false));
        let mut adjusted = 0usize;
        while let Ok(ev) = events.try_recv() {
            if matches!(ev, SessionEvent::BudgetAdjusted { .. }) {
                adjusted += 1;
            }
        }
        assert!(adjusted >= 1);

        let capped = FakeCli::new(
            r#"
for i in 1 2 3 4 5 6; do
    receive
    respond "type @e1 \\\"step-$i\\\""
done
"#,
        )?;
        let mut cap_events = capped.brain.subscribe();
        let mut cap_req = task("endless progress", InputMode::Background);
        cap_req.max_turns = 2;
        cap_req.max_turns_hard = Some(4);
        let cap_status = capped.run_req(cap_req).await?;
        assert_eq!(cap_status.state, RunState::Stopped, "{cap_status:?}");
        assert_eq!(cap_status.turn, 4);
        assert_eq!(
            cap_status.stop_reason,
            Some(StopReason::TurnBudgetExhausted)
        );
        assert_eq!(cap_status.resumable, Some(true));
        let mut saved = false;
        while let Ok(ev) = cap_events.try_recv() {
            if let SessionEvent::CheckpointSaved { checkpoint } = ev {
                saved = checkpoint.run_id == cap_status.run_id && checkpoint.turn == 4;
            }
        }
        assert!(saved);

        let clamped = FakeCli::new(r#"receive; respond 'done \"ok\"'"#)?;
        let mut clamp_req = task("simple", InputMode::Background);
        clamp_req.max_turns = 2;
        clamp_req.max_turns_hard = Some(9999);
        let clamp_status = clamped.run_req(clamp_req).await?;
        assert_eq!(clamp_status.hard_max_turns, Some(crate::ABSOLUTE_MAX_TURNS));
        Ok(())
    }

    #[tokio::test]
    async fn stagnation_detector_stops_repeating_noop_loop_before_hard_cap() -> Result<()> {
        let fake = FakeCli::new(
            r#"
for i in 1 2 3 4 5 6; do
    receive
    respond 'wait 0'
done
"#,
        )?;
        let mut req = task("looping", InputMode::Background);
        req.max_turns = 2;
        req.max_turns_hard = Some(10);
        req.stagnation_limit = Some(2);
        let status = fake.run_req(req).await?;
        assert_eq!(status.state, RunState::Stopped, "{status:?}");
        assert_eq!(status.turn, 2);
        assert_eq!(status.stop_reason, Some(StopReason::StagnationLimitReached));
        assert_eq!(status.resumable, Some(true));
        Ok(())
    }

    #[tokio::test]
    async fn context_limit_stops_cleanly_saves_checkpoint_and_allows_fresh_resume() -> Result<()> {
        let payload = "x".repeat(900);
        let script = format!(
            r#"
receive
case "$frame" in
    *"Resuming from checkpoint"*) respond 'done \"resumed ok\"' ;;
    *) respond 'type @e1 \"{payload}\"'; receive; respond 'type @e1 \"second\"' ;;
esac
"#
        );
        let fake = FakeCli::new(&script)?;
        let mut req = task("heavy context", InputMode::Background);
        req.max_turns = 4;
        req.max_turns_hard = Some(8);
        req.max_context_tokens = Some(256);
        let stopped = fake.run_req(req).await?;
        assert_eq!(stopped.state, RunState::Stopped, "{stopped:?}");
        assert_eq!(stopped.stop_reason, Some(StopReason::ContextLimitReached));
        assert_eq!(stopped.resumable, Some(true));

        let mut resume_req = task("heavy context", InputMode::Background);
        resume_req.max_turns = 4;
        resume_req.max_turns_hard = Some(8);
        resume_req.max_context_tokens = Some(24_000);
        resume_req.resume_run_id = Some(stopped.run_id.clone());
        let resumed = fake.run_req(resume_req).await?;
        assert_eq!(resumed.state, RunState::Done, "{resumed:?}");
        assert_eq!(resumed.summary, "resumed ok");
        Ok(())
    }

    #[tokio::test]
    async fn transient_rate_limit_retries_bounded_and_preserves_checkpoint() -> Result<()> {
        let recover = FakeCli::new(
            r#"
turns=$(grep -c '^turn$' "$log" || true)
receive
if [ "$turns" = "0" ]; then
    printf '{"type":"result","status":"error","result":"HTTP 429 rate limit"}\n'
else
    respond 'done \"recovered 429\"'
fi
"#,
        )?;
        let ok = recover.run().await?;
        assert_eq!(ok.state, RunState::Done, "{ok:?}");
        assert_eq!(ok.summary, "recovered 429");
        assert_eq!(recover.counts()?, (2, 2));

        let exhausted = FakeCli::new(
            r#"
turns=$(grep -c '^turn$' "$log" || true)
if [ "$turns" = "0" ]; then
    receive
    respond 'type @e1 \"saved\"'
    receive
    printf '{"type":"result","status":"error","result":"HTTP 429 rate limit"}\n'
else
    receive
    printf '{"type":"result","status":"error","result":"HTTP 429 rate limit"}\n'
fi
"#,
        )?;
        let failed = exhausted.run().await?;
        assert_eq!(failed.state, RunState::Failed, "{failed:?}");
        assert_eq!(failed.stop_reason, Some(StopReason::RetryLimitReached));
        assert_eq!(failed.resumable, Some(true));
        let cp = exhausted
            .brain
            .checkpoint_for(&failed.run_id, &Principal::local("local"))
            .unwrap();
        assert_eq!(cp.confirmed_steps, vec!["type @e1".to_string()]);
        Ok(())
    }

    #[tokio::test]
    async fn pause_and_resume_preserve_state_enforce_auth_and_recheck_safety() -> Result<()> {
        let fake = FakeCli::new(
            r#"
receive
case "$frame" in
    *"Resuming from checkpoint"*)
        case "$frame" in
            *"checkpoint-note"*) respond 'press cmd+q\ndone \"resumed safe\"' ;;
            *) exit 2 ;;
        esac
        ;;
    *)
        respond 'note \"checkpoint-note\"\ntype @e1 \"part-1\"'
        receive
        exec sleep 60
        ;;
esac
"#,
        )?;
        let client = authenticated_client(fake.brain.clone());
        let mut owner_ws = client.websocket(OWNER).await?;

        let started = client
            .api(
                "run",
                OWNER,
                Some(json!({"task":"deep flow","engine":"fake","mode":"background"})),
                200,
            )
            .await?;
        assert_eq!(started["state"], "running");
        fake.wait_for_turn(2).await?;

        for denied in [OTHER, READER] {
            client.api("pause", denied, Some(json!({})), 403).await?;
        }

        let paused = client.api("pause", OWNER, Some(json!({})), 200).await?;
        assert_eq!(paused["ok"], true);
        assert_eq!(paused["status"]["state"], "paused");
        assert_eq!(paused["status"]["stop_reason"], "user_paused");
        assert_eq!(paused["status"]["resumable"], true);
        assert_eq!(
            paused["checkpoint"]["confirmed_steps"],
            json!(["note", "type @e1"])
        );
        assert_eq!(paused["checkpoint"]["notes"], json!(["checkpoint-note"]));
        assert_eq!(fake.brain.active_cli_processes(), 0);
        fake.assert_reaped()?;

        for denied in [OTHER, READER] {
            client
                .api(
                    "resume",
                    denied,
                    Some(json!({"run_id": paused["status"]["run_id"]})),
                    403,
                )
                .await?;
        }
        client.api("resume", OTHER, Some(json!({})), 404).await?;

        let resumed = client
            .api("resume", OWNER, Some(json!({"extra_turns": 4})), 200)
            .await?;
        assert_eq!(resumed["state"], "running");
        let pending = socket_event(&mut owner_ws, "confirmation_required").await?;
        send_confirmation(&mut owner_ws, &pending["confirmation_id"]).await?;
        loop {
            let ev = socket_event(&mut owner_ws, "status_changed").await?;
            if ev["status"]["state"] == "done" {
                assert_eq!(ev["status"]["summary"], "resumed safe");
                break;
            }
        }
        client
            .api(
                "resume",
                OWNER,
                Some(json!({"run_id": resumed["run_id"]})),
                400,
            )
            .await?;
        Ok(())
    }

    #[tokio::test]
    async fn checkpoints_isolate_owners_on_id_collision_and_reject_arbitrary_ids() -> Result<()> {
        let (_, brain) = setup(5);
        let owner_a = Principal {
            workspace_id: "workspace".into(),
            subject: "alice".into(),
            can_read: true,
            can_write: true,
            can_approve: true,
        };
        let owner_b = Principal {
            workspace_id: "workspace".into(),
            subject: "bob".into(),
            can_read: true,
            can_write: true,
            can_approve: true,
        };
        let sample =
            |run_id: &str, task_name: &str, stop_reason: StopReason| sf_protocol::RunCheckpoint {
                run_id: run_id.into(),
                task: task_name.into(),
                mode: InputMode::Background,
                engine: "demo".into(),
                model: None,
                target_app: None,
                turn: 1,
                allocated_turns: 4,
                hard_max_turns: 8,
                commands_executed: 1,
                tokens_used: 100,
                max_context_tokens: 24_000,
                confirmed_steps: vec![],
                notes: vec![],
                last_tree_hash: None,
                stop_reason: Some(stop_reason),
                step_profile: sf_protocol::StepProfile::Gui,
                computer_id: None,
            };

        brain.save_checkpoint(
            owner_a.clone(),
            sample("shared-id", "a-task", StopReason::UserPaused),
        );
        brain.save_checkpoint(
            owner_a.clone(),
            sample("parent-id", "a-parent", StopReason::UserPaused),
        );
        brain.save_checkpoint(
            owner_b.clone(),
            sample("shared-id", "b-task", StopReason::UserPaused),
        );

        assert_eq!(
            brain.lookup_checkpoint(Some("shared-id"), &owner_a)?.task,
            "a-task"
        );
        assert_eq!(
            brain.lookup_checkpoint(Some("shared-id"), &owner_b)?.task,
            "b-task"
        );

        brain.mark_completed_checkpoints(
            owner_b.clone(),
            Some("parent-id"),
            sample("shared-id", "b-done", StopReason::Completed),
        );

        let a_parent = brain.lookup_checkpoint(Some("parent-id"), &owner_a)?;
        assert_eq!(a_parent.stop_reason, Some(StopReason::UserPaused));
        let a_shared = brain.lookup_checkpoint(Some("shared-id"), &owner_a)?;
        assert_eq!(a_shared.task, "a-task");
        assert_eq!(a_shared.stop_reason, Some(StopReason::UserPaused));
        assert_eq!(
            brain.lookup_checkpoint(Some("shared-id"), &owner_b),
            Err(crate::brain::CheckpointError::AlreadyCompleted)
        );

        let reserved = brain.reserve_run_id();
        let allocated = reserved.id().to_owned();
        assert!(!allocated.is_empty());
        assert_ne!(allocated, "shared-id");
        assert_ne!(allocated, "parent-id");
        let second_reserved = brain.reserve_run_id();
        assert_ne!(allocated, second_reserved.id());
        assert_eq!(brain.active_reserved_run_ids(), 2);
        drop(reserved);
        drop(second_reserved);
        assert_eq!(brain.active_reserved_run_ids(), 0);

        brain.save_checkpoint(
            owner_a.clone(),
            sample("done-id", "a-finished", StopReason::Completed),
        );

        let client = authenticated_client(brain.clone());
        for bad_id in ["nonexistent", "", "../escape"] {
            client
                .api("resume", OWNER, Some(json!({"run_id": bad_id})), 404)
                .await?;
        }
        client
            .api(
                "run",
                OWNER,
                Some(json!({"task": "resume missing", "resume_run_id": "nonexistent"})),
                404,
            )
            .await?;
        client
            .api(
                "run",
                OTHER,
                Some(json!({"task": "steal", "resume_run_id": "parent-id"})),
                403,
            )
            .await?;
        assert_eq!(
            brain
                .lookup_checkpoint(Some("parent-id"), &owner_a)?
                .stop_reason,
            Some(StopReason::UserPaused)
        );
        client
            .api(
                "run",
                OWNER,
                Some(json!({"task": "replay done", "resume_run_id": "done-id"})),
                400,
            )
            .await?;
        Ok(())
    }

    #[tokio::test]
    async fn active_run_id_reservation_is_atomic_released_and_owner_buckets_prevent_eviction()
    -> Result<()> {
        let desktop = Arc::new(PrivateDesktop::default());
        let brain = Arc::new(StarfallBrain::new(desktop.clone(), BrainConfig::default()));
        assert_eq!(brain.active_reserved_run_ids(), 0);
        let barrier = Arc::new(std::sync::Barrier::new(16));
        let mut handles = Vec::new();
        for _ in 0..16 {
            let b = brain.clone();
            let bar = barrier.clone();
            handles.push(std::thread::spawn(move || {
                bar.wait();
                b.reserve_run_id()
            }));
        }
        let guards: Vec<_> = handles.into_iter().map(|h| h.join().unwrap()).collect();
        assert_eq!(brain.active_reserved_run_ids(), 16);
        let ids: std::collections::HashSet<String> =
            guards.iter().map(|g| g.id().to_owned()).collect();
        assert_eq!(ids.len(), 16);
        drop(guards);
        assert_eq!(brain.active_reserved_run_ids(), 0);

        let owner_a = Principal {
            workspace_id: "workspace".into(),
            subject: "alice".into(),
            can_read: true,
            can_write: true,
            can_approve: true,
        };
        let owner_b = Principal {
            workspace_id: "workspace".into(),
            subject: "bob".into(),
            can_read: true,
            can_write: true,
            can_approve: true,
        };
        let bad_req = TaskRunRequest {
            task: "   ".into(),
            mode: InputMode::DryRun,
            engine: Some("demo".into()),
            model: None,
            target_app: None,
            max_turns: 1,
            max_turns_hard: None,
            max_context_tokens: None,
            stagnation_limit: None,
            resume_run_id: None,
            computer_id: None,
            step_profile: None,
            ..Default::default()
        };
        assert!(brain.prepare(bad_req, None, owner_a.clone()).is_err());
        assert_eq!(desktop.releases.load(Ordering::SeqCst), 0);
        assert_eq!(brain.active_reserved_run_ids(), 0);

        let unknown_engine_req = TaskRunRequest {
            engine: Some("does-not-exist".into()),
            ..task("hello", InputMode::DryRun)
        };
        assert!(
            brain
                .prepare(unknown_engine_req, None, owner_a.clone())
                .is_err()
        );
        assert_eq!(desktop.releases.load(Ordering::SeqCst), 0);
        assert_eq!(brain.active_reserved_run_ids(), 0);

        let sample = |run_id: &str, stop_reason: StopReason| sf_protocol::RunCheckpoint {
            run_id: run_id.into(),
            task: "isolated".into(),
            mode: InputMode::Background,
            engine: "demo".into(),
            model: None,
            target_app: None,
            turn: 1,
            allocated_turns: 4,
            hard_max_turns: 8,
            commands_executed: 1,
            tokens_used: 100,
            max_context_tokens: 24_000,
            confirmed_steps: vec![],
            notes: vec![],
            last_tree_hash: None,
            stop_reason: Some(stop_reason),
            step_profile: sf_protocol::StepProfile::Gui,
            computer_id: None,
        };
        brain.save_checkpoint(
            owner_a.clone(),
            sample("alice-paused", StopReason::UserPaused),
        );
        brain.save_checkpoint(owner_a.clone(), sample("alice-done", StopReason::Completed));
        for i in 0..80 {
            brain.save_checkpoint(
                owner_b.clone(),
                sample(&format!("bob-run-{i}"), StopReason::UserPaused),
            );
        }
        assert_eq!(
            brain
                .lookup_checkpoint(Some("alice-paused"), &owner_a)?
                .run_id,
            "alice-paused"
        );
        assert_eq!(
            brain.lookup_checkpoint(Some("alice-done"), &owner_a),
            Err(crate::brain::CheckpointError::AlreadyCompleted)
        );
        assert_eq!(
            brain.lookup_checkpoint(Some("bob-run-0"), &owner_b),
            Err(crate::brain::CheckpointError::NotFound)
        );

        let fake = FakeCli::new("receive; exec sleep 60")?;
        let client = authenticated_client(fake.brain.clone());
        let mut owner_ws = client.websocket(OWNER).await?;
        let mut other_ws = client.websocket(OTHER).await?;
        let mut reader_ws = client.websocket(READER).await?;

        let started = client
            .api(
                "run",
                OWNER,
                Some(json!({"task":"ws-isolation","engine":"fake","mode":"background"})),
                200,
            )
            .await?;
        let run_id = started["run_id"].as_str().unwrap().to_owned();
        fake.wait_for_turn(1).await?;
        assert_eq!(fake.brain.active_reserved_run_ids(), 1);

        let paused = client.api("pause", OWNER, Some(json!({})), 200).await?;
        assert_eq!(paused["status"]["state"], "paused");
        assert_eq!(paused["status"]["run_id"], run_id);
        assert_eq!(paused["checkpoint"]["run_id"], run_id);
        assert_eq!(fake.brain.active_reserved_run_ids(), 0);
        fake.assert_reaped()?;

        let mut owner_saw_checkpoint = false;
        timeout(Duration::from_secs(5), async {
            loop {
                let ev = read_event(&mut owner_ws).await?;
                if ev["event"] == "checkpoint_saved" {
                    owner_saw_checkpoint = true;
                }
                if ev["event"] == "status_changed" && ev["status"]["state"] == "paused" {
                    break;
                }
            }
            Ok::<_, anyhow::Error>(())
        })
        .await??;
        assert!(owner_saw_checkpoint);

        for sock in [&mut other_ws, &mut reader_ws] {
            assert!(
                timeout(Duration::from_millis(200), read_event(sock))
                    .await
                    .is_err()
            );
        }
        fake.brain.stop()?;
        for (is_owner, sock) in [
            (true, &mut owner_ws),
            (false, &mut other_ws),
            (false, &mut reader_ws),
        ] {
            loop {
                let ev = read_event(sock).await?;
                if ev["event"] == "killed" {
                    break;
                }
                assert!(
                    is_owner || ev["event"] != "checkpoint_saved",
                    "unexpected private event before killed fence: {ev}"
                );
            }
        }

        let prepared = brain.prepare(
            task("drop reserved", InputMode::DryRun),
            None,
            owner_a.clone(),
        )?;
        assert_eq!(brain.active_reserved_run_ids(), 1);
        drop(prepared);
        assert_eq!(brain.active_reserved_run_ids(), 0);
        assert_eq!(desktop.releases.load(Ordering::SeqCst), 1);

        let blocked = FakeCli::new("receive; exec sleep 60")?;
        let state = Arc::new(RuntimeState::new(blocked.brain.clone()));
        let abort_client = Client::start(starfall_router(state.clone()));
        abort_client
            .request("run", Some(json!({"task":"abort-release","engine":"fake"})))
            .await?;
        blocked.wait_for_turn(1).await?;
        assert_eq!(blocked.brain.active_reserved_run_ids(), 1);
        state.shutdown_within(Duration::from_millis(5)).await?;
        assert!(state.is_closed());
        assert_eq!(blocked.brain.active_reserved_run_ids(), 0);
        blocked.assert_reaped()?;
        for endpoint in ["run", "resume", "pause"] {
            abort_client
                .http(
                    &format!("/v2/starfall/{endpoint}"),
                    "Host: localhost\r\n",
                    Some(json!({"task":"late","engine":"fake"})),
                    503,
                )
                .await?;
        }
        Ok(())
    }

    #[tokio::test]
    async fn checkpoint_lineage_tombstones_workspace_isolation_and_pause_terminal_races()
    -> Result<()> {
        let (_, brain) = setup(5);
        let alice = Principal {
            workspace_id: "workspace".into(),
            subject: "alice".into(),
            can_read: true,
            can_write: true,
            can_approve: true,
        };
        let bob = Principal {
            workspace_id: "workspace".into(),
            subject: "bob".into(),
            can_read: true,
            can_write: true,
            can_approve: true,
        };
        let foreign = Principal {
            workspace_id: "workspace-other".into(),
            subject: "alice".into(),
            can_read: true,
            can_write: true,
            can_approve: true,
        };
        let cp = |id: &str, stop_reason: StopReason| sf_protocol::RunCheckpoint {
            run_id: id.into(),
            task: "lineage".into(),
            mode: InputMode::Background,
            engine: "demo".into(),
            model: None,
            target_app: None,
            turn: 1,
            allocated_turns: 4,
            hard_max_turns: 8,
            commands_executed: 1,
            tokens_used: 50,
            max_context_tokens: 24_000,
            confirmed_steps: vec![],
            notes: vec![],
            last_tree_hash: None,
            stop_reason: Some(stop_reason),
            step_profile: sf_protocol::StepProfile::Gui,
            computer_id: None,
        };

        brain.save_checkpoint(alice.clone(), cp("r1-paused", StopReason::UserPaused));
        assert_eq!(
            brain.lookup_checkpoint(Some("r1-paused"), &foreign),
            Err(crate::brain::CheckpointError::NotFound)
        );
        assert_eq!(
            brain.lookup_checkpoint(Some("r1-paused"), &bob),
            Err(crate::brain::CheckpointError::Forbidden)
        );

        for i in 0..80 {
            brain.mark_completed_checkpoints(
                alice.clone(),
                None,
                cp(&format!("alice-done-{i}"), StopReason::Completed),
            );
        }
        assert_eq!(
            brain.lookup_checkpoint(Some("r1-paused"), &alice)?.run_id,
            "r1-paused"
        );

        for o in 0..70 {
            let ephemeral = Principal {
                workspace_id: "workspace".into(),
                subject: format!("ephemeral-{o}"),
                can_read: true,
                can_write: true,
                can_approve: true,
            };
            brain.mark_completed_checkpoints(
                ephemeral,
                None,
                cp(&format!("eph-done-{o}"), StopReason::Completed),
            );
        }
        assert_eq!(
            brain.lookup_checkpoint(Some("r1-paused"), &alice)?.run_id,
            "r1-paused"
        );

        brain.save_checkpoint_with_parent(
            alice.clone(),
            cp("r2-paused", StopReason::UserPaused),
            Some((alice.clone(), "r1-paused".into())),
            crate::RunIntent::default(),
        );
        brain.mark_completed_lineage(
            alice.clone(),
            Some((alice.clone(), "r2-paused".into())),
            cp("r3-done", StopReason::Completed),
        );
        for id in ["r3-done", "r2-paused", "r1-paused"] {
            assert_eq!(
                brain.lookup_checkpoint(Some(id), &alice),
                Err(crate::brain::CheckpointError::AlreadyCompleted)
            );
        }
        assert!(brain.latest_checkpoint(&alice).is_none());

        let denied_cli = FakeCli::new(r#"receive; respond 'type @e3 \"secret\"'"#)?;
        denied_cli
            .brain
            .save_checkpoint(alice.clone(), cp("prior-paused", StopReason::UserPaused));
        let mut denied_req = task("safety deny", InputMode::Background);
        denied_req.engine = Some("fake".into());
        let denied_run = denied_cli.brain.prepare(denied_req, None, alice.clone())?;
        let denied_status = denied_cli.brain.run(denied_run, None).await;
        assert_eq!(denied_status.state, RunState::Failed);
        assert_eq!(denied_status.stop_reason, Some(StopReason::SafetyDenied));
        assert_eq!(denied_status.resumable, Some(false));
        assert_eq!(
            denied_cli
                .brain
                .lookup_checkpoint(Some("prior-paused"), &alice)?
                .run_id,
            "prior-paused"
        );
        Ok(())
    }

    #[derive(Default)]
    struct HookedBackend {
        mock: MockOsBackend,
        fail_release: std::sync::atomic::AtomicBool,
        pause_on_release: std::sync::Mutex<Option<Arc<StarfallBrain>>>,
        releases: AtomicUsize,
    }

    impl OsBackend for HookedBackend {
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
            self.mock.os_name()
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
        fn capture_tree(&self, app: Option<&str>, max_nodes: usize) -> Result<UiTreeSnapshot> {
            self.mock.capture_tree(app, max_nodes)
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
            self.mock.execute(cmd, mode, tree, app)
        }
        fn release_all(&self) -> Result<()> {
            self.releases.fetch_add(1, Ordering::SeqCst);
            let brain = self.pause_on_release.lock().unwrap().take();
            if let Some(brain) = brain {
                let _ = brain.pause();
            }
            if self.fail_release.load(Ordering::SeqCst) {
                anyhow::bail!("forced release failure");
            }
            self.mock.release_all()
        }
    }

    #[tokio::test]
    async fn cleanup_failure_and_terminal_pause_races_preserve_non_resumable_states() -> Result<()>
    {
        let alice = Principal {
            workspace_id: "workspace".into(),
            subject: "alice".into(),
            can_read: true,
            can_write: true,
            can_approve: true,
        };
        let hooked_deny = Arc::new(HookedBackend::default());
        hooked_deny.fail_release.store(true, Ordering::SeqCst);
        let (deny_log, deny_brain) = FakeCli::with_backend(
            r#"receive; respond 'type @e3 \"secret\"'"#,
            hooked_deny.clone(),
        )?;
        *hooked_deny.pause_on_release.lock().unwrap() = Some(deny_brain.clone());
        let mut deny_req = task("safety deny cleanup fail", InputMode::Background);
        deny_req.engine = Some("fake".into());
        let deny_run = deny_brain.prepare(deny_req, None, alice.clone())?;
        let deny_id = deny_run.status.run_id.clone();
        let deny_status = deny_brain.run(deny_run, None).await;
        let _ = fs::remove_file(&deny_log);
        assert_eq!(deny_status.state, RunState::Failed);
        assert_eq!(deny_status.stop_reason, Some(StopReason::SafetyDenied));
        assert_eq!(deny_status.resumable, Some(false));
        assert!(
            deny_status
                .error
                .as_deref()
                .is_some_and(|e| e.contains("Input release failed: forced release failure"))
        );
        assert_eq!(
            deny_brain.lookup_checkpoint(Some(&deny_id), &alice),
            Err(crate::brain::CheckpointError::NotFound)
        );
        assert!(deny_brain.latest_checkpoint(&alice).is_none());

        let hooked_done = Arc::new(HookedBackend::default());
        hooked_done.fail_release.store(true, Ordering::SeqCst);
        let (done_log, done_brain) = FakeCli::with_backend(
            r#"receive; respond 'done \"finished\"'"#,
            hooked_done.clone(),
        )?;
        *hooked_done.pause_on_release.lock().unwrap() = Some(done_brain.clone());
        done_brain.save_checkpoint(
            alice.clone(),
            RunCheckpoint {
                run_id: "parent-paused".into(),
                task: "done race".into(),
                mode: InputMode::Background,
                engine: "fake".into(),
                model: None,
                target_app: None,
                turn: 1,
                allocated_turns: 4,
                hard_max_turns: 8,
                commands_executed: 1,
                tokens_used: 100,
                max_context_tokens: 24_000,
                confirmed_steps: vec![],
                notes: vec![],
                last_tree_hash: None,
                stop_reason: Some(StopReason::UserPaused),
                step_profile: sf_protocol::StepProfile::Gui,
                computer_id: None,
            },
        );
        let mut done_req = task("done cleanup fail", InputMode::Background);
        done_req.engine = Some("fake".into());
        done_req.resume_run_id = Some("parent-paused".into());
        let done_run = done_brain.prepare(done_req, None, alice.clone())?;
        let done_id = done_run.status.run_id.clone();
        let done_status = done_brain.run(done_run, None).await;
        let _ = fs::remove_file(&done_log);
        assert_eq!(done_status.state, RunState::Done);
        assert_eq!(done_status.stop_reason, Some(StopReason::Completed));
        assert_eq!(done_status.resumable, Some(false));
        assert!(
            done_status
                .error
                .as_deref()
                .is_some_and(|e| e.contains("Input release failed: forced release failure"))
        );
        assert!(done_brain.checkpoint_for(&done_id, &alice).is_none());
        assert!(done_brain.latest_checkpoint(&alice).is_none());
        assert_eq!(
            done_brain.lookup_checkpoint(Some("parent-paused"), &alice),
            Err(crate::brain::CheckpointError::AlreadyCompleted)
        );
        Ok(())
    }

    struct MultiWorkspaceAuthorizer {
        tokens: std::collections::HashMap<String, Principal>,
    }

    impl crate::HostAuthorizer for MultiWorkspaceAuthorizer {
        fn authorize(
            &self,
            headers: &axum::http::HeaderMap,
            _host: Option<&str>,
            operation: crate::Operation,
        ) -> std::result::Result<Principal, crate::AuthError> {
            let token = headers
                .get(axum::http::header::AUTHORIZATION)
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.split_once(' '))
                .filter(|(scheme, _)| scheme.eq_ignore_ascii_case("bearer"))
                .map(|(_, tok)| tok)
                .ok_or(crate::AuthError::Unauthorized)?;
            let principal = self
                .tokens
                .get(token)
                .ok_or(crate::AuthError::Unauthorized)?;
            let allowed = match operation {
                crate::Operation::Read => principal.can_read,
                crate::Operation::Write => principal.can_write,
                crate::Operation::Decide => principal.can_approve,
            };
            allowed
                .then(|| principal.clone())
                .ok_or(crate::AuthError::Forbidden)
        }
    }

    #[tokio::test]
    async fn ws_sentinel_filtering_cross_workspace_cap_idle_stop_and_status_precedence()
    -> Result<()> {
        let fake = FakeCli::new(
            r#"
receive
respond 'say \"ws-say-sentinel\"\nclick @e2'
receive
respond 'note \"ws-note-sentinel\"\ntype @e1 \"ws-type-sentinel\"\ndone \"ws-done-sentinel\"'
"#,
        )?;
        let foreign = "Authorization: Bearer foreign\r\n";
        let tokens: std::collections::HashMap<String, Principal> = [
            ("owner", "workspace", "alice", true, true),
            ("other", "workspace", "bob", true, true),
            ("reader", "workspace", "alice", false, false),
            ("foreign", "workspace-other", "carol", true, true),
        ]
        .map(|(token, ws, subject, can_write, can_approve)| {
            (
                token.to_string(),
                Principal {
                    workspace_id: ws.into(),
                    subject: subject.into(),
                    can_read: true,
                    can_write,
                    can_approve,
                },
            )
        })
        .into();
        let strict_client = Client::start(mounted_router(
            Arc::new(RuntimeState::new(fake.brain.clone())),
            Arc::new(HostAuthPolicy::authenticated("workspace", tokens.clone())),
        ));
        strict_client.api("doctor", foreign, None, 401).await?;

        let policy = Arc::new(MultiWorkspaceAuthorizer { tokens });
        let state = Arc::new(RuntimeState::new(fake.brain.clone()));
        let client = Client::start(mounted_router(state.clone(), policy));
        let mut owner_ws = client.websocket(OWNER).await?;
        let mut other_ws = client.websocket(OTHER).await?;
        let mut foreign_ws = client.websocket(foreign).await?;

        let started = client
            .api(
                "run",
                OWNER,
                Some(json!({
                    "task": "sentinel ws test",
                    "engine": "fake",
                    "mode": "background",
                    "max_turns": 1,
                    "max_turns_hard": 4
                })),
                200,
            )
            .await?;
        let run_id = started["run_id"].as_str().unwrap().to_owned();

        let mut saw_planned_type = false;
        let mut saw_say = false;
        let mut saw_executed = false;
        let mut saw_budget = false;
        let mut saw_done = false;
        timeout(Duration::from_secs(5), async {
            loop {
                let ev = read_event(&mut owner_ws).await?;
                assert!(!ev.to_string().contains("ws-type-sentinel"), "{ev}");
                match ev["event"].as_str() {
                    Some("command_planned") if ev["command"]["op"] == "type_ref" => {
                        assert_eq!(ev["command"]["text"], "‹16자›");
                        saw_planned_type = true;
                    }
                    Some("say") if ev["text"] == "ws-say-sentinel" => {
                        saw_say = true;
                    }
                    Some("command_executed") => {
                        saw_executed = true;
                    }
                    Some("budget_adjusted") => {
                        saw_budget = true;
                    }
                    Some("status_changed")
                        if ev["status"]["run_id"] == run_id && ev["status"]["state"] == "done" =>
                    {
                        saw_done = true;
                        break;
                    }
                    _ => {}
                }
            }
            Ok::<_, anyhow::Error>(())
        })
        .await??;
        assert!(saw_planned_type && saw_say && saw_executed && saw_budget && saw_done);

        let exhausted_run = client
            .api(
                "run",
                OWNER,
                Some(json!({
                    "task": "sentinel checkpoint",
                    "engine": "fake",
                    "mode": "background",
                    "max_turns": 1,
                    "max_turns_hard": 1
                })),
                200,
            )
            .await?;
        let exhausted_id = exhausted_run["run_id"].as_str().unwrap().to_owned();
        let mut saw_checkpoint = false;
        timeout(Duration::from_secs(5), async {
            loop {
                let ev = read_event(&mut owner_ws).await?;
                if ev["event"] == "checkpoint_saved" && ev["checkpoint"]["run_id"] == exhausted_id {
                    saw_checkpoint = true;
                }
                if ev["event"] == "status_changed"
                    && ev["status"]["run_id"] == exhausted_id
                    && ev["status"]["state"] == "stopped"
                {
                    break;
                }
            }
            Ok::<_, anyhow::Error>(())
        })
        .await??;
        assert!(saw_checkpoint);

        for sock in [&mut other_ws, &mut foreign_ws] {
            assert!(
                timeout(Duration::from_millis(200), read_event(sock))
                    .await
                    .is_err()
            );
        }
        fake.brain.stop()?;
        for sock in [&mut other_ws, &mut foreign_ws] {
            let ev = read_event(sock).await?;
            assert_eq!(
                ev["event"], "killed",
                "expected only killed fence, got {ev}"
            );
        }

        let pause_cli = FakeCli::new("receive; exec sleep 60")?;
        let alice = Principal {
            workspace_id: "workspace".into(),
            subject: "alice".into(),
            can_read: true,
            can_write: true,
            can_approve: true,
        };
        let ws_a = Principal {
            workspace_id: "workspace-a".into(),
            ..alice.clone()
        };
        let cp = |id: &str| RunCheckpoint {
            run_id: id.into(),
            task: "cap".into(),
            mode: InputMode::Background,
            engine: "demo".into(),
            model: None,
            target_app: None,
            turn: 1,
            allocated_turns: 4,
            hard_max_turns: 8,
            commands_executed: 1,
            tokens_used: 40,
            max_context_tokens: 24_000,
            confirmed_steps: vec![],
            notes: vec![],
            last_tree_hash: None,
            stop_reason: Some(StopReason::UserPaused),
            step_profile: sf_protocol::StepProfile::Gui,
            computer_id: None,
        };
        pause_cli
            .brain
            .save_checkpoint(ws_a.clone(), cp("ws-a-paused"));
        for i in 0..70 {
            let ws_b_owner = Principal {
                workspace_id: "workspace-b".into(),
                subject: format!("b-owner-{i}"),
                can_read: true,
                can_write: true,
                can_approve: true,
            };
            pause_cli
                .brain
                .save_checkpoint(ws_b_owner, cp(&format!("ws-b-paused-{i}")));
        }
        assert_eq!(
            pause_cli
                .brain
                .lookup_checkpoint(Some("ws-a-paused"), &ws_a)?
                .run_id,
            "ws-a-paused"
        );

        let demo_desktop = Arc::new(PrivateDesktop::default());
        let demo_brain = Arc::new(StarfallBrain::new(
            demo_desktop.clone(),
            BrainConfig::default(),
        ));
        let demo_policy = Arc::new(MultiWorkspaceAuthorizer {
            tokens: [
                ("owner", "workspace", "alice", true, true),
                ("other", "workspace", "bob", true, true),
                ("foreign", "workspace-other", "carol", true, true),
            ]
            .map(|(token, ws, subject, can_write, can_approve)| {
                (
                    token.to_string(),
                    Principal {
                        workspace_id: ws.into(),
                        subject: subject.into(),
                        can_read: true,
                        can_write,
                        can_approve,
                    },
                )
            })
            .into(),
        });
        let demo_state = Arc::new(RuntimeState::new(demo_brain.clone()));
        let demo_client = Client::start(mounted_router(demo_state.clone(), demo_policy));
        let mut demo_owner = demo_client.websocket(OWNER).await?;
        let mut demo_other = demo_client.websocket(OTHER).await?;
        let mut demo_foreign = demo_client.websocket(foreign).await?;

        demo_client
            .api(
                "run",
                OWNER,
                Some(json!({"task":"press cmd+q","mode":"background","engine":"demo"})),
                200,
            )
            .await?;
        let owner_confirm = socket_event(&mut demo_owner, "confirmation_required").await?;
        let other_confirm = socket_event(&mut demo_other, "confirmation_required").await?;
        assert_eq!(
            owner_confirm["confirmation_id"],
            other_confirm["confirmation_id"]
        );
        assert!(
            timeout(Duration::from_millis(200), read_event(&mut demo_foreign))
                .await
                .is_err()
        );
        send_confirmation(&mut demo_other, &other_confirm["confirmation_id"]).await?;
        assert_eq!(
            socket_event(&mut demo_other, "rejected").await?["reason"],
            "Permission denied"
        );
        demo_client
            .api("resume", OWNER, Some(json!({})), 409)
            .await?;
        demo_client.api("stop", OWNER, Some(json!({})), 200).await?;
        let _ = socket_event(&mut demo_owner, "killed").await?;
        loop {
            let ev = read_event(&mut demo_owner).await?;
            if ev["event"] == "status_changed" && ev["status"]["state"] == "stopped" {
                break;
            }
        }

        let releases_idle_before = demo_desktop.releases.load(Ordering::SeqCst);
        demo_client.api("stop", OTHER, Some(json!({})), 403).await?;
        assert_eq!(
            demo_desktop.releases.load(Ordering::SeqCst),
            releases_idle_before
        );
        demo_client.api("stop", OWNER, Some(json!({})), 200).await?;
        assert_eq!(
            demo_desktop.releases.load(Ordering::SeqCst),
            releases_idle_before
        );
        assert!(
            timeout(Duration::from_millis(150), read_event(&mut demo_owner))
                .await
                .is_err()
        );

        demo_state.shutdown().await?;
        for endpoint in ["run", "resume", "pause"] {
            demo_client
                .api(
                    endpoint,
                    OWNER,
                    Some(json!({"task":"after shutdown","engine":"demo"})),
                    503,
                )
                .await?;
        }
        Ok(())
    }

    #[tokio::test]
    async fn done_tombstones_never_evict_paused_owners_or_workspaces_and_preflight_start_matches_state()
    -> Result<()> {
        let (_, brain) = setup(5);
        let paused_cp = |id: &str| RunCheckpoint {
            run_id: id.into(),
            task: "paused".into(),
            mode: InputMode::Background,
            engine: "demo".into(),
            model: None,
            target_app: None,
            turn: 1,
            allocated_turns: 4,
            hard_max_turns: 8,
            commands_executed: 1,
            tokens_used: 50,
            max_context_tokens: 24_000,
            confirmed_steps: vec![],
            notes: vec![],
            last_tree_hash: None,
            stop_reason: Some(StopReason::UserPaused),
            step_profile: sf_protocol::StepProfile::Gui,
            computer_id: None,
        };
        let done_cp = |id: &str| RunCheckpoint {
            stop_reason: Some(StopReason::Completed),
            ..paused_cp(id)
        };
        for i in 0..64 {
            let owner = Principal {
                workspace_id: "workspace-full".into(),
                subject: format!("u-{i}"),
                can_read: true,
                can_write: true,
                can_approve: true,
            };
            brain.save_checkpoint(owner, paused_cp(&format!("pause-u-{i}")));
        }
        let eph_owner = Principal {
            workspace_id: "workspace-full".into(),
            subject: "ephemeral-done".into(),
            can_read: true,
            can_write: true,
            can_approve: true,
        };
        brain.mark_completed_lineage(eph_owner.clone(), None, done_cp("done-eph"));
        assert_eq!(
            brain.lookup_checkpoint(Some("done-eph"), &eph_owner),
            Err(crate::brain::CheckpointError::NotFound)
        );
        for i in 0..64 {
            let owner = Principal {
                workspace_id: "workspace-full".into(),
                subject: format!("u-{i}"),
                can_read: true,
                can_write: true,
                can_approve: true,
            };
            assert_eq!(
                brain
                    .lookup_checkpoint(Some(&format!("pause-u-{i}")), &owner)?
                    .run_id,
                format!("pause-u-{i}")
            );
        }

        let (_, brain_ws) = setup(5);
        for i in 0..64 {
            let ws_owner = Principal {
                workspace_id: format!("ws-{i}"),
                subject: "alice".into(),
                can_read: true,
                can_write: true,
                can_approve: true,
            };
            brain_ws.save_checkpoint(ws_owner, paused_cp(&format!("pause-ws-{i}")));
        }
        let overflow_ws = Principal {
            workspace_id: "ws-64".into(),
            subject: "alice".into(),
            can_read: true,
            can_write: true,
            can_approve: true,
        };
        brain_ws.mark_completed_lineage(overflow_ws.clone(), None, done_cp("done-ws-64"));
        assert_eq!(
            brain_ws.lookup_checkpoint(Some("done-ws-64"), &overflow_ws),
            Err(crate::brain::CheckpointError::NotFound)
        );
        for i in 0..64 {
            let ws_owner = Principal {
                workspace_id: format!("ws-{i}"),
                subject: "alice".into(),
                can_read: true,
                can_write: true,
                can_approve: true,
            };
            assert_eq!(
                brain_ws
                    .lookup_checkpoint(Some(&format!("pause-ws-{i}")), &ws_owner)?
                    .run_id,
                format!("pause-ws-{i}")
            );
        }

        let fake = FakeCli::new(
            r#"receive; while [ -s "$log" ]; do sleep 0.01; done; respond 'done \"k1-done\"'"#,
        )?;
        let state = Arc::new(RuntimeState::new(fake.brain.clone()));
        let alice = Principal {
            workspace_id: "workspace".into(),
            subject: "alice".into(),
            can_read: true,
            can_write: true,
            can_approve: true,
        };
        let bob = Principal {
            workspace_id: "workspace".into(),
            subject: "bob".into(),
            can_read: true,
            can_write: true,
            can_approve: true,
        };
        assert!(matches!(
            state.preflight_start(&alice, Some("k1")),
            crate::server::StartPreflight::Ready
        ));
        let r1 = state
            .start_run(
                alice.clone(),
                Some("k1"),
                crate::server::RunInput {
                    task: "preflight active".into(),
                    mode: Some(InputMode::Background),
                    engine: Some("fake".into()),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        fake.wait_for_turn(1).await?;
        assert!(matches!(
            state.preflight_start(&alice, Some("k1")),
            crate::server::StartPreflight::IdempotentReplay(ref st) if st.run_id == r1.run_id
        ));
        assert!(matches!(
            state.preflight_start(&alice, None),
            crate::server::StartPreflight::ActiveConflict
        ));
        assert!(matches!(
            state.preflight_start(&alice, Some("k2")),
            crate::server::StartPreflight::ActiveConflict
        ));
        assert!(matches!(
            state.preflight_start(&bob, Some("k1")),
            crate::server::StartPreflight::ActiveConflict
        ));

        fs::write(&fake.log, "")?;
        timeout(Duration::from_secs(3), async {
            while !state
                .latest_status()
                .is_some_and(|s| s.run_id == r1.run_id && s.state == RunState::Done)
            {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await?;
        assert!(matches!(
            state.preflight_start(&alice, Some("k1")),
            crate::server::StartPreflight::IdempotentReplay(ref st)
                if st.run_id == r1.run_id && st.state == RunState::Done
        ));
        assert!(matches!(
            state.preflight_start(&alice, Some("k2")),
            crate::server::StartPreflight::Ready
        ));
        assert!(matches!(
            state.preflight_start(&bob, Some("k1")),
            crate::server::StartPreflight::Ready
        ));

        state.shutdown().await?;
        assert!(matches!(
            state.preflight_start(&alice, Some("k1")),
            crate::server::StartPreflight::Closed
        ));
        assert!(matches!(
            state.preflight_start(&alice, None),
            crate::server::StartPreflight::Closed
        ));
        Ok(())
    }

    #[tokio::test]
    async fn tombstone_eviction_can_reclaim_mru_tombstone_only_owner_and_workspace() -> Result<()> {
        let (_, brain) = setup(5);
        let mk_cp = |id: &str, reason: StopReason| RunCheckpoint {
            run_id: id.into(),
            task: "p2a".into(),
            mode: InputMode::Background,
            engine: "demo".into(),
            model: None,
            target_app: None,
            turn: 1,
            allocated_turns: 4,
            hard_max_turns: 8,
            commands_executed: 1,
            tokens_used: 50,
            max_context_tokens: 24_000,
            confirmed_steps: vec![],
            notes: vec![],
            last_tree_hash: None,
            stop_reason: Some(reason),
            step_profile: sf_protocol::StepProfile::Gui,
            computer_id: None,
        };
        let mk_owner = |ws: &str, sub: &str| Principal {
            workspace_id: ws.into(),
            subject: sub.into(),
            can_read: true,
            can_write: true,
            can_approve: true,
        };

        for i in 0..63 {
            let owner = mk_owner("workspace-p2a", &format!("paused-{i}"));
            brain.save_checkpoint(owner, mk_cp(&format!("p-{i}"), StopReason::UserPaused));
        }
        let mru_tombstone_owner = mk_owner("workspace-p2a", "tombstone-mru");
        brain.save_checkpoint(
            mru_tombstone_owner.clone(),
            mk_cp("mru-done", StopReason::Completed),
        );
        assert_eq!(
            brain.lookup_checkpoint(Some("mru-done"), &mru_tombstone_owner),
            Err(crate::brain::CheckpointError::AlreadyCompleted)
        );

        let new_done_owner = mk_owner("workspace-p2a", "done-65");
        brain.save_checkpoint(
            new_done_owner.clone(),
            mk_cp("new-done", StopReason::Completed),
        );
        assert_eq!(
            brain.lookup_checkpoint(Some("new-done"), &new_done_owner),
            Err(crate::brain::CheckpointError::AlreadyCompleted)
        );
        for i in 0..63 {
            let owner = mk_owner("workspace-p2a", &format!("paused-{i}"));
            assert_eq!(
                brain
                    .lookup_checkpoint(Some(&format!("p-{i}")), &owner)?
                    .run_id,
                format!("p-{i}")
            );
        }

        let (_, brain_ws) = setup(5);
        for i in 0..63 {
            let owner = mk_owner(&format!("ws-paused-{i}"), "alice");
            brain_ws.save_checkpoint(owner, mk_cp(&format!("ws-p-{i}"), StopReason::UserPaused));
        }
        let mru_done_ws = mk_owner("ws-tombstone-mru", "alice");
        brain_ws.save_checkpoint(
            mru_done_ws.clone(),
            mk_cp("ws-mru-done", StopReason::Completed),
        );
        let overflow_ws = mk_owner("ws-done-65", "alice");
        brain_ws.save_checkpoint(
            overflow_ws.clone(),
            mk_cp("ws-new-done", StopReason::Completed),
        );
        assert_eq!(
            brain_ws.lookup_checkpoint(Some("ws-new-done"), &overflow_ws),
            Err(crate::brain::CheckpointError::AlreadyCompleted)
        );
        for i in 0..63 {
            let owner = mk_owner(&format!("ws-paused-{i}"), "alice");
            assert_eq!(
                brain_ws
                    .lookup_checkpoint(Some(&format!("ws-p-{i}")), &owner)?
                    .run_id,
                format!("ws-p-{i}")
            );
        }
        Ok(())
    }

    #[tokio::test]
    async fn mark_completed_lineage_skips_evicted_ancestor_without_evicting_resumable_owners()
    -> Result<()> {
        let (_, brain) = setup(5);
        let mk_cp = |id: &str, reason: StopReason| RunCheckpoint {
            run_id: id.into(),
            task: "p2b".into(),
            mode: InputMode::Background,
            engine: "demo".into(),
            model: None,
            target_app: None,
            turn: 1,
            allocated_turns: 4,
            hard_max_turns: 8,
            commands_executed: 1,
            tokens_used: 50,
            max_context_tokens: 24_000,
            confirmed_steps: vec![],
            notes: vec![],
            last_tree_hash: None,
            stop_reason: Some(reason),
            step_profile: sf_protocol::StepProfile::Gui,
            computer_id: None,
        };
        let mk_owner = |sub: &str| Principal {
            workspace_id: "workspace-p2b".into(),
            subject: sub.into(),
            can_read: true,
            can_write: true,
            can_approve: true,
        };

        let retry_owner = mk_owner("retry-owner");
        brain.save_checkpoint(
            retry_owner.clone(),
            mk_cp("retry-cp", StopReason::RetryLimitReached),
        );
        for i in 0..63 {
            brain.save_checkpoint(
                mk_owner(&format!("paused-{i}")),
                mk_cp(&format!("p-{i}"), StopReason::UserPaused),
            );
        }
        let evicted_ancestor = mk_owner("evicted-ancestor");
        let child_owner = mk_owner("paused-0");
        brain.mark_completed_lineage(
            child_owner.clone(),
            Some((evicted_ancestor.clone(), "missing-ancestor".into())),
            mk_cp("child-done", StopReason::Completed),
        );
        assert_eq!(
            brain.lookup_checkpoint(Some("child-done"), &child_owner),
            Err(crate::brain::CheckpointError::AlreadyCompleted)
        );
        assert_eq!(
            brain.lookup_checkpoint(Some("missing-ancestor"), &evicted_ancestor),
            Err(crate::brain::CheckpointError::NotFound)
        );
        assert_eq!(
            brain
                .lookup_checkpoint(Some("retry-cp"), &retry_owner)?
                .run_id,
            "retry-cp"
        );
        Ok(())
    }
}

mod next_wave {
    use super::*;
    use crate::{
        CompletionGate, DisplayLockTable, EvidenceBundle, ModelAssessor, PartialReplanTracker,
        PostCondition, assess_deterministic, classify_step_profile, format_suffix_replan_prompt,
        profile_tool_prompt, requires_display_lock,
    };
    use std::time::Instant;
    use tokio::sync::Barrier;

    struct CountingAssessor {
        calls: AtomicUsize,
        pass: bool,
    }

    impl ModelAssessor for CountingAssessor {
        fn evaluate(
            &self,
            binding: &RoleBinding,
            _task: &str,
            _ev: &EvidenceBundle,
        ) -> Result<AssessmentVerdict> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            Ok(AssessmentVerdict {
                passed: self.pass,
                tier: AssessmentTier::ModelAssessor,
                reason: format!("judged by {}", binding.engine_id),
                evidence: Vec::new(),
            })
        }
    }

    fn assessor_binding() -> RoleBinding {
        RoleBinding {
            role: StarfallRole::Assessor,
            engine_id: "codex".into(),
            model_hint: None,
            effort_hint: None,
            tier: RoleTier::Fast,
            session_isolated: true,
        }
    }

    #[test]
    fn step_profiles_classify_deterministically_and_scope_tools() {
        for (text, expected) in [
            (
                "Open https://example.com and read the title",
                StepProfile::Browser,
            ),
            ("switch to the second tab", StepProfile::Browser),
            ("브라우저에서 검색", StepProfile::Browser),
            ("웹 페이지 확인", StepProfile::Browser),
            ("cargo test the workspace", StepProfile::Gui),
            ("git status then commit", StepProfile::Gui),
            ("run it in the Terminal", StepProfile::Gui),
            ("파일 정리", StepProfile::Gui),
            ("빌드 후 테스트", StepProfile::Gui),
            (
                "Reply to the unread emails from Alice in Mail",
                StepProfile::Gui,
            ),
            ("Format the table with random domain data", StepProfile::Gui),
            ("open HTTP://example.com", StepProfile::Browser),
            ("see (https://example.com)", StepProfile::Browser),
            ("browser에서 확인", StepProfile::Browser),
            ("Find Jev in Directory", StepProfile::Gui),
            ("Click the Save button", StepProfile::Gui),
        ] {
            assert_eq!(classify_step_profile(text, None), expected, "{text}");
        }
        assert_eq!(
            classify_step_profile("cargo build", Some(StepProfile::Gui)),
            StepProfile::Gui
        );
        assert_eq!(
            classify_step_profile("Click Save", Some(StepProfile::Shell)),
            StepProfile::Shell
        );
        assert!(requires_display_lock(StepProfile::Gui));
        assert!(!requires_display_lock(StepProfile::Browser));
        assert!(!requires_display_lock(StepProfile::Shell));
        let (gui, browser, shell) = (
            profile_tool_prompt(StepProfile::Gui),
            profile_tool_prompt(StepProfile::Browser),
            profile_tool_prompt(StepProfile::Shell),
        );
        assert!(gui.contains("@eN") && gui.contains("press"));
        assert!(browser.contains("open") && browser.contains("fill"));
        assert!(shell.contains("run \"command\""));
        for narrow in [browser, shell] {
            assert!(
                !narrow.contains("@eN") && !narrow.contains("press"),
                "{narrow}"
            );
        }
        assert!(!shell.contains("open") && !browser.contains("run "));
    }

    #[test]
    fn deterministic_tier_decides_without_model_and_gate_rejects_bare_done() {
        let changed = EvidenceBundle {
            before_hash: "a".into(),
            after_hash: "b".into(),
            tree_text: "Saved report.txt".into(),
            exit_code: Some(0),
            receipt_summary: Some("wrote report.txt".into()),
            model_summary: "done".into(),
            ..Default::default()
        };
        let strict = PostCondition {
            expected_tree_hash_change: true,
            expected_text_contains: Some("Saved".into()),
            expected_exit_zero: Some(true),
            expected_file_receipt: Some("report.txt".into()),
        };
        let pass = assess_deterministic(&strict, &changed).unwrap();
        assert!(pass.passed);
        assert_eq!(pass.tier, AssessmentTier::Deterministic);
        assert_eq!(pass.evidence.len(), 4);

        let failed_exit = EvidenceBundle {
            exit_code: Some(2),
            ..changed.clone()
        };
        let fail = assess_deterministic(&strict, &failed_exit).unwrap();
        assert!(!fail.passed && fail.tier == AssessmentTier::Deterministic);
        assert!(
            !assess_deterministic(&PostCondition::default(), &failed_exit)
                .unwrap()
                .passed
        );
        assert!(
            assess_deterministic(&PostCondition::default(), &changed)
                .unwrap()
                .passed
        );

        let hash_only = PostCondition {
            expected_tree_hash_change: true,
            ..Default::default()
        };
        let stale = EvidenceBundle {
            before_hash: "a".into(),
            after_hash: "a".into(),
            model_summary: "I finished everything".into(),
            ..Default::default()
        };
        assert!(!assess_deterministic(&hash_only, &stale).unwrap().passed);
        let dirty = EvidenceBundle {
            dirty_changed: true,
            ..stale.clone()
        };
        assert!(assess_deterministic(&hash_only, &dirty).unwrap().passed);
        let missing_receipt = PostCondition {
            expected_file_receipt: Some("report.txt".into()),
            ..Default::default()
        };
        assert!(
            !assess_deterministic(&missing_receipt, &stale)
                .unwrap()
                .passed
        );
        assert!(assess_deterministic(&PostCondition::default(), &stale).is_none());

        let bare = CompletionGate::default().assess(None, "task", &stale);
        assert!(!bare.passed, "{bare:?}");

        let binding = assessor_binding();
        for pass in [true, false] {
            let judge = Arc::new(CountingAssessor {
                calls: AtomicUsize::new(0),
                pass,
            });
            let gate = CompletionGate::default().with_assessor(judge.clone());
            let decisive = gate.assess(Some(&binding), "task", &changed);
            assert!(decisive.passed && decisive.tier == AssessmentTier::Deterministic);
            assert_eq!(judge.calls.load(Ordering::SeqCst), 0);
            let ambiguous = gate.assess(Some(&binding), "task", &stale);
            assert_eq!(ambiguous.passed, pass);
            assert_eq!(ambiguous.tier, AssessmentTier::ModelAssessor);
            assert_eq!(judge.calls.load(Ordering::SeqCst), 1);
            assert!(!gate.assess(None, "task", &stale).passed);
            assert_eq!(judge.calls.load(Ordering::SeqCst), 1);
        }
        let strict_gate =
            CompletionGate::new(hash_only).with_assessor(Arc::new(CountingAssessor {
                calls: AtomicUsize::new(0),
                pass: true,
            }));
        assert!(!strict_gate.assess(Some(&binding), "task", &stale).passed);
    }

    #[test]
    fn partial_replan_locks_verified_prefix_and_requests_suffix_only() {
        let mut tracker = PartialReplanTracker::new(1);
        tracker.record_verified("open settings");
        tracker.record_verified("click network");
        assert!(tracker.can_replan());
        let state = tracker.fail("toggle not found");
        assert_eq!(state.verified_prefix, ["open settings", "click network"]);
        assert_eq!(state.failed_step_index, 3);
        assert_eq!(state.failure_reason, "toggle not found");
        assert!(!tracker.can_replan());
        assert!(tracker.is_verified("open settings") && !tracker.is_verified("toggle wifi"));
        let prompt = format_suffix_replan_prompt(&state, "Turn on wifi");
        assert!(prompt.contains("Step 3 failed: toggle not found"));
        assert!(prompt.contains("Steps 1..2 are verified and completed. Do not repeat them"));
        assert!(prompt.contains("1. open settings\n2. click network\n"));
        assert!(prompt.contains("Replan ONLY the remaining suffix starting at step 3"));
        assert!(prompt.ends_with("Original task: Turn on wifi"));
        let first = PartialReplanTracker::new(2).fail("nothing ran");
        assert_eq!(first.failed_step_index, 1);
        assert!(format_suffix_replan_prompt(&first, "t").contains("No steps are verified yet"));
    }

    async fn locked_step(
        table: DisplayLockTable,
        profile: StepProfile,
        computer: &'static str,
        display: u32,
        barrier: Arc<Barrier>,
    ) -> Vec<(String, u32)> {
        let _guard = if requires_display_lock(profile) {
            Some(table.acquire_gui(computer, display).await)
        } else {
            None
        };
        barrier.wait().await;
        let holders = table.active_holders();
        barrier.wait().await;
        holders
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn gui_steps_on_same_display_strictly_serialize() -> Result<()> {
        let table = DisplayLockTable::new();
        let inside = Arc::new(AtomicUsize::new(0));
        let peak = Arc::new(AtomicUsize::new(0));
        let origin = Instant::now();
        let mut handles = Vec::new();
        for _ in 0..8 {
            let (table, inside, peak) = (table.clone(), inside.clone(), peak.clone());
            handles.push(tokio::spawn(async move {
                let guard = table.acquire_gui("mac-a", 1).await;
                let entered = origin.elapsed();
                peak.fetch_max(inside.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
                assert_eq!(guard.key(), ("mac-a", 1));
                assert_eq!(table.active_holders(), [("mac-a".to_owned(), 1)]);
                tokio::time::sleep(Duration::from_millis(10)).await;
                inside.fetch_sub(1, Ordering::SeqCst);
                let left = origin.elapsed();
                drop(guard);
                (entered, left)
            }));
        }
        let mut spans = Vec::new();
        for handle in handles {
            spans.push(handle.await?);
        }
        spans.sort();
        assert_eq!(peak.load(Ordering::SeqCst), 1);
        assert!(
            spans.windows(2).all(|pair| pair[0].1 <= pair[1].0),
            "{spans:?}"
        );
        assert!(table.active_holders().is_empty());

        let barrier = Arc::new(Barrier::new(2));
        let pair = async {
            tokio::join!(
                locked_step(table.clone(), StepProfile::Gui, "mac-a", 1, barrier.clone()),
                locked_step(table.clone(), StepProfile::Gui, "mac-a", 1, barrier.clone()),
            )
        };
        assert!(timeout(Duration::from_millis(200), pair).await.is_err());
        Ok(())
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn different_computers_and_non_gui_profiles_overlap() -> Result<()> {
        let table = DisplayLockTable::new();
        let spawn_pair = |a: (StepProfile, &'static str, u32),
                          b: (StepProfile, &'static str, u32)| {
            let barrier = Arc::new(Barrier::new(2));
            let first = tokio::spawn(locked_step(table.clone(), a.0, a.1, a.2, barrier.clone()));
            let second = tokio::spawn(locked_step(table.clone(), b.0, b.1, b.2, barrier));
            async move {
                timeout(Duration::from_secs(2), async {
                    anyhow::Ok((first.await?, second.await?))
                })
                .await?
            }
        };
        let both = vec![("mac-a".to_owned(), 0), ("mac-b".to_owned(), 0)];
        let (a, b) = spawn_pair(
            (StepProfile::Gui, "mac-a", 0),
            (StepProfile::Gui, "mac-b", 0),
        )
        .await?;
        assert_eq!((a, b), (both.clone(), both));
        let displays = vec![("mac-a".to_owned(), 0), ("mac-a".to_owned(), 1)];
        let (a, b) = spawn_pair(
            (StepProfile::Gui, "mac-a", 0),
            (StepProfile::Gui, "mac-a", 1),
        )
        .await?;
        assert_eq!((a, b), (displays.clone(), displays));
        let only_gui = vec![("mac-a".to_owned(), 0)];
        for other in [StepProfile::Shell, StepProfile::Browser] {
            let (a, b) = spawn_pair((StepProfile::Gui, "mac-a", 0), (other, "mac-a", 0)).await?;
            assert_eq!((a, b), (only_gui.clone(), only_gui.clone()));
        }
        let (a, b) = spawn_pair(
            (StepProfile::Shell, "mac-a", 0),
            (StepProfile::Browser, "mac-a", 0),
        )
        .await?;
        assert!(a.is_empty() && b.is_empty());
        assert!(table.active_holders().is_empty());
        Ok(())
    }

    #[cfg(unix)]
    mod gated {
        use super::*;
        use crate::{
            BrowserAction, BrowserExecutor, MockBrowserExecutor, MockShellExecutor,
            SessionModelAssessor, ShellExecutor, StepReceipt,
        };
        use sf_engine::RoleResolver;
        use std::{fs, path::PathBuf, sync::Mutex};

        const ASSESSED: &str = r#"while :; do receive; case "$frame" in *"completion assessor"*) respond "$VERDICT";; *) respond 'done \"finished\"';; esac; done"#;

        struct Cli {
            log: PathBuf,
            registry: EngineRegistry,
            id: String,
        }

        impl Drop for Cli {
            fn drop(&mut self) {
                let _ = fs::remove_file(&self.log);
            }
        }

        impl Cli {
            fn new(id: &str, script: &str) -> Result<Self> {
                let log = std::env::temp_dir().join(format!("sf-gated-{}", new_id()));
                fs::File::create_new(&log)?;
                let builtins = EngineRegistry::builtin();
                let mut manifest = builtins.get("claude-code").unwrap().clone();
                manifest.id = id.into();
                manifest.auth_hints.clear();
                manifest.supports_image = true;
                manifest.binary = "/bin/sh".into();
                let preamble = r#"
set -eu
log=$1
printf '%s\n' "$$" >> "$log"
receive() {
    IFS= read -r frame || exit 0
    printf 'turn\n' >> "$log"
}
respond() {
    printf '{"type":"result","result":"%s"}\n' "$1"
}
"#;
                manifest.args = vec![
                    "-c".into(),
                    format!("{preamble}\n{script}"),
                    id.into(),
                    log.to_string_lossy().into_owned(),
                ];
                let registry = EngineRegistry::from_manifests(vec![
                    manifest,
                    builtins.get("demo").unwrap().clone(),
                ]);
                Ok(Self {
                    log,
                    registry,
                    id: id.into(),
                })
            }

            fn brain(&self) -> StarfallBrain {
                StarfallBrain::with_registry(
                    Arc::new(MockOsBackend::new()),
                    BrainConfig::default(),
                    self.registry.clone(),
                )
            }

            fn request(&self, text: &str) -> TaskRunRequest {
                let mut req = task(text, InputMode::Background);
                req.engine = Some(self.id.clone());
                req
            }

            fn counts(&self) -> Result<(usize, usize)> {
                let log = fs::read_to_string(&self.log)?;
                let turns = log.lines().filter(|line| *line == "turn").count();
                Ok((log.lines().count() - turns, turns))
            }
        }

        fn shell_request(cli: &Cli, text: &str) -> TaskRunRequest {
            TaskRunRequest {
                step_profile: Some(StepProfile::Shell),
                ..cli.request(text)
            }
        }

        async fn run(brain: &StarfallBrain, req: TaskRunRequest) -> Result<TaskRunStatus> {
            timeout(Duration::from_secs(10), brain.run_task(req, None)).await?
        }

        fn assessed(verdict: &str) -> String {
            ASSESSED.replace("$VERDICT", verdict)
        }

        #[tokio::test]
        async fn single_oauth_engine_resolves_every_role_and_completes_gated_run() -> Result<()> {
            for id in ["claude-code", "codex", "gemini", "aether"] {
                let cli = Cli::new(id, &assessed("PASS evidence matches"))?;
                let statuses = cli.registry.discover_all();
                assert!(
                    cli.registry
                        .iter()
                        .all(|m| m.transport != EngineTransport::DirectHttp),
                    "{id}"
                );
                let ready: Vec<&str> = RoleResolver::ready_oauth(&statuses)
                    .iter()
                    .map(|status| status.id.as_str())
                    .collect();
                assert_eq!(ready, [id]);
                let gate = CompletionGate::default()
                    .with_assessor(Arc::new(SessionModelAssessor::new(cli.registry.clone())));
                let brain = cli.brain().with_completion_gate(gate);
                let plan = brain.role_plan().unwrap();
                assert!(plan.single_oauth, "{id}");
                assert_eq!(plan.ready_oauth_engines, [id]);
                for role in [
                    StarfallRole::ContextKeeper,
                    StarfallRole::Executor,
                    StarfallRole::VisionParser,
                    StarfallRole::Assessor,
                ] {
                    let binding = plan.for_role(role);
                    assert_eq!((binding.role, binding.engine_id.as_str()), (role, id));
                }
                assert!(plan.assessor.session_isolated && plan.vision_parser.session_isolated);
                let status = run(&brain, cli.request("Search Directory")).await?;
                assert_eq!(status.state, RunState::Done, "{id}: {status:?}");
                assert_eq!(status.stop_reason, Some(StopReason::Completed));
                assert_eq!(status.engine, id);
                assert_eq!(cli.counts()?, (2, 2), "{id}");
                assert!(brain.display_locks().active_holders().is_empty());
            }
            Ok(())
        }

        #[tokio::test]
        async fn unilateral_done_is_rejected_without_evidence_or_assessor_approval() -> Result<()> {
            let cli = Cli::new("codex", &assessed("FAIL screen is unchanged"))?;
            let rejecting = CompletionGate::default()
                .with_assessor(Arc::new(SessionModelAssessor::new(cli.registry.clone())))
                .with_max_replans(0);
            let status = run(
                &cli.brain().with_completion_gate(rejecting),
                cli.request("Search Directory"),
            )
            .await?;
            assert_eq!(status.state, RunState::Failed, "{status:?}");
            assert_eq!(status.stop_reason, Some(StopReason::ActionFailed));
            let error = status.error.unwrap_or_default();
            assert!(error.contains("Completion rejected"), "{error}");
            assert!(error.contains("screen is unchanged"), "{error}");
            assert_eq!(cli.counts()?, (2, 2));

            let cli = Cli::new("codex", &assessed("PASS never consulted"))?;
            let unassessed = CompletionGate::default().with_max_replans(0);
            let status = run(
                &cli.brain().with_completion_gate(unassessed),
                cli.request("Search Directory"),
            )
            .await?;
            assert_eq!(status.state, RunState::Failed, "{status:?}");
            assert!(
                status
                    .error
                    .unwrap_or_default()
                    .contains("Completion rejected")
            );
            assert_eq!(cli.counts()?, (1, 1));

            let cli = Cli::new("codex", &assessed("PASS never consulted"))?;
            let ungated = run(&cli.brain(), cli.request("Search Directory")).await?;
            assert_eq!(ungated.state, RunState::Done, "{ungated:?}");

            let cli = Cli::new(
                "codex",
                r#"receive; respond 'done \"all tests pass\"'; receive; respond 'done \"really\"'"#,
            )?;
            let shell = Arc::new(MockShellExecutor::default());
            let brain = cli
                .brain()
                .with_shell_executor(shell.clone())
                .with_completion_gate(CompletionGate::default().with_max_replans(1));
            let status = run(&brain, shell_request(&cli, "cargo test the workspace")).await?;
            assert_eq!(status.state, RunState::Failed, "{status:?}");
            assert!(
                status
                    .error
                    .unwrap_or_default()
                    .contains("Completion rejected")
            );
            assert!(shell.calls().is_empty());
            assert_eq!(cli.counts()?, (1, 2));
            Ok(())
        }

        #[tokio::test]
        async fn failed_step_replans_suffix_without_replaying_verified_prefix() -> Result<()> {
            let cli = Cli::new(
                "claude-code",
                r#"receive
respond 'run \"cargo build\"\nrun \"cargo test\"\ndone \"ok\"'
receive
case "$frame" in
*"Partial Replan"*"Do not repeat"*"cargo build"*"Replan ONLY the remaining suffix starting at step 2"*)
    respond 'run \"cargo build\"\nrun \"cargo test --fixed\"\ndone \"suffix ok\"';;
*) respond 'done \"lost banner\"';;
esac"#,
            )?;
            let shell = Arc::new(MockShellExecutor::new([
                StepReceipt::success("built"),
                StepReceipt::failure(101, "test failed"),
                StepReceipt::success("tests pass").with_receipt("report.txt"),
            ]));
            let gate = CompletionGate::new(PostCondition {
                expected_exit_zero: Some(true),
                expected_file_receipt: Some("report.txt".into()),
                expected_text_contains: Some("tests pass".into()),
                ..Default::default()
            });
            let brain = cli
                .brain()
                .with_shell_executor(shell.clone())
                .with_completion_gate(gate);
            let status = run(&brain, shell_request(&cli, "cargo test the workspace")).await?;
            assert_eq!(status.state, RunState::Done, "{status:?}");
            assert_eq!(status.summary, "suffix ok");
            assert_eq!(
                shell.calls(),
                ["cargo build", "cargo test", "cargo test --fixed"]
            );
            assert_eq!(status.commands_executed, 2);
            assert_eq!(cli.counts()?, (1, 2));
            Ok(())
        }

        #[tokio::test]
        async fn assessor_rejection_replans_suffix_then_passes() -> Result<()> {
            let cli = Cli::new(
                "gemini",
                r#"receive
respond 'open \"https://example.com\"\ndone \"continued\"'
receive
case "$frame" in
*"Partial Replan"*"Completion rejected"*"Do not repeat"*)
    respond 'open \"https://example.com\"\nclick \".continue\"\ndone \"continued\"';;
*) respond 'done \"lost banner\"';;
esac"#,
            )?;
            let browser = Arc::new(MockBrowserExecutor::new([
                StepReceipt::success("form"),
                StepReceipt::success("Thanks for continuing"),
            ]));
            let gate = CompletionGate::new(PostCondition {
                expected_text_contains: Some("Thanks".into()),
                ..Default::default()
            });
            let brain = cli
                .brain()
                .with_browser_executor(browser.clone())
                .with_completion_gate(gate);
            let status = run(&brain, cli.request("Open https://example.com and continue")).await?;
            assert_eq!(status.state, RunState::Done, "{status:?}");
            assert_eq!(
                browser.calls(),
                [
                    BrowserAction::Open {
                        url: "https://example.com".into()
                    },
                    BrowserAction::Click {
                        selector: ".continue".into()
                    },
                ]
            );
            Ok(())
        }

        #[tokio::test]
        async fn browser_click_triggers_risk_confirmation_and_surface_policy_blocks_own_url()
        -> Result<()> {
            struct DenyOwnUrl;
            impl crate::SurfacePolicy for DenyOwnUrl {
                fn check_app(&self, _app_or_bundle: &str) -> crate::SurfaceVerdict {
                    crate::SurfaceVerdict::Allow
                }
                fn check_url(&self, url: &str) -> crate::SurfaceVerdict {
                    if url.contains("127.0.0.1:4207") {
                        crate::SurfaceVerdict::deny("own_page", "host page blocked")
                    } else {
                        crate::SurfaceVerdict::Allow
                    }
                }
            }

            let cli = Cli::new(
                "gemini",
                r#"receive
respond 'click \"Delete Account\"\ndone \"deleted\"'"#,
            )?;
            let browser = Arc::new(MockBrowserExecutor::default());
            let brain = cli
                .brain()
                .with_browser_executor(browser.clone())
                .with_surface_policy(Arc::new(DenyOwnUrl));
            let mut events = brain.subscribe();
            let status = run(
                &brain,
                TaskRunRequest {
                    step_profile: Some(StepProfile::Browser),
                    ..cli.request("Inspect account settings on browser")
                },
            )
            .await?;
            assert_eq!(status.state, RunState::Stopped);
            assert_eq!(status.stop_reason, Some(StopReason::ConfirmationDeclined));
            assert!(browser.calls().is_empty());
            let mut saw_delete_effect = false;
            while let Ok(ev) = events.try_recv() {
                if let SessionEvent::SafetyChecked { verdict, .. } = ev
                    && verdict.effect_class == Some(EffectClass::Delete)
                {
                    saw_delete_effect = true;
                }
            }
            assert!(saw_delete_effect);

            let direct_cli = Cli::new(
                "gemini",
                r#"receive
respond 'click \"Delete Account\"\ndone \"deleted\"'"#,
            )?;
            let direct_browser = Arc::new(MockBrowserExecutor::default());
            let direct_brain = direct_cli
                .brain()
                .with_browser_executor(direct_browser.clone())
                .with_surface_policy(Arc::new(DenyOwnUrl));
            let direct_status = run(
                &direct_brain,
                TaskRunRequest {
                    step_profile: Some(StepProfile::Browser),
                    ..direct_cli.request("Delete Account on browser")
                },
            )
            .await?;
            assert_eq!(direct_status.state, RunState::Done);
            assert_eq!(direct_browser.calls().len(), 1);

            let own_cli = Cli::new(
                "gemini",
                r#"receive
respond 'open \"http://127.0.0.1:4207/v1/cards\"\ndone \"opened\"'"#,
            )?;
            let own_browser = Arc::new(MockBrowserExecutor::default());
            let own_brain = own_cli
                .brain()
                .with_browser_executor(own_browser.clone())
                .with_surface_policy(Arc::new(DenyOwnUrl));
            let blocked = run(
                &own_brain,
                TaskRunRequest {
                    step_profile: Some(StepProfile::Browser),
                    ..own_cli.request("Open http://127.0.0.1:4207/v1/cards")
                },
            )
            .await?;
            assert_eq!(blocked.state, RunState::Failed);
            assert_eq!(blocked.stop_reason, Some(StopReason::SafetyDenied));
            assert!(own_browser.calls().is_empty());
            Ok(())
        }

        #[tokio::test]
        async fn fill_secret_fails_closed_by_default_and_never_leaks_or_caches_when_wired()
        -> Result<()> {
            struct CanaryFiller {
                secret: &'static str,
                filled: std::sync::Mutex<Vec<String>>,
            }
            impl crate::SecretFiller for CanaryFiller {
                fn fill(&self, req: &FillRequest) -> std::result::Result<FillReceipt, FillRefusal> {
                    if req.origin != "claude.ai" {
                        return Err(FillRefusal::OriginMismatch {
                            expected: "claude.ai".into(),
                            actual: req.origin.clone(),
                        });
                    }
                    self.filled.lock().unwrap().push(format!(
                        "{}:{}:{}",
                        req.target,
                        req.slot.as_str(),
                        self.secret
                    ));
                    Ok(FillReceipt {
                        slot: req.slot,
                        origin: req.origin.clone(),
                        via: "vault".into(),
                    })
                }
            }

            let backend = Arc::new(MockOsBackend::new());
            let default_brain = StarfallBrain::new(backend.clone(), BrainConfig::default());
            let denied = default_brain
                .act(
                    ActionCommand::FillSecret {
                        target: "@e3".into(),
                        slot: SecretSlot::Password,
                        origin: "claude.ai".into(),
                    },
                    InputMode::Background,
                    Some("Directory".into()),
                    None,
                )
                .await?;
            assert_eq!(denied.state, RunState::Failed);

            let canary = "CANARY_SECRET_991188";
            let filler = Arc::new(CanaryFiller {
                secret: canary,
                filled: std::sync::Mutex::default(),
            });
            let receipts = Arc::new(MemoryReceiptSink::new());
            let skills = crate::SkillCache::new();
            let memo = crate::MemoStore::new();
            let brain = StarfallBrain::new(backend, BrainConfig::default())
                .with_secret_filler(filler.clone())
                .with_receipt_sink(receipts.clone())
                .with_skill_cache(skills.clone())
                .with_memo_store(memo.clone());
            let mut events = brain.subscribe();
            let ok = brain
                .act(
                    ActionCommand::FillSecret {
                        target: "@e3".into(),
                        slot: SecretSlot::Password,
                        origin: "claude.ai".into(),
                    },
                    InputMode::Background,
                    Some("Directory".into()),
                    None,
                )
                .await?;
            assert_eq!(ok.state, RunState::Done);
            assert_eq!(filler.filled.lock().unwrap().len(), 1);
            assert_eq!(skills.skill_count(), 0);
            assert!(memo.is_empty());
            assert!(!format!("{ok:?}").contains(canary));
            for receipt in receipts.receipts() {
                assert!(!format!("{receipt:?}").contains(canary));
            }
            while let Ok(ev) = events.try_recv() {
                assert!(!format!("{ev:?}").contains(canary));
            }
            Ok(())
        }

        #[tokio::test]
        async fn persistent_latch_blocks_retries_until_explicit_handback() -> Result<()> {
            use crate::LatchStore;
            let latch = Arc::new(crate::MemoryLatchStore::new());
            latch.pause("bot-a", "latch01", 100)?;
            let brain = StarfallBrain::new(Arc::new(MockOsBackend::new()), BrainConfig::default())
                .with_latch_store(latch.clone(), "bot-a");
            let err = brain
                .run_task(task("search alpha", InputMode::Drive), None)
                .await
                .unwrap_err();
            assert!(err.to_string().contains("human_takeover_paused"), "{err}");
            latch.clear("bot-a")?;
            let ok = brain
                .run_task(task("search alpha", InputMode::Background), None)
                .await?;
            assert_eq!(ok.state, RunState::Done);
            Ok(())
        }

        #[tokio::test]
        async fn shell_profile_keeps_destructive_command_deny() -> Result<()> {
            let cli = Cli::new(
                "codex",
                r#"receive; respond 'run \"csrutil disable\"\ndone \"off\"'"#,
            )?;
            let shell = Arc::new(MockShellExecutor::default());
            let brain = cli.brain().with_shell_executor(shell.clone());
            let status = run(&brain, shell_request(&cli, "cargo clean the workspace")).await?;
            assert_eq!(status.state, RunState::Failed, "{status:?}");
            assert_eq!(status.stop_reason, Some(StopReason::SafetyDenied));
            assert!(shell.calls().is_empty());
            Ok(())
        }

        struct WatchingExecutor {
            table: DisplayLockTable,
            seen: Mutex<Vec<Vec<(String, u32)>>>,
        }

        impl WatchingExecutor {
            fn observe(&self, output: &str) -> Result<StepReceipt> {
                self.seen.lock().unwrap().push(self.table.active_holders());
                Ok(StepReceipt::success(output))
            }
        }

        impl ShellExecutor for WatchingExecutor {
            fn run(
                &self,
                command: &str,
                _cancel: &std::sync::atomic::AtomicBool,
            ) -> Result<StepReceipt> {
                self.observe(command)
            }
        }

        impl BrowserExecutor for WatchingExecutor {
            fn perform(&self, action: &BrowserAction) -> Result<StepReceipt> {
                self.observe(&format!("{action:?}"))
            }
        }

        #[tokio::test]
        async fn web_and_file_tasks_skip_the_display_lock_while_gui_waits_for_it() -> Result<()> {
            let table = DisplayLockTable::new();
            let held = table.acquire_gui("mac-a", 3).await;
            let holder = vec![("mac-a".to_owned(), 3)];
            for (text, reply, profile) in [
                (
                    "git status of the repo",
                    r#"run \"git status\"\ndone \"clean\""#,
                    StepProfile::Shell,
                ),
                (
                    "Open https://example.com",
                    r#"open \"https://example.com\"\ndone \"opened\""#,
                    StepProfile::Browser,
                ),
            ] {
                let cli = Cli::new("claude-code", &format!("receive; respond '{reply}'"))?;
                let watcher = Arc::new(WatchingExecutor {
                    table: table.clone(),
                    seen: Mutex::default(),
                });
                let brain = cli
                    .brain()
                    .with_display_locks(table.clone())
                    .with_display("mac-a", 3)
                    .with_shell_executor(watcher.clone())
                    .with_browser_executor(watcher.clone());
                let mut req = cli.request(text);
                req.step_profile = (profile == StepProfile::Shell).then_some(profile);
                assert_eq!(brain.step_profile(&req)?, profile);
                let status = run(&brain, req).await?;
                assert_eq!(status.state, RunState::Done, "{status:?}");
                assert_eq!(*watcher.seen.lock().unwrap(), std::slice::from_ref(&holder));
            }

            let brain = Arc::new(
                StarfallBrain::new(Arc::new(MockOsBackend::new()), BrainConfig::default())
                    .with_display_locks(table.clone())
                    .with_display("mac-a", 3),
            );
            let req = task("Find Jev in Directory", InputMode::DryRun);
            assert_eq!(brain.step_profile(&req)?, StepProfile::Gui);
            let gui = tokio::spawn({
                let brain = brain.clone();
                async move { brain.run_task(req, None).await }
            });
            tokio::time::sleep(Duration::from_millis(150)).await;
            assert!(!gui.is_finished());
            assert_eq!(table.active_holders(), holder);
            drop(held);
            let status = timeout(Duration::from_secs(10), gui).await???;
            assert_eq!(status.state, RunState::Done, "{status:?}");
            assert!(table.active_holders().is_empty());

            let mut other = task("Find Jev in Directory", InputMode::DryRun);
            other.computer_id = Some("mac-b".into());
            let held = table.acquire_gui("mac-a", 3).await;
            let status = timeout(Duration::from_secs(10), brain.run_task(other, None)).await??;
            assert_eq!(status.state, RunState::Done, "{status:?}");
            drop(held);
            Ok(())
        }

        #[tokio::test]
        async fn action_failure_and_stale_ref_feed_back_and_recover() -> Result<()> {
            let cli = Cli::new(
                "claude-code",
                r#"receive
respond 'click @e99'
receive
case "$frame" in
*"FAILED: click @e99"*)
    respond 'click @e1';;
*) respond 'fail \"missing stale feedback\"';;
esac
receive
case "$frame" in
*"FAILED: click @e1"*"occluded"*)
    respond 'open_app \"Calculator\"';;
*) respond 'fail \"missing occluded feedback\"';;
esac
receive
case "$frame" in
*"OK: open_app"*)
    respond 'done \"recovered cleanly\"';;
*) respond 'fail \"missing open_app ok\"';;
esac"#,
            )?;
            let backend = Arc::new(MockOsBackend::new());
            backend.set_occluder(true);
            let brain =
                StarfallBrain::with_registry(backend, BrainConfig::default(), cli.registry.clone());
            let mut req = cli.request("Open Calculator and finish");
            req.mode = InputMode::Drive;
            let status = run(&brain, req).await?;
            assert_eq!(status.state, RunState::Done, "{status:?}");
            assert_eq!(status.summary, "recovered cleanly");
            assert_eq!(cli.counts()?, (1, 4));
            Ok(())
        }

        #[tokio::test]
        async fn fail_command_marks_run_failed_not_done() -> Result<()> {
            let cli = Cli::new("codex", r#"receive; respond 'fail \"app missing\"'"#)?;
            let status = run(&cli.brain(), cli.request("Open MissingApp")).await?;
            assert_eq!(status.state, RunState::Failed, "{status:?}");
            assert_eq!(status.stop_reason, Some(StopReason::ActionFailed));
            assert_eq!(status.error.as_deref(), Some("app missing"));
            Ok(())
        }

        struct ShiftingBackend {
            inner: MockOsBackend,
            launched: std::sync::atomic::AtomicBool,
            pid: std::sync::atomic::AtomicU32,
        }

        impl ShiftingBackend {
            fn new() -> Self {
                Self {
                    inner: MockOsBackend::new(),
                    launched: std::sync::atomic::AtomicBool::new(false),
                    pid: std::sync::atomic::AtomicU32::new(100),
                }
            }
        }

        impl OsBackend for ShiftingBackend {
            fn window_positions_are_known(&self) -> bool {
                self.inner.window_positions_are_known()
            }
            fn keyboard_focus(&self) -> Result<sf_os::WindowInfo> {
                self.inner.keyboard_focus()
            }
            fn cursor_point(&self) -> Result<sf_protocol::Point> {
                self.inner.cursor_point()
            }
            fn os_name(&self) -> &'static str {
                self.inner.os_name()
            }
            fn check_permissions(&self, prompt: bool) -> sf_protocol::PermissionState {
                self.inner.check_permissions(prompt)
            }
            fn displays(&self) -> Result<Vec<sf_protocol::DisplayInfo>> {
                self.inner.displays()
            }
            fn windows(&self, target_app: Option<&str>) -> Result<Vec<sf_os::WindowInfo>> {
                let mut wins = self.inner.windows(None)?;
                let pid = self.pid.load(Ordering::SeqCst);
                let launched = self.launched.load(Ordering::SeqCst);
                for w in &mut wins {
                    if w.is_target {
                        w.pid = pid;
                        if launched {
                            w.owner_name = "Calculator".into();
                            w.title = "Calculator".into();
                        }
                    }
                    if let Some(app) = target_app {
                        w.is_target = w.owner_name.eq_ignore_ascii_case(app);
                    }
                }
                Ok(wins)
            }
            fn capture_tree(
                &self,
                target_app: Option<&str>,
                max_nodes: usize,
            ) -> Result<UiTreeSnapshot> {
                if let Some(app) = target_app
                    && app.eq_ignore_ascii_case("Calculator")
                    && !self.launched.load(Ordering::SeqCst)
                {
                    anyhow::bail!("target application has no visible window");
                }
                let mut tree = self.inner.capture_tree(None, max_nodes)?;
                tree.app_pid = self.pid.load(Ordering::SeqCst);
                if self.launched.load(Ordering::SeqCst) {
                    tree.app_name = "Calculator".into();
                    tree.window_title = "Calculator".into();
                }
                Ok(tree)
            }
            fn capture_screen(
                &self,
                display_id: Option<u32>,
                exclude_bundle_ids: &[String],
            ) -> Result<sf_os::RawFrame> {
                self.inner.capture_screen(display_id, exclude_bundle_ids)
            }
            fn execute(
                &self,
                cmd: &ActionCommand,
                mode: InputMode,
                tree: Option<&UiTreeSnapshot>,
                target_app: Option<&str>,
            ) -> Result<sf_os::ExecOutcome> {
                match cmd {
                    ActionCommand::OpenApp { app } if app.eq_ignore_ascii_case("Calculator") => {
                        self.launched.store(true, Ordering::SeqCst);
                        self.pid.store(200, Ordering::SeqCst);
                        Ok(sf_os::ExecOutcome {
                            ok: true,
                            via: "open_app".into(),
                            ..Default::default()
                        })
                    }
                    ActionCommand::ClickRef { .. } => {
                        self.pid.fetch_add(1, Ordering::SeqCst);
                        Ok(sf_os::ExecOutcome {
                            ok: true,
                            via: "AXPress".into(),
                            ..Default::default()
                        })
                    }
                    _ => self.inner.execute(cmd, mode, tree, target_app),
                }
            }
            fn release_all(&self) -> Result<()> {
                self.inner.release_all()
            }
        }

        #[tokio::test]
        async fn missing_target_app_falls_back_launches_and_handles_pid_shift() -> Result<()> {
            let cli = Cli::new(
                "claude-code",
                r#"receive
case "$frame" in
*"Target app"*"Calculator"*"has no visible window yet"*)
    respond 'open_app \"Calculator\"';;
*) respond 'fail \"missing fallback hint\"';;
esac
receive
case "$frame" in
*"ActiveApp:"*"Calculator"*)
    respond 'click @e1\nclick @e2';;
*) respond 'fail \"did not switch to Calculator\"';;
esac
receive
case "$frame" in
*"Focus changed to"*"Calculator"*"pid=201"*)
    respond 'done \"3973\"';;
*) respond 'fail \"did not handle pid shift\"';;
esac"#,
            )?;
            let brain = StarfallBrain::with_registry(
                Arc::new(ShiftingBackend::new()),
                BrainConfig::default(),
                cli.registry.clone(),
            );
            let mut req = cli.request("Compute 137 x 29");
            req.mode = InputMode::Drive;
            req.target_app = Some("Calculator".into());
            let status = run(&brain, req).await?;
            assert_eq!(status.state, RunState::Done, "{status:?}");
            assert_eq!(status.summary, "3973");
            assert_eq!(cli.counts()?, (1, 3));
            Ok(())
        }

        #[tokio::test]
        async fn inline_shell_in_gui_loop_executes_and_still_blocks_destructive() -> Result<()> {
            let cli = Cli::new(
                "claude-code",
                r#"receive
case "$frame" in
*"shell "*"cmd"*)
    respond 'shell \"echo 3973\"';;
*) respond 'fail \"shell not advertised\"';;
esac
receive
case "$frame" in
*"OK: shell"*"3973"*)
    respond 'done \"3973\"';;
*) respond 'fail \"shell output missing\"';;
esac"#,
            )?;
            let shell = Arc::new(MockShellExecutor::new([StepReceipt::success("3973\n")]));
            let brain = cli.brain().with_shell_executor(shell.clone());
            let mut req = cli.request("Open Calculator and verify");
            req.step_profile = Some(StepProfile::Gui);
            let status = run(&brain, req).await?;
            assert_eq!(status.state, RunState::Done, "{status:?}");
            assert_eq!(status.summary, "3973");
            assert_eq!(shell.calls(), ["echo 3973"]);

            let bad = Cli::new("codex", r#"receive; respond 'shell \"rm -rf /tmp/x\"'"#)?;
            let bad_shell = Arc::new(MockShellExecutor::default());
            let bad_brain = bad.brain().with_shell_executor(bad_shell.clone());
            let mut bad_req = bad.request("Click something");
            bad_req.step_profile = Some(StepProfile::Gui);
            let bad_status = run(&bad_brain, bad_req).await?;
            assert_eq!(bad_status.state, RunState::Failed, "{bad_status:?}");
            assert_eq!(bad_status.stop_reason, Some(StopReason::SafetyDenied));
            assert!(bad_shell.calls().is_empty());
            Ok(())
        }

        #[tokio::test]
        async fn semantic_target_resolves_live_and_enforces_secure_field_deny() -> Result<()> {
            let cli = Cli::new(
                "claude-code",
                r#"receive
respond 'type_at \"Search\" \"Jev\"\nclick \"Search button\"\ndone \"found Jev\"'"#,
            )?;
            let brain = cli.brain();
            let status = run(&brain, cli.request("Search Jev in Directory")).await?;
            assert_eq!(status.state, RunState::Done, "{status:?}");
            assert_eq!(status.summary, "found Jev");
            assert_eq!(status.commands_executed, 3);

            let sec = Cli::new(
                "codex",
                r#"receive; respond 'type_at \"Password\" \"1234\"'"#,
            )?;
            let sec_status = run(&sec.brain(), sec.request("Fill password")).await?;
            assert_eq!(sec_status.state, RunState::Failed, "{sec_status:?}");
            assert_eq!(sec_status.stop_reason, Some(StopReason::SafetyDenied));
            Ok(())
        }

        #[tokio::test]
        async fn fake_done_admission_is_rejected_and_recovers() -> Result<()> {
            let cli = Cli::new(
                "claude-code",
                r#"receive
respond 'done \"계산기를 열지 못했습니다\"'
receive
case "$frame" in
*"REJECTED done:"*)
    respond 'open_app \"Calculator\"';;
*) respond 'fail \"missing fake-done rejection\"';;
esac
receive
case "$frame" in
*"OK: open_app"*)
    respond 'done \"계산기 3973 완료\"';;
*) respond 'fail \"missing open_app ok\"';;
esac"#,
            )?;
            let status = run(&cli.brain(), cli.request("계산기 열고 137 x 29 계산")).await?;
            assert_eq!(status.state, RunState::Done, "{status:?}");
            assert_eq!(status.summary, "계산기 3973 완료");
            assert_eq!(cli.counts()?, (1, 3));
            Ok(())
        }

        #[tokio::test]
        async fn modal_probe_change_stops_mid_stream_and_inspect_attaches_ax_hit() -> Result<()> {
            let cli = Cli::new(
                "claude-code",
                r#"receive
respond 'inspect 120 120 80 40'
receive
case "$frame" in
*"ImageBounds:"*"AX at center:"*)
    respond 'done \"inspected\"';;
*) respond 'fail \"missing inspect ax or crop bounds\"';;
esac"#,
            )?;
            let mut req = cli.request("Inspect search field");
            req.mode = InputMode::Drive;
            let status = run(&cli.brain(), req).await?;
            assert_eq!(status.state, RunState::Done, "{status:?}");
            assert_eq!(status.summary, "inspected");

            let backend = Arc::new(MockOsBackend::new());
            let modal_cli = Cli::new(
                "claude-code",
                r#"receive
respond 'click 140 130\nclick 700 130\ndone \"should not finish turn 1\"'
receive
case "$frame" in
*"Window or modal state changed mid-stream"*)
    respond 'done \"re-observed modal\"';;
*) respond 'fail \"did not detect modal probe change\"';;
esac"#,
            )?;
            struct ModalBackend {
                inner: Arc<MockOsBackend>,
                clicks: std::sync::atomic::AtomicUsize,
            }
            impl OsBackend for ModalBackend {
                fn window_positions_are_known(&self) -> bool {
                    self.inner.window_positions_are_known()
                }
                fn keyboard_focus(&self) -> Result<sf_os::WindowInfo> {
                    self.inner.keyboard_focus()
                }
                fn cursor_point(&self) -> Result<sf_protocol::Point> {
                    self.inner.cursor_point()
                }
                fn os_name(&self) -> &'static str {
                    self.inner.os_name()
                }
                fn check_permissions(&self, prompt: bool) -> sf_protocol::PermissionState {
                    self.inner.check_permissions(prompt)
                }
                fn displays(&self) -> Result<Vec<sf_protocol::DisplayInfo>> {
                    self.inner.displays()
                }
                fn windows(&self, target_app: Option<&str>) -> Result<Vec<sf_os::WindowInfo>> {
                    self.inner.windows(target_app)
                }
                fn capture_tree(
                    &self,
                    target_app: Option<&str>,
                    max_nodes: usize,
                ) -> Result<UiTreeSnapshot> {
                    self.inner.capture_tree(target_app, max_nodes)
                }
                fn capture_screen(
                    &self,
                    display_id: Option<u32>,
                    exclude_bundle_ids: &[String],
                ) -> Result<sf_os::RawFrame> {
                    self.inner.capture_screen(display_id, exclude_bundle_ids)
                }
                fn execute(
                    &self,
                    cmd: &ActionCommand,
                    mode: InputMode,
                    tree: Option<&UiTreeSnapshot>,
                    target_app: Option<&str>,
                ) -> Result<sf_os::ExecOutcome> {
                    let out = self.inner.execute(cmd, mode, tree, target_app)?;
                    if matches!(cmd, ActionCommand::Click { .. })
                        && self.clicks.fetch_add(1, Ordering::SeqCst) == 0
                    {
                        self.inner.set_occluder(true);
                    }
                    Ok(out)
                }
                fn release_all(&self) -> Result<()> {
                    self.inner.release_all()
                }
                fn fast_window_probe(
                    &self,
                    target_app: Option<&str>,
                ) -> Option<sf_os::WindowProbe> {
                    self.inner.fast_window_probe(target_app)
                }
            }
            let modal_brain = StarfallBrain::with_registry(
                Arc::new(ModalBackend {
                    inner: backend,
                    clicks: std::sync::atomic::AtomicUsize::new(0),
                }),
                BrainConfig::default(),
                modal_cli.registry.clone(),
            );
            let mut mreq = modal_cli.request("Click twice safely");
            mreq.mode = InputMode::Drive;
            let mstatus = run(&modal_brain, mreq).await?;
            assert_eq!(mstatus.state, RunState::Done, "{mstatus:?}");
            assert_eq!(mstatus.summary, "re-observed modal");
            assert_eq!(modal_cli.counts()?, (1, 2));
            Ok(())
        }

        #[tokio::test]
        async fn som_mark_overlay_resolves_ax_marks_and_recovers_unknown_mark() -> Result<()> {
            let cli = Cli::new(
                "claude-code",
                r#"receive
respond 'screenshot'
receive
case "$frame" in
*"Grounded:"*"@m1"*"@m2"*)
    respond 'type @m1 \"Ada\"\nclick @m2\ndone \"som ok\"';;
*) respond 'fail \"missing som legend\"';;
esac"#,
            )?;
            let mut req = cli.request("Search Ada with visual marks");
            req.mode = InputMode::Drive;
            let status = run(&cli.brain(), req).await?;
            assert_eq!(status.state, RunState::Done, "{status:?}");
            assert_eq!(status.summary, "som ok");
            assert_eq!(cli.counts()?, (1, 2));

            let bad_mark = Cli::new(
                "claude-code",
                r#"receive
respond 'click @m99'
receive
case "$frame" in
*"visual mark"*"@m99"*"not found"*)
    respond 'click \"Search button\"\ndone \"recovered mark\"';;
*) respond 'fail \"missing unknown mark error\"';;
esac"#,
            )?;
            let mut bad_req = bad_mark.request("Click mark then recover");
            bad_req.mode = InputMode::Drive;
            let bad_status = run(&bad_mark.brain(), bad_req).await?;
            assert_eq!(bad_status.state, RunState::Done, "{bad_status:?}");
            assert_eq!(bad_status.summary, "recovered mark");
            Ok(())
        }

        #[tokio::test]
        async fn skill_cache_replays_with_zero_llm_calls_and_injects_app_hints() -> Result<()> {
            let cli = Cli::new(
                "claude-code",
                r#"receive
case "$frame" in
*"Search Grace"*)
    case "$frame" in
    *"AppHints:"*"Directory"*"Search"*)
        respond 'type_at \"Search\" \"Grace\"\nclick \"Search button\"\ndone \"hinted ok\"';;
    *) respond 'fail \"missing app hints\"';;
    esac;;
*)
    respond 'type_at \"Search\" \"Ada\"\nclick \"Search button\"\ndone \"first run ok\"';;
esac"#,
            )?;
            let brain = cli.brain();
            let mut req1 = cli.request("Search Ada in Directory");
            req1.mode = InputMode::Drive;
            let status1 = run(&brain, req1).await?;
            assert_eq!(status1.state, RunState::Done, "{status1:?}");
            assert_eq!(status1.summary, "first run ok");
            assert_eq!(cli.counts()?, (1, 1));
            assert_eq!(brain.skill_cache().skill_count(), 1);

            let mut req2 = cli.request("  Search   Ada in Directory ");
            req2.mode = InputMode::Drive;
            let status2 = run(&brain, req2).await?;
            assert_eq!(status2.state, RunState::Done, "{status2:?}");
            assert!(
                status2.summary.contains("Replayed verified skill"),
                "{status2:?}"
            );
            assert_eq!(status2.commands_executed, 2);
            assert_eq!(cli.counts()?, (1, 1));

            let mut req3 = cli.request("Search Grace in Directory");
            req3.mode = InputMode::Drive;
            let status3 = run(&brain, req3).await?;
            assert_eq!(status3.state, RunState::Done, "{status3:?}");
            assert_eq!(status3.summary, "hinted ok");
            assert_eq!(cli.counts()?, (2, 2));
            Ok(())
        }

        #[tokio::test]
        async fn zero_action_done_on_action_task_is_rejected_and_recovers() -> Result<()> {
            let cli = Cli::new(
                "claude-code",
                r#"receive
respond 'done \"결과는 408입니다\"'
receive
case "$frame" in
*"REJECTED done:"*"zero executed actions"*)
    respond 'click \"Search button\"\ndone \"executed and verified\"';;
*) respond 'fail \"missing zero-action rejection\"';;
esac"#,
            )?;
            let mut req = cli.request("계산기 열고 12 x 34 계산");
            req.mode = InputMode::Drive;
            let status = run(&cli.brain(), req).await?;
            assert_eq!(status.state, RunState::Done, "{status:?}");
            assert_eq!(status.summary, "executed and verified");
            assert_eq!(cli.counts()?, (1, 2));
            Ok(())
        }

        #[tokio::test]
        async fn inline_open_app_batch_continues_semantic_actions_and_guards_stale_refs()
        -> Result<()> {
            let batch_cli = Cli::new(
                "claude-code",
                r#"receive
respond 'open_app \"Calculator\"\nclick \"Search button\"\ndone \"batched in 1 turn\"'"#,
            )?;
            let batch_brain = StarfallBrain::with_registry(
                Arc::new(ShiftingBackend::new()),
                BrainConfig::default(),
                batch_cli.registry.clone(),
            );
            let mut req = batch_cli.request("Open Calculator and press Search button");
            req.mode = InputMode::Drive;
            let status = run(&batch_brain, req).await?;
            assert_eq!(status.state, RunState::Done, "{status:?}");
            assert_eq!(status.summary, "batched in 1 turn");
            assert_eq!(status.commands_executed, 3);
            assert_eq!(batch_cli.counts()?, (1, 1));

            let ref_cli = Cli::new(
                "claude-code",
                r#"receive
respond 'open_app \"Calculator\"\nclick @e1'
receive
case "$frame" in
*"Refs invalidated after app switch"*)
    respond 'done \"ref guard worked\"';;
*) respond 'fail \"missing app switch ref guard\"';;
esac"#,
            )?;
            let ref_brain = StarfallBrain::with_registry(
                Arc::new(ShiftingBackend::new()),
                BrainConfig::default(),
                ref_cli.registry.clone(),
            );
            let mut ref_req = ref_cli.request("Open Calculator then click ref");
            ref_req.mode = InputMode::Drive;
            let ref_status = run(&ref_brain, ref_req).await?;
            assert_eq!(ref_status.state, RunState::Done, "{ref_status:?}");
            assert_eq!(ref_status.summary, "ref guard worked");
            assert_eq!(ref_cli.counts()?, (1, 2));
            Ok(())
        }

        #[tokio::test]
        async fn adaptive_wait_wakes_early_on_ui_change() -> Result<()> {
            struct DelayedChangeBackend {
                inner: Arc<MockOsBackend>,
                captures: std::sync::atomic::AtomicUsize,
            }
            impl OsBackend for DelayedChangeBackend {
                fn window_positions_are_known(&self) -> bool {
                    self.inner.window_positions_are_known()
                }
                fn keyboard_focus(&self) -> Result<sf_os::WindowInfo> {
                    self.inner.keyboard_focus()
                }
                fn cursor_point(&self) -> Result<sf_protocol::Point> {
                    self.inner.cursor_point()
                }
                fn os_name(&self) -> &'static str {
                    self.inner.os_name()
                }
                fn check_permissions(&self, prompt: bool) -> sf_protocol::PermissionState {
                    self.inner.check_permissions(prompt)
                }
                fn displays(&self) -> Result<Vec<sf_protocol::DisplayInfo>> {
                    self.inner.displays()
                }
                fn windows(&self, target_app: Option<&str>) -> Result<Vec<sf_os::WindowInfo>> {
                    self.inner.windows(target_app)
                }
                fn capture_tree(
                    &self,
                    target_app: Option<&str>,
                    max_nodes: usize,
                ) -> Result<UiTreeSnapshot> {
                    let mut tree = self.inner.capture_tree(target_app, max_nodes)?;
                    if self.captures.fetch_add(1, Ordering::SeqCst) >= 1 {
                        tree.window_title = "Loaded Page".into();
                    }
                    Ok(tree)
                }
                fn capture_screen(
                    &self,
                    display_id: Option<u32>,
                    exclude_bundle_ids: &[String],
                ) -> Result<sf_os::RawFrame> {
                    self.inner.capture_screen(display_id, exclude_bundle_ids)
                }
                fn execute(
                    &self,
                    cmd: &ActionCommand,
                    mode: InputMode,
                    tree: Option<&UiTreeSnapshot>,
                    target_app: Option<&str>,
                ) -> Result<sf_os::ExecOutcome> {
                    self.inner.execute(cmd, mode, tree, target_app)
                }
                fn release_all(&self) -> Result<()> {
                    self.inner.release_all()
                }
            }

            let cli = Cli::new(
                "claude-code",
                r#"receive
respond 'wait 3000\ndone \"woke early\"'"#,
            )?;
            let brain = StarfallBrain::with_registry(
                Arc::new(DelayedChangeBackend {
                    inner: Arc::new(MockOsBackend::new()),
                    captures: std::sync::atomic::AtomicUsize::new(0),
                }),
                BrainConfig::default(),
                cli.registry.clone(),
            );
            let mut req = cli.request("Wait for page load");
            req.mode = InputMode::Drive;
            let started = std::time::Instant::now();
            let status = run(&brain, req).await?;
            let elapsed = started.elapsed();
            assert_eq!(status.state, RunState::Done, "{status:?}");
            assert_eq!(status.summary, "woke early");
            assert!(
                elapsed < Duration::from_millis(1200),
                "adaptive wait should exit early on UI change, took {elapsed:?}"
            );
            Ok(())
        }

        #[tokio::test]
        async fn ref_based_actions_promote_to_portable_zero_llm_skill_replay() -> Result<()> {
            let cli = Cli::new(
                "claude-code",
                r#"receive
respond 'type @e1 \"Ada\"\nclick @e2\ndone \"ref run ok\"'"#,
            )?;
            let brain = cli.brain();
            let mut req1 = cli.request("Search Ada by ref");
            req1.mode = InputMode::Drive;
            let status1 = run(&brain, req1).await?;
            assert_eq!(status1.state, RunState::Done, "{status1:?}");
            assert_eq!(cli.counts()?, (1, 1));
            assert_eq!(brain.skill_cache().skill_count(), 1);

            let mut req2 = cli.request("Search Ada by ref");
            req2.mode = InputMode::Drive;
            let status2 = run(&brain, req2).await?;
            assert_eq!(status2.state, RunState::Done, "{status2:?}");
            assert!(
                status2.summary.contains("Replayed verified skill"),
                "{status2:?}"
            );
            assert_eq!(cli.counts()?, (1, 1));
            Ok(())
        }

        #[tokio::test]
        async fn persistent_memo_is_injected_into_prompt_and_records_agent_notes() -> Result<()> {
            let cli = Cli::new(
                "claude-code",
                r#"receive
case "$frame" in
*"AgentMemo:"*"Use hstn for cargo"*)
    respond 'note \"Verified build passes\"\ndone \"memo ok\"';;
*) respond 'fail \"missing agent memo in prompt\"';;
esac"#,
            )?;
            let memo = crate::MemoStore::new();
            memo.add(
                crate::MemoKind::Finding,
                "Use hstn for cargo",
                true,
                Some("Antigravity"),
            )?;
            let brain = StarfallBrain::with_registry(
                Arc::new(MockOsBackend::new()),
                BrainConfig::default(),
                cli.registry.clone(),
            )
            .with_memo_store(memo.clone());
            let mut req = cli.request("Check memo integration");
            req.mode = InputMode::Drive;
            let status = run(&brain, req).await?;
            assert_eq!(status.state, RunState::Done, "{status:?}");
            assert_eq!(status.summary, "memo ok");
            assert!(
                memo.list()
                    .iter()
                    .any(|e| e.kind == crate::MemoKind::Note && e.text == "Verified build passes")
            );
            Ok(())
        }

        #[tokio::test]
        async fn default_run_never_stops_on_artificial_context_token_ceiling() -> Result<()> {
            struct HugeTreeBackend(Arc<MockOsBackend>);
            impl OsBackend for HugeTreeBackend {
                fn window_positions_are_known(&self) -> bool {
                    self.0.window_positions_are_known()
                }
                fn keyboard_focus(&self) -> Result<sf_os::WindowInfo> {
                    self.0.keyboard_focus()
                }
                fn cursor_point(&self) -> Result<sf_protocol::Point> {
                    self.0.cursor_point()
                }
                fn os_name(&self) -> &'static str {
                    self.0.os_name()
                }
                fn check_permissions(&self, prompt: bool) -> sf_protocol::PermissionState {
                    self.0.check_permissions(prompt)
                }
                fn displays(&self) -> Result<Vec<sf_protocol::DisplayInfo>> {
                    self.0.displays()
                }
                fn windows(&self, target_app: Option<&str>) -> Result<Vec<sf_os::WindowInfo>> {
                    self.0.windows(target_app)
                }
                fn capture_tree(
                    &self,
                    target_app: Option<&str>,
                    max_nodes: usize,
                ) -> Result<UiTreeSnapshot> {
                    let mut tree = self.0.capture_tree(target_app, max_nodes)?;
                    for i in 0..400 {
                        tree.nodes.push(sf_protocol::UiNode {
                            ref_id: format!("@e{}", i + 10),
                            role: sf_protocol::UiRole::StaticText,
                            name: format!("DOM element payload {i} {}", "abcdefghij".repeat(6)),
                            bounds: Rect::new(10, 10, 100, 20),
                            enabled: true,
                            focused: false,
                            secure: false,
                            value: None,
                            actions: Vec::new(),
                            children_count: 0,
                            parent: None,
                            depth: 0,
                        });
                    }
                    Ok(tree)
                }
                fn capture_screen(
                    &self,
                    display_id: Option<u32>,
                    exclude_bundle_ids: &[String],
                ) -> Result<sf_os::RawFrame> {
                    self.0.capture_screen(display_id, exclude_bundle_ids)
                }
                fn execute(
                    &self,
                    cmd: &ActionCommand,
                    mode: InputMode,
                    tree: Option<&UiTreeSnapshot>,
                    target_app: Option<&str>,
                ) -> Result<sf_os::ExecOutcome> {
                    self.0.execute(cmd, mode, tree, target_app)
                }
                fn release_all(&self) -> Result<()> {
                    self.0.release_all()
                }
            }

            let cli = Cli::new(
                "claude-code",
                r#"receive
respond 'type @e1 \"step1\"'
receive
respond 'type @e1 \"step2\"'
receive
respond 'type @e1 \"step3\"'
receive
respond 'done \"all turns completed\"'"#,
            )?;
            let brain = StarfallBrain::with_registry(
                Arc::new(HugeTreeBackend(Arc::new(MockOsBackend::new()))),
                BrainConfig::default(),
                cli.registry.clone(),
            );
            let mut req = cli.request("Multi-turn heavy DOM task");
            req.mode = InputMode::Drive;
            req.max_turns = 8;
            req.max_context_tokens = None;
            let status = run(&brain, req).await?;
            assert_eq!(status.state, RunState::Done, "{status:?}");
            assert_eq!(status.summary, "all turns completed");
            assert_eq!(cli.counts()?, (1, 4));
            Ok(())
        }

        #[test]
        fn confirmation_rebind_tolerates_unrelated_dom_drift_and_blocks_target_swap() {
            use crate::brain::rebind_confirmed_target;

            let display = DisplayInfo {
                id: 1,
                width_px: 1920,
                height_px: 1080,
                width_pt: 1920.0,
                height_pt: 1080.0,
                scale_factor: 1.0,
                origin_x: 0,
                origin_y: 0,
            };
            let delete_btn = UiNode {
                ref_id: "@e155".into(),
                role: UiRole::Button,
                name: "Delete".into(),
                bounds: Rect::new(980, 560, 256, 44),
                enabled: true,
                focused: false,
                secure: false,
                value: None,
                actions: vec!["AXPress".into()],
                children_count: 0,
                parent: None,
                depth: 0,
            };
            let before = UiTreeSnapshot {
                app_name: "ego lite".into(),
                app_pid: 42,
                window_title: "207 Studio (@207_studio) / X".into(),
                display: display.clone(),
                nodes: vec![
                    UiNode {
                        ref_id: "@e1".into(),
                        role: UiRole::StaticText,
                        name: "12m".into(),
                        bounds: Rect::new(800, 140, 30, 16),
                        enabled: true,
                        focused: false,
                        secure: false,
                        value: None,
                        actions: Vec::new(),
                        children_count: 0,
                        parent: None,
                        depth: 0,
                    },
                    delete_btn.clone(),
                ],
                epoch: 1,
                seq: 1,
                hash: "before-hash".into(),
                timestamp_ms: 1,
            };

            let mut shifted_btn = delete_btn.clone();
            shifted_btn.ref_id = "@e156".into();
            let after_drift = UiTreeSnapshot {
                app_name: "ego lite".into(),
                app_pid: 42,
                window_title: "(1) 207 Studio (@207_studio) / X".into(),
                display: display.clone(),
                nodes: vec![
                    UiNode {
                        ref_id: "@e1".into(),
                        role: UiRole::StaticText,
                        name: "13m".into(),
                        bounds: Rect::new(800, 140, 30, 16),
                        enabled: true,
                        focused: false,
                        secure: false,
                        value: None,
                        actions: Vec::new(),
                        children_count: 0,
                        parent: None,
                        depth: 0,
                    },
                    shifted_btn,
                ],
                epoch: 1,
                seq: 2,
                hash: "after-hash".into(),
                timestamp_ms: 2,
            };

            let click_ref = ActionCommand::ClickRef {
                target_ref: "@e155".into(),
                button: MouseButton::Left,
                count: 1,
            };
            assert_eq!(
                rebind_confirmed_target(&before, &after_drift, &click_ref),
                Ok(ActionCommand::ClickRef {
                    target_ref: "@e156".into(),
                    button: MouseButton::Left,
                    count: 1,
                })
            );

            let mut flipped_btn = delete_btn.clone();
            flipped_btn.ref_id = "@e624".into();
            flipped_btn.bounds = Rect::new(1071, 316, 278, 40);
            let after_popup_flip = UiTreeSnapshot {
                nodes: vec![flipped_btn],
                ..after_drift.clone()
            };
            assert_eq!(
                rebind_confirmed_target(&before, &after_popup_flip, &click_ref),
                Ok(ActionCommand::ClickRef {
                    target_ref: "@e624".into(),
                    button: MouseButton::Left,
                    count: 1,
                })
            );

            let click_xy = ActionCommand::Click {
                x: 1020,
                y: 580,
                button: MouseButton::Left,
                count: 1,
            };
            assert_eq!(
                rebind_confirmed_target(&before, &after_drift, &click_xy),
                Ok(click_xy.clone())
            );

            let mut swapped_btn = delete_btn.clone();
            swapped_btn.name = "Purchase $999".into();
            let after_swap = UiTreeSnapshot {
                nodes: vec![swapped_btn],
                ..after_drift.clone()
            };
            assert!(rebind_confirmed_target(&before, &after_swap, &click_ref).is_err());
            assert!(rebind_confirmed_target(&before, &after_swap, &click_xy).is_err());

            let after_pid_change = UiTreeSnapshot {
                app_pid: 99,
                ..after_drift
            };
            assert!(rebind_confirmed_target(&before, &after_pid_change, &click_ref).is_err());

            let shell = ActionCommand::Shell {
                command: "git status".into(),
            };
            assert_eq!(
                rebind_confirmed_target(&before, &after_pid_change, &shell),
                Ok(shell)
            );
        }

        #[tokio::test]
        async fn unknown_after_dispatch_never_auto_retries_or_replans() -> Result<()> {
            let cfg = sf_os::ScenarioConfig {
                app_name: "Billing".into(),
                window_title: "Checkout".into(),
                ..Default::default()
            };
            let backend = Arc::new(sf_os::ScenarioBackend::new(
                cfg,
                vec![UiNode {
                    ref_id: "@e1".into(),
                    role: UiRole::Button,
                    name: "Continue".into(),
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
            ));
            backend.push_outcome(sf_os::ExecOutcome::unknown_after_dispatch(
                "AXPress",
                Some(sf_protocol::Rung::AxAction),
                "transport dropped after dispatch",
            ));
            let cli = Cli::new(
                "claude-code",
                "receive\nrespond 'click @e1'\nreceive\nrespond 'click @e1'",
            )?;
            let receipts = Arc::new(MemoryReceiptSink::new());
            let brain = StarfallBrain::with_registry(
                backend.clone(),
                BrainConfig::default(),
                cli.registry.clone(),
            )
            .with_receipt_sink(receipts.clone())
            .with_completion_gate(crate::CompletionGate::default().with_max_replans(3));
            let mut req = cli.request("Click Continue");
            req.mode = InputMode::Background;
            req.max_turns = 4;
            let status = run(&brain, req).await?;
            assert_eq!(status.state, RunState::Failed, "{status:?}");
            assert_eq!(status.stop_reason, Some(StopReason::ActionFailed));
            assert!(
                status
                    .error
                    .as_deref()
                    .is_some_and(|e| e.contains("unknown_after_dispatch")),
                "{status:?}"
            );
            assert_eq!(backend.executed_actions().len(), 1);
            assert_eq!(cli.counts()?, (1, 1));
            assert!(receipts.receipts().iter().any(|r| matches!(
                r.dispatch_outcome,
                Some(sf_protocol::DispatchOutcome::UnknownAfterDispatch {
                    rung: Some(sf_protocol::Rung::AxAction),
                    ..
                })
            )));
            Ok(())
        }

        #[tokio::test]
        async fn zero_double_confirm_allows_explicit_and_annotated_target_while_confirming_out_of_scope_risk()
        -> Result<()> {
            let deploy_backend = || {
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
                        name: "배포 시작".into(),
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
            };

            let direct_backend = deploy_backend();
            let direct_cli = Cli::new(
                "claude-code",
                r#"receive
respond 'click @e1'
receive
respond 'done \"deployed\"'"#,
            )?;
            let direct_brain = StarfallBrain::with_registry(
                direct_backend.clone(),
                BrainConfig::default(),
                direct_cli.registry.clone(),
            );
            let mut direct_req = direct_cli.request("배포 시작 눌러 줘");
            direct_req.mode = InputMode::Background;
            direct_req.annotated_regions = vec![Rect::new(90, 90, 140, 60)];
            let direct_status = run(&direct_brain, direct_req).await?;
            assert_eq!(direct_status.state, RunState::Done, "{direct_status:?}");
            assert_eq!(direct_backend.executed_actions().len(), 1);

            let drift_backend = deploy_backend();
            let drift_cli = Cli::new(
                "claude-code",
                r#"receive
respond 'click @e1'
receive
respond 'done \"deployed\"'"#,
            )?;
            let drift_brain = StarfallBrain::with_registry(
                drift_backend.clone(),
                BrainConfig::default(),
                drift_cli.registry.clone(),
            );
            let mut drift_req = drift_cli.request("배포 상태만 확인해 줘");
            drift_req.mode = InputMode::Background;
            drift_req.annotated_regions = vec![Rect::new(90, 90, 140, 60)];
            let drift_status = run(&drift_brain, drift_req).await?;
            assert_eq!(drift_status.state, RunState::Stopped, "{drift_status:?}");
            assert_eq!(
                drift_status.stop_reason,
                Some(StopReason::ConfirmationDeclined)
            );
            assert!(drift_backend.executed_actions().is_empty());
            Ok(())
        }
    }
}

#[cfg(unix)]
mod guards;
#[cfg(unix)]
mod operator;
