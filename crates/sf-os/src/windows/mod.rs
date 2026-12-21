mod clipboard;
mod input;
mod pure;
mod screen;
mod shell;
mod uia;
mod window;

pub use crate::desktop::Desktop as WindowsBackend;
pub(super) use shell::{launch_app, open_url};

use crate::CapabilityProbe;
use ::windows::Win32::System::Com::{COINIT, COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};
use anyhow::{Context, Result, anyhow, bail};
use serde_json::Value;
use sf_protocol::{DisplayInfo, PermissionState, Point};

pub fn attach_parent_console() {
    use ::windows::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
    let _ = unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
}

struct Com;

impl Com {
    fn enter(model: COINIT) -> Result<Self> {
        unsafe { CoInitializeEx(None, model) }.ok()?;
        Ok(Self)
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        unsafe { CoUninitialize() }
    }
}

fn on_com_thread<T: Send>(model: COINIT, work: impl FnOnce() -> Result<T> + Send) -> Result<T> {
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .spawn_scoped(scope, move || {
                let _com = Com::enter(model)?;
                work()
            })?
            .join()
            .map_err(|_| anyhow!("Windows 데스크톱 작업이 중단됐어요"))?
    })
}

fn on_desktop_thread<T: Send>(work: impl FnOnce() -> Result<T> + Send) -> Result<T> {
    on_com_thread(COINIT_MULTITHREADED, move || {
        screen::become_dpi_aware();
        work()
    })
}

pub(super) fn invoke(request: Value) -> Result<Vec<u8>> {
    on_desktop_thread(|| dispatch(&request))
}

fn field<T: serde::de::DeserializeOwned>(request: &Value, name: &str) -> Result<T> {
    serde_json::from_value(request[name].clone())
        .with_context(|| format!("invalid desktop request field {name}"))
}

fn json<T: serde::Serialize>(value: T) -> Result<Vec<u8>> {
    Ok(serde_json::to_vec(&value)?)
}

fn dispatch(request: &Value) -> Result<Vec<u8>> {
    let op = request["op"]
        .as_str()
        .context("desktop request without op")?;
    match op {
        "permissions" => json(permissions()),
        "displays" => json(screen::displays()?),
        "cursor" => json(screen::cursor()?),
        "screen" => screen::capture(&field::<DisplayInfo>(request, "display")?),
        "windows" => json(window::list()?),
        "focus_app" => json(window::focus(&field::<String>(request, "app")?)?),
        "probe" => json(window::probe()?),
        "inspect_point" => json(uia::inspect_point(
            field::<Point>(request, "point")?,
            request["app"].as_str(),
        )?),
        "tree" => json(uia::tree(
            field(request, "pid")?,
            request["title"].as_str().unwrap_or_default(),
            field(request, "limit")?,
        )?),
        "input" if request["mode"] == "background" => json(uia::act(request)?),
        "input" => json(input::drive(request)?),
        _ => bail!("unsupported desktop operation {op}"),
    }
}

fn permissions() -> PermissionState {
    let accessibility = uia::reachable();
    PermissionState {
        accessibility,
        screen_recording: screen::can_capture(),
        input_monitoring: false,
        tier0_ax_ready: accessibility,
        note: "관리자 권한으로 실행 중인 창은 조작할 수 없어요.".into(),
    }
}

fn probe(id: &str, label: &str, ready: bool, yes: &str, no: &str) -> CapabilityProbe {
    CapabilityProbe {
        id: id.into(),
        label: label.into(),
        detail: if ready { yes } else { no }.into(),
        ready,
        required: true,
        install_hint: None,
    }
}

pub(super) const fn window_positions_are_known() -> bool {
    true
}

pub(super) fn capability_probes() -> Vec<CapabilityProbe> {
    on_desktop_thread(|| {
        Ok(vec![
            probe(
                "ui_automation",
                "UI 자동화",
                uia::reachable(),
                "앱의 버튼과 입력란을 읽을 수 있어요.",
                "UI 자동화에 연결하지 못했어요. Windows를 다시 시작한 뒤 확인해 주세요.",
            ),
            probe(
                "input_injection",
                "마우스·키보드 입력",
                input::desktop_is_interactive(),
                "클릭과 타이핑을 보낼 수 있어요. 관리자 권한 창은 제외돼요.",
                "화면이 잠겨 있거나 원격 세션이 최소화되어 입력할 수 없어요.",
            ),
            probe(
                "dpi_awareness",
                "화면 배율 인식",
                screen::is_dpi_aware(),
                "모니터마다 다른 배율에서도 정확한 위치를 눌러요.",
                "화면 배율을 인식하지 못해 클릭 위치가 어긋날 수 있어요.",
            ),
            probe(
                "screen_capture",
                "화면 캡처",
                screen::can_capture(),
                "화면을 읽을 수 있어요.",
                "화면을 캡처하지 못했어요. 화면 잠금을 풀고 다시 확인해 주세요.",
            ),
        ])
    })
    .unwrap_or_default()
}
