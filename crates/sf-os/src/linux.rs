pub use crate::desktop::Desktop as LinuxBackend;

use crate::{CapabilityProbe, OpenableUrl, TextEntry, excluded};
use anyhow::{Context, Result, anyhow, bail, ensure};
use serde_json::{Value, json};
use sf_protocol::{
    ActionCommand, DisplayInfo, Key, MouseButton, PermissionState, Platform, Point, Rect,
};
use std::{
    collections::HashMap,
    ffi::{OsStr, OsString},
    fs,
    io::{Read, Write},
    os::unix::{
        fs::{DirBuilderExt, PermissionsExt},
        net::UnixDatagram,
        process::CommandExt,
    },
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus, Stdio},
    sync::{
        Mutex,
        atomic::{AtomicU64, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

const TOOL_TIMEOUT: Duration = Duration::from_secs(10);
const CLIPBOARD_TIMEOUT: Duration = Duration::from_secs(3);
const BRIDGE_TIMEOUT: Duration = Duration::from_secs(90);
const HEALTH_TIMEOUT: Duration = Duration::from_secs(4);
const FOCUS_SETTLE: Duration = Duration::from_millis(120);
const PASTE_SETTLE: Duration = Duration::from_millis(500);
const PIXELS_PER_NOTCH: u32 = 100;
const MAX_NOTCHES: u32 = 100;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Session {
    X11,
    Wayland,
    Headless,
}

impl Session {
    fn name(self) -> &'static str {
        match self {
            Self::X11 => "x11",
            Self::Wayland => "wayland",
            Self::Headless => "headless",
        }
    }
}

fn detect_session(wayland_display: Option<&OsStr>, display: Option<&OsStr>) -> Session {
    let set = |value: Option<&OsStr>| value.is_some_and(|v| !v.is_empty());
    if set(wayland_display) {
        Session::Wayland
    } else if set(display) {
        Session::X11
    } else {
        Session::Headless
    }
}

struct Host {
    session: Session,
    path: OsString,
    uinput: PathBuf,
}

impl Host {
    fn current() -> Self {
        Self {
            session: detect_session(
                std::env::var_os("WAYLAND_DISPLAY").as_deref(),
                std::env::var_os("DISPLAY").as_deref(),
            ),
            path: std::env::var_os("PATH").unwrap_or_default(),
            uinput: "/dev/uinput".into(),
        }
    }

    fn which(&self, name: &str) -> Option<PathBuf> {
        std::env::split_paths(&self.path)
            .map(|dir| dir.join(name))
            .find(|file| {
                fs::metadata(file).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
            })
    }

    fn install_hint(&self, package: Package) -> String {
        let manager = [
            ("apt-get", Manager::Apt),
            ("dnf", Manager::Dnf),
            ("pacman", Manager::Pacman),
            ("zypper", Manager::Zypper),
        ]
        .into_iter()
        .find_map(|(program, manager)| self.which(program).map(|_| manager));
        install_command(manager, package)
    }
}

#[derive(Clone, Copy)]
enum Manager {
    Apt,
    Dnf,
    Pacman,
    Zypper,
}

#[derive(Clone, Copy, Debug)]
enum Package {
    Python,
    Gi,
    Atspi,
    Xlib,
    Xdotool,
    Ydotool,
    Wtype,
    Xclip,
    WlClipboard,
    Grim,
    Scrot,
    Portal,
}

fn install_command(manager: Option<Manager>, package: Package) -> String {
    use Manager::*;
    let manager = manager.unwrap_or(Apt);
    let names = match (package, manager) {
        (Package::Python, Pacman) => "python",
        (Package::Python, _) => "python3",
        (Package::Gi, Apt) => "python3-gi gir1.2-gtk-3.0",
        (Package::Gi, Dnf) => "python3-gobject gtk3",
        (Package::Gi, Pacman) => "python-gobject gtk3",
        (Package::Gi, Zypper) => "python3-gobject python3-gobject-Gdk typelib-1_0-Gtk-3_0",
        (Package::Atspi, Apt) => "at-spi2-core gir1.2-atspi-2.0",
        (Package::Atspi, Zypper) => "at-spi2-core typelib-1_0-Atspi-2_0",
        (Package::Atspi, _) => "at-spi2-core",
        (Package::Xlib, Pacman) => "python-xlib",
        (Package::Xlib, Zypper) => "python3-python-xlib",
        (Package::Xlib, _) => "python3-xlib",
        (Package::Xdotool, _) => "xdotool",
        (Package::Ydotool, _) => "ydotool",
        (Package::Wtype, _) => "wtype",
        (Package::Xclip, _) => "xclip",
        (Package::WlClipboard, _) => "wl-clipboard",
        (Package::Grim, _) => "grim",
        (Package::Scrot, _) => "scrot",
        (Package::Portal, _) => "xdg-desktop-portal xdg-desktop-portal-gtk",
    };
    let install = match manager {
        Apt => "sudo apt install",
        Dnf => "sudo dnf install",
        Pacman => "sudo pacman -S",
        Zypper => "sudo zypper install",
    };
    format!("{install} {names}")
}

fn finish(child: &mut Child, timeout: Duration) -> Result<ExitStatus> {
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(status);
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            bail!("응답이 없어 중단했어요");
        }
        thread::sleep(Duration::from_millis(5));
    }
}

fn drain(source: Option<impl Read + Send + 'static>) -> thread::JoinHandle<Vec<u8>> {
    thread::spawn(move || {
        let mut bytes = Vec::new();
        if let Some(mut source) = source {
            let _ = source.read_to_end(&mut bytes);
        }
        bytes
    })
}

struct Output {
    status: ExitStatus,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

fn capture(command: &mut Command, input: Option<&[u8]>, timeout: Duration) -> Result<Output> {
    let mut child = command
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let stdout = drain(child.stdout.take());
    let stderr = drain(child.stderr.take());
    if let (Some(mut stdin), Some(input)) = (child.stdin.take(), input) {
        let input = input.to_vec();
        thread::spawn(move || stdin.write_all(&input));
    }
    let status = finish(&mut child, timeout)?;
    Ok(Output {
        status,
        stdout: stdout.join().unwrap_or_default(),
        stderr: stderr.join().unwrap_or_default(),
    })
}

fn run<S: AsRef<OsStr>>(
    program: &Path,
    args: &[S],
    input: Option<&[u8]>,
    timeout: Duration,
) -> Result<Vec<u8>> {
    let name = program.file_name().unwrap_or_default().to_string_lossy();
    let output = capture(Command::new(program).args(args), input, timeout)
        .with_context(|| format!("{name} 실행에 실패했어요"))?;
    ensure!(
        output.status.success(),
        "{name} 실행에 실패했어요 ({})",
        output.status
    );
    Ok(output.stdout)
}

fn feed(program: &Path, args: &[&str], input: &[u8]) -> Result<()> {
    let name = program.file_name().unwrap_or_default().to_string_lossy();
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .with_context(|| format!("{name} 실행에 실패했어요"))?;
    let sent = child
        .stdin
        .take()
        .context("no stdin")
        .and_then(|mut stdin| Ok(stdin.write_all(input)?));
    let status = finish(&mut child, CLIPBOARD_TIMEOUT)?;
    ensure!(status.success(), "{name} 실행에 실패했어요 ({status})");
    sent
}

fn bridge_failure(host: &Host, op: &str, stderr: &[u8], status: ExitStatus) -> anyhow::Error {
    let stderr = String::from_utf8_lossy(stderr);
    let code = stderr
        .lines()
        .rev()
        .find_map(|line| line.strip_prefix("starfall:"))
        .unwrap_or_default();
    let missing = |what: &str, package| {
        anyhow!(
            "{what} 없어서 화면을 다룰 수 없어요. 설치: {}",
            host.install_hint(package)
        )
    };
    match code.split_once(':') {
        Some(("missing", "gi")) => missing("PyGObject가", Package::Gi),
        Some(("missing", "atspi")) => missing("AT-SPI2가", Package::Atspi),
        Some(("missing", "xlib")) => missing("python-xlib가", Package::Xlib),
        Some(("missing", "display")) => anyhow!("그래픽 세션에 연결하지 못했어요"),
        Some(("say", message)) => anyhow!("{message}"),
        Some(("error", kind)) => anyhow!("desktop bridge failed for {op} ({kind})"),
        _ => anyhow!("desktop bridge failed for {op} ({status})"),
    }
}

fn bridge_within(host: &Host, mut request: Value, timeout: Duration) -> Result<Vec<u8>> {
    let python = host.which("python3").with_context(|| {
        format!(
            "python3를 찾지 못했어요. 설치: {}",
            host.install_hint(Package::Python)
        )
    })?;
    request["session"] = json!(host.session.name());
    let mut command = Command::new(python);
    command.args(["-I", "-c", BRIDGE]);
    if host.session == Session::X11 {
        command.env("GDK_SCALE", "1");
    }
    let output = capture(&mut command, Some(&serde_json::to_vec(&request)?), timeout)?;
    let op = request["op"].as_str().unwrap_or_default();
    if !output.status.success() {
        return Err(bridge_failure(host, op, &output.stderr, output.status));
    }
    Ok(output.stdout)
}

fn bridge(host: &Host, request: Value) -> Result<Vec<u8>> {
    bridge_within(host, request, BRIDGE_TIMEOUT)
}

fn health(host: &Host) -> Result<Value> {
    Ok(serde_json::from_slice(&bridge_within(
        host,
        json!({"op":"health"}),
        HEALTH_TIMEOUT,
    )?)?)
}

pub(super) fn invoke(request: Value) -> Result<Vec<u8>> {
    let host = Host::current();
    match request["op"].as_str() {
        Some("permissions") => Ok(serde_json::to_vec(&permissions(&host))?),
        Some("displays") => displays(&host, request),
        Some("windows") => windows(&host, request),
        Some("screen") => screen(&host, &request),
        Some("input") => input(&host, request),
        _ => bridge(&host, request),
    }
}

fn permissions(host: &Host) -> PermissionState {
    let probes = probes(host);
    let ready = |id: &str| probes.iter().any(|p| p.id == id && p.ready);
    let missing: Vec<&str> = probes
        .iter()
        .filter(|p| !p.ready)
        .map(|p| p.detail.as_str())
        .collect();
    PermissionState {
        accessibility: ready("linux.atspi"),
        screen_recording: ready("linux.capture"),
        input_monitoring: false,
        tier0_ax_ready: ready("linux.atspi"),
        note: if missing.is_empty() {
            format!("{} 준비됨", host.session.name())
        } else {
            missing.join(" / ")
        },
    }
}

pub(super) fn window_positions_are_known() -> bool {
    Host::current().session != Session::Wayland
}

pub(super) fn capability_probes() -> Vec<CapabilityProbe> {
    probes(&Host::current())
}

fn probe(
    id: &str,
    label: &str,
    state: std::result::Result<String, (String, Option<String>)>,
) -> CapabilityProbe {
    let (ready, detail, install_hint) = match state {
        Ok(detail) => (true, detail, None),
        Err((detail, hint)) => (false, detail, hint),
    };
    CapabilityProbe {
        id: id.into(),
        label: label.into(),
        detail,
        ready,
        required: true,
        install_hint,
    }
}

fn probes(host: &Host) -> Vec<CapabilityProbe> {
    let health = health(host);
    vec![
        probe("linux.session", "화면 세션", session_state(host.session)),
        probe(
            "linux.atspi",
            "화면 읽기 (AT-SPI2)",
            atspi_state(host, &health),
        ),
        probe("linux.input", "마우스·키보드 입력", input_state(host)),
        probe(
            "linux.clipboard",
            "붙여넣기 (클립보드)",
            clipboard_state(host),
        ),
        probe(
            "linux.capture",
            "화면 캡처",
            capture_state(host, health.as_ref().is_ok_and(|h| h["portal"] == true)),
        ),
    ]
}

type State = std::result::Result<String, (String, Option<String>)>;

fn session_state(session: Session) -> State {
    match session {
        Session::X11 => Ok("X11 세션이에요".into()),
        Session::Wayland => Ok("Wayland 세션이에요. 일부 창 조작은 제한돼요".into()),
        Session::Headless => Err(("그래픽 세션을 찾지 못했어요".into(), None)),
    }
}

fn atspi_state(host: &Host, health: &Result<Value>) -> State {
    let missing =
        |detail: &str, package| Err((detail.to_string(), Some(host.install_hint(package))));
    if host.which("python3").is_none() {
        return missing("python3가 필요해요", Package::Python);
    }
    let Ok(health) = health else {
        return missing("PyGObject를 불러오지 못했어요", Package::Gi);
    };
    if health["atspi"] != true {
        missing("AT-SPI2에 연결하지 못했어요", Package::Atspi)
    } else if host.session == Session::X11 && health["xlib"] != true {
        missing("창 목록을 읽으려면 python-xlib가 필요해요", Package::Xlib)
    } else {
        Ok("버튼과 입력란을 읽을 수 있어요".into())
    }
}

fn input_state(host: &Host) -> State {
    let missing = |detail: &str, hint: String| Err((detail.to_string(), Some(hint)));
    match host.session {
        Session::X11 if host.which("xdotool").is_some() => Ok("xdotool로 조작해요".into()),
        Session::X11 => missing("xdotool이 필요해요", host.install_hint(Package::Xdotool)),
        Session::Wayland => match ydotool(host) {
            Ok((Driver::YdotoolLegacy, _)) => Ok(
                "ydotool 0.1로 클릭과 키 입력을 해요. 끌기와 스크롤은 1.0 이상이 필요해요".into(),
            ),
            Ok(_) => Ok("ydotool로 조작해요".into()),
            Err(YdotoolGap::Missing) if host.which("wtype").is_some() => missing(
                "키 입력만 가능해요. 클릭하려면 ydotool이 필요해요",
                host.install_hint(Package::Ydotool),
            ),
            Err(YdotoolGap::Missing) => missing(
                "ydotool과 wtype이 필요해요",
                format!(
                    "{} && {}",
                    host.install_hint(Package::Ydotool),
                    host.install_hint(Package::Wtype)
                ),
            ),
            Err(YdotoolGap::NoUinput) => missing(
                "ydotool이 /dev/uinput을 쓸 수 없어요",
                UINPUT_HINT.to_string(),
            ),
            Err(YdotoolGap::DaemonDown) => {
                missing("ydotoold가 실행 중이 아니에요", YDOTOOLD_HINT.to_string())
            }
        },
        Session::Headless => headless(),
    }
}

fn headless() -> State {
    Err(("그래픽 세션이 필요해요".into(), None))
}

fn clipboard_state(host: &Host) -> State {
    if host.session == Session::Headless {
        return headless();
    }
    match Clipboard::find(host) {
        Ok(_) => Ok("한글과 긴 글을 붙여넣을 수 있어요".into()),
        Err(_) if host.session == Session::Wayland => Err((
            "wl-clipboard가 필요해요".into(),
            Some(host.install_hint(Package::WlClipboard)),
        )),
        Err(_) => Err((
            "한글을 입력하려면 xclip이 필요해요".into(),
            Some(host.install_hint(Package::Xclip)),
        )),
    }
}

fn capture_state(host: &Host, portal: bool) -> State {
    match host.session {
        Session::Headless => headless(),
        Session::Wayland if grim_works(host) => Ok("grim으로 캡처해요".into()),
        Session::Wayland if portal => Ok("화면 캡처 포털을 써요. 처음에 허용을 물어봐요".into()),
        Session::Wayland => Err((
            "화면 캡처 도구가 필요해요".into(),
            Some(format!(
                "{} 또는 {}",
                host.install_hint(Package::Grim),
                host.install_hint(Package::Portal)
            )),
        )),
        _ if capture_tools(host).is_empty() => Err((
            "화면 캡처 도구가 필요해요".into(),
            Some(host.install_hint(Package::Scrot)),
        )),
        _ => Ok("화면을 캡처할 수 있어요".into()),
    }
}

fn grim_works(host: &Host) -> bool {
    host.which("grim").is_some_and(|grim| {
        run(
            &grim,
            &["-t", "ppm", "-g", "0,0 1x1", "-"],
            None,
            CLIPBOARD_TIMEOUT,
        )
        .is_ok()
    })
}

fn ppm_size(bytes: &[u8]) -> Option<(u32, u32)> {
    let header = std::str::from_utf8(bytes.get(..bytes.len().min(32))?).map_or_else(
        |e| std::str::from_utf8(&bytes[..e.valid_up_to()]).ok(),
        Some,
    )?;
    let mut fields = header.split_ascii_whitespace();
    (fields.next()? == "P6").then_some(())?;
    Some((fields.next()?.parse().ok()?, fields.next()?.parse().ok()?))
}

fn region(display: &DisplayInfo) -> String {
    format!(
        "{},{} {}x{}",
        display.origin_x, display.origin_y, display.width_pt as u32, display.height_pt as u32
    )
}

fn displays(host: &Host, request: Value) -> Result<Vec<u8>> {
    static PHYSICAL: Mutex<Option<HashMap<String, (u32, u32)>>> = Mutex::new(None);
    let raw = bridge(host, request)?;
    let Some(grim) = host
        .which("grim")
        .filter(|_| host.session == Session::Wayland)
    else {
        return Ok(raw);
    };
    let mut displays: Vec<DisplayInfo> = serde_json::from_slice(&raw)?;
    let mut known = PHYSICAL.lock().expect("display cache poisoned");
    let known = known.get_or_insert_with(HashMap::new);
    for display in displays.iter_mut().filter(|d| d.scale_factor > 1.0) {
        let region = region(display);
        let size = known.get(&region).copied().or_else(|| {
            let frame = run(
                &grim,
                &["-t", "ppm", "-g", &region, "-"],
                None,
                TOOL_TIMEOUT,
            )
            .ok()?;
            ppm_size(&frame)
        });
        if let Some((width, height)) = size {
            known.insert(region, (width, height));
            display.width_px = width;
            display.height_px = height;
            display.scale_factor = width as f32 / display.width_pt;
        }
    }
    Ok(serde_json::to_vec(&displays)?)
}

fn conceal_unplaceable(windows: &mut [Value], desktop: Rect) {
    let secret = |w: &Value| excluded(w["owner_name"].as_str().unwrap_or_default(), &[]);
    for window in windows.iter_mut().filter(|w| secret(w)) {
        window["bounds"] = json!(desktop);
    }
    windows.sort_by_key(|w| !secret(w));
}

fn union(displays: &[DisplayInfo]) -> Rect {
    let left = displays.iter().map(|d| d.origin_x).min().unwrap_or(0);
    let top = displays.iter().map(|d| d.origin_y).min().unwrap_or(0);
    let right = displays
        .iter()
        .map(|d| d.origin_x + d.width_pt as i32)
        .max();
    let bottom = displays
        .iter()
        .map(|d| d.origin_y + d.height_pt as i32)
        .max();
    Rect::new(
        left,
        top,
        (right.unwrap_or(0) - left).max(0) as u32,
        (bottom.unwrap_or(0) - top).max(0) as u32,
    )
}

fn windows(host: &Host, request: Value) -> Result<Vec<u8>> {
    let raw = bridge(host, request)?;
    if host.session != Session::Wayland {
        return Ok(raw);
    }
    let mut windows: Vec<Value> = serde_json::from_slice(&raw)?;
    if windows
        .iter()
        .any(|w| excluded(w["owner_name"].as_str().unwrap_or_default(), &[]))
    {
        let displays: Vec<DisplayInfo> =
            serde_json::from_slice(&bridge(host, json!({"op":"displays"}))?)?;
        conceal_unplaceable(&mut windows, union(&displays));
    }
    Ok(serde_json::to_vec(&windows)?)
}

fn capture_tools(host: &Host) -> Vec<(&'static str, PathBuf)> {
    let names: &[&'static str] = match host.session {
        Session::Wayland => &["grim"],
        _ => &["scrot", "import", "gnome-screenshot"],
    };
    names
        .iter()
        .filter_map(|&name| host.which(name).map(|path| (name, path)))
        .collect()
}

fn capture_args(tool: &str, display: &DisplayInfo, file: &str) -> (Vec<String>, &'static str) {
    let owned = |args: &[&str]| args.iter().map(ToString::to_string).collect();
    match tool {
        "grim" => (owned(&["-g", &region(display), file]), "monitor"),
        "import" => (owned(&["-silent", "-window", "root", file]), "root"),
        "gnome-screenshot" => (owned(&["-f", file]), "root"),
        _ => (owned(&[file]), "root"),
    }
}

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Result<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let base = std::env::var_os("XDG_RUNTIME_DIR")
            .map(PathBuf::from)
            .filter(|dir| dir.is_dir())
            .unwrap_or_else(std::env::temp_dir);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let dir = base.join(format!(
            "starfall-{}-{nanos}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::DirBuilder::new().mode(0o700).create(&dir)?;
        Ok(Self(dir))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn screen(host: &Host, request: &Value) -> Result<Vec<u8>> {
    let display: DisplayInfo = serde_json::from_value(request["display"].clone())?;
    let scratch = Scratch::new()?;
    let file = scratch.0.join("screen.png");
    let name = file.to_str().context("임시 경로를 만들지 못했어요")?;
    let mut failure = None;
    for (tool, program) in capture_tools(host) {
        let (args, space) = capture_args(tool, &display, name);
        match run(&program, &args, None, TOOL_TIMEOUT) {
            Ok(_) if file.is_file() => {
                return bridge(
                    host,
                    json!({"op":"decode","file":name,"space":space,"display":display}),
                );
            }
            Ok(_) => failure = Some(anyhow!("{tool}이 화면을 저장하지 않았어요")),
            Err(err) => failure = Some(err),
        }
    }
    if host.session == Session::Wayland {
        return bridge(host, json!({"op":"portal","display":display}));
    }
    Err(failure.unwrap_or_else(|| {
        anyhow!(
            "화면 캡처 도구가 필요해요. 설치: {}",
            host.install_hint(Package::Scrot)
        )
    }))
}

fn keysym(key: Key) -> Option<&'static str> {
    Some(match key {
        Key::Control => "Control_L",
        Key::Shift => "Shift_L",
        Key::Alt => "Alt_L",
        Key::Super | Key::Command => "Super_L",
        Key::Enter => "Return",
        Key::KeypadEnter => "KP_Enter",
        Key::Escape => "Escape",
        Key::Tab => "Tab",
        Key::Space => "space",
        Key::Backspace => "BackSpace",
        Key::Delete => "Delete",
        Key::Insert => "Insert",
        Key::Home => "Home",
        Key::End => "End",
        Key::PageUp => "Prior",
        Key::PageDown => "Next",
        Key::Up => "Up",
        Key::Down => "Down",
        Key::Left => "Left",
        Key::Right => "Right",
        Key::CapsLock => "Caps_Lock",
        Key::PrintScreen => "Print",
        Key::Menu => "Menu",
        Key::Clear => "Clear",
        Key::KeypadAdd => "KP_Add",
        Key::KeypadSubtract => "KP_Subtract",
        Key::KeypadMultiply => "KP_Multiply",
        Key::KeypadDivide => "KP_Divide",
        Key::KeypadEqual => "KP_Equal",
        Key::Function | Key::F(_) | Key::KeypadDigit(_) | Key::Char(_) => return None,
    })
}

fn evdev(key: Key) -> Option<(&'static str, u16)> {
    const FUNCTION: [(&str, u16); 12] = [
        ("f1", 59),
        ("f2", 60),
        ("f3", 61),
        ("f4", 62),
        ("f5", 63),
        ("f6", 64),
        ("f7", 65),
        ("f8", 66),
        ("f9", 67),
        ("f10", 68),
        ("f11", 87),
        ("f12", 88),
    ];
    Some(match key {
        Key::Control => ("ctrl", 29),
        Key::Shift => ("shift", 42),
        Key::Alt => ("alt", 56),
        Key::Super => ("super", 125),
        Key::Enter => ("enter", 28),
        Key::Escape => ("esc", 1),
        Key::Tab => ("tab", 15),
        Key::Space => (" ", 57),
        Key::Backspace => ("backspace", 14),
        Key::Delete => ("delete", 111),
        Key::Insert => ("insert", 110),
        Key::Home => ("home", 102),
        Key::End => ("end", 107),
        Key::PageUp => ("pageup", 104),
        Key::PageDown => ("pagedown", 109),
        Key::Up => ("up", 103),
        Key::Down => ("down", 108),
        Key::Left => ("left", 105),
        Key::Right => ("right", 106),
        Key::F(n) => return FUNCTION.get(usize::from(n).wrapping_sub(1)).copied(),
        _ => return None,
    })
}

#[derive(Clone, Copy)]
enum XKey<'a> {
    Known(Key),
    Keysym(&'a str),
}

impl<'a> XKey<'a> {
    fn parse(name: &'a str) -> Result<Self> {
        let mut chars = name.chars();
        let literal = chars.next().filter(|_| chars.next().is_none());
        match Key::parse(name) {
            Some(Key::Char(folded)) => Ok(Self::Known(Key::Char(literal.unwrap_or(folded)))),
            Some(key) => Ok(Self::Known(key.on(Platform::Linux))),
            None if literal.is_none()
                && !name.is_empty()
                && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') =>
            {
                Ok(Self::Keysym(name))
            }
            None => bail!("알 수 없는 키 이름이에요"),
        }
    }

    fn xkb(&self) -> Result<String> {
        Ok(match *self {
            Self::Keysym(name) => name.into(),
            Self::Known(Key::Char(c)) if c.is_ascii_alphanumeric() => c.to_string(),
            Self::Known(Key::Char(c)) => format!("U{:04X}", u32::from(c)),
            Self::Known(Key::F(n)) => format!("F{n}"),
            Self::Known(Key::KeypadDigit(n)) => format!("KP_{n}"),
            Self::Known(key) => keysym(key).context("누를 수 없는 키예요")?.into(),
        })
    }

    fn legacy(&self) -> Result<String> {
        match *self {
            Self::Known(Key::Char(c)) if c.is_ascii_graphic() && c != '+' => {
                Some(c.to_ascii_lowercase().to_string())
            }
            Self::Known(key) => evdev(key).map(|(name, _)| name.into()),
            Self::Keysym(_) => None,
        }
        .context("ydotool로는 누를 수 없는 키예요")
    }

    fn code(&self) -> Result<u16> {
        const ROWS: [(&str, u16); 4] = [
            ("1234567890-=", 2),
            ("qwertyuiop[]", 16),
            ("asdfghjkl;'`", 30),
            ("\\zxcvbnm,./", 43),
        ];
        match *self {
            Self::Known(Key::Char(c)) => ROWS.iter().find_map(|(row, start)| {
                row.find(c.to_ascii_lowercase()).map(|at| start + at as u16)
            }),
            Self::Known(key) => evdev(key).map(|(_, code)| code),
            Self::Keysym(_) => None,
        }
        .context("ydotool로는 누를 수 없는 키예요")
    }

    fn modifier(&self) -> Option<&'static str> {
        Some(match self {
            Self::Known(Key::Control) => "ctrl",
            Self::Known(Key::Shift) => "shift",
            Self::Known(Key::Alt) => "alt",
            Self::Known(Key::Super) => "logo",
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Driver {
    Xdotool,
    Ydotool,
    YdotoolLegacy,
    Wtype,
}

impl Driver {
    fn name(self) -> &'static str {
        match self {
            Self::Xdotool => "xdotool",
            Self::Ydotool | Self::YdotoolLegacy => "ydotool",
            Self::Wtype => "wtype",
        }
    }
}

#[derive(Clone, Copy)]
enum Step {
    Move(i32, i32),
    Click(MouseButton, u8),
    Down(MouseButton),
    Up(MouseButton),
    Wheel(i32, i32),
}

fn notches(pixels: i32) -> i32 {
    let whole = pixels.unsigned_abs().div_ceil(PIXELS_PER_NOTCH);
    pixels.signum() * whole.min(MAX_NOTCHES) as i32
}

fn steps(action: &ActionCommand, point: Option<Point>, released: MouseButton) -> Result<Vec<Step>> {
    use ActionCommand::*;
    let at = |point: Option<Point>| -> Result<Step> {
        let p = point.context("좌표가 없어요")?;
        Ok(Step::Move(p.x, p.y))
    };
    Ok(match *action {
        Click {
            x,
            y,
            button,
            count,
        } => vec![Step::Move(x, y), Step::Click(button, count)],
        ClickRef { button, count, .. } => vec![at(point)?, Step::Click(button, count)],
        DoubleClick { x, y } => vec![Step::Move(x, y), Step::Click(MouseButton::Left, 2)],
        Move { x, y } => vec![Step::Move(x, y)],
        Scroll { x, y, dx, dy } => vec![Step::Move(x, y), Step::Wheel(notches(dx), notches(dy))],
        Drag { x1, y1, x2, y2 } => vec![
            Step::Move(x1, y1),
            Step::Down(MouseButton::Left),
            Step::Move(x1 + (x2 - x1) / 2, y1 + (y2 - y1) / 2),
            Step::Move(x2, y2),
            Step::Up(MouseButton::Left),
        ],
        HoldMouse { button } => vec![Step::Down(button)],
        ReleaseMouse => vec![Step::Up(released)],
        _ => bail!("지원하지 않는 동작이에요"),
    })
}

fn pointer_plan(driver: Driver, steps: &[Step]) -> Result<Vec<Vec<String>>> {
    let words = |args: &[&dyn ToString]| args.iter().map(|a| a.to_string()).collect::<Vec<_>>();
    let x_button = |b| match b {
        MouseButton::Left => 1,
        MouseButton::Middle => 2,
        MouseButton::Right => 3,
    };
    let y_button = |b| match b {
        MouseButton::Left => 0,
        MouseButton::Right => 1,
        MouseButton::Middle => 2,
    };
    let mut plan = Vec::new();
    for &step in steps {
        match (driver, step) {
            (Driver::Xdotool, Step::Move(x, y)) => plan.push(words(&[&"mousemove", &x, &y])),
            (Driver::Xdotool, Step::Click(b, n)) => {
                plan.push(words(&[&"click", &"--repeat", &n, &x_button(b)]));
            }
            (Driver::Xdotool, Step::Down(b)) => plan.push(words(&[&"mousedown", &x_button(b)])),
            (Driver::Xdotool, Step::Up(b)) => plan.push(words(&[&"mouseup", &x_button(b)])),
            (Driver::Xdotool, Step::Wheel(dx, dy)) => {
                for (delta, positive, negative) in [(dy, 4, 5), (dx, 7, 6)] {
                    if delta != 0 {
                        let button = if delta > 0 { positive } else { negative };
                        let times = delta.unsigned_abs();
                        plan.push(words(&[&"click", &"--repeat", &times, &button]));
                    }
                }
            }
            (Driver::Ydotool, Step::Move(x, y)) => {
                plan.push(words(&[&"mousemove", &"--absolute", &"-x", &x, &"-y", &y]))
            }
            (Driver::Ydotool, Step::Click(b, n)) => plan.push(words(&[
                &"click",
                &"--repeat",
                &n,
                &format!("0x{:02X}", 0xC0 | y_button(b)),
            ])),
            (Driver::Ydotool, Step::Down(b)) => {
                plan.push(words(&[&"click", &format!("0x{:02X}", 0x40 | y_button(b))]))
            }
            (Driver::Ydotool, Step::Up(b)) => {
                plan.push(words(&[&"click", &format!("0x{:02X}", 0x80 | y_button(b))]))
            }
            (Driver::Ydotool, Step::Wheel(dx, dy)) => {
                plan.push(words(&[&"mousemove", &"--wheel", &"-x", &dx, &"-y", &dy]))
            }
            (Driver::YdotoolLegacy, Step::Move(x, y)) => {
                plan.push(words(&[&"mousemove", &x, &y]));
            }
            (Driver::YdotoolLegacy, Step::Click(b, n)) => {
                let button = match b {
                    MouseButton::Left => 1,
                    MouseButton::Right => 2,
                    MouseButton::Middle => 3,
                };
                plan.extend((0..n).map(|_| words(&[&"click", &button])));
            }
            _ => bail!("끌기·스크롤·누르고 있기는 ydotool 1.0 이상이 필요해요"),
        }
    }
    let chained = driver == Driver::Xdotool && !plan.is_empty();
    Ok(if chained { vec![plan.concat()] } else { plan })
}

fn key_plan(driver: Driver, action: &ActionCommand) -> Result<Vec<String>> {
    let (verb, names): (Option<bool>, Vec<&str>) = match action {
        ActionCommand::Press { keys } => (None, keys.iter().map(String::as_str).collect()),
        ActionCommand::Hold { key } => (Some(true), vec![key.as_str()]),
        ActionCommand::Release { key } => (Some(false), vec![key.as_str()]),
        _ => bail!("지원하지 않는 동작이에요"),
    };
    let keys = names
        .into_iter()
        .map(XKey::parse)
        .collect::<Result<Vec<_>>>()?;
    let mut args = Vec::new();
    match driver {
        Driver::Xdotool => {
            args.push(
                match verb {
                    None => "key",
                    Some(true) => "keydown",
                    Some(false) => "keyup",
                }
                .into(),
            );
            let chord = keys.iter().map(XKey::xkb).collect::<Result<Vec<_>>>()?;
            args.push(chord.join("+"));
        }
        Driver::Wtype => {
            ensure!(verb.is_none(), "키를 누르고 있으려면 ydotool이 필요해요");
            for name in keys.iter().filter_map(XKey::modifier) {
                args.extend(["-M".into(), name.into()]);
            }
            for key in keys.iter().filter(|k| k.modifier().is_none()) {
                args.extend(["-k".into(), key.xkb()?]);
            }
            for name in keys.iter().rev().filter_map(XKey::modifier) {
                args.extend(["-m".into(), name.into()]);
            }
            args.extend(WTYPE_PADDING.map(String::from));
        }
        Driver::Ydotool => {
            args.push("key".into());
            let codes = keys.iter().map(XKey::code).collect::<Result<Vec<_>>>()?;
            if verb != Some(false) {
                args.extend(codes.iter().map(|c| format!("{c}:1")));
            }
            if verb != Some(true) {
                args.extend(codes.iter().rev().map(|c| format!("{c}:0")));
            }
        }
        Driver::YdotoolLegacy => {
            ensure!(
                verb.is_none(),
                "키를 누르고 있으려면 ydotool 1.0 이상이 필요해요"
            );
            let chord = keys.iter().map(XKey::legacy).collect::<Result<Vec<_>>>()?;
            args.extend(["key".into(), chord.join("+")]);
        }
    }
    Ok(args)
}

const WTYPE_PADDING: [&str; 2] = ["-k", "VoidSymbol"];

const YDOTOOLD_HINT: &str = "sudo ydotoold --socket-path=\"$XDG_RUNTIME_DIR/.ydotool_socket\" --socket-own=\"$(id -u):$(id -g)\"";

enum YdotoolGap {
    Missing,
    DaemonDown,
    NoUinput,
}

const UINPUT_HINT: &str = "sudo setfacl -m u:$(id -un):rw /dev/uinput";

fn ydotool_socket() -> PathBuf {
    std::env::var_os("YDOTOOL_SOCKET")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("XDG_RUNTIME_DIR")
                .map(|dir| PathBuf::from(dir).join(".ydotool_socket"))
        })
        .unwrap_or_else(|| "/tmp/.ydotool_socket".into())
}

fn ydotool(host: &Host) -> std::result::Result<(Driver, PathBuf), YdotoolGap> {
    let program = host.which("ydotool").ok_or(YdotoolGap::Missing)?;
    let help = capture(Command::new(&program).arg("help"), None, CLIPBOARD_TIMEOUT)
        .map_err(|_| YdotoolGap::Missing)?;
    let legacy = [help.stdout, help.stderr]
        .iter()
        .any(|text| String::from_utf8_lossy(text).contains("recorder"));
    if legacy {
        fs::OpenOptions::new()
            .write(true)
            .open(&host.uinput)
            .map_err(|_| YdotoolGap::NoUinput)?;
        return Ok((Driver::YdotoolLegacy, program));
    }
    UnixDatagram::unbound()
        .and_then(|socket| socket.connect(ydotool_socket()))
        .map_err(|_| YdotoolGap::DaemonDown)?;
    Ok((Driver::Ydotool, program))
}

fn drivers(host: &Host, keyboard: bool) -> Result<Vec<(Driver, PathBuf)>> {
    let mut found = Vec::new();
    match host.session {
        Session::X11 => {
            found.extend(host.which("xdotool").map(|p| (Driver::Xdotool, p)));
            ensure!(
                !found.is_empty(),
                "xdotool이 필요해요. 설치: {}",
                host.install_hint(Package::Xdotool)
            );
        }
        Session::Wayland => {
            if keyboard {
                found.extend(host.which("wtype").map(|p| (Driver::Wtype, p)));
            }
            match ydotool(host) {
                Ok(driver) => found.push(driver),
                Err(YdotoolGap::DaemonDown) if found.is_empty() => {
                    bail!("ydotoold가 실행 중이 아니에요. 실행: {YDOTOOLD_HINT}")
                }
                Err(YdotoolGap::NoUinput) if found.is_empty() => {
                    bail!("ydotool이 /dev/uinput을 쓸 수 없어요. 실행: {UINPUT_HINT}")
                }
                Err(_) => {}
            }
            ensure!(
                !found.is_empty(),
                "Wayland에서 입력하려면 ydotool이 필요해요. 설치: {}",
                host.install_hint(Package::Ydotool)
            );
        }
        Session::Headless => bail!("그래픽 세션을 찾지 못했어요"),
    }
    Ok(found)
}

fn point_with(host: &Host, steps: &[Step]) -> Result<&'static str> {
    let (driver, program) = drivers(host, false)?.swap_remove(0);
    for args in pointer_plan(driver, steps)? {
        run(&program, &args, None, TOOL_TIMEOUT)?;
    }
    Ok(driver.name())
}

fn keys_with(host: &Host, action: &ActionCommand) -> Result<&'static str> {
    let mut failure = anyhow!("키를 누를 도구가 없어요");
    for (driver, program) in drivers(host, true)? {
        match key_plan(driver, action).and_then(|args| run(&program, &args, None, TOOL_TIMEOUT)) {
            Ok(_) => return Ok(driver.name()),
            Err(err) => failure = err,
        }
    }
    Err(failure)
}

fn types_faithfully(text: &str) -> bool {
    text.chars().all(|c| matches!(c, ' '..='~' | '\n' | '\t'))
}

fn wtype_for(host: &Host) -> Option<PathBuf> {
    host.which("wtype")
        .filter(|wtype| run(wtype, &WTYPE_PADDING, None, TOOL_TIMEOUT).is_ok())
}

fn type_with_wtype(wtype: &Path, text: &str, patience: Duration) -> Result<()> {
    for piece in text.split_inclusive(['\n', '\t']) {
        let (body, key) = if let Some(body) = piece.strip_suffix('\n') {
            (body, Some("enter"))
        } else if let Some(body) = piece.strip_suffix('\t') {
            (body, Some("tab"))
        } else {
            (piece, None)
        };
        if !body.is_empty() {
            run(wtype, &["-"], Some(body.as_bytes()), patience)?;
        }
        if let Some(key) = key {
            let press = ActionCommand::Press {
                keys: vec![key.into()],
            };
            run(wtype, &key_plan(Driver::Wtype, &press)?, None, TOOL_TIMEOUT)?;
        }
    }
    Ok(())
}

fn type_text(host: &Host, text: &str, entry: TextEntry) -> Result<&'static str> {
    let patience = TOOL_TIMEOUT + Duration::from_millis(50) * text.chars().count() as u32;
    match host.session {
        Session::X11 if types_faithfully(text) => {
            let (driver, program) = drivers(host, true)?.swap_remove(0);
            run(
                &program,
                &["type", "--file", "-"],
                Some(text.as_bytes()),
                patience,
            )?;
            Ok(driver.name())
        }
        Session::Wayland => match wtype_for(host) {
            Some(wtype) => {
                type_with_wtype(&wtype, text, patience)?;
                Ok("wtype")
            }
            None => paste(host, text, entry),
        },
        _ => paste(host, text, entry),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Surface {
    Ordinary,
    Terminal,
    LegacyTerminal,
}

fn surface(names: &[String]) -> Surface {
    const TERMINALS: &[&str] = &[
        "alacritty",
        "com.mitchellh.ghostty",
        "deepin-terminal",
        "foot",
        "footclient",
        "ghostty",
        "gnome-terminal",
        "gnome-terminal-server",
        "guake",
        "hyper",
        "kgx",
        "kitty",
        "konsole",
        "lxterminal",
        "mate-terminal",
        "org.gnome.console",
        "org.gnome.ptyxis",
        "org.wezfurlong.wezterm",
        "ptyxis",
        "qterminal",
        "tabby",
        "terminator",
        "terminology",
        "tilda",
        "tilix",
        "wezterm",
        "wezterm-gui",
        "xfce4-terminal",
        "yakuake",
    ];
    const LEGACY: &[&str] = &["xterm", "uxterm", "urxvt", "rxvt", "st", "st-256color"];
    let any = |list: &[&str]| {
        names
            .iter()
            .any(|name| list.contains(&name.to_ascii_lowercase().as_str()))
    };
    if any(TERMINALS) {
        Surface::Terminal
    } else if any(LEGACY) {
        Surface::LegacyTerminal
    } else {
        Surface::Ordinary
    }
}

fn paste_chord(surface: Surface) -> Result<ActionCommand> {
    let keys: &[&str] = match surface {
        Surface::Ordinary => &["ctrl", "v"],
        Surface::Terminal => &["ctrl", "shift", "v"],
        Surface::LegacyTerminal => {
            bail!("이 터미널은 붙여넣기 단축키를 지원하지 않아요. 다른 터미널을 사용해 주세요")
        }
    };
    Ok(ActionCommand::Press {
        keys: keys.iter().map(ToString::to_string).collect(),
    })
}

fn paste(host: &Host, text: &str, entry: TextEntry) -> Result<&'static str> {
    ensure!(
        entry == TextEntry::MayPaste,
        "보안 입력란에는 클립보드를 쓸 수 없고, 이 환경에서는 이 글자를 키로 칠 수 없어요"
    );
    let clipboard = Clipboard::find(host)?;
    let names: Vec<String> = bridge(host, json!({"op":"active_class"}))
        .ok()
        .and_then(|raw| serde_json::from_slice(&raw).ok())
        .unwrap_or_default();
    let chord = paste_chord(surface(&names))?;
    drivers(host, true)?;
    clipboard.lend(text.as_bytes(), PASTE_SETTLE, || {
        keys_with(host, &chord).map(drop)
    })?;
    Ok("clipboard")
}

enum Clipboard {
    Xclip(PathBuf),
    Xsel(PathBuf),
    Wayland { copy: PathBuf, paste: PathBuf },
}

#[derive(Debug, PartialEq, Eq)]
enum Saved {
    Nothing,
    Text(Vec<u8>),
    Typed(&'static str, Vec<u8>),
}

const TEXT_TYPES: &[&str] = &[
    "UTF8_STRING",
    "text/plain;charset=utf-8",
    "text/plain",
    "STRING",
    "TEXT",
];

fn worth_keeping(types: &[String]) -> Option<&'static str> {
    ["x-special/gnome-copied-files", "image/png", "text/uri-list"]
        .iter()
        .chain(TEXT_TYPES)
        .copied()
        .find(|wanted| types.iter().any(|t| t == wanted))
}

impl Clipboard {
    fn find(host: &Host) -> Result<Self> {
        let found = match host.session {
            Session::Wayland => host
                .which("wl-copy")
                .zip(host.which("wl-paste"))
                .map(|(copy, paste)| Self::Wayland { copy, paste }),
            _ => host
                .which("xclip")
                .map(Self::Xclip)
                .or_else(|| host.which("xsel").map(Self::Xsel)),
        };
        let package = match host.session {
            Session::Wayland => Package::WlClipboard,
            _ => Package::Xclip,
        };
        found.with_context(|| {
            format!(
                "붙여넣기 도구가 필요해요. 설치: {}",
                host.install_hint(package)
            )
        })
    }

    fn read(&self, mime: &str) -> Option<Vec<u8>> {
        match self {
            Self::Xclip(program) => run(
                program,
                &["-selection", "clipboard", "-t", mime, "-o"],
                None,
                CLIPBOARD_TIMEOUT,
            ),
            Self::Xsel(program) => run(
                program,
                &["--clipboard", "--output"],
                None,
                CLIPBOARD_TIMEOUT,
            ),
            Self::Wayland { paste, .. } => run(
                paste,
                &["--no-newline", "--type", mime],
                None,
                CLIPBOARD_TIMEOUT,
            ),
        }
        .ok()
    }

    fn text(&self) -> Option<Vec<u8>> {
        match self {
            Self::Wayland { .. } => self.read("text"),
            _ => self.read("UTF8_STRING"),
        }
    }

    fn types(&self) -> Vec<String> {
        let listed = match self {
            Self::Xclip(_) => self.read("TARGETS"),
            Self::Xsel(_) => self
                .text()
                .filter(|t| !t.is_empty())
                .map(|_| b"UTF8_STRING".to_vec()),
            Self::Wayland { paste, .. } => {
                run(paste, &["--list-types"], None, CLIPBOARD_TIMEOUT).ok()
            }
        };
        String::from_utf8_lossy(&listed.unwrap_or_default())
            .lines()
            .map(str::to_string)
            .collect()
    }

    fn write(&self, mime: Option<&str>, data: &[u8]) -> Result<()> {
        match self {
            Self::Xclip(program) => {
                let mut args = vec!["-selection", "clipboard", "-i"];
                args.extend(mime.into_iter().flat_map(|m| ["-t", m]));
                feed(program, &args, data)
            }
            Self::Xsel(program) => feed(program, &["--clipboard", "--input"], data),
            Self::Wayland { copy, .. } => {
                let mime = mime.unwrap_or("text/plain;charset=utf-8");
                feed(copy, &["--type", mime], data)
            }
        }
    }

    fn clear(&self) -> Result<()> {
        match self {
            Self::Xclip(_) => self.write(None, b""),
            Self::Xsel(program) => feed(program, &["--clipboard", "--clear"], b""),
            Self::Wayland { copy, .. } => feed(copy, &["--clear"], b""),
        }
    }

    fn save(&self) -> Saved {
        let Some(mime) = worth_keeping(&self.types()) else {
            return Saved::Nothing;
        };
        let text = TEXT_TYPES.contains(&mime);
        match if text { self.text() } else { self.read(mime) } {
            Some(data) if data.is_empty() => Saved::Nothing,
            Some(data) if text => Saved::Text(data),
            Some(data) => Saved::Typed(mime, data),
            None => Saved::Nothing,
        }
    }

    fn restore(&self, saved: &Saved) -> Result<()> {
        match saved {
            Saved::Nothing => self.clear(),
            Saved::Text(data) => self.write(None, data),
            Saved::Typed(mime, data) => self.write(Some(mime), data),
        }
    }

    fn holds(&self, text: &[u8]) -> bool {
        self.text().is_some_and(|held| held == text)
    }

    fn lend(
        &self,
        text: &[u8],
        settle: Duration,
        press: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        let saved = self.save();
        self.write(None, text)?;
        let deadline = Instant::now() + Duration::from_secs(1);
        while !self.holds(text) {
            if Instant::now() >= deadline {
                let _ = self.restore(&saved);
                bail!("클립보드에 글을 넣지 못했어요");
            }
            thread::sleep(Duration::from_millis(10));
        }
        let pressed = press();
        if pressed.is_ok() {
            thread::sleep(settle);
        }
        if self.holds(text) {
            let _ = self.restore(&saved);
        }
        pressed
    }
}

fn semantic(host: &Host, mut request: Value, action: ActionCommand) -> Result<Vec<u8>> {
    request["mode"] = json!("background");
    request["action"] = json!(action);
    bridge(host, request)
}

fn input(host: &Host, request: Value) -> Result<Vec<u8>> {
    let action: ActionCommand = serde_json::from_value(request["action"].clone())
        .map_err(|_| anyhow!("지원하지 않는 동작이에요"))?;
    if request["mode"] == "background" {
        return bridge(host, request);
    }
    let point: Option<Point> = serde_json::from_value(request["point"].clone()).unwrap_or(None);
    let released =
        serde_json::from_value(request["action"]["button"].clone()).unwrap_or(MouseButton::Left);
    let wayland = host.session == Session::Wayland;
    let entry =
        serde_json::from_value(request["entry"].clone()).unwrap_or(TextEntry::KeystrokesOnly);
    let via = match &action {
        ActionCommand::FocusRef { target_ref }
        | ActionCommand::TypeRef { target_ref, .. }
        | ActionCommand::PasteRef { target_ref, .. } => {
            let focused = if wayland {
                let focus = ActionCommand::FocusRef {
                    target_ref: target_ref.clone(),
                };
                semantic(host, request, focus)?;
                "AT-SPI2"
            } else {
                let p = point.context("좌표가 없어요")?;
                let click = [Step::Move(p.x, p.y), Step::Click(MouseButton::Left, 1)];
                point_with(host, &click)?
            };
            thread::sleep(FOCUS_SETTLE);
            match &action {
                ActionCommand::TypeRef { text, .. } => type_text(host, text, entry)?,
                ActionCommand::PasteRef { text, .. } => paste(host, text, entry)?,
                _ => focused,
            }
        }
        ActionCommand::ClickRef { button, count, .. } if wayland => {
            ensure!(
                *button == MouseButton::Left && *count == 1,
                "Wayland에서는 참조로 한 번 왼쪽 클릭만 할 수 있어요. 좌표 클릭을 사용해 주세요"
            );
            return semantic(host, request, action);
        }
        ActionCommand::Type { text } => type_text(host, text, entry)?,
        ActionCommand::Paste { text } => paste(host, text, entry)?,
        ActionCommand::Press { .. }
        | ActionCommand::Hold { .. }
        | ActionCommand::Release { .. } => keys_with(host, &action)?,
        _ => point_with(host, &steps(&action, point, released)?)?,
    };
    Ok(serde_json::to_vec(via)?)
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Entry {
    id: String,
    names: Vec<String>,
    wm_class: Option<String>,
    exec: Vec<String>,
    terminal: bool,
    listed: bool,
}

fn exec_words(line: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word = String::new();
    let (mut quoted, mut started) = (false, false);
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => (quoted, started) = (!quoted, true),
            '\\' if quoted => word.extend(chars.next()),
            '%' => {
                if chars.next() == Some('%') {
                    word.push('%');
                    started = true;
                }
            }
            c if c.is_whitespace() && !quoted => {
                if started {
                    words.push(std::mem::take(&mut word));
                }
                started = false;
            }
            c => {
                word.push(c);
                started = true;
            }
        }
    }
    if started {
        words.push(word);
    }
    words
}

fn parse_entry(id: &str, contents: &str) -> Option<Entry> {
    let mut entry = Entry {
        id: id.into(),
        listed: true,
        ..Entry::default()
    };
    let mut inside = false;
    for line in contents.lines().map(str::trim) {
        if line.starts_with('[') {
            inside = line == "[Desktop Entry]";
            continue;
        }
        let Some((key, value)) = line.split_once('=').filter(|_| inside) else {
            continue;
        };
        match (key.trim(), value.trim()) {
            ("Type", kind) if kind != "Application" => return None,
            ("Hidden", "true") => return None,
            ("NoDisplay", "true") => entry.listed = false,
            ("Terminal", "true") => entry.terminal = true,
            ("StartupWMClass", class) => entry.wm_class = Some(class.into()),
            ("Exec", exec) => entry.exec = exec_words(exec),
            (key, name) if key == "Name" || key.starts_with("Name[") => {
                entry.names.push(name.into());
            }
            _ => {}
        }
    }
    (!entry.exec.is_empty()).then_some(entry)
}

fn match_rank(entry: &Entry, query: &str) -> Option<u8> {
    let same = |other: &str| other.to_lowercase() == query;
    let program = entry
        .exec
        .first()
        .and_then(|p| Path::new(p).file_name())
        .and_then(OsStr::to_str);
    let long_enough = query.chars().count() >= 2;
    if same(&entry.id) {
        Some(0)
    } else if entry.names.iter().any(|n| same(n)) {
        Some(1)
    } else if entry.wm_class.as_deref().is_some_and(same)
        || entry.id.rsplit('.').next().is_some_and(same)
    {
        Some(2)
    } else if program.is_some_and(same) {
        Some(3)
    } else if long_enough
        && entry
            .names
            .iter()
            .any(|n| n.to_lowercase().split_whitespace().any(|w| w == query))
    {
        Some(4)
    } else if long_enough
        && entry
            .names
            .iter()
            .any(|n| n.to_lowercase().starts_with(query))
    {
        Some(5)
    } else {
        None
    }
}

fn find_entry<'a>(entries: &'a [Entry], query: &str) -> Option<&'a Entry> {
    let query = query.trim().to_lowercase();
    let query = query.strip_suffix(".desktop").unwrap_or(&query);
    entries
        .iter()
        .filter_map(|e| match_rank(e, query).map(|rank| ((!e.listed, rank, e.id.len()), e)))
        .min_by_key(|(order, _)| *order)
        .map(|(_, e)| e)
}

fn application_dirs() -> Vec<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let user = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| home.as_ref().map(|h| h.join(".local/share")));
    let system = std::env::var_os("XDG_DATA_DIRS")
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    user.into_iter()
        .chain(std::env::split_paths(&system))
        .chain(home.map(|h| h.join(".local/share/flatpak/exports/share")))
        .chain([
            "/var/lib/flatpak/exports/share".into(),
            "/var/lib/snapd/desktop".into(),
        ])
        .map(|dir| dir.join("applications"))
        .collect()
}

fn desktop_entries(dirs: &[PathBuf]) -> Vec<Entry> {
    let mut entries: Vec<Entry> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for dir in dirs {
        let Ok(files) = fs::read_dir(dir) else {
            continue;
        };
        for path in files.flatten().map(|f| f.path()) {
            let Some(id) = path
                .file_name()
                .and_then(OsStr::to_str)
                .and_then(|n| n.strip_suffix(".desktop"))
            else {
                continue;
            };
            if seen.insert(id.to_string()) {
                entries.extend(
                    fs::read_to_string(&path)
                        .ok()
                        .and_then(|text| parse_entry(id, &text)),
                );
            }
        }
    }
    entries
}

fn detached(program: &Path, args: &[String]) -> Result<Child> {
    Ok(Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()?)
}

fn reap(mut child: Child) {
    thread::spawn(move || child.wait());
}

fn command_for(host: &Host, entries: &[Entry], app: &str) -> Result<(PathBuf, Vec<String>)> {
    let resolve = |program: &str| {
        if program.contains('/') {
            Some(PathBuf::from(program)).filter(|p| p.is_file())
        } else {
            host.which(program)
        }
    };
    let entry = find_entry(entries, app).with_context(|| format!("{app} 앱을 찾지 못했어요"))?;
    let mut words = entry.exec.clone();
    if entry.terminal {
        words.splice(0..0, ["x-terminal-emulator".into(), "-e".into()]);
    }
    let program = words.remove(0);
    let program =
        resolve(&program).with_context(|| format!("{program} 프로그램을 찾지 못했어요"))?;
    Ok((program, words))
}

pub(super) fn launch_app(app: &str) -> Result<()> {
    ensure!(!app.trim().is_empty(), "application name is empty");
    let host = Host::current();
    let (program, args) = command_for(&host, &desktop_entries(&application_dirs()), app)?;
    let _ = bridge_within(&host, json!({"op":"accessibility"}), HEALTH_TIMEOUT);
    reap(detached(&program, &args)?);
    Ok(())
}

pub(super) fn open_url(url: &OpenableUrl) -> Result<()> {
    let host = Host::current();
    let (program, mut args) = host
        .which("xdg-open")
        .map(|p| (p, Vec::new()))
        .or_else(|| host.which("gio").map(|p| (p, vec!["open".to_string()])))
        .context("주소를 열 xdg-open이 없어요")?;
    args.push(url.as_str().to_string());
    let mut child = detached(&program, &args)?;
    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline {
        if let Some(status) = child.try_wait()? {
            ensure!(status.success(), "주소를 열지 못했어요 ({status})");
            return Ok(());
        }
        thread::sleep(Duration::from_millis(20));
    }
    reap(child);
    Ok(())
}

const BRIDGE: &str = r#"
import json, os, resource, shutil, subprocess, sys, time

resource.setrlimit(resource.RLIMIT_CORE,(0,0))

def fail(code):
    sys.stderr.write('\nstarfall:'+code+'\n')
    sys.exit(3)

try:
    import gi
    from gi.repository import Gio, GLib
except ImportError:
    fail('missing:gi')

class Failure(Exception):
    pass

request=json.load(sys.stdin)
op=request['op']
wayland=request['session']=='wayland'
ROLES={'frame':'window','dialog':'dialog','alert':'dialog','file chooser':'dialog','push button':'button','button':'button',
       'toggle button':'button','entry':'text_field','password text':'text_field','text':'text_area','link':'link',
       'menu item':'menu_item','page tab':'tab','check box':'check_box','radio button':'radio_button','combo box':'combo_box',
       'list':'list','list box':'list','list item':'list_item','label':'static_text','static':'static_text','image':'image',
       'panel':'group','section':'group','filler':'group','document web':'group','heading':'static_text','scroll pane':'scroll_area','tool bar':'toolbar'}
NOWHERE=dict(x=0,y=0,w=0,h=0)

def emit(value):
    print(json.dumps(value))
    sys.exit(0)

def accessibility_bus():
    try:
        bus=Gio.bus_get_sync(Gio.BusType.SESSION,None)
        return bool(bus.call_sync('org.a11y.Bus','/org/a11y/bus','org.a11y.Bus','GetAddress',
                                  None,None,Gio.DBusCallFlags.NONE,2000,None).unpack()[0])
    except GLib.Error:
        return False

def atspi():
    if not accessibility_bus():
        fail('missing:atspi')
    try:
        gi.require_version('Atspi','2.0')
        from gi.repository import Atspi
    except (ImportError,ValueError):
        fail('missing:atspi')
    Atspi.init()
    return Atspi

def gdk():
    try:
        gi.require_version('Gdk','3.0')
        from gi.repository import Gdk
    except (ImportError,ValueError):
        fail('missing:gi')
    if Gdk.Display.get_default() is None:
        fail('missing:display')
    return Gdk

class Server:
    def __init__(self):
        try:
            from Xlib import X, display, protocol
        except ImportError:
            fail('missing:xlib')
        self.X=X
        self.protocol=protocol
        self.display=display.Display()
        self.root=self.display.screen().root

    def prop(self,win,name,default):
        value=win.get_full_property(self.display.intern_atom(name),self.X.AnyPropertyType)
        return value.value if value is not None else default

    def window(self,wid):
        return self.display.create_resource_object('window',wid)

    def listed(self):
        ids=self.prop(self.root,'_NET_CLIENT_LIST_STACKING',None)
        if ids is None:
            raise Failure('창 관리자가 창 목록(EWMH)을 제공하지 않아요')
        return list(reversed(ids))

    def active(self):
        return self.prop(self.root,'_NET_ACTIVE_WINDOW',[0])[0]

    def viewable(self,win):
        return win.get_attributes().map_state==self.X.IsViewable

    def identity(self,win):
        pid=int(self.prop(win,'_NET_WM_PID',[0])[0])
        classes=win.get_wm_class() or ()
        name=self.prop(win,'_NET_WM_NAME',b'')
        title=name.decode('utf-8','replace') if name else str(win.get_wm_name() or '')
        return pid,classes,title

def children(element,limit):
    for i in range(min(limit,element.get_child_count())):
        child=element.get_child_at_index(i)
        if child is not None:
            yield child

def apps():
    desktop=atspi().get_desktop(0)
    yield from children(desktop,desktop.get_child_count())

def showing_windows():
    A=atspi()
    for app in apps():
        try:
            for win in children(app,app.get_child_count()):
                state=win.get_state_set()
                if state.contains(A.StateType.SHOWING):
                    yield app,win,state.contains(A.StateType.ACTIVE)
        except GLib.Error:
            continue

def bounds(element):
    A=atspi()
    box=A.Component.get_extents(element,A.CoordType.SCREEN)
    return dict(x=box.x,y=box.y,w=max(0,box.width),h=max(0,box.height))

def contains_pt(box,x,y):
    return box['w']>0 and box['h']>0 and box['x']<=x<box['x']+box['w'] and box['y']<=y<box['y']+box['h']

def window(pid,owner,title,box,active):
    return dict(pid=max(0,int(pid)),owner_name=owner,title=title,bounds=box,layer=0,is_target=active,is_own=False)

def make_node(A,element,ref_id):
    role=element.get_role_name()
    secure=element.get_role()==A.Role.PASSWORD_TEXT or role=='password text'
    state=element.get_state_set()
    interfaces=element.get_interfaces()
    box=bounds(element) if 'Component' in interfaces else NOWHERE
    actions=[A.Action.get_action_name(element,i) for i in range(A.Action.get_n_actions(element))] if 'Action' in interfaces else []
    kind=ROLES.get(role,'unknown')
    if role=='text' and state.contains(A.StateType.SINGLE_LINE):
        kind='text_field'
    elif state.contains(A.StateType.EDITABLE) and kind not in ('text_field','text_area','combo_box'):
        kind='text_area'
    value=None
    if not secure and 'Text' in interfaces:
        value=A.Text.get_text(element,0,min(4096,A.Text.get_character_count(element))).replace('\ufffc','')
        if not value and kind not in ('text_field','text_area','combo_box'):
            value=None
    node=dict(ref_id=ref_id,role=kind,name=element.get_name() or '',
              value=value,bounds=box,secure=secure,actions=actions,enabled=state.contains(A.StateType.ENABLED),
              focused=state.contains(A.StateType.FOCUSED),children_count=max(0,element.get_child_count()))
    return node,actions

def walk(A,root,limit):
    stack=[(root,0)]
    count=0
    while stack and count<limit:
        element,depth=stack.pop()
        try:
            node,actions=make_node(A,element,'@e'+str(count+1))
            below=[] if node['secure'] or depth>=64 else list(children(element,limit-count))
        except GLib.Error:
            continue
        count+=1
        yield element,node,actions
        stack.extend((child,depth+1) for child in reversed(below))

def windows():
    if wayland:
        result=[window(app.get_process_id(),app.get_name() or '',win.get_name() or '',bounds(win),active)
                for app,win,active in showing_windows()]
        return sorted(result,key=lambda w:not w['is_target'])
    server=Server()
    active=server.active()
    result=[]
    for wid in server.listed():
        try:
            win=server.window(wid)
            if not server.viewable(win):
                continue
            pid,classes,title=server.identity(win)
            pos=server.root.translate_coords(win,0,0)
            geo=win.get_geometry()
            left,right,top,bottom=server.prop(win,'_NET_FRAME_EXTENTS',[0,0,0,0])
        except Exception:
            continue
        box=dict(x=pos.x-left,y=pos.y-top,w=geo.width+left+right,h=geo.height+top+bottom)
        result.append(window(pid,classes[-1] if classes else '',title,box,wid==active))
    return result

def monitors():
    display=gdk().Display.get_default()
    for index in range(display.get_n_monitors()):
        m=display.get_monitor(index)
        g=m.get_geometry()
        scale=m.get_scale_factor() if wayland else 1
        yield dict(id=index,width_px=g.width*scale,height_px=g.height*scale,width_pt=g.width,height_pt=g.height,
                   origin_x=g.x,origin_y=g.y,scale_factor=scale)

def matches(needle,pid,names):
    low=needle.lower()
    if needle.isdigit() and pid==int(needle):
        return 2
    lowered=[n.lower() for n in names]
    if low in lowered:
        return 2
    return 1 if any(low in n for n in lowered) else 0

def until(check):
    for _ in range(20):
        if check():
            return True
        time.sleep(0.05)
    return False

def focus_app():
    needle=(request.get('app') or '').strip()
    if not needle:
        emit(False)
    if wayland:
        A=atspi()
        found=[(matches(needle,app.get_process_id(),[app.get_name() or '',win.get_name() or '']),win)
               for app,win,_ in showing_windows()]
        found=sorted((f for f in found if f[0]),key=lambda f:-f[0])
        if not found:
            emit(False)
        target=found[0][1]
        A.Component.grab_focus(target)
        def active():
            target.clear_cache()
            return target.get_state_set().contains(A.StateType.ACTIVE)
        emit(until(active))
    server=Server()
    found=[]
    for wid in server.listed():
        try:
            win=server.window(wid)
            pid,classes,title=server.identity(win)
            score=matches(needle,pid,[*classes,title])
            if score:
                found.append((score,server.viewable(win),wid))
        except Exception:
            continue
    if not found:
        emit(False)
    wid=max(found,key=lambda f:f[:2])[2]
    target=server.window(wid)
    def front():
        return server.active()==wid and server.viewable(target)
    def ewmh():
        atom=server.display.intern_atom('_NET_ACTIVE_WINDOW')
        event=server.protocol.event.ClientMessage(window=target,client_type=atom,data=(32,[2,server.X.CurrentTime,0,0,0]))
        server.root.send_event(event,event_mask=server.X.SubstructureRedirectMask|server.X.SubstructureNotifyMask)
        target.map()
        server.display.flush()
    def tool(*command):
        if shutil.which(command[0]):
            try:
                subprocess.run(command,stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL,timeout=3)
            except subprocess.TimeoutExpired:
                pass
    for activate in (ewmh,lambda:tool('wmctrl','-i','-a',hex(wid)),lambda:tool('xdotool','windowactivate',str(wid))):
        activate()
        if until(front):
            emit(True)
    emit(False)

def active_class():
    if wayland:
        emit([app.get_name() or '' for app,_,active in showing_windows() if active])
    server=Server()
    emit(list(server.window(server.active()).get_wm_class() or ()))

def probe():
    try:
        vis=[w for w in windows() if w['bounds']['w']>0 and w['bounds']['h']>0 and w['owner_name']]
    except Exception:
        emit(None)
    if not vis:
        emit(None)
    front=vis[0]
    emit(dict(frontmost_pid=front['pid'],visible_count=len(vis),frontmost_bounds=front['bounds']))

def inspect_point():
    p=request['point']
    x,y=int(p['x']),int(p['y'])
    target_app=(request.get('app') or '').strip()
    low=target_app.lower()
    pid_match=int(target_app) if target_app.isdigit() else None
    A=atspi()
    target_pid=None
    target_title=None
    try:
        ws=windows()
    except Exception:
        ws=[]
    if target_app:
        matched=[w for w in ws if (pid_match is not None and w['pid']==pid_match) or w['owner_name'].lower()==low]
        chosen=next((w for w in matched if contains_pt(w['bounds'],x,y)),matched[0] if matched else None)
    else:
        chosen=next((w for w in ws if contains_pt(w['bounds'],x,y)),next((w for w in ws if w['is_target']),None))
    if chosen is not None:
        target_pid=chosen['pid']
        target_title=chosen['title']
    candidates=[]
    for app in apps():
        apid=app.get_process_id()
        aname=(app.get_name() or '').lower()
        if target_pid is not None and apid==target_pid:
            candidates.insert(0,app)
        elif target_app and ((pid_match is not None and apid==pid_match) or aname==low):
            candidates.append(app)
        elif not target_app and target_pid is None:
            candidates.append(app)
    def at(element):
        return A.Component.get_accessible_at_point(element,x,y,A.CoordType.SCREEN)
    for app in candidates:
        wins=list(children(app,app.get_child_count()))
        if target_title:
            wins.sort(key=lambda w:w.get_name()!=target_title)
        for win in wins:
            if not win.get_state_set().contains(A.StateType.SHOWING):
                continue
            if 'Component' not in win.get_interfaces():
                continue
            hit=at(win)
            if hit is None:
                if not contains_pt(bounds(win),x,y):
                    continue
                hit=win
            for _ in range(32):
                if 'Component' not in hit.get_interfaces():
                    break
                deeper=at(hit)
                if deeper is None or deeper==hit:
                    break
                hit=deeper
            node,_=make_node(A,hit,'')
            emit(node)
    emit(None)

def enable_accessibility():
    try:
        Gio.bus_get_sync(Gio.BusType.SESSION,None).call_sync(
            'org.a11y.Bus','/org/a11y/bus','org.freedesktop.DBus.Properties','Set',
            GLib.Variant('(ssv)',('org.a11y.Status','IsEnabled',GLib.Variant('b',True))),
            None,Gio.DBusCallFlags.NONE,2000,None)
    except GLib.Error:
        pass

def app_root():
    app=next((a for a in apps() if a.get_process_id()==request['pid']),None)
    if app is None:
        return None
    if hasattr(app,'clear_cache'):
        app.clear_cache()
    return next((w for w in children(app,app.get_child_count()) if w.get_name()==request['title']),app)

def hollow(items):
    if len(items)<=1 and request['limit']>1:
        return True
    return any(element.get_role_name() in ('document web','document frame') and node['children_count']==0
               for element,node,_ in items)

def wake(items):
    for element,_,_ in items:
        try:
            element.get_relation_set()
        except GLib.Error:
            pass

def collect(A):
    items=[]
    for attempt in range(6):
        root=app_root()
        items=list(walk(A,root,request['limit'])) if root is not None else []
        if items and not hollow(items):
            break
        if attempt==0:
            enable_accessibility()
        wake(items)
        time.sleep(0.25)
    if not items:
        raise Failure('이 앱은 접근성 정보를 제공하지 않아요. 앱을 다시 시작해 주세요')
    return items

def insert(A,element,text):
    if A.Text.get_n_selections(element)>0:
        chosen=A.Text.get_selection(element,0)
        position=chosen.start_offset
        A.EditableText.delete_text(element,chosen.start_offset,chosen.end_offset)
    else:
        position=A.Text.get_caret_offset(element)
    if position<0:
        position=A.Text.get_character_count(element)
    done=A.EditableText.insert_text(element,position,text,len(text.encode()))
    A.Text.set_caret_offset(element,position+len(text))
    return done

def tree():
    A=atspi()
    items=collect(A)
    if op=='tree':
        emit([node for _,node,_ in items])
    element,node,actions=items[-1]
    expected=request['node']
    if not node['enabled'] or any(node[k]!=expected[k] for k in ('ref_id','role','name','secure','bounds')):
        raise Failure('화면이 바뀌었어요 (stale reference)')
    action=request['action']
    kind=action['op']
    if kind=='focus_ref':
        success=A.Component.grab_focus(element)
    elif kind=='type_ref':
        success=A.EditableText.set_text_contents(element,action['text'])
    elif kind=='paste_ref':
        success=insert(A,element,action['text'])
    elif kind=='click_ref' and action['button']=='left' and action['count']==1:
        index=next((i for i,a in enumerate(actions) if a.lower() in ('press','click','activate','toggle','jump')),None)
        success=index is not None and A.Action.do_action(element,index)
    else:
        raise Failure('백그라운드에서는 할 수 없는 동작이에요')
    if not success:
        raise Failure('앱이 접근성 동작을 거절했어요')
    emit('AT-SPI2')

def write_bgra(image,display):
    from gi.repository import GdkPixbuf
    w,h=display['width_px'],display['height_px']
    if (image.get_width(),image.get_height())!=(w,h):
        image=image.scale_simple(w,h,GdkPixbuf.InterpType.BILINEAR)
    n=image.get_n_channels()
    stride=image.get_rowstride()
    data=image.get_pixels()
    rows=b''.join(data[y*stride:y*stride+w*n] for y in range(h))
    out=bytearray(w*h*4)
    out[0::4]=rows[2::n]
    out[1::4]=rows[1::n]
    out[2::4]=rows[0::n]
    out[3::4]=b'\xff'*(w*h)
    sys.stdout.buffer.write(out)

def load(path,space):
    gi.require_version('GdkPixbuf','2.0')
    from gi.repository import GdkPixbuf
    image=GdkPixbuf.Pixbuf.new_from_file(path)
    d=request['display']
    if space!='monitor':
        left,top,sx,sy=0,0,1,1
        if space=='union':
            screens=list(monitors())
            left=min(m['origin_x'] for m in screens)
            top=min(m['origin_y'] for m in screens)
            sx=image.get_width()/(max(m['origin_x']+m['width_pt'] for m in screens)-left)
            sy=image.get_height()/(max(m['origin_y']+m['height_pt'] for m in screens)-top)
        x,y=round((d['origin_x']-left)*sx),round((d['origin_y']-top)*sy)
        w,h=round(d['width_pt']*sx),round(d['height_pt']*sy)
        if x<0 or y<0 or x+w>image.get_width() or y+h>image.get_height():
            raise Failure('캡처한 화면 크기가 모니터 배치와 달라요')
        image=image.new_subpixbuf(x,y,w,h)
    write_bgra(image,d)

def portal():
    bus=Gio.bus_get_sync(Gio.BusType.SESSION,None)
    desktop='org.freedesktop.portal.Desktop'
    token='sf'+os.urandom(12).hex()
    sender=bus.get_unique_name()[1:].replace('.','_')
    path='/org/freedesktop/portal/desktop/request/'+sender+'/'+token
    loop=GLib.MainLoop()
    result=[]
    def response(bus,sender,path,interface,signal,params):
        code,values=params.unpack()
        if code==0:
            result.append(values['uri'])
        loop.quit()
    subscription=bus.signal_subscribe(desktop,'org.freedesktop.portal.Request','Response',path,None,Gio.DBusSignalFlags.NONE,response)
    opts={'handle_token':GLib.Variant('s',token),'interactive':GLib.Variant('b',False)}
    try:
        bus.call_sync(desktop,'/org/freedesktop/portal/desktop','org.freedesktop.portal.Screenshot','Screenshot',
                      GLib.Variant('(sa{sv})',('',opts)),None,Gio.DBusCallFlags.NONE,30000,None)
    except GLib.Error:
        raise Failure('화면 캡처 포털을 쓸 수 없어요. grim 또는 xdg-desktop-portal을 설치해 주세요')
    GLib.timeout_add_seconds(60,loop.quit)
    loop.run()
    bus.signal_unsubscribe(subscription)
    if not result:
        raise Failure('화면 캡처가 허용되지 않았어요')
    shot=Gio.File.new_for_uri(result[0]).get_path()
    try:
        load(shot,'union')
    finally:
        os.unlink(shot)

def health():
    result=dict(atspi=False,xlib=False,portal=False)
    enable_accessibility()
    try:
        gi.require_version('Atspi','2.0')
        from gi.repository import Atspi
        if accessibility_bus():
            Atspi.init()
            result['atspi']=Atspi.get_desktop(0) is not None
    except (ImportError,ValueError,GLib.Error):
        pass
    try:
        import Xlib.display
        result['xlib']=True
    except ImportError:
        pass
    try:
        bus=Gio.bus_get_sync(Gio.BusType.SESSION,None)
        names=[]
        for method in ('ListNames','ListActivatableNames'):
            names+=bus.call_sync('org.freedesktop.DBus','/org/freedesktop/DBus','org.freedesktop.DBus',method,
                                 None,None,Gio.DBusCallFlags.NONE,1000,None).unpack()[0]
        result['portal']='org.freedesktop.portal.Desktop' in names
    except GLib.Error:
        pass
    emit(result)

def main():
    if op=='health':
        health()
    elif op=='accessibility':
        enable_accessibility()
    elif op=='displays':
        emit(list(monitors()))
    elif op=='windows':
        emit(windows())
    elif op=='focus_app':
        focus_app()
    elif op=='active_class':
        active_class()
    elif op=='probe':
        probe()
    elif op=='inspect_point':
        inspect_point()
    elif op=='tree' or (op=='input' and request.get('mode')=='background'):
        tree()
    elif op=='decode':
        load(request['file'],request['space'])
    elif op=='portal':
        portal()
    elif op=='cursor':
        display=gdk().Display.get_default()
        _,x,y=display.get_default_seat().get_pointer().get_position()
        emit(dict(x=x,y=y))

try:
    main()
except Failure as error:
    fail('say:'+str(error))
except Exception as error:
    fail('error:'+type(error).__name__)
"#;

#[cfg(test)]
mod tests {
    use super::*;

    const FAKE_XCLIP: &str = r#"#!/bin/sh
dir=$(dirname "$0")
mode=out; mime=UTF8_STRING
while [ $# -gt 0 ]; do
  case "$1" in -i) mode=in ;; -t) mime=$2; shift ;; -selection) shift ;; esac
  shift
done
if [ $mode = in ]; then
  cat > "$dir/data"; echo "$mime" > "$dir/mime"; (sleep 5 &); exit 0
fi
[ -f "$dir/mime" ] || exit 1
if [ "$mime" = TARGETS ]; then echo TARGETS; cat "$dir/mime"; exit 0; fi
[ "$mime" = "$(cat "$dir/mime")" ] && cat "$dir/data"
"#;

    const FAKE_XDOTOOL: &str = r#"#!/bin/sh
dir=$(dirname "$0")
echo "$*" >> "$dir/log"
[ "$1" = type ] && cat >> "$dir/typed"
[ "$1" = key ] && [ -f "$dir/data" ] && cp "$dir/data" "$dir/pasted"
exit 0
"#;

    fn script(dir: &Path, name: &str, body: &str) -> PathBuf {
        let path = dir.join(name);
        let status = capture(
            Command::new("sh")
                .args(["-c", "cat > \"$1\" && chmod 755 \"$1\"", "sh"])
                .arg(&path),
            Some(body.as_bytes()),
            TOOL_TIMEOUT,
        )
        .unwrap()
        .status;
        assert!(status.success());
        path
    }

    fn host(session: Session, dir: &Path) -> Host {
        Host {
            session,
            path: dir.into(),
            uinput: dir.join("uinput"),
        }
    }

    fn desk() -> (Scratch, Host) {
        let dir = Scratch::new().unwrap();
        script(&dir.0, "xclip", FAKE_XCLIP);
        script(&dir.0, "xdotool", FAKE_XDOTOOL);
        let host = host(Session::X11, &dir.0);
        (dir, host)
    }

    fn holding(dir: &Path, mime: &str, data: &[u8]) {
        fs::write(dir.join("mime"), format!("{mime}\n")).unwrap();
        fs::write(dir.join("data"), data).unwrap();
    }

    fn held(dir: &Path) -> (String, Vec<u8>) {
        (
            fs::read_to_string(dir.join("mime"))
                .unwrap()
                .trim()
                .to_string(),
            fs::read(dir.join("data")).unwrap(),
        )
    }

    fn log(dir: &Path) -> String {
        fs::read_to_string(dir.join("log")).unwrap_or_default()
    }

    fn act_as(host: &Host, action: ActionCommand, entry: TextEntry) -> Result<String> {
        let request = json!({
            "op": "input",
            "action": action,
            "mode": "drive",
            "point": {"x": 5, "y": 6},
            "entry": entry,
        });
        Ok(serde_json::from_slice(&input(host, request)?)?)
    }

    fn act(host: &Host, action: ActionCommand) -> Result<String> {
        act_as(host, action, TextEntry::MayPaste)
    }

    #[test]
    fn a_secure_node_on_x11_never_reaches_the_clipboard() {
        let (dir, host) = desk();
        holding(&dir.0, "UTF8_STRING", b"mine");
        let secret = "비밀번호123";
        for action in [
            ActionCommand::TypeRef {
                target_ref: "@e1".into(),
                text: secret.into(),
            },
            ActionCommand::PasteRef {
                target_ref: "@e1".into(),
                text: "ascii".into(),
            },
            ActionCommand::Type {
                text: secret.into(),
            },
        ] {
            let error = act_as(&host, action, TextEntry::KeystrokesOnly).unwrap_err();
            assert!(!format!("{error:#}").contains(secret));
        }
        let unmarked = json!({"op":"input","action":{"op":"type","text":secret},"mode":"drive"});
        assert!(input(&host, unmarked).is_err());
        assert_eq!(held(&dir.0), ("UTF8_STRING".into(), b"mine".to_vec()));
        assert!(!dir.0.join("pasted").exists());
        let via = act_as(
            &host,
            ActionCommand::Type {
                text: "hunter2".into(),
            },
            TextEntry::KeystrokesOnly,
        )
        .unwrap();
        assert_eq!(via, "xdotool");
        assert_eq!(fs::read(dir.0.join("typed")).unwrap(), b"hunter2");
    }

    #[test]
    fn a_secure_node_on_wayland_without_a_working_wtype_never_reaches_the_clipboard() {
        for wtype in [None, Some("#!/bin/sh\nexit 1\n")] {
            let dir = Scratch::new().unwrap();
            for tool in ["wl-copy", "wl-paste"] {
                script(
                    &dir.0,
                    tool,
                    "#!/bin/sh\n: > \"$(dirname \"$0\")/clipboard-used\"\n",
                );
            }
            if let Some(body) = wtype {
                script(&dir.0, "wtype", body);
            }
            let host = host(Session::Wayland, &dir.0);
            for action in [
                ActionCommand::Type {
                    text: "hunter2".into(),
                },
                ActionCommand::Paste {
                    text: "hunter2".into(),
                },
            ] {
                assert!(act_as(&host, action, TextEntry::KeystrokesOnly).is_err());
            }
            assert!(!dir.0.join("clipboard-used").exists());
        }
    }

    #[test]
    fn only_a_secure_node_demands_keystrokes() {
        let mut node: sf_protocol::UiNode = serde_json::from_value(json!({
            "ref_id":"@e1","role":"text_field","name":"Password","value":null,
            "bounds":{"x":0,"y":0,"w":1,"h":1},"secure":true,"actions":[],
            "enabled":true,"focused":false,"children_count":0,
        }))
        .unwrap();
        assert_eq!(TextEntry::for_node(Some(&node)), TextEntry::KeystrokesOnly);
        node.secure = false;
        assert_eq!(TextEntry::for_node(Some(&node)), TextEntry::MayPaste);
        assert_eq!(TextEntry::for_node(None), TextEntry::MayPaste);
    }

    #[test]
    fn only_installed_applications_can_be_launched() {
        let dir = Scratch::new().unwrap();
        let loose: Vec<PathBuf> = ["editor", "poweroff", "x.sh", "x.bat"]
            .into_iter()
            .map(|name| script(&dir.0, name, "#!/bin/sh\n"))
            .collect();
        let host = host(Session::X11, &dir.0);
        let entries = [entry(
            "org.test.Notes",
            "Name=Notes\nExec=editor --new %f\n",
        )];
        for app in loose.iter().map(|path| path.to_str().unwrap()).chain([
            "/home/u/x.sh",
            "poweroff",
            r"\\server\share\x.exe",
            "x.bat",
        ]) {
            assert!(command_for(&host, &entries, app).is_err(), "{app}");
        }
        assert_eq!(
            command_for(&host, &entries, "Notes").unwrap(),
            (dir.0.join("editor"), vec!["--new".to_string()])
        );
    }

    fn words(plan: &[Vec<String>]) -> Vec<String> {
        plan.iter().map(|args| args.join(" ")).collect()
    }

    #[test]
    fn wayland_wins_over_the_xwayland_display() {
        let some = |v: &'static str| Some(OsStr::new(v));
        assert_eq!(
            detect_session(some("wayland-0"), some(":0")),
            Session::Wayland
        );
        assert_eq!(detect_session(None, some(":0")), Session::X11);
        assert_eq!(detect_session(some(""), some(":1")), Session::X11);
        assert_eq!(detect_session(None, some("")), Session::Headless);
    }

    #[test]
    fn install_hints_follow_the_package_manager() {
        let hint = |m, p| install_command(Some(m), p);
        assert_eq!(
            hint(Manager::Apt, Package::Xdotool),
            "sudo apt install xdotool"
        );
        assert_eq!(
            hint(Manager::Dnf, Package::Xlib),
            "sudo dnf install python3-xlib"
        );
        assert_eq!(
            hint(Manager::Pacman, Package::Xlib),
            "sudo pacman -S python-xlib"
        );
        assert_eq!(
            hint(Manager::Zypper, Package::WlClipboard),
            "sudo zypper install wl-clipboard"
        );
        let dir = Scratch::new().unwrap();
        script(&dir.0, "dnf", "#!/bin/sh\n");
        assert_eq!(
            host(Session::X11, &dir.0).install_hint(Package::Grim),
            "sudo dnf install grim"
        );
    }

    #[test]
    fn key_chords_are_rendered_for_each_tool() {
        let press = |keys: &[&str]| ActionCommand::Press {
            keys: keys.iter().map(ToString::to_string).collect(),
        };
        let plan = |driver, action: &ActionCommand| key_plan(driver, action).unwrap().join(" ");
        let chord = press(&["Ctrl", "shift", "v"]);
        assert_eq!(plan(Driver::Xdotool, &chord), "key Control_L+Shift_L+v");
        assert_eq!(
            plan(Driver::Wtype, &chord),
            "-M ctrl -M shift -k v -m shift -m ctrl -k VoidSymbol",
            "GTK3 cannot match a shortcut on the last key of a wtype keymap"
        );
        assert_eq!(
            plan(Driver::Ydotool, &chord),
            "key 29:1 42:1 47:1 47:0 42:0 29:0"
        );
        assert_eq!(plan(Driver::YdotoolLegacy, &chord), "key ctrl+shift+v");
        assert_eq!(
            plan(Driver::YdotoolLegacy, &press(&["space"])),
            "key  ",
            "0.1 reads the word space as the letter s"
        );
        assert_eq!(plan(Driver::Xdotool, &press(&["Return"])), "key Return");
        assert_eq!(
            plan(Driver::Xdotool, &press(&["ctrl", "+"])),
            "key Control_L+U002B"
        );
        let hold = ActionCommand::Hold { key: "a".into() };
        let release = ActionCommand::Release { key: "a".into() };
        assert_eq!(plan(Driver::Xdotool, &hold), "keydown a");
        assert_eq!(plan(Driver::Ydotool, &hold), "key 30:1");
        assert_eq!(plan(Driver::Ydotool, &release), "key 30:0");
        assert_eq!(
            plan(
                Driver::Xdotool,
                &press(&["cmd", "A", "page_up", "F5", "KP_0", "Menu"])
            ),
            "key Super_L+A+Prior+F5+KP_0+Menu"
        );
        assert_eq!(
            plan(Driver::Ydotool, &press(&["win", "f12", "right"])),
            "key 125:1 88:1 106:1 106:0 88:0 125:0"
        );
        assert!(key_plan(Driver::Wtype, &hold).is_err());
        assert!(key_plan(Driver::YdotoolLegacy, &hold).is_err());
        assert!(key_plan(Driver::Xdotool, &press(&["a; rm"])).is_err());
        assert!(key_plan(Driver::YdotoolLegacy, &press(&["XF86AudioPlay"])).is_err());
    }

    #[test]
    fn pointer_commands_match_each_tool_syntax() {
        let plan = |driver, action| {
            words(&pointer_plan(driver, &steps(&action, None, MouseButton::Left).unwrap()).unwrap())
        };
        let right = ActionCommand::Click {
            x: 10,
            y: 20,
            button: MouseButton::Right,
            count: 2,
        };
        assert_eq!(
            plan(Driver::Xdotool, right.clone()),
            ["mousemove 10 20 click --repeat 2 3"]
        );
        assert_eq!(
            plan(Driver::Ydotool, right.clone()),
            ["mousemove --absolute -x 10 -y 20", "click --repeat 2 0xC1"]
        );
        assert_eq!(
            plan(Driver::YdotoolLegacy, right),
            ["mousemove 10 20", "click 2", "click 2"]
        );
        let drag = ActionCommand::Drag {
            x1: 0,
            y1: 0,
            x2: 100,
            y2: 40,
        };
        assert_eq!(
            plan(Driver::Xdotool, drag.clone()),
            ["mousemove 0 0 mousedown 1 mousemove 50 20 mousemove 100 40 mouseup 1"]
        );
        assert_eq!(plan(Driver::Ydotool, drag.clone())[1], "click 0x40");
        let drag = steps(&drag, None, MouseButton::Left).unwrap();
        assert!(pointer_plan(Driver::YdotoolLegacy, &drag).is_err());
        let scroll = ActionCommand::Scroll {
            x: 5,
            y: 6,
            dx: 0,
            dy: -300,
        };
        assert_eq!(
            plan(Driver::Xdotool, scroll.clone()),
            ["mousemove 5 6 click --repeat 3 5"]
        );
        assert_eq!(
            plan(Driver::Ydotool, scroll)[1],
            "mousemove --wheel -x 0 -y -3"
        );
    }

    #[test]
    fn scroll_pixels_become_whole_wheel_notches() {
        assert_eq!([0, 1, -100, 250].map(notches), [0, 1, -1, 3]);
        assert_eq!(notches(i32::MIN), -100);
    }

    #[test]
    fn a_held_right_button_is_released_as_right() {
        let (dir, host) = desk();
        input(
            &host,
            json!({"op":"input","action":{"op":"release_mouse","button":"right"}}),
        )
        .unwrap();
        assert_eq!(log(&dir.0), "mouseup 3\n");
    }

    #[test]
    fn ascii_is_typed_and_leaves_the_clipboard_alone() {
        let (dir, host) = desk();
        holding(&dir.0, "UTF8_STRING", b"mine");
        let via = act(
            &host,
            ActionCommand::Type {
                text: "hello world\n".into(),
            },
        )
        .unwrap();
        assert_eq!(via, "xdotool");
        assert_eq!(log(&dir.0), "type --file -\n");
        assert_eq!(fs::read(dir.0.join("typed")).unwrap(), b"hello world\n");
        assert!(!dir.0.join("pasted").exists());
    }

    #[test]
    fn hangul_is_pasted_and_the_previous_clipboard_returns() {
        let (dir, host) = desk();
        holding(&dir.0, "UTF8_STRING", "이전 내용".as_bytes());
        let started = Instant::now();
        let text = "안녕하세요 👋 日本語";
        let via = act(&host, ActionCommand::Type { text: text.into() }).unwrap();
        assert_eq!(via, "clipboard");
        assert_eq!(log(&dir.0), "key Control_L+v\n");
        assert_eq!(fs::read(dir.0.join("pasted")).unwrap(), text.as_bytes());
        assert_eq!(held(&dir.0).1, "이전 내용".as_bytes());
        assert!(
            started.elapsed() < Duration::from_secs(4),
            "waited on the pipes of the forked clipboard owner"
        );
    }

    #[test]
    fn a_copied_image_survives_a_paste() {
        let (dir, host) = desk();
        holding(&dir.0, "image/png", b"\x89PNG\0\xff");
        act(&host, ActionCommand::Paste { text: "x".into() }).unwrap();
        assert_eq!(
            held(&dir.0),
            ("image/png".into(), b"\x89PNG\0\xff".to_vec())
        );
    }

    #[test]
    fn an_empty_or_unreadable_clipboard_is_cleared_not_filled_with_our_text() {
        for previous in [None, Some("application/x-private")] {
            let (dir, host) = desk();
            if let Some(mime) = previous {
                holding(&dir.0, mime, b"opaque");
            }
            act(
                &host,
                ActionCommand::Paste {
                    text: "secret".into(),
                },
            )
            .unwrap();
            assert_eq!(held(&dir.0).1, b"");
        }
    }

    #[test]
    fn a_clipboard_changed_during_the_paste_is_not_overwritten() {
        let (dir, host) = desk();
        holding(&dir.0, "UTF8_STRING", b"old");
        let clipboard = Clipboard::find(&host).unwrap();
        clipboard
            .lend(b"ours", Duration::ZERO, || {
                holding(&dir.0, "UTF8_STRING", b"the user just copied this");
                Ok(())
            })
            .unwrap();
        assert_eq!(held(&dir.0).1, b"the user just copied this");
    }

    #[test]
    fn a_failed_paste_restores_the_clipboard_and_never_echoes_the_text() {
        let (dir, host) = desk();
        holding(&dir.0, "UTF8_STRING", b"old");
        script(&dir.0, "xdotool", "#!/bin/sh\nexit 1\n");
        let error = act(
            &host,
            ActionCommand::Paste {
                text: "비밀번호123".into(),
            },
        )
        .unwrap_err();
        assert!(!format!("{error:#}").contains("비밀번호"));
        assert_eq!(held(&dir.0).1, b"old");
    }

    #[test]
    fn wayland_typing_presses_return_and_tab_as_their_own_keys() {
        let dir = Scratch::new().unwrap();
        script(
            &dir.0,
            "wtype",
            "#!/bin/sh\ndir=$(dirname \"$0\")\necho \"$*\" >> \"$dir/log\"\nif [ \"$1\" = - ]; then cat >> \"$dir/log\"; echo >> \"$dir/log\"; fi\n",
        );
        let text = "한글\t👋\n".into();
        let via = act(
            &host(Session::Wayland, &dir.0),
            ActionCommand::Type { text },
        )
        .unwrap();
        assert_eq!(via, "wtype");
        assert_eq!(
            log(&dir.0),
            "-k VoidSymbol\n-\n한글\n-k Tab -k VoidSymbol\n-\n👋\n-k Return -k VoidSymbol\n"
        );
    }

    #[test]
    fn wayland_clipboard_text_is_declared_as_text_not_guessed() {
        let dir = Scratch::new().unwrap();
        script(
            &dir.0,
            "wl-copy",
            "#!/bin/sh\ndir=$(dirname \"$0\")\necho \"$*\" >> \"$dir/log\"\ncat > \"$dir/data\"\n",
        );
        script(&dir.0, "wl-paste", "#!/bin/sh\n");
        let clipboard = Clipboard::find(&host(Session::Wayland, &dir.0)).unwrap();
        clipboard.write(None, b"PASTED").unwrap();
        assert_eq!(log(&dir.0), "--type text/plain;charset=utf-8\n");
    }

    #[test]
    fn terminals_get_their_own_paste_chord() {
        let chord = |class: &str| {
            paste_chord(surface(&[class.to_string()])).map(|a| match a {
                ActionCommand::Press { keys } => keys.join("+"),
                _ => String::new(),
            })
        };
        assert_eq!(chord("Gnome-terminal").unwrap(), "ctrl+shift+v");
        assert_eq!(chord("konsole").unwrap(), "ctrl+shift+v");
        assert_eq!(chord("Firefox").unwrap(), "ctrl+v");
        assert!(chord("XTerm").is_err());
    }

    #[test]
    fn a_missing_tool_is_named_with_how_to_install_it() {
        let dir = Scratch::new().unwrap();
        script(&dir.0, "apt-get", "#!/bin/sh\n");
        let click = ActionCommand::Move { x: 1, y: 1 };
        for (session, hint) in [
            (Session::X11, "sudo apt install xdotool"),
            (Session::Wayland, "sudo apt install ydotool"),
        ] {
            let error = act(&host(session, &dir.0), click.clone()).unwrap_err();
            assert!(error.to_string().contains(hint), "{error}");
        }
    }

    #[test]
    fn ydotool_versions_are_told_apart_by_their_help() {
        let dir = Scratch::new().unwrap();
        let host = host(Session::Wayland, &dir.0);
        script(
            &dir.0,
            "ydotool",
            "#!/bin/sh\nprintf 'click\\nmousemove\\nrecorder\\n' >&2\n[ \"$1\" = help ] || echo \"$*\" >> \"$(dirname \"$0\")/log\"\n",
        );
        fs::write(&host.uinput, "").unwrap();
        act(&host, ActionCommand::Move { x: 3, y: 4 }).unwrap();
        assert_eq!(log(&dir.0), "mousemove 3 4\n");
    }

    #[test]
    fn old_ydotool_without_uinput_access_is_reported_not_ready() {
        let dir = Scratch::new().unwrap();
        script(&dir.0, "ydotool", "#!/bin/sh\necho recorder\n");
        let host = host(Session::Wayland, &dir.0);
        let (detail, hint) = input_state(&host).unwrap_err();
        assert!(detail.contains("uinput"));
        assert_eq!(hint.as_deref(), Some(UINPUT_HINT));
    }

    #[test]
    fn probes_work_and_explain_themselves_without_python() {
        let dir = Scratch::new().unwrap();
        script(&dir.0, "pacman", "#!/bin/sh\n");
        let probes = probes(&host(Session::X11, &dir.0));
        let ids: Vec<_> = probes.iter().map(|p| p.id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "linux.session",
                "linux.atspi",
                "linux.input",
                "linux.clipboard",
                "linux.capture"
            ]
        );
        assert!(probes[0].ready);
        for probe in &probes[1..] {
            assert!(!probe.ready, "{}", probe.id);
            assert!(
                probe
                    .install_hint
                    .as_deref()
                    .is_some_and(|h| h.starts_with("sudo pacman -S ") && !h.contains('\n')),
                "{}",
                probe.id
            );
        }
    }

    #[test]
    fn bridge_failures_name_the_missing_piece_without_leaking_output() {
        let host = host(Session::X11, Path::new("/nonexistent"));
        let status = Command::new("false").status().unwrap();
        let message = |stderr: &str| bridge_failure(&host, "input", stderr.as_bytes(), status);
        assert!(
            message("warning\nstarfall:missing:xlib\n")
                .to_string()
                .contains("python3-xlib")
        );
        let crashed = message("Traceback: secret\nstarfall:error:ValueError\n").to_string();
        assert!(crashed.contains("ValueError") && !crashed.contains("secret"));
        assert!(!message("secret").to_string().contains("secret"));
    }

    #[test]
    fn a_password_manager_of_unknown_position_hides_the_whole_desktop() {
        let mut windows = vec![
            json!({"owner_name":"Editor","bounds":{"x":0,"y":0,"w":10,"h":10}}),
            json!({"owner_name":"1Password","bounds":{"x":0,"y":0,"w":10,"h":10}}),
        ];
        conceal_unplaceable(&mut windows, Rect::new(0, 0, 3840, 1080));
        assert_eq!(windows[0]["owner_name"], "1Password");
        assert_eq!(windows[0]["bounds"]["w"], 3840);
        assert_eq!(windows[1]["bounds"]["w"], 10);
    }

    #[test]
    fn grim_dimensions_come_from_the_ppm_header() {
        assert_eq!(
            ppm_size(b"P6\n3840 2160\n255\n\xff\x00"),
            Some((3840, 2160))
        );
        assert_eq!(ppm_size(b"\x89PNG"), None);
    }

    fn entry(id: &str, body: &str) -> Entry {
        parse_entry(id, &format!("[Desktop Entry]\nType=Application\n{body}")).unwrap()
    }

    #[test]
    fn free_text_finds_the_matching_application() {
        let entries = [
            entry(
                "org.mozilla.firefox",
                "Name=Firefox Web Browser\nName[ko]=파이어폭스\nExec=firefox %u\n[Desktop Action new]\nExec=firefox --new\n",
            ),
            entry(
                "firefox-helper",
                "Name=Firefox\nNoDisplay=true\nExec=helper\n",
            ),
            entry(
                "code",
                "Name=Visual Studio Code\nStartupWMClass=Code\nExec=\"/opt/My Code/code\" --unity %F\n",
            ),
        ];
        let id = |q| find_entry(&entries, q).map(|e| e.id.as_str());
        assert_eq!(id("Firefox"), Some("org.mozilla.firefox"));
        assert_eq!(id("파이어폭스"), Some("org.mozilla.firefox"));
        assert_eq!(id("visual studio code"), Some("code"));
        assert_eq!(id("Visual"), Some("code"));
        assert_eq!(id("nothing"), None);
        assert_eq!(entries[0].exec, ["firefox"]);
        assert_eq!(entries[2].exec, ["/opt/My Code/code", "--unity"]);
        assert_eq!(
            parse_entry("x", "[Desktop Entry]\nHidden=true\nExec=x\n"),
            None
        );
    }

    #[test]
    fn launched_programs_leave_no_zombies() {
        let child = detached(Path::new("/bin/true"), &[]).unwrap();
        let proc = PathBuf::from(format!("/proc/{}", child.id()));
        reap(child);
        let deadline = Instant::now() + Duration::from_secs(3);
        while proc.exists() {
            assert!(Instant::now() < deadline, "child was never reaped");
            thread::sleep(Duration::from_millis(10));
        }
    }

    const LIVE_WINDOW: &str = r#"
import sys, gi
gi.require_version('Gtk','3.0')
from gi.repository import Gtk
window=Gtk.Window(title='Starfall Live')
box=Gtk.Box(orientation=Gtk.Orientation.VERTICAL)
entry=Gtk.Entry(); entry.get_accessible().set_name('message')
secret=Gtk.Entry(); secret.set_visibility(False); secret.set_text('hunter2-secret')
button=Gtk.Button(label='Press me')
def note(name,value):
    open(sys.argv[1]+'/'+name,'w').write(value)
entry.connect('changed',lambda e:note('entry',e.get_text()))
button.connect('clicked',lambda b:note('clicked','yes'))
for widget in (entry,secret,button):
    box.pack_start(widget,False,False,0)
window.add(box); window.set_default_size(480,240); window.show_all(); Gtk.main()
"#;

    struct Running(Child);

    impl Drop for Running {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    #[test]
    #[ignore = "needs a live X11 or Wayland session with AT-SPI2, PyGObject and a clipboard tool"]
    fn live_round_trip_through_a_real_window() {
        use crate::OsBackend;
        use sf_protocol::{InputMode, UiRole};

        let dir = Scratch::new().unwrap();
        let _window = Running(
            Command::new("python3")
                .args(["-c", LIVE_WINDOW])
                .arg(&dir.0)
                .spawn()
                .unwrap(),
        );
        thread::sleep(Duration::from_secs(2));
        let host = Host::current();
        let clipboard = Clipboard::find(&host).unwrap();
        clipboard.write(None, b"previous").unwrap();
        let desktop = LinuxBackend::new();
        let app = _window.0.id().to_string();
        let tree = || desktop.capture_tree(Some(&app), 100).unwrap();
        let first = tree();
        assert!(!format!("{:?}", first.nodes).contains("hunter2"));
        let find = |role: UiRole| first.nodes.iter().find(|n| n.role == role).unwrap();
        let field = find(UiRole::TextField).ref_id.clone();
        let button = find(UiRole::Button).ref_id.clone();
        let read = |name: &str| fs::read_to_string(dir.0.join(name)).unwrap_or_default();
        let run = |action: ActionCommand, mode| {
            let outcome = desktop
                .execute(&action, mode, Some(&tree()), Some(&app))
                .unwrap();
            assert!(outcome.ok, "{:?}", outcome.error);
            thread::sleep(Duration::from_millis(300));
        };
        let korean = "안녕하세요 👋 日本語";

        run(
            ActionCommand::ClickRef {
                target_ref: button,
                button: MouseButton::Left,
                count: 1,
            },
            InputMode::Drive,
        );
        assert_eq!(read("clicked"), "yes");
        run(
            ActionCommand::PasteRef {
                target_ref: field.clone(),
                text: korean.into(),
            },
            InputMode::Drive,
        );
        assert_eq!(read("entry"), korean);
        assert_eq!(clipboard.text().as_deref(), Some(b"previous".as_slice()));
        run(
            ActionCommand::Press {
                keys: vec!["ctrl".into(), "a".into()],
            },
            InputMode::Drive,
        );
        run(
            ActionCommand::Type {
                text: "typed 123".into(),
            },
            InputMode::Drive,
        );
        assert_eq!(read("entry"), "typed 123");
        run(
            ActionCommand::TypeRef {
                target_ref: field,
                text: "뒤에서".into(),
            },
            InputMode::Background,
        );
        assert_eq!(read("entry"), "뒤에서");

        let display = desktop.displays().unwrap().remove(0);
        let frame = desktop.capture_screen(Some(display.id), &[]).unwrap();
        assert_eq!(
            (frame.width, frame.height),
            (display.width_px, display.height_px)
        );
        if host.session == Session::X11 {
            let minimise = "xdotool search --name '^Starfall Live$' windowminimize";
            run_shell(minimise);
            assert!(
                desktop
                    .windows(Some(&app))
                    .unwrap()
                    .iter()
                    .all(|w| !w.is_target)
            );
        }
        let focus = ActionCommand::FocusApp {
            app: "Starfall Live".into(),
        };
        assert!(
            desktop
                .execute(&focus, InputMode::Drive, None, None)
                .unwrap()
                .ok
        );
        assert!(
            desktop
                .windows(Some(&app))
                .unwrap()
                .iter()
                .any(|w| w.is_target)
        );
    }

    fn run_shell(line: &str) {
        run(Path::new("/bin/sh"), &["-c", line], None, TOOL_TIMEOUT).unwrap();
        thread::sleep(Duration::from_millis(500));
    }
}
