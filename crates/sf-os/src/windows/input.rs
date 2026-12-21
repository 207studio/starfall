use super::pure::{self, Key, KeyName, Stroke};
use super::{clipboard, field, window};
use ::windows::Win32::Foundation::{ERROR_ACCESS_DENIED, HANDLE, HWND, POINT};
use ::windows::Win32::Security::{
    GetSidSubAuthority, GetSidSubAuthorityCount, GetTokenInformation, TOKEN_MANDATORY_LABEL,
    TOKEN_QUERY, TokenIntegrityLevel,
};
use ::windows::Win32::System::StationsAndDesktops::{
    CloseDesktop, DESKTOP_CONTROL_FLAGS, DESKTOP_READOBJECTS, OpenInputDesktop,
};
use ::windows::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
};
use ::windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBD_EVENT_FLAGS, KEYBDINPUT,
    KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, MAPVK_VK_TO_VSC, MOUSE_EVENT_FLAGS,
    MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_HWHEEL, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP,
    MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_MOVE, MOUSEEVENTF_RIGHTDOWN,
    MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_VIRTUALDESK, MOUSEEVENTF_WHEEL, MOUSEINPUT, MapVirtualKeyW,
    SendInput, VIRTUAL_KEY, VkKeyScanW,
};
use ::windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_SWAPBUTTON,
    SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, WindowFromPoint,
};
use ::windows::core::Owned;
use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;
use sf_protocol::{ActionCommand, MouseButton, Point};
use std::time::Duration;

const BLOCKED: &str = "Windows가 입력을 차단했어요. 화면이 잠겨 있거나 대상 창이 관리자 권한으로 실행 중일 수 있어요.";
const ELEVATED: &str = "대상 창이 관리자 권한으로 실행 중이라 입력할 수 없어요. 그 앱을 일반 권한으로 다시 열어 주세요.";

fn pause(milliseconds: u64) {
    std::thread::sleep(Duration::from_millis(milliseconds));
}

fn send(inputs: &[INPUT]) -> Result<()> {
    let sent = unsafe { SendInput(inputs, size_of::<INPUT>() as i32) };
    ensure!(sent as usize == inputs.len(), BLOCKED);
    Ok(())
}

fn mouse(flags: MOUSE_EVENT_FLAGS, dx: i32, dy: i32, data: i32) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx,
                dy,
                mouseData: data as u32,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

fn keyboard(vk: u16, scan: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(vk),
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

pub fn claim_last_input() -> Result<()> {
    send(&[mouse(MOUSEEVENTF_MOVE, 0, 0, 0)])
}

pub fn desktop_is_interactive() -> bool {
    unsafe {
        OpenInputDesktop(DESKTOP_CONTROL_FLAGS(0), false, DESKTOP_READOBJECTS)
            .map(|desktop| {
                let _ = CloseDesktop(desktop);
            })
            .is_ok()
    }
}

fn integrity(process: HANDLE) -> ::windows::core::Result<u32> {
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(process, TOKEN_QUERY, &mut token)?;
        let token = Owned::new(token);
        let mut buffer = [0u64; 16];
        let mut length = 0;
        GetTokenInformation(
            *token,
            TokenIntegrityLevel,
            Some(buffer.as_mut_ptr().cast()),
            size_of_val(&buffer) as u32,
            &mut length,
        )?;
        let label = &*buffer.as_ptr().cast::<TOKEN_MANDATORY_LABEL>();
        let count = *GetSidSubAuthorityCount(label.Label.Sid);
        Ok(*GetSidSubAuthority(
            label.Label.Sid,
            u32::from(count.saturating_sub(1)),
        ))
    }
}

fn outranks_us(pid: u32) -> bool {
    let Ok(ours) = integrity(unsafe { GetCurrentProcess() }) else {
        return false;
    };
    let Ok(process) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) })
    else {
        return false;
    };
    let process = unsafe { Owned::new(process) };
    match integrity(*process) {
        Ok(theirs) => theirs > ours,
        Err(error) => error.code() == ERROR_ACCESS_DENIED.to_hresult(),
    }
}

fn ensure_reachable(target: HWND) -> Result<()> {
    ensure!(
        target.is_invalid() || !outranks_us(window::process_of(target)),
        ELEVATED
    );
    Ok(())
}

fn ensure_keyboard_reachable() -> Result<()> {
    ensure_reachable(unsafe { GetForegroundWindow() })
}

fn glide(to: Point) -> Result<()> {
    let (x, y) = unsafe {
        (
            pure::absolute(
                to.x,
                GetSystemMetrics(SM_XVIRTUALSCREEN),
                GetSystemMetrics(SM_CXVIRTUALSCREEN),
            ),
            pure::absolute(
                to.y,
                GetSystemMetrics(SM_YVIRTUALSCREEN),
                GetSystemMetrics(SM_CYVIRTUALSCREEN),
            ),
        )
    };
    let flags = MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK;
    send(&[mouse(flags, x, y, 0)])
}

fn move_to(to: Point) -> Result<()> {
    ensure_reachable(unsafe { WindowFromPoint(POINT { x: to.x, y: to.y }) })?;
    glide(to)
}

fn button(button: MouseButton, down: bool) -> Result<()> {
    let swapped = unsafe { GetSystemMetrics(SM_SWAPBUTTON) } != 0;
    let button = match button {
        MouseButton::Left if swapped => MouseButton::Right,
        MouseButton::Right if swapped => MouseButton::Left,
        other => other,
    };
    let (press, release) = match button {
        MouseButton::Left => (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP),
        MouseButton::Right => (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP),
        MouseButton::Middle => (MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP),
    };
    send(&[mouse(if down { press } else { release }, 0, 0, 0)])
}

fn click(at: Option<Point>, which: MouseButton, count: u8) -> Result<()> {
    move_to(at.context("click without a position")?)?;
    for _ in 0..count {
        pause(30);
        button(which, true)?;
        pause(10);
        button(which, false)?;
    }
    Ok(())
}

fn drag(from: Point, to: Point) -> Result<()> {
    ensure_reachable(unsafe { WindowFromPoint(POINT { x: to.x, y: to.y }) })?;
    move_to(from)?;
    pause(30);
    button(MouseButton::Left, true)?;
    let moved = pure::drag_path(from, to).into_iter().try_for_each(|step| {
        pause(10);
        glide(step)
    });
    pause(60);
    moved.and(button(MouseButton::Left, false))
}

fn scroll(at: Option<Point>, dx: i32, dy: i32) -> Result<()> {
    move_to(at.context("scroll without a position")?)?;
    for (flag, pixels) in [(MOUSEEVENTF_WHEEL, dy), (MOUSEEVENTF_HWHEEL, dx)] {
        for step in pure::wheel_steps(pixels) {
            send(&[mouse(flag, 0, 0, step)])?;
            pause(10);
        }
    }
    Ok(())
}

fn key(key: Key, down: bool) -> Result<()> {
    let scan = unsafe { MapVirtualKeyW(u32::from(key.vk), MAPVK_VK_TO_VSC) } as u16;
    let mut flags = KEYBD_EVENT_FLAGS(0);
    if key.extended {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    if !down {
        flags |= KEYEVENTF_KEYUP;
    }
    send(&[keyboard(key.vk, scan, flags)])
}

fn plain(vk: u16) -> Key {
    Key {
        vk,
        extended: false,
    }
}

fn resolve(name: &str) -> Result<(Key, Vec<Key>)> {
    match pure::key_name(name) {
        Some(KeyName::Virtual(key)) => Ok((key, Vec::new())),
        Some(KeyName::Character(ch)) => {
            let mut units = [0; 2];
            let [unit] = *ch.encode_utf16(&mut units) else {
                bail!("지원하지 않는 키 이름이에요: {name}");
            };
            let scanned = unsafe { VkKeyScanW(unit) };
            ensure!(scanned != -1, "지원하지 않는 키 이름이에요: {name}");
            let [vk, state] = (scanned as u16).to_le_bytes();
            let modifiers = [(1, pure::VK_SHIFT), (2, pure::VK_CONTROL), (4, 0x12)]
                .into_iter()
                .filter(|&(bit, _)| state & bit != 0)
                .map(|(_, vk)| plain(vk))
                .collect();
            Ok((plain(u16::from(vk)), modifiers))
        }
        None => bail!("지원하지 않는 키 이름이에요: {name}"),
    }
}

pub fn chord(names: &[&str]) -> Result<()> {
    let mut keys = Vec::new();
    for name in names {
        let (main, modifiers) = resolve(name)?;
        for wanted in modifiers.into_iter().chain([main]) {
            if !keys.contains(&wanted) {
                keys.push(wanted);
            }
        }
    }
    ensure_keyboard_reachable()?;
    let mut held = 0;
    let pressed = keys.iter().try_for_each(|&next| {
        key(next, true)?;
        held += 1;
        pause(8);
        Ok(())
    });
    keys[..held]
        .iter()
        .rev()
        .fold(pressed, |result: Result<()>, &down| {
            let released = key(down, false);
            result.and(released)
        })
}

fn tap(vk: u16) -> Result<()> {
    key(plain(vk), true)?;
    key(plain(vk), false)
}

fn type_text(text: &str) -> Result<()> {
    ensure_keyboard_reachable()?;
    for stroke in pure::typing_strokes(text) {
        match stroke {
            Stroke::Enter => tap(pure::VK_RETURN)?,
            Stroke::Tab => tap(pure::VK_TAB)?,
            Stroke::Text(chunk) => {
                let events: Vec<INPUT> = pure::unicode_events(&chunk)
                    .into_iter()
                    .map(|(unit, down)| {
                        let flags = if down {
                            KEYEVENTF_UNICODE
                        } else {
                            KEYEVENTF_UNICODE | KEYEVENTF_KEYUP
                        };
                        keyboard(0, unit, flags)
                    })
                    .collect();
                send(&events)?;
            }
        }
        pause(5);
    }
    Ok(())
}

fn focus_field(at: Option<Point>) -> Result<()> {
    click(at, MouseButton::Left, 1)?;
    pause(80);
    Ok(())
}

fn paste(text: &str) -> Result<&'static str> {
    ensure_keyboard_reachable()?;
    clipboard::paste(text, || chord(&["ctrl", "v"]))?;
    Ok("clipboard")
}

fn held_button(action: &Value) -> MouseButton {
    field(action, "button").unwrap_or_default()
}

pub fn drive(request: &Value) -> Result<&'static str> {
    use ActionCommand::*;
    const VIA: &str = "SendInput";
    let at: Option<Point> = field(request, "point")?;
    match field::<ActionCommand>(request, "action")? {
        Click {
            button: which,
            count,
            ..
        }
        | ClickRef {
            button: which,
            count,
            ..
        } => click(at, which, count)?,
        DoubleClick { .. } => click(at, MouseButton::Left, 2)?,
        FocusRef { .. } => click(at, MouseButton::Left, 1)?,
        Move { .. } => move_to(at.context("move without a position")?)?,
        Drag { x1, y1, x2, y2 } => drag(Point { x: x1, y: y1 }, Point { x: x2, y: y2 })?,
        Scroll { dx, dy, .. } => scroll(at, dx, dy)?,
        Type { text } => type_text(&text)?,
        TypeRef { text, .. } => {
            focus_field(at)?;
            type_text(&text)?;
        }
        Paste { text } => return paste(&text),
        PasteRef { text, .. } => {
            focus_field(at)?;
            return paste(&text);
        }
        Press { keys } => chord(&keys.iter().map(String::as_str).collect::<Vec<_>>())?,
        Hold { key: name } => {
            let (main, _) = resolve(&name)?;
            ensure_keyboard_reachable()?;
            key(main, true)?;
        }
        Release { key: name } => key(resolve(&name)?.0, false)?,
        HoldMouse { button: which } => button(which, true)?,
        ReleaseMouse => button(held_button(&request["action"]), false)?,
        _ => bail!("Windows에서 지원하지 않는 입력이에요"),
    }
    Ok(VIA)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_requests_keep_the_held_button() -> Result<()> {
        let request = serde_json::json!({"action":{"op":"release_mouse","button":"right"}});
        assert_eq!(
            field::<ActionCommand>(&request, "action")?,
            ActionCommand::ReleaseMouse
        );
        assert_eq!(held_button(&request["action"]), MouseButton::Right);
        Ok(())
    }
}
