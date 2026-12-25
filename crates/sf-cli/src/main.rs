mod args;
mod events;

use anyhow::{Context, Result};
use args::{Command, MemoCommand, RunOptions, USAGE};
use events::{Notice, watch_events};
use sf_engine::select_engine;
use sf_protocol::{ActionCommand, EngineStatus, InputMode, RunState, SessionEvent, TaskRunRequest};
use sf_runtime::{
    BrainConfig, ConfirmBroker, HumanInputBroker, LocalShellExecutor, MemoStore, RuntimeState,
    SkillCache, StarfallBrain,
    readiness::{evaluate_readiness_for, probe_host_snapshot},
};
use std::{
    env,
    future::Future,
    io::{self, IsTerminal, Write},
    net::SocketAddr,
    path::PathBuf,
    sync::Arc,
};

fn bare_brain() -> StarfallBrain {
    StarfallBrain::new(sf_os::default_backend(), BrainConfig::default())
}

fn agent_brain(
    mode: InputMode,
    enable_shell: bool,
    use_skill_cache: bool,
    enable_overlay: bool,
) -> Result<Arc<StarfallBrain>> {
    let config = BrainConfig {
        mode,
        ..BrainConfig::default()
    };
    let mut brain = StarfallBrain::new(sf_os::default_backend(), config);
    if enable_shell {
        brain = brain.with_shell_executor(Arc::new(LocalShellExecutor::default()));
    }
    if use_skill_cache && let Some(path) = SkillCache::default_cache_path() {
        brain = brain.with_skill_cache(SkillCache::with_path(path)?);
    }
    if let Some(path) = MemoStore::default_path() {
        brain = brain.with_memo_store(MemoStore::with_path(path)?);
    }
    if enable_overlay && mode == InputMode::Drive {
        brain = brain.with_overlay(sf_runtime::OverlayHandle::spawn());
    }
    Ok(Arc::new(brain))
}

async fn stop_on_interrupt<T>(
    brain: &Arc<StarfallBrain>,
    interrupt: impl Future<Output = io::Result<()>> + Send + 'static,
    work: impl Future<Output = T>,
) -> T {
    let stopper = brain.clone();
    let watcher = tokio::spawn(async move {
        if interrupt.await.is_ok()
            && let Err(error) = stopper.stop()
        {
            eprintln!("Input release failed: {error}");
        }
    });
    let out = work.await;
    watcher.abort();
    let _ = watcher.await;
    out
}

async fn cmd_doctor(json_out: bool) -> Result<()> {
    let brain = bare_brain();
    let report = brain.doctor_report();
    let snap = probe_host_snapshot().await;
    let readiness = evaluate_readiness_for(&report.permissions, &snap, "Starfall");
    if json_out {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "os": report.os,
                "arch": report.arch,
                "permissions": report.permissions,
                "engines": report.engines,
                "recommended_engine": report.recommended_engine,
                "first_run_clicks_required": report.first_run_clicks_required,
                "readiness": readiness,
            }))?
        );
        return Ok(());
    }
    println!("OS: {} ({})", report.os, report.arch);
    println!(
        "Readiness: live={} away={} ({})",
        readiness.ready_for_live, readiness.ready_for_away, readiness.headline
    );
    println!(
        "Permissions: accessibility={} screen_recording={} input_monitoring={} tier0_ax_ready={}",
        report.permissions.accessibility,
        report.permissions.screen_recording,
        report.permissions.input_monitoring,
        report.permissions.tier0_ax_ready
    );
    if !report.permissions.note.is_empty() {
        println!("Note: {}", report.permissions.note);
    }
    println!(
        "Recommended engine: {}",
        report.recommended_engine.as_deref().unwrap_or("none")
    );
    for engine in &report.engines {
        let status = if engine.auth_ready {
            "ready"
        } else if engine.installed {
            "installed (unauthenticated)"
        } else {
            "not installed"
        };
        println!(
            "  - {} (priority={}, transport={:?}): {}",
            engine.id, engine.priority, engine.transport, status
        );
    }
    Ok(())
}

async fn cmd_observe(app: Option<String>, vision: bool, json_out: bool) -> Result<()> {
    let brain = bare_brain();
    let (tree, packet, text) = brain.observe(app.as_deref(), vision)?;
    if json_out {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "app_name": tree.app_name,
                "app_pid": tree.app_pid,
                "window_title": tree.window_title,
                "display": tree.display,
                "node_count": tree.nodes.len(),
                "nodes": tree.nodes,
                "packet": packet,
                "text": text,
            }))?
        );
    } else {
        println!(
            "App: {} (pid={}) Window: {:?}",
            tree.app_name, tree.app_pid, tree.window_title
        );
        println!(
            "Display: {}x{} origin=({},{}) AX coverage: {:.2} Nodes: {}",
            tree.display.width_pt as i32,
            tree.display.height_pt as i32,
            tree.display.origin_x,
            tree.display.origin_y,
            packet.ax_coverage,
            tree.nodes.len()
        );
        println!("{text}");
    }
    Ok(())
}

async fn cmd_act(
    action: ActionCommand,
    mode: InputMode,
    app: Option<String>,
    json_out: bool,
) -> Result<()> {
    let brain = agent_brain(mode, true, false, false)?;
    let status = stop_on_interrupt(
        &brain,
        tokio::signal::ctrl_c(),
        brain.act(action, mode, app, None),
    )
    .await?;
    if json_out {
        println!("{}", serde_json::to_string_pretty(&status)?);
    } else {
        println!(
            "state={:?} stop_reason={:?} summary={:?} error={:?}",
            status.state, status.stop_reason, status.summary, status.error
        );
    }
    if status.state != RunState::Done {
        std::process::exit(1);
    }
    Ok(())
}

fn user_finished(read: io::Result<usize>, line: &str) -> bool {
    matches!(read, Ok(n) if n > 0) && !line.trim().eq_ignore_ascii_case("q")
}

fn apply_fast_mode(
    request: &mut TaskRunRequest,
    engines: &[EngineStatus],
    recommended: Option<&str>,
) {
    let explicit = request.engine.as_deref().filter(|id| *id != "auto");
    let pick = select_engine(engines, recommended, explicit, true);
    if explicit.is_none_or(|id| pick.engine == Some(id)) {
        let model = pick.model;
        if let Some(engine) = pick.engine.map(str::to_owned) {
            request.engine = Some(engine);
        }
        request.model = request.model.take().or_else(|| model.map(str::to_owned));
    }
}

fn ask_for_help(prompt: String, request_id: String, inputs: HumanInputBroker) {
    std::thread::spawn(move || {
        eprintln!("[도움 필요] {prompt}");
        let stdin = io::stdin();
        let completed = if stdin.is_terminal() {
            eprint!("직접 마친 뒤 Enter를 눌러 주세요 (그만두려면 q): ");
            let _ = io::stderr().flush();
            let mut line = String::new();
            let read = stdin.read_line(&mut line);
            user_finished(read, &line)
        } else {
            eprintln!("대화형 터미널이 아니라서 답을 받을 수 없어 작업을 멈춰요.");
            false
        };
        inputs.resolve(&request_id, completed);
    });
}

fn ask_to_confirm(action: String, reason: String, id: String, broker: ConfirmBroker) {
    std::thread::spawn(move || {
        eprint!("[confirm] Allow {action} ({reason})? [y/N]: ");
        let _ = io::stderr().flush();
        let mut line = String::new();
        let allow = io::stdin().read_line(&mut line).is_ok()
            && matches!(line.trim().to_ascii_lowercase().as_str(), "y" | "yes");
        broker.confirm(&id, allow);
    });
}

fn report_progress(event: SessionEvent) {
    match event {
        SessionEvent::CommandPlanned { seq, command } => {
            eprintln!("[#{seq}] plan: {:?}", command);
        }
        SessionEvent::CommandExecuted {
            seq,
            ok,
            via,
            error,
            ..
        } => {
            if ok {
                eprintln!("[#{seq}] ok ({via})");
            } else {
                eprintln!(
                    "[#{seq}] failed ({via}): {}",
                    error.as_deref().unwrap_or("error")
                );
            }
        }
        SessionEvent::Say { text } => {
            eprintln!("[say] {text}");
        }
        SessionEvent::BudgetAdjusted {
            previous_limit,
            new_limit,
            ..
        } => {
            eprintln!("[budget] extended {previous_limit} -> {new_limit}");
        }
        _ => {}
    }
}

async fn cmd_run(options: RunOptions) -> Result<()> {
    let RunOptions {
        mut request,
        shell,
        skill_cache,
        fast,
        overlay,
        yes,
        json: json_out,
    } = options;
    let brain = agent_brain(request.mode, shell, skill_cache, overlay)?;
    if fast {
        let report = brain.doctor_report();
        apply_fast_mode(
            &mut request,
            &report.engines,
            report.recommended_engine.as_deref(),
        );
    }
    let broker = ConfirmBroker::new();
    let events = brain.subscribe();
    let inputs = brain.human_inputs().clone();
    let event_broker = broker.clone();
    let event_task = tokio::spawn(async move {
        watch_events(events, &event_broker, &inputs, |notice| match notice {
            Notice::Progress(event) if !json_out => report_progress(*event),
            Notice::Progress(_) => {}
            Notice::Help { id, prompt } => ask_for_help(prompt, id, inputs.clone()),
            Notice::Confirm { id, action, reason } if yes => {
                if !json_out {
                    eprintln!("[confirm] auto-approved: {action} ({reason})");
                }
                event_broker.confirm(&id, true);
            }
            Notice::Confirm { id, action, reason } => {
                ask_to_confirm(action, reason, id, event_broker.clone());
            }
        })
        .await;
    });

    let status = stop_on_interrupt(
        &brain,
        tokio::signal::ctrl_c(),
        brain.run_task(request, Some(broker)),
    )
    .await;
    drop(brain);
    event_task.await?;
    let status = status?;

    if json_out {
        println!("{}", serde_json::to_string_pretty(&status)?);
    } else {
        println!(
            "State: {:?} (stop_reason={:?}, engine={}, turns={}, commands={})",
            status.state, status.stop_reason, status.engine, status.turn, status.commands_executed
        );
        if !status.summary.is_empty() {
            println!("Summary: {}", status.summary);
        }
        if let Some(err) = &status.error {
            eprintln!("Error: {err}");
        }
    }
    if status.state != RunState::Done {
        std::process::exit(1);
    }
    Ok(())
}

async fn cmd_bench(json_out: bool) -> Result<()> {
    let report = tokio::task::spawn_blocking(sf_runtime::run_benchmarks).await??;
    if json_out {
        println!("{}", serde_json::to_string_pretty(&report)?);
        return Ok(());
    }
    println!(
        "Starfall Bench ({}/{}, debug={}, trials={})",
        report.os, report.arch, report.debug, report.trials
    );
    println!(
        "  semantic_per_step:   median={:.2}us (min={:.2}, max={:.2})",
        report.semantic_per_step.median_us,
        report.semantic_per_step.min_us,
        report.semantic_per_step.max_us
    );
    println!(
        "  workflow_total:      median={:.2}us (min={:.2}, max={:.2})",
        report.workflow_total.median_us, report.workflow_total.min_us, report.workflow_total.max_us
    );
    println!(
        "  change_gate/frame:   median={:.2}us (min={:.2}, max={:.2}) [{}x{}]",
        report.change_gate_per_frame.median_us,
        report.change_gate_per_frame.min_us,
        report.change_gate_per_frame.max_us,
        report.bgra_frame[0],
        report.bgra_frame[1]
    );
    println!(
        "  parser+safety+ref:   median={:.2}us (min={:.2}, max={:.2})",
        report.parser_safety_ref_per_command.median_us,
        report.parser_safety_ref_per_command.min_us,
        report.parser_safety_ref_per_command.max_us
    );
    println!(
        "  resolve_ko_en:       median={:.2}us (min={:.2}, max={:.2})",
        report.resolve_cross_lingual_per_query.median_us,
        report.resolve_cross_lingual_per_query.min_us,
        report.resolve_cross_lingual_per_query.max_us
    );
    println!(
        "  som_overlay/frame:   median={:.2}us (min={:.2}, max={:.2})",
        report.som_overlay_per_frame.median_us,
        report.som_overlay_per_frame.min_us,
        report.som_overlay_per_frame.max_us
    );
    println!(
        "  skill_cache_lookup:  median={:.2}us (min={:.2}, max={:.2})",
        report.skill_cache_lookup_per_query.median_us,
        report.skill_cache_lookup_per_query.min_us,
        report.skill_cache_lookup_per_query.max_us
    );
    println!(
        "  tokens:              starfall={} vs freefall={} vs skydive_1fps={}",
        report.estimated_tokens.starfall_tokens,
        report.estimated_tokens.freefall_baseline_tokens,
        report.estimated_tokens.skydive_1fps_tokens
    );
    println!(
        "  jpeg:                dirty={}B ({} tok) vs full={}B ({} tok)",
        report.dirty_jpeg_bytes,
        report.dirty_estimated_tokens,
        report.full_jpeg_bytes,
        report.full_estimated_tokens
    );
    Ok(())
}

fn open_memo_store(path: Option<PathBuf>) -> Result<MemoStore> {
    let path = path
        .filter(|path| path.is_absolute())
        .context("memo commands need HOME or USERPROFILE set to an absolute directory")?;
    MemoStore::with_path(path)
}

fn cmd_memo(command: MemoCommand) -> Result<()> {
    let store = open_memo_store(MemoStore::default_path())?;
    match command {
        MemoCommand::List => {
            let entries = store.list();
            if entries.is_empty() {
                println!("No memos stored.");
                return Ok(());
            }
            for e in entries {
                let pin = if e.pinned { "[PIN] " } else { "" };
                let app = e
                    .source_app
                    .as_deref()
                    .map(|a| format!(" ({a})"))
                    .unwrap_or_default();
                println!("{} {pin}[{}]{app} {}", e.id, e.kind.tag(), e.text);
            }
        }
        MemoCommand::Add { kind, text, pinned } => {
            let entry = store
                .add(kind, &text, pinned, None)?
                .context("memo text was empty or contained sensitive credentials")?;
            println!("Saved memo {} [{}]", entry.id, entry.kind.tag());
        }
        MemoCommand::Pin(id) => {
            let state = store
                .toggle_pin(&id)?
                .with_context(|| format!("memo not found: {id}"))?;
            println!("Memo {id} pinned={state}");
        }
        MemoCommand::Delete(id) => {
            if !store.delete(&id)? {
                anyhow::bail!("memo not found: {id}");
            }
            println!("Deleted memo {id}");
        }
        MemoCommand::Clear { all: true } => {
            store.clear_all()?;
            println!("Cleared all memos.");
        }
        MemoCommand::Clear { all: false } => {
            store.clear_unpinned()?;
            println!("Cleared unpinned memos.");
        }
    }
    Ok(())
}

fn cmd_hud(args: Vec<String>) -> Result<()> {
    let bin = env::var_os("STARFALL_HUD_BIN")
        .filter(|v| !v.is_empty())
        .map(std::path::PathBuf::from)
        .or_else(|| {
            env::current_exe()
                .ok()
                .and_then(|exe| exe.parent().map(|d| d.join("starfall-hud")))
                .filter(|p| p.is_file())
        })
        .unwrap_or_else(|| std::path::PathBuf::from("starfall-hud"));
    let status = std::process::Command::new(&bin)
        .args(args)
        .status()
        .with_context(|| format!("failed to launch {}", bin.display()))?;
    if !status.success() {
        std::process::exit(status.code().unwrap_or(1));
    }
    Ok(())
}

async fn cmd_mcp(mode: InputMode, shell: bool) -> Result<()> {
    let state = Arc::new(RuntimeState::new(agent_brain(mode, shell, true, false)?));
    sf_runtime::mcp::run_stdio(state).await
}

async fn cmd_serve(bind: SocketAddr, mode: InputMode, shell: bool) -> Result<()> {
    let state = Arc::new(RuntimeState::new(agent_brain(mode, shell, true, false)?));
    sf_runtime::serve(state, bind, None).await
}

#[tokio::main]
async fn main() -> Result<()> {
    match args::parse(env::args().skip(1).collect())? {
        Command::Help => {
            println!("{USAGE}");
            Ok(())
        }
        Command::Doctor { json } => cmd_doctor(json).await,
        Command::Observe { app, vision, json } => cmd_observe(app, vision, json).await,
        Command::Run(options) => cmd_run(*options).await,
        Command::Act {
            action,
            mode,
            app,
            json,
        } => cmd_act(action, mode, app, json).await,
        Command::Memo(command) => cmd_memo(command),
        Command::Hud(args) => cmd_hud(args),
        Command::Bench { json } => cmd_bench(json).await,
        Command::Mcp { mode, shell } => cmd_mcp(mode, shell).await,
        Command::Serve { bind, mode, shell } => cmd_serve(bind, mode, shell).await,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_enter_resumes_while_q_eof_and_read_errors_decline() {
        assert!(user_finished(Ok(1), "\n"));
        assert!(user_finished(Ok(5), "done\n"));
        assert!(!user_finished(Ok(2), "q\n"));
        assert!(!user_finished(Ok(2), "Q\n"));
        assert!(!user_finished(Ok(0), ""));
        assert!(!user_finished(Err(io::ErrorKind::BrokenPipe.into()), ""));
    }

    fn engine(id: &str, ready: bool) -> EngineStatus {
        EngineStatus {
            id: id.into(),
            display_name: id.into(),
            binary: id.into(),
            transport: sf_protocol::EngineTransport::JsonRpc,
            installed: ready,
            auth_ready: ready,
            subscription_zero_token: ready,
            resolved_path: None,
            priority: 1,
        }
    }

    #[test]
    fn fast_mode_never_replaces_an_explicit_engine() {
        let engines = [engine("aether", true), engine("codex", false)];
        let fast = |preferred: Option<&str>| {
            let mut request = TaskRunRequest {
                engine: preferred.map(str::to_owned),
                ..Default::default()
            };
            apply_fast_mode(&mut request, &engines, None);
            (request.engine, request.model)
        };
        let aether = (Some("aether".into()), Some("gpt-6-luna".into()));
        assert_eq!(fast(None), aether);
        assert_eq!(fast(Some("auto")), aether);
        assert_eq!(fast(Some("codex")), (Some("codex".into()), None));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn an_interrupt_stops_the_run_and_returns_its_final_status() {
        let brain = Arc::new(StarfallBrain::new(
            Arc::new(sf_os::MockOsBackend::new()),
            BrainConfig::default(),
        ));
        let started = std::time::Instant::now();
        let status = stop_on_interrupt(
            &brain,
            async {
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                Ok(())
            },
            brain.act(
                ActionCommand::Wait { ms: 8_000 },
                InputMode::Drive,
                None,
                None,
            ),
        )
        .await
        .unwrap();
        assert_eq!(status.state, RunState::Stopped);
        assert!(started.elapsed() < std::time::Duration::from_secs(4));
    }
}
