use crate::{
    AuditPhase, BrainConfig, ConfirmBroker, ConstellationAuthPolicy, MemoryReceiptSink, Principal,
    RuntimeState, StarfallBrain, mcp, mounted_router, mounted_routes, run_benchmarks,
    starfall_router, starfall_routes,
};
use anyhow::Result;
use serde_json::{Value, json};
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
    assert_eq!(backend.releases.load(Ordering::Relaxed), 2);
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
            task("hold shift", InputMode::Background),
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
            assert!(matches!(
                history.as_slice(),
                [ActionCommand::Hold { .. }, ActionCommand::Release { .. }]
            ));
        } else {
            assert!(history.is_empty());
        }
        assert_eq!(backend.held_inputs(), (vec![], None));
    }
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
        task("hold shift", InputMode::Drive),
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
    assert_eq!(report.ring_frames_pushed, 500);
    assert!((8_000_000..=8 * 1024 * 1024).contains(&report.ring_peak_payload_bytes));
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
                Some(json!({"task":"hold shift","mode":"drive","engine":"demo"})),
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
        json!({"op":"hold_mouse"}),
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
                task("hold shift", InputMode::Background),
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

fn authenticated_policy() -> ConstellationAuthPolicy {
    ConstellationAuthPolicy::authenticated(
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
        policy: ConstellationAuthPolicy,
        revoked: AtomicBool,
    }

    impl crate::HostAuthorizer for Revocable {
        fn authorize(
            &self,
            headers: &axum::http::HeaderMap,
            host: Option<&str>,
            operation: &str,
        ) -> Result<Principal, crate::AuthError> {
            if operation == "decisions.write" && self.revoked.load(Ordering::SeqCst) {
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
            Some(json!({"task":"hold shift","engine":"demo","mode":"background"})),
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
    assert_eq!(backend.executed_actions().len(), 2);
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

#[test]
fn constellation_manifests_feed_the_injected_registry_when_present() -> Result<()> {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../constellation-v2/crates/cst-exec/engines");
    if !dir.try_exists()? {
        return Ok(());
    }
    let registry = EngineRegistry::load_constellation_dir(&dir)?;
    assert_eq!(registry.get("codex").unwrap().args, ["app-server"]);
    let brain = StarfallBrain::with_registry(
        Arc::new(MockOsBackend::new()),
        BrainConfig::default(),
        registry.subscription_only(),
    );
    let available = brain.doctor_report().engines;
    assert!(
        available
            .iter()
            .any(|e| e.id == "codex" && e.transport == EngineTransport::JsonRpc)
    );
    assert!(available.iter().all(|e| e.subscription_zero_token
        && e.transport != EngineTransport::DirectHttp
        && e.id != "demo"));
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
        fn new(script: &str) -> Result<Self> {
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

        async fn run(&self) -> Result<TaskRunStatus> {
            let mut req = task("Search Directory", InputMode::Background);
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
        let mut events = fake.brain.subscribe();
        client
            .request(
                "run",
                Some(json!({"task":"blocked","engine":"fake","mode":"background"})),
            )
            .await?;
        let id = confirmation(&mut events).await?;
        state.confirmations.confirm(&id, true);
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
            let first = confirmation(&mut events).await?;
            send_confirmation(&mut socket, &json!(first)).await?;
            let stale = if pending {
                confirmation(&mut events).await?
            } else {
                fake.wait_for_turn(2).await?;
                first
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
}
