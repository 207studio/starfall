use super::*;
use crate::{
    LocalShellExecutor, MemoKind, MemoStore, MockBrowserExecutor, Operation, SkillCache,
    SurfacePolicy, SurfaceVerdict, serve,
};
use sf_protocol::StepProfile;
use std::{fs, path::PathBuf};
use tokio::time::{Instant, sleep, timeout};

const DENIED_APP: &str = "Vault";
const DENIED_URL: &str = "https://vault.example";

struct DenyVault;

impl SurfacePolicy for DenyVault {
    fn check_app(&self, app: &str) -> SurfaceVerdict {
        if app == DENIED_APP {
            SurfaceVerdict::deny("denied_app", "protected app")
        } else {
            SurfaceVerdict::Allow
        }
    }

    fn check_url(&self, url: &str) -> SurfaceVerdict {
        if url.starts_with(DENIED_URL) {
            SurfaceVerdict::deny("denied_url", "protected url")
        } else {
            SurfaceVerdict::Allow
        }
    }
}

struct Engine {
    registry: EngineRegistry,
}

impl Engine {
    fn replying(body: &str) -> Self {
        let mut manifest = EngineRegistry::builtin()
            .get("claude-code")
            .unwrap()
            .clone();
        manifest.id = "fake".into();
        manifest.auth_hints.clear();
        manifest.binary = "/bin/sh".into();
        let preamble = r#"receive() { IFS= read -r frame; }
respond() { printf '{"type":"result","result":"%s"}\n' "$1"; }"#;
        manifest.args = vec!["-c".into(), format!("{preamble}\n{body}")];
        Self {
            registry: EngineRegistry::from_manifests(vec![manifest]),
        }
    }

    fn brain(&self, backend: Arc<dyn OsBackend>) -> StarfallBrain {
        StarfallBrain::with_registry(backend, BrainConfig::default(), self.registry.clone())
    }
}

fn request(text: &str) -> TaskRunRequest {
    TaskRunRequest {
        engine: Some("fake".into()),
        target_app: None,
        ..task(text, InputMode::Background)
    }
}

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("sf-guards-{}", new_id()));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[tokio::test]
async fn serve_refuses_a_non_loopback_bind() -> Result<()> {
    let state = Arc::new(RuntimeState::new(StarfallBrain::new(
        Arc::new(MockOsBackend::new()),
        BrainConfig::default(),
    )));
    let refused = timeout(
        Duration::from_secs(2),
        serve(state, "0.0.0.0:0".parse()?, None),
    )
    .await?;
    assert!(refused.unwrap_err().to_string().contains("non-loopback"));
    Ok(())
}

#[tokio::test]
async fn local_only_access_requires_a_loopback_host() -> Result<()> {
    let policy = HostAuthPolicy::local_only("local");
    let headers = axum::http::HeaderMap::new();
    let authorize =
        |host| crate::HostAuthorizer::authorize(&policy, &headers, host, Operation::Read);
    assert_eq!(authorize(None), Err(crate::AuthError::Forbidden));
    assert_eq!(
        authorize(Some("evil.example")),
        Err(crate::AuthError::Forbidden)
    );
    assert!(authorize(Some("127.0.0.1:4000")).is_ok());

    let state = Arc::new(RuntimeState::new(StarfallBrain::new(
        Arc::new(MockOsBackend::new()),
        BrainConfig::default(),
    )));
    let client = Client::start(crate::starfall_router(state));
    client.http("/v2/starfall/doctor", "", None, 403).await?;
    Ok(())
}

#[tokio::test]
async fn a_denied_surface_is_refused_in_batches_replays_and_observation() -> Result<()> {
    let engine = Engine::replying(
        "receive\nrespond 'open_app \\\"Vault\\\"\\nopen_url \\\"https://vault.example\\\"'\nreceive\nrespond 'fail \\\"stop\\\"'",
    );
    let backend = Arc::new(MockOsBackend::new());
    let brain = engine
        .brain(backend.clone())
        .with_surface_policy(Arc::new(DenyVault));
    let status = brain.run_task(request("tidy up"), None).await?;
    assert_eq!(status.state, RunState::Failed, "{status:?}");
    assert!(
        backend.executed_actions().is_empty(),
        "{:?}",
        backend.executed_actions()
    );

    let skills = SkillCache::new();
    skills.record_success(
        "open the safe",
        "",
        &[ActionCommand::OpenApp {
            app: DENIED_APP.into(),
        }],
    )?;
    let engine = Engine::replying("receive\nrespond 'fail \\\"stop\\\"'");
    let brain = engine
        .brain(backend.clone())
        .with_skill_cache(skills.clone())
        .with_surface_policy(Arc::new(DenyVault));
    brain.run_task(request("open the safe"), None).await?;
    assert!(backend.executed_actions().is_empty());
    assert_eq!(skills.skill_count(), 0);

    let refused = brain.observe(Some(DENIED_APP), false).unwrap_err();
    assert!(refused.to_string().contains("surface_denied:denied_app"));
    let mut targeted = request("read it");
    targeted.target_app = Some(DENIED_APP.into());
    let status = brain.run_task(targeted, None).await?;
    assert!(
        status
            .error
            .as_deref()
            .is_some_and(|error| error.contains("surface_denied")),
        "{status:?}"
    );
    Ok(())
}

struct NoWindows(MockOsBackend);

impl OsBackend for NoWindows {
    fn os_name(&self) -> &'static str {
        self.0.os_name()
    }
    fn check_permissions(&self, prompt: bool) -> PermissionState {
        self.0.check_permissions(prompt)
    }
    fn displays(&self) -> Result<Vec<DisplayInfo>> {
        self.0.displays()
    }
    fn windows(&self, _app: Option<&str>) -> Result<Vec<WindowInfo>> {
        anyhow::bail!("window enumeration failed")
    }
    fn capture_tree(&self, app: Option<&str>, max: usize) -> Result<UiTreeSnapshot> {
        self.0.capture_tree(app, max)
    }
    fn capture_screen(&self, id: Option<u32>, excluded: &[String]) -> Result<RawFrame> {
        self.0.capture_screen(id, excluded)
    }
    fn execute(
        &self,
        cmd: &ActionCommand,
        mode: InputMode,
        tree: Option<&UiTreeSnapshot>,
        app: Option<&str>,
    ) -> Result<ExecOutcome> {
        self.0.execute(cmd, mode, tree, app)
    }
    fn release_all(&self) -> Result<()> {
        self.0.release_all()
    }
    fn window_positions_are_known(&self) -> bool {
        self.0.window_positions_are_known()
    }
    fn keyboard_focus(&self) -> Result<WindowInfo> {
        self.0.keyboard_focus()
    }
    fn cursor_point(&self) -> Result<sf_protocol::Point> {
        self.0.cursor_point()
    }
}

#[test]
fn a_window_enumeration_failure_fails_the_observation() {
    let brain = StarfallBrain::new(
        Arc::new(NoWindows(MockOsBackend::new())),
        BrainConfig::default(),
    );
    let error = brain.observe(None, false).unwrap_err();
    assert!(error.to_string().contains("window enumeration failed"));
}

#[cfg(unix)]
fn alive(pid: &str) -> bool {
    std::process::Command::new("/bin/sh")
        .args(["-c", &format!("kill -0 {pid} 2>/dev/null")])
        .status()
        .unwrap()
        .success()
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn stop_and_pause_reap_inline_and_profile_shells_quickly() -> Result<()> {
    for (profile, verb) in [(StepProfile::Gui, "shell"), (StepProfile::Shell, "run")] {
        for pause in [false, true] {
            let dir = TempDir::new();
            let pids = dir.0.join("pids");
            let file = pids.display();
            let engine = Engine::replying(&format!(
                "receive\nrespond '{verb} \\\"sleep 1000 & echo $! > {file}; wait\\\"'\nreceive"
            ));
            let brain = Arc::new(
                engine
                    .brain(Arc::new(MockOsBackend::new()))
                    .with_shell_executor(Arc::new(LocalShellExecutor::default())),
            );
            let mut req = request("wait around");
            req.step_profile = Some(profile);
            let run = tokio::spawn({
                let brain = brain.clone();
                async move { brain.run_task(req, None).await }
            });
            let pid = timeout(Duration::from_secs(10), async {
                loop {
                    match fs::read_to_string(&pids) {
                        Ok(text) if text.ends_with('\n') => return text.trim().to_owned(),
                        _ => sleep(Duration::from_millis(10)).await,
                    }
                }
            })
            .await?;
            let stopped = Instant::now();
            if pause {
                brain.pause()?;
            } else {
                brain.stop()?;
            }
            while alive(&pid) {
                assert!(
                    stopped.elapsed() < Duration::from_millis(600),
                    "{verb} pause={pause}: child {pid} survived"
                );
                sleep(Duration::from_millis(10)).await;
            }
            timeout(Duration::from_secs(5), run).await???;
        }
    }
    Ok(())
}

#[tokio::test]
async fn resume_keeps_the_profile_and_computer_of_the_original_run() -> Result<()> {
    let engine = Engine::replying("receive\nrespond 'fail \\\"later\\\"'");
    for (text, profile) in [
        ("파일 정리해줘", StepProfile::Gui),
        ("read the headline", StepProfile::Browser),
    ] {
        let brain = Arc::new(
            engine
                .brain(Arc::new(MockOsBackend::new()))
                .with_browser_executor(Arc::new(MockBrowserExecutor::new([]))),
        );
        let state = RuntimeState::new(brain.clone());
        let owner = Principal::local("local");
        let saved = || {
            let cp = brain.latest_checkpoint(&owner).unwrap();
            (cp.run_id, cp.step_profile, cp.computer_id)
        };
        let mut req = request(text);
        req.step_profile = Some(profile);
        req.computer_id = Some("mac-b".into());
        brain.run_task(req, None).await?;
        let (first, kept, computer) = saved();
        assert_eq!((kept, computer.as_deref()), (profile, Some("mac-b")));

        brain.resume_task(Some(&first), None, None, None).await?;
        let (second, kept, computer) = saved();
        assert_ne!(first, second);
        assert_eq!((kept, computer.as_deref()), (profile, Some("mac-b")));

        state
            .resume_run(owner.clone(), Default::default())
            .await
            .map_err(|(code, body)| anyhow::anyhow!("{code}: {}", body.0))?;
        timeout(Duration::from_secs(5), async {
            while saved().0 == second {
                sleep(Duration::from_millis(5)).await;
            }
        })
        .await?;
        let (_, kept, computer) = saved();
        assert_eq!((kept, computer.as_deref()), (profile, Some("mac-b")));
        state.shutdown().await?;
    }
    Ok(())
}

#[tokio::test]
async fn mcp_run_advertises_the_step_profile() -> Result<()> {
    let state = RuntimeState::new(StarfallBrain::new(
        Arc::new(MockOsBackend::new()),
        BrainConfig::default(),
    ));
    let listed = crate::mcp::handle_request(
        &state,
        json!({"jsonrpc":"2.0","id":1,"method":"tools/list"}),
    )
    .await
    .unwrap();
    let run = listed["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|tool| tool["name"] == "starfall_run")
        .unwrap();
    assert_eq!(
        run["inputSchema"]["properties"]["step_profile"]["enum"],
        json!(["gui", "browser", "shell"])
    );
    Ok(())
}

#[test]
fn two_handles_adding_concurrently_keep_every_entry() -> Result<()> {
    let dir = TempDir::new();
    let path = dir.0.join("memo.json");
    let handles = [
        MemoStore::with_path(path.clone())?,
        MemoStore::with_path(path.clone())?,
    ];
    std::thread::scope(|scope| {
        for (writer, store) in handles.iter().enumerate() {
            scope.spawn(move || {
                for i in 0..20 {
                    store
                        .add(MemoKind::Note, &format!("{writer}-{i}"), false, None)
                        .unwrap();
                }
            });
        }
    });
    assert_eq!(MemoStore::with_path(path)?.len(), 40);
    Ok(())
}

#[test]
fn a_corrupt_store_is_reported_and_left_intact() -> Result<()> {
    let dir = TempDir::new();
    let memo_path = dir.0.join("memo.json");
    let skill_path = dir.0.join("skills.json");
    let memo = MemoStore::with_path(memo_path.clone())?;
    let skills = SkillCache::with_path(skill_path.clone())?;
    for path in [&memo_path, &skill_path] {
        fs::write(path, "{not json")?;
    }
    assert!(MemoStore::with_path(memo_path.clone()).is_err());
    assert!(SkillCache::with_path(skill_path.clone()).is_err());
    assert!(memo.add(MemoKind::Note, "kept", false, None).is_err());
    assert!(memo.clear_all().is_err());
    assert!(skills.invalidate_task("anything").is_err());
    for path in [&memo_path, &skill_path] {
        assert_eq!(fs::read_to_string(path)?, "{not json");
    }
    Ok(())
}

#[cfg(unix)]
#[test]
fn an_unwritable_directory_fails_the_write() -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let dir = TempDir::new();
    let store = MemoStore::with_path(dir.0.join("memo.json"))?;
    store.add(MemoKind::Note, "first", false, None)?;
    fs::set_permissions(&dir.0, fs::Permissions::from_mode(0o500))?;
    let added = store.add(MemoKind::Note, "second", false, None);
    fs::set_permissions(&dir.0, fs::Permissions::from_mode(0o700))?;
    assert!(added.is_err());
    assert_eq!(store.len(), 1);
    assert_eq!(MemoStore::with_path(dir.0.join("memo.json"))?.len(), 1);
    Ok(())
}

#[tokio::test]
async fn a_memo_that_cannot_be_saved_is_surfaced() -> Result<()> {
    let dir = TempDir::new();
    let path = dir.0.join("memo.json");
    let memo = MemoStore::with_path(path.clone())?;
    fs::write(&path, "{not json")?;
    let engine = Engine::replying("receive\nrespond 'note \\\"remember\\\"\\ndone \\\"ok\\\"'");
    let brain = engine
        .brain(Arc::new(MockOsBackend::new()))
        .with_memo_store(memo);
    let mut events = brain.subscribe();
    let status = brain.run_task(request("take a note"), None).await?;
    assert_eq!(status.state, RunState::Done, "{status:?}");
    let mut surfaced = false;
    while let Ok(event) = events.try_recv() {
        surfaced |= matches!(
            event,
            SessionEvent::Say { text } if text.starts_with("Memo not saved")
        );
    }
    assert!(surfaced);
    Ok(())
}

#[test]
fn skills_typing_into_a_sensitive_target_are_not_cached() -> Result<()> {
    let skills = SkillCache::new();
    for command in [
        ActionCommand::TypeTarget {
            target: "API token".into(),
            text: "abc".into(),
        },
        ActionCommand::PasteTarget {
            target: "Password".into(),
            text: "abc".into(),
        },
    ] {
        skills.record_success("fill the form", "Browser", &[command])?;
    }
    assert_eq!(skills.skill_count(), 0);
    Ok(())
}
