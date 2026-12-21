use sf_overlay::{OverlayCommand, OverlayPhase};
use sf_protocol::{Point, Rect};
use std::io::Write;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

fn wait_exit_bounded(mut child: Child, timeout: Duration) -> i32 {
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return status.code().unwrap_or(-1),
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    panic!("starfall-overlay did not exit within {timeout:?}");
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(err) => panic!("try_wait failed: {err}"),
        }
    }
}

#[test]
fn daemon_exits_zero_on_quit_command() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_starfall-overlay"))
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn starfall-overlay");
    {
        let mut stdin = child.stdin.take().unwrap();
        let _ = stdin.write_all(b"{\"type\":\"quit\"}\n");
        let _ = stdin.flush();
    }
    assert_eq!(wait_exit_bounded(child, Duration::from_secs(3)), 0);
}

#[test]
fn daemon_exits_zero_on_immediate_eof() {
    let child = Command::new(env!("CARGO_BIN_EXE_starfall-overlay"))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn starfall-overlay");
    assert_eq!(wait_exit_bounded(child, Duration::from_secs(3)), 0);
}

fn spawn_piped() -> Child {
    Command::new(env!("CARGO_BIN_EXE_starfall-overlay"))
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn starfall-overlay")
}

fn assert_outlives(lines: &[&[u8]]) {
    let mut child = spawn_piped();
    let mut stdin = child.stdin.take().unwrap();
    for line in lines {
        stdin.write_all(line).unwrap();
        stdin.write_all(b"\n").unwrap();
    }
    stdin.flush().unwrap();
    std::thread::sleep(Duration::from_millis(200));
    assert!(
        child.try_wait().unwrap().is_none(),
        "daemon stopped reading"
    );
    for _ in 0..2000 {
        stdin
            .write_all(b"{\"type\":\"hide\"}\n")
            .expect("parent must never see a broken pipe");
    }
    stdin.write_all(b"{\"type\":\"quit\"}\n").unwrap();
    stdin.flush().unwrap();
    assert_eq!(wait_exit_bounded(child, Duration::from_secs(3)), 0);
    drop(stdin);
}

#[test]
fn daemon_survives_malformed_and_unknown_lines() {
    assert_outlives(&[
        b"",
        b"not json",
        b"{\"type\":\"dance\"}",
        b"{\"type\":\"show\"}",
        b"{\"type\":",
        b"[]",
    ]);
}

#[cfg(not(target_os = "macos"))]
#[test]
fn daemon_survives_bytes_that_are_not_utf8() {
    assert_outlives(&[b"\xff\xfe\x00"]);
}

#[test]
fn daemon_exits_zero_when_the_parent_closes_the_pipe_mid_line() {
    let mut child = spawn_piped();
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(b"{\"type\":\"hi").unwrap();
    drop(stdin);
    assert_eq!(wait_exit_bounded(child, Duration::from_secs(3)), 0);
}

#[test]
fn daemon_processes_show_hide_quit_cleanly() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_starfall-overlay"))
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn starfall-overlay");
    {
        let mut stdin = child.stdin.take().unwrap();
        let show = serde_json::to_string(&OverlayCommand::Show {
            display: Rect::new(0, 0, 1280, 800),
            window: Some(Rect::new(80, 80, 720, 480)),
            target: Some(Rect::new(220, 180, 120, 34)),
            cursor: None,
            click_ripple: false,
            gaze: None,
            phase: OverlayPhase::Acting,
            label: "✦ STARFALL · Click \"게시하기\" · 0.4s · Esc×2".to_string(),
            elapsed_ms: 400,
        })
        .unwrap();
        let _ = writeln!(stdin, "{show}");
        let _ = stdin.flush();
        std::thread::sleep(Duration::from_millis(40));
        let _ = writeln!(stdin, "{{\"type\":\"hide\"}}");
        let _ = writeln!(stdin, "{{\"type\":\"quit\"}}");
        let _ = stdin.flush();
    }
    assert_eq!(wait_exit_bounded(child, Duration::from_secs(3)), 0);
}

#[test]
fn daemon_processes_virtual_cursor_glide_and_click_ripple() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_starfall-overlay"))
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn starfall-overlay");
    {
        let mut stdin = child.stdin.take().unwrap();
        let show_click = serde_json::to_string(&OverlayCommand::Show {
            display: Rect::new(0, 0, 1280, 800),
            window: Some(Rect::new(80, 80, 720, 480)),
            target: Some(Rect::new(380, 290, 80, 40)),
            cursor: Some(Point { x: 420, y: 310 }),
            click_ripple: true,
            gaze: Some(Point { x: 240, y: 580 }),
            phase: OverlayPhase::Acting,
            label: "✦ STARFALL · Click".to_string(),
            elapsed_ms: 120,
        })
        .unwrap();
        let _ = writeln!(stdin, "{show_click}");
        let _ = stdin.flush();
        std::thread::sleep(Duration::from_millis(50));

        let show_glide = serde_json::to_string(&OverlayCommand::Show {
            display: Rect::new(0, 0, 1280, 800),
            window: Some(Rect::new(80, 80, 720, 480)),
            target: Some(Rect::new(640, 400, 80, 40)),
            cursor: Some(Point { x: 680, y: 420 }),
            click_ripple: false,
            gaze: None,
            phase: OverlayPhase::Done,
            label: "✦ STARFALL · Move".to_string(),
            elapsed_ms: 280,
        })
        .unwrap();
        let _ = writeln!(stdin, "{show_glide}");
        let _ = stdin.flush();
        std::thread::sleep(Duration::from_millis(50));

        let _ = writeln!(stdin, "{{\"type\":\"hide\"}}");
        let _ = writeln!(stdin, "{{\"type\":\"quit\"}}");
        let _ = stdin.flush();
    }
    assert_eq!(wait_exit_bounded(child, Duration::from_secs(3)), 0);
}

#[cfg(target_os = "macos")]
#[test]
fn overlay_handle_spawn_send_quit_and_drop() {
    use sf_overlay::OverlayHandle;
    use std::sync::Mutex;

    static ENV_LOCK: Mutex<()> = Mutex::new(());
    let _guard = ENV_LOCK.lock().unwrap();
    let prev_bin = std::env::var_os("STARFALL_OVERLAY_BIN");
    let prev_no = std::env::var_os("STARFALL_NO_OVERLAY");
    unsafe {
        std::env::remove_var("STARFALL_NO_OVERLAY");
        std::env::set_var(
            "STARFALL_OVERLAY_BIN",
            env!("CARGO_BIN_EXE_starfall-overlay"),
        );
    }

    let handle = OverlayHandle::spawn();
    assert!(handle.is_active());
    let cloned = handle.clone();
    handle.show(
        Rect::new(0, 0, 1280, 800),
        Some(Rect::new(100, 100, 600, 400)),
        Some(Rect::new(200, 200, 100, 32)),
        OverlayPhase::SkillReplay,
        "✦ STARFALL · Replay",
        120,
    );
    handle.show_with_cursor(
        Rect::new(0, 0, 1280, 800),
        Some(Rect::new(100, 100, 600, 400)),
        Some(Rect::new(380, 290, 80, 40)),
        Some(Point { x: 420, y: 310 }),
        true,
        OverlayPhase::Acting,
        "✦ STARFALL · Click",
        180,
    );
    handle.show_bot(
        Rect::new(0, 0, 1280, 800),
        Some(Rect::new(100, 100, 600, 400)),
        Some(Rect::new(380, 290, 80, 40)),
        Some(Point { x: 420, y: 310 }),
        true,
        Some(Point { x: 220, y: 600 }),
        OverlayPhase::Acting,
        "✦ STARFALL · Bot Gaze",
        200,
    );
    cloned.hide();
    cloned.send(&OverlayCommand::Quit);
    assert!(!handle.is_active());
    handle.show(
        Rect::new(0, 0, 1280, 800),
        None,
        None,
        OverlayPhase::Done,
        "Done",
        200,
    );
    drop(cloned);
    drop(handle);

    match prev_bin {
        Some(val) => unsafe {
            std::env::set_var("STARFALL_OVERLAY_BIN", val);
        },
        None => unsafe {
            std::env::remove_var("STARFALL_OVERLAY_BIN");
        },
    }
    match prev_no {
        Some(val) => unsafe {
            std::env::set_var("STARFALL_NO_OVERLAY", val);
        },
        None => unsafe {
            std::env::remove_var("STARFALL_NO_OVERLAY");
        },
    }
}
