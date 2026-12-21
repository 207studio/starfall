use anyhow::{Context, Result, bail};
use sf_protocol::{InputMode, RunState, SessionEvent, StepProfile, TaskRunRequest};
use sf_runtime::{
    BrainConfig, ConfirmBroker, LocalShellExecutor, RuntimeState, SkillCache, StarfallBrain,
    readiness::{evaluate_readiness_for, probe_host_snapshot},
};
use std::{
    env,
    io::{self, Write},
    net::SocketAddr,
    sync::Arc,
};

fn usage() -> &'static str {
    "Usage:
  starfall doctor [--json]
  starfall observe [--app <name>] [--vision] [--json]
  starfall run <task> [--mode drive|background|dry_run] [--engine <id>] [--model <id>]
                      [--app <name>] [--max-turns N] [--hard-max-turns N]
                      [--profile gui|auto|shell|browser] [--shell] [--fast] [--no-overlay]
                      [--no-skill-cache] [--yes] [--json]
  starfall act <action-line> [--mode drive|background|dry_run] [--app <name>] [--json]
  starfall bench [--json]
  starfall mcp [--mode drive|background|dry_run] [--shell]
  starfall serve [--bind 127.0.0.1:4210] [--mode drive|background|dry_run] [--shell]"
}

fn parse_mode(value: &str) -> Result<InputMode> {
    match value.to_ascii_lowercase().as_str() {
        "drive" => Ok(InputMode::Drive),
        "background" | "bg" => Ok(InputMode::Background),
        "dry_run" | "dry-run" | "dryrun" => Ok(InputMode::DryRun),
        other => bail!("unknown mode: {other}"),
    }
}

fn parse_profile(value: &str) -> Result<Option<StepProfile>> {
    match value.to_ascii_lowercase().as_str() {
        "auto" => Ok(None),
        "gui" => Ok(Some(StepProfile::Gui)),
        "shell" => Ok(Some(StepProfile::Shell)),
        "browser" => Ok(Some(StepProfile::Browser)),
        other => bail!("unknown profile: {other}"),
    }
}

fn build_brain(
    mode: InputMode,
    enable_shell: bool,
    use_skill_cache: bool,
    enable_overlay: bool,
) -> Arc<StarfallBrain> {
    let config = BrainConfig {
        mode,
        ..BrainConfig::default()
    };
    let mut brain = StarfallBrain::new(sf_os::default_backend(), config);
    if enable_shell {
        brain = brain.with_shell_executor(Arc::new(LocalShellExecutor::default()));
    }
    if use_skill_cache && let Some(path) = SkillCache::default_cache_path() {
        brain = brain.with_skill_cache(SkillCache::with_path(path));
    }
    if enable_overlay && mode == InputMode::Drive {
        brain = brain.with_overlay(sf_runtime::OverlayHandle::spawn());
    }
    Arc::new(brain)
}

fn next_arg(args: &mut std::vec::IntoIter<String>, flag: &str) -> Result<String> {
    args.next()
        .with_context(|| format!("missing value for {flag}"))
}

async fn cmd_doctor(args: Vec<String>) -> Result<()> {
    let json_out = args.iter().any(|a| a == "--json");
    let brain = build_brain(InputMode::Drive, false, false, false);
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

async fn cmd_observe(args: Vec<String>) -> Result<()> {
    let mut app = None;
    let mut vision = false;
    let mut json_out = false;
    let mut it = args.into_iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--app" => app = Some(next_arg(&mut it, "--app")?),
            "--vision" => vision = true,
            "--json" => json_out = true,
            other => bail!("unknown flag for observe: {other}"),
        }
    }
    let brain = build_brain(InputMode::Drive, false, false, false);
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

async fn cmd_act(args: Vec<String>) -> Result<()> {
    let mut mode = InputMode::Drive;
    let mut app = None;
    let mut json_out = false;
    let mut parts = Vec::new();
    let mut it = args.into_iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--mode" => mode = parse_mode(&next_arg(&mut it, "--mode")?)?,
            "--app" => app = Some(next_arg(&mut it, "--app")?),
            "--json" => json_out = true,
            other if other.starts_with("--") => bail!("unknown flag for act: {other}"),
            _ => parts.push(arg),
        }
    }
    let line = parts.join(" ");
    let cmd = sf_engine::parse_line(&line)
        .with_context(|| format!("invalid action syntax: {line:?}"))?;
    let brain = build_brain(mode, true, false, false);
    let status = brain.act(cmd, mode, app, None).await?;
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

async fn cmd_run(args: Vec<String>) -> Result<()> {
    let mut mode = InputMode::Drive;
    let mut engine = None;
    let mut model = None;
    let mut target_app = None;
    let mut max_turns = 12u32;
    let mut hard_max_turns = Some(32u32);
    let mut profile: Option<StepProfile> = Some(StepProfile::Gui);
    let mut enable_shell = false;
    let mut use_skill_cache = true;
    let mut fast = false;
    let mut no_overlay = false;
    let mut auto_confirm = false;
    let mut json_out = false;
    let mut task_parts = Vec::new();
    let mut it = args.into_iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--mode" => mode = parse_mode(&next_arg(&mut it, "--mode")?)?,
            "--engine" => engine = Some(next_arg(&mut it, "--engine")?),
            "--model" => model = Some(next_arg(&mut it, "--model")?),
            "--app" => target_app = Some(next_arg(&mut it, "--app")?),
            "--max-turns" => {
                max_turns = next_arg(&mut it, "--max-turns")?
                    .parse()
                    .context("invalid --max-turns")?;
            }
            "--hard-max-turns" => {
                hard_max_turns = Some(
                    next_arg(&mut it, "--hard-max-turns")?
                        .parse()
                        .context("invalid --hard-max-turns")?,
                );
            }
            "--profile" => profile = parse_profile(&next_arg(&mut it, "--profile")?)?,
            "--shell" => enable_shell = true,
            "--fast" => fast = true,
            "--no-overlay" => no_overlay = true,
            "--no-skill-cache" => use_skill_cache = false,
            "--yes" | "-y" => auto_confirm = true,
            "--json" => json_out = true,
            other if other.starts_with("--") => bail!("unknown flag for run: {other}"),
            _ => task_parts.push(arg),
        }
    }
    let task = task_parts.join(" ").trim().to_owned();
    if task.is_empty() {
        bail!("task text is required\n\n{}", usage());
    }
    let brain = build_brain(mode, enable_shell, use_skill_cache, !no_overlay);
    if fast && model.is_none() {
        let chosen = engine.as_deref().unwrap_or("auto");
        let is_codex = chosen == "codex"
            || (chosen == "auto"
                && brain.doctor_report().recommended_engine.as_deref() == Some("codex"));
        if is_codex {
            model = Some("gpt-6.2-sol".into());
        }
    }
    let broker = ConfirmBroker::new();
    let mut events = brain.subscribe();
    let broker_for_events = broker.clone();
    let quiet = json_out;
    let event_task = tokio::spawn(async move {
        while let Ok(ev) = events.recv().await {
            match ev {
                SessionEvent::CommandPlanned { seq, command } if !quiet => {
                    eprintln!("[#{seq}] plan: {:?}", command);
                }
                SessionEvent::CommandExecuted {
                    seq,
                    ok,
                    via,
                    error,
                    ..
                } if !quiet => {
                    if ok {
                        eprintln!("[#{seq}] ok ({via})");
                    } else {
                        eprintln!(
                            "[#{seq}] failed ({via}): {}",
                            error.as_deref().unwrap_or("error")
                        );
                    }
                }
                SessionEvent::Say { text } if !quiet => {
                    eprintln!("[say] {text}");
                }
                SessionEvent::BudgetAdjusted {
                    previous_limit,
                    new_limit,
                    ..
                } if !quiet => {
                    eprintln!("[budget] extended {previous_limit} -> {new_limit}");
                }
                SessionEvent::ConfirmationRequired {
                    confirmation_id,
                    command,
                    verdict,
                    ..
                } => {
                    if auto_confirm {
                        if !quiet {
                            eprintln!("[confirm] auto-approved: {:?} ({})", command, verdict.reason);
                        }
                        broker_for_events.confirm(&confirmation_id, true);
                    } else {
                        let broker = broker_for_events.clone();
                        tokio::task::spawn_blocking(move || {
                            eprint!(
                                "[confirm] Allow {:?} ({})? [y/N]: ",
                                command, verdict.reason
                            );
                            let _ = io::stderr().flush();
                            let mut line = String::new();
                            let allow = io::stdin().read_line(&mut line).is_ok()
                                && matches!(line.trim().to_ascii_lowercase().as_str(), "y" | "yes");
                            broker.confirm(&confirmation_id, allow);
                        });
                    }
                }
                _ => {}
            }
        }
    });

    let brain_stop = brain.clone();
    let ctrl_c = tokio::spawn(async move {
        if tokio::signal::ctrl_c().await.is_ok() {
            let _ = brain_stop.stop();
        }
    });

    let req = TaskRunRequest {
        task,
        mode,
        engine,
        model,
        target_app,
        max_turns,
        max_turns_hard: hard_max_turns.map(|cap| cap.max(max_turns)),
        max_context_tokens: None,
        stagnation_limit: None,
        resume_run_id: None,
        computer_id: None,
        step_profile: profile,
    };
    let status = brain.run_task(req, Some(broker)).await?;
    ctrl_c.abort();
    event_task.abort();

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

async fn cmd_bench(args: Vec<String>) -> Result<()> {
    let json_out = args.iter().any(|a| a == "--json");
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
        report.workflow_total.median_us,
        report.workflow_total.min_us,
        report.workflow_total.max_us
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
    println!(
        "  ring_memory:         peak={} / {} bytes ({} frames)",
        report.ring_peak_payload_bytes, report.ring_capacity_bytes, report.ring_frames_pushed
    );
    Ok(())
}

async fn cmd_mcp(args: Vec<String>) -> Result<()> {
    let mut mode = InputMode::Drive;
    let mut enable_shell = false;
    let mut it = args.into_iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--mode" => mode = parse_mode(&next_arg(&mut it, "--mode")?)?,
            "--shell" => enable_shell = true,
            other => bail!("unknown flag for mcp: {other}"),
        }
    }
    let state = Arc::new(RuntimeState::new(build_brain(
        mode,
        enable_shell,
        true,
        false,
    )));
    sf_runtime::mcp::run_stdio(state).await
}

async fn cmd_serve(args: Vec<String>) -> Result<()> {
    let mut bind: SocketAddr = "127.0.0.1:4210".parse()?;
    let mut mode = InputMode::Drive;
    let mut enable_shell = false;
    let mut it = args.into_iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--bind" => bind = next_arg(&mut it, "--bind")?.parse()?,
            "--mode" => mode = parse_mode(&next_arg(&mut it, "--mode")?)?,
            "--shell" => enable_shell = true,
            other => bail!("unknown flag for serve: {other}"),
        }
    }
    let state = Arc::new(RuntimeState::new(build_brain(
        mode,
        enable_shell,
        true,
        false,
    )));
    sf_runtime::serve(state, bind, None).await
}

#[tokio::main]
async fn main() -> Result<()> {
    let mut args: Vec<String> = env::args().skip(1).collect();
    if args.is_empty() || matches!(args[0].as_str(), "-h" | "--help" | "help") {
        println!("{}", usage());
        return Ok(());
    }
    let cmd = args.remove(0);
    match cmd.as_str() {
        "doctor" => cmd_doctor(args).await,
        "observe" => cmd_observe(args).await,
        "run" => cmd_run(args).await,
        "act" => cmd_act(args).await,
        "bench" => cmd_bench(args).await,
        "mcp" => cmd_mcp(args).await,
        "serve" => cmd_serve(args).await,
        other => bail!("unknown subcommand: {other}\n\n{}", usage()),
    }
}
