use super::on_com_thread;
use crate::OpenableUrl;
use ::windows::Win32::System::Com::COINIT_APARTMENTTHREADED;
use ::windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW,
};
use ::windows::Win32::UI::Shell::{
    SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW, ShellExecuteExW,
};
use ::windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use ::windows::core::{PCWSTR, w};
use anyhow::{Context, Result, ensure};
use std::path::{Path, PathBuf};

fn execute(target: &str) -> Result<()> {
    ensure!(!target.contains('\0'), "invalid target");
    let wide: Vec<u16> = target.encode_utf16().chain([0]).collect();
    on_com_thread(COINIT_APARTMENTTHREADED, || {
        let mut info = SHELLEXECUTEINFOW {
            cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
            lpVerb: w!("open"),
            lpFile: PCWSTR(wide.as_ptr()),
            nShow: SW_SHOWNORMAL.0,
            ..Default::default()
        };
        unsafe { ShellExecuteExW(&mut info) }.context("Windows가 열지 못했어요")
    })
}

fn find_shortcut(folder: &Path, wanted: &str, depth: u8) -> Option<PathBuf> {
    let mut folders = Vec::new();
    for entry in std::fs::read_dir(folder).ok()?.flatten() {
        let path = entry.path();
        if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            folders.push(path);
        } else if path
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("lnk"))
            && path
                .file_stem()
                .and_then(|stem| stem.to_str())
                .is_some_and(|stem| stem.to_lowercase() == wanted)
        {
            return Some(path);
        }
    }
    folders
        .into_iter()
        .filter(|_| depth > 0)
        .find_map(|folder| find_shortcut(&folder, wanted, depth - 1))
}

fn start_menu_shortcut(app: &str) -> Option<PathBuf> {
    let wanted = app.to_lowercase();
    ["APPDATA", "ProgramData"]
        .into_iter()
        .filter_map(std::env::var_os)
        .find_map(|root| {
            let folder = PathBuf::from(root).join("Microsoft\\Windows\\Start Menu\\Programs");
            find_shortcut(&folder, &wanted, 4)
        })
}

fn registered_app(app: &str) -> Option<PathBuf> {
    let file = if app.to_ascii_lowercase().ends_with(".exe") {
        app.to_string()
    } else {
        format!("{app}.exe")
    };
    let key: Vec<u16> = format!("SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\App Paths\\{file}")
        .encode_utf16()
        .chain([0])
        .collect();
    [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE]
        .into_iter()
        .find_map(|root| {
            let mut value = [0u16; 1024];
            let mut bytes = size_of_val(&value) as u32;
            unsafe {
                RegGetValueW(
                    root,
                    PCWSTR(key.as_ptr()),
                    PCWSTR::null(),
                    RRF_RT_REG_SZ,
                    None,
                    Some(value.as_mut_ptr().cast()),
                    Some(&mut bytes),
                )
            }
            .ok()
            .ok()?;
            let path = String::from_utf16_lossy(value.get(..bytes as usize / 2)?);
            let path = PathBuf::from(path.trim_end_matches('\0').trim_matches('"'));
            path.is_file().then_some(path)
        })
}

fn installed_app(app: &str) -> Option<PathBuf> {
    if app.is_empty() || app.contains(['\\', '/', ':', '\0']) {
        return None;
    }
    start_menu_shortcut(app).or_else(|| registered_app(app))
}

pub fn launch_app(app: &str) -> Result<()> {
    let target = installed_app(app.trim()).with_context(|| format!("{app} 앱을 찾지 못했어요"))?;
    execute(target.to_str().context("unreadable application path")?)
}

pub fn open_url(url: &OpenableUrl) -> Result<()> {
    execute(url.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcuts_are_found_by_name_in_nested_folders() -> Result<()> {
        let root = std::env::temp_dir().join(format!("sf-shortcuts-{}", std::process::id()));
        let nested = root.join("Vendor");
        std::fs::create_dir_all(&nested)?;
        std::fs::write(nested.join("Visual Studio Code.lnk"), b"")?;
        std::fs::write(root.join("Visual Studio Code.txt"), b"")?;
        let found = find_shortcut(&root, "visual studio code", 4);
        let missing = find_shortcut(&root, "visual studio", 4);
        std::fs::remove_dir_all(&root)?;
        assert_eq!(found, Some(nested.join("Visual Studio Code.lnk")));
        assert_eq!(missing, None);
        Ok(())
    }

    #[test]
    fn only_installed_applications_can_be_launched() {
        for app in [
            "/home/u/x.sh",
            "poweroff",
            r"\\server\share\x.exe",
            r"C:\Windows\System32\cmd.exe",
            "sf-missing.bat",
            "",
        ] {
            assert_eq!(installed_app(app), None, "{app}");
        }
    }
}
