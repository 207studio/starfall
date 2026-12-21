use crate::{BrainConfig, SkillCache, StarfallBrain};
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use sf_engine::{LineCommandParser, TokenLedger};
use sf_os::{MockOsBackend, OsBackend, default_backend};
use sf_perception::{
    BoundedFrameRing, ChangeGate, FREEFALL_TOKENS_PER_TURN, FrameEntry, PerceptionEngine,
    PixelFormat, TargetResolution, encode_dirty_tile, encode_full_keyframe, encode_som_overlay,
    resolve_ax_target,
};
use sf_protocol::{ActionCommand, InputMode, MouseButton, Rect, SafetyAction, UiTreeSnapshot};
use sf_safety::SafetyGate;
use std::{hint::black_box, time::Instant};

const WIDTH: u32 = 2560;
const HEIGHT: u32 = 1600;
const STRIDE: usize = WIDTH as usize * 4;
const TRIALS: usize = 5;
const RING_LIMIT: usize = 8 * 1024 * 1024;

#[derive(Debug, Serialize)]
pub struct Timing {
    pub median_us: f64,
    pub min_us: f64,
    pub max_us: f64,
}

impl Timing {
    fn from(mut times: [f64; TRIALS]) -> Self {
        times.sort_by(f64::total_cmp);
        Self {
            median_us: times[TRIALS / 2],
            min_us: times[0],
            max_us: times[TRIALS - 1],
        }
    }
}

#[derive(Debug, Serialize)]
pub struct BenchmarkReport {
    pub os: &'static str,
    pub arch: &'static str,
    pub debug: bool,
    pub trials: usize,
    pub workflow_steps: usize,
    pub assumed_seconds_per_step: u32,
    pub semantic_per_step: Timing,
    pub workflow_total: Timing,
    pub estimated_tokens: TokenLedger,
    pub change_gate_per_frame: Timing,
    pub change_gate_grid: [u32; 2],
    pub bgra_frame: [u32; 2],
    pub dirty_rect: Rect,
    pub dirty_jpeg_bytes: usize,
    pub full_jpeg_bytes: usize,
    pub dirty_estimated_tokens: usize,
    pub full_estimated_tokens: usize,
    pub ring_frames_pushed: usize,
    pub ring_peak_payload_bytes: usize,
    pub ring_capacity_bytes: usize,
    pub parser_safety_ref_per_command: Timing,
    pub resolve_cross_lingual_per_query: Timing,
    pub som_overlay_per_frame: Timing,
    pub skill_cache_lookup_per_query: Timing,
    pub first_run_clicks: FirstRunClicks,
}

#[derive(Debug, Serialize)]
pub struct FirstRunClicks {
    pub starfall_doctor: u8,
    pub freefall_estimate: u8,
    pub openai_skydive_estimate: u8,
    pub scope: &'static str,
}

fn workflow() -> Result<(f64, f64, TokenLedger)> {
    let backend = MockOsBackend::new();
    let mut engine = PerceptionEngine::new();
    let mut ledger = TokenLedger::default();
    let mut elapsed = std::time::Duration::ZERO;
    let total = Instant::now();
    let mut tree = backend.capture_tree(Some("Directory"), 0)?;
    for query in ["J", "Je", "Jev", "Jev A", "Jev Adams"] {
        for action in [
            ActionCommand::TypeRef {
                target_ref: "@e1".into(),
                text: query.into(),
            },
            ActionCommand::ClickRef {
                target_ref: "@e2".into(),
                button: Default::default(),
                count: 1,
            },
        ] {
            let outcome = backend.execute(
                &action,
                InputMode::Background,
                Some(&tree),
                Some("Contacts"),
            )?;
            ensure!(outcome.ok, "Workflow dispatch failed");
            tree = backend.capture_tree(Some("Directory"), 0)?;
            let input = tree.clone();
            let start = Instant::now();
            let (packet, text) = engine.process(input, None, false)?;
            elapsed += start.elapsed();
            ensure!(
                packet.ax_coverage >= 0.35 && !text.is_empty() && text.contains(query),
                "Missing AX change"
            );
            ledger.record_turn(packet.estimated_tokens, 1000);
        }
    }
    ensure!(
        tree.nodes[3].value.as_deref() == Some("Results for Jev Adams"),
        "Wrong workflow result"
    );
    Ok((
        elapsed.as_secs_f64() * 1e6 / 10.0,
        total.elapsed().as_secs_f64() * 1e6,
        ledger,
    ))
}

fn command_latency(tree: &UiTreeSnapshot) -> Result<f64> {
    let mut parser = LineCommandParser::new();
    let start = Instant::now();
    for _ in 0..1000 {
        ensure!(
            parser.push(black_box("click @")).is_empty(),
            "Premature command"
        );
        let commands = parser.push(black_box("e2\n"));
        let [cmd] = commands.as_slice() else {
            anyhow::bail!("Invalid command stream")
        };
        let verdict = SafetyGate.assess(cmd, Some(tree));
        ensure!(verdict.action == SafetyAction::Allow, "Unexpected verdict");
        let id = cmd.target_ref().context("Missing ref")?;
        let node = tree
            .nodes
            .iter()
            .find(|n| n.enabled && n.ref_id == id)
            .context("Missing button")?;
        ensure!(black_box(node.bounds.center()).x == 700, "Wrong target");
    }
    Ok(start.elapsed().as_secs_f64() * 1e6 / 1000.0)
}

fn gate_latency(frames: &[Vec<u8>; 2]) -> Result<(f64, Rect)> {
    let mut gate = ChangeGate::new();
    let mut feed = |i: usize| {
        gate.feed(&frames[i], WIDTH, HEIGHT, STRIDE, PixelFormat::Bgra)
            .context("Missing dirty region")
    };
    ensure!(
        feed(0)?.bounding == Rect::new(0, 0, WIDTH, HEIGHT),
        "Missing initial frame"
    );
    let expected = feed(1)?.bounding;
    let start = Instant::now();
    for i in 0..12 {
        ensure!(
            black_box(feed(i % 2)?).bounding == expected,
            "Unstable change gate"
        );
    }
    Ok((start.elapsed().as_secs_f64() * 1e6 / 12.0, expected))
}

fn retina_frames() -> [Vec<u8>; 2] {
    let mut before = vec![255; HEIGHT as usize * STRIDE];
    for y in (80..1500).step_by(60) {
        for row in y..y + 8 {
            let start = row * STRIDE + 400;
            before[start..start + 5600]
                .as_chunks_mut::<4>()
                .0
                .fill([64, 72, 80, 255]);
        }
    }
    let mut after = before.clone();
    for y in 300..380 {
        let start = y * STRIDE + 400 * 4;
        after[start..start + 320 * 4]
            .as_chunks_mut::<4>()
            .0
            .fill([220, 120, 40, 255]);
    }
    [before, after]
}

fn jpeg_bytes(encoded: &str) -> usize {
    encoded.len() / 4 * 3 - (encoded.len() - encoded.trim_end_matches('=').len())
}

fn ring_peak() -> Result<usize> {
    let mut ring = BoundedFrameRing::default();
    let mut peak = 0;
    for seq in 0..500 {
        let entry = FrameEntry {
            seq,
            timestamp_ms: seq as i64 * 125,
            width: 256,
            height: 160,
            bytes: vec![seq as u8; 256 * 160 * 4],
        };
        ensure!(
            ring.push(entry) && ring.bytes_used() <= RING_LIMIT,
            "Ring exceeded budget or rejected frame"
        );
        peak = peak.max(ring.bytes_used());
    }
    ensure!(
        ring.latest().is_some_and(|f| f.seq == 499) && ring.len() < 500,
        "Ring did not roll over"
    );
    Ok(peak)
}

fn resolve_latency(tree: &UiTreeSnapshot) -> Result<f64> {
    let start = Instant::now();
    for _ in 0..500 {
        let hit = resolve_ax_target(black_box("검색 버튼"), tree, false);
        ensure!(
            matches!(hit, TargetResolution::Matched { .. }),
            "Missing cross-lingual match"
        );
    }
    Ok(start.elapsed().as_secs_f64() * 1e6 / 500.0)
}

fn som_latency(frame: &[u8], tree: &UiTreeSnapshot) -> Result<f64> {
    let start = Instant::now();
    let res = encode_som_overlay(
        frame,
        WIDTH,
        HEIGHT,
        STRIDE,
        PixelFormat::Bgra,
        Rect::new(0, 0, WIDTH, HEIGHT),
        tree,
        1280,
        80,
        36,
    )?;
    ensure!(
        !res.marks.is_empty() && res.jpeg_b64.starts_with("/9j/"),
        "Bad SoM overlay"
    );
    Ok(start.elapsed().as_secs_f64() * 1e6)
}

fn skill_cache_latency() -> Result<f64> {
    let cache = SkillCache::new();
    cache.record_success(
        "Open Calculator and compute 619 x 47",
        "Calculator",
        &[
            ActionCommand::OpenApp {
                app: "Calculator".into(),
            },
            ActionCommand::ClickTarget {
                target: "곱하기".into(),
                button: MouseButton::Left,
                count: 1,
            },
        ],
    );
    let start = Instant::now();
    for _ in 0..1000 {
        ensure!(
            black_box(cache.lookup_exact("Open Calculator and compute 619 x 47")).is_some(),
            "Missing cached skill"
        );
    }
    Ok(start.elapsed().as_secs_f64() * 1e6 / 1000.0)
}

pub fn run_benchmarks() -> Result<BenchmarkReport> {
    let frames = retina_frames();
    let tree = MockOsBackend::new().capture_tree(None, 0)?;
    let (_, _, estimated_tokens) = workflow()?;
    let (_, dirty_rect) = gate_latency(&frames)?;
    ensure!(
        dirty_rect == Rect::new(400, 300, 320, 80),
        "Wrong dirty tile"
    );
    command_latency(&tree)?;
    resolve_latency(&tree)?;
    som_latency(&frames[1], &tree)?;
    skill_cache_latency()?;
    let mut semantic = [0.0; TRIALS];
    let mut total = [0.0; TRIALS];
    let mut gate = [0.0; TRIALS];
    let mut commands = [0.0; TRIALS];
    let mut resolve = [0.0; TRIALS];
    let mut som = [0.0; TRIALS];
    let mut skill_lookup = [0.0; TRIALS];
    for i in 0..TRIALS {
        let (step, workflow_us, ledger) = workflow()?;
        ensure!(
            ledger.starfall_tokens == estimated_tokens.starfall_tokens,
            "Token count drifted"
        );
        semantic[i] = step;
        total[i] = workflow_us;
        gate[i] = gate_latency(&frames)?.0;
        commands[i] = command_latency(&tree)?;
        resolve[i] = resolve_latency(&tree)?;
        som[i] = som_latency(&frames[1], &tree)?;
        skill_lookup[i] = skill_cache_latency()?;
    }
    let (tile, bounds) = encode_dirty_tile(
        &frames[1],
        WIDTH,
        HEIGHT,
        STRIDE,
        PixelFormat::Bgra,
        dirty_rect,
        1280,
        80,
    )?;
    let (full, frame) = encode_full_keyframe(
        &frames[1],
        WIDTH,
        HEIGHT,
        STRIDE,
        PixelFormat::Bgra,
        1280,
        80,
    )?;
    ensure!(
        bounds == dirty_rect && tile.starts_with("/9j/") && full.starts_with("/9j/"),
        "Bad JPEG output"
    );
    let doctor = StarfallBrain::new(default_backend(), BrainConfig::default()).doctor_report();
    Ok(BenchmarkReport {
        os: std::env::consts::OS,
        arch: std::env::consts::ARCH,
        debug: cfg!(debug_assertions),
        trials: TRIALS,
        workflow_steps: 10,
        assumed_seconds_per_step: 1,
        semantic_per_step: Timing::from(semantic),
        workflow_total: Timing::from(total),
        estimated_tokens,
        change_gate_per_frame: Timing::from(gate),
        change_gate_grid: [256, 160],
        bgra_frame: [WIDTH, HEIGHT],
        dirty_rect,
        dirty_jpeg_bytes: jpeg_bytes(&tile),
        full_jpeg_bytes: jpeg_bytes(&full),
        dirty_estimated_tokens: (bounds.area() as usize * FREEFALL_TOKENS_PER_TURN)
            .div_ceil(frame.area() as usize),
        full_estimated_tokens: FREEFALL_TOKENS_PER_TURN,
        ring_frames_pushed: 500,
        ring_peak_payload_bytes: ring_peak()?,
        ring_capacity_bytes: RING_LIMIT,
        parser_safety_ref_per_command: Timing::from(commands),
        resolve_cross_lingual_per_query: Timing::from(resolve),
        som_overlay_per_frame: Timing::from(som),
        skill_cache_lookup_per_query: Timing::from(skill_lookup),
        first_run_clicks: FirstRunClicks {
            starfall_doctor: doctor.first_run_clicks_required,
            freefall_estimate: 3,
            openai_skydive_estimate: 1,
            scope: "In-app estimates excluding OS permissions and sign-in. Freefall selects Demo, Continue, Run a dry run. Skydive opens from the sidebar with the default shortcut and typed input.",
        },
    })
}
