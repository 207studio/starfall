use super::{on_com_thread, pure};
use ::windows::Win32::System::Com::COINIT_APARTMENTTHREADED;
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

pub fn launch_app(app: &str) -> Result<()> {
    let app = app.trim();
    ensure!(!app.is_empty(), "application name is empty");
    execute(app).or_else(|error| {
        let shortcut = start_menu_shortcut(app).ok_or(error)?;
        execute(shortcut.to_str().context("unreadable shortcut path")?)
    })
}

pub fn open_url(url: &str) -> Result<()> {
    execute(pure::openable_url(url).context("http, https, mailto 주소만 열 수 있어요")?)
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
    fn open_url_rejects_non_web_targets_before_touching_the_shell() {
        for url in ["sf-missing-program.exe", "file:///Z:/sf-missing.bat"] {
            let error = open_url(url).expect_err(url).to_string();
            assert!(error.contains("http, https, mailto"), "{error}");
        }
    }
}
