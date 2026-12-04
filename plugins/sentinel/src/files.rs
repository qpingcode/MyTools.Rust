//! The plugin's folder on disk: `runner.ps1`, the guards folder with its first example, new
//! guards from a template, and opening files in their default app.
use crate::store::Paths;
use mytools_plugin_api::i18n::Catalog;
use std::{
    fs, io,
    path::{Path, PathBuf},
};

/// Windows PowerShell reads a script without a BOM in the ANSI code page, which breaks
/// Chinese text, so the scripts Sentinel writes start with one.
const BOM: &str = "\u{feff}";

/// Writes `runner.ps1`, and on the first run creates the guards folder with an example that
/// keeps the current proxy setup script.
pub fn prepare(paths: &Paths, catalog: &Catalog) -> io::Result<()> {
    fs::create_dir_all(&paths.root)?;
    write_if_changed(&paths.runner, &format!("{BOM}{}", crate::runner::SCRIPT))?;
    if paths.guards.exists() {
        return Ok(());
    }
    fs::create_dir_all(&paths.guards)?;
    if let Some(url) = platform::proxy_setup_script() {
        let script = proxy_example(&url, catalog);
        fs::write(
            paths.guards.join("proxy-pac.guard.ps1"),
            format!("{BOM}{script}"),
        )?;
    }
    Ok(())
}

fn write_if_changed(path: &Path, content: &str) -> io::Result<()> {
    if fs::read_to_string(path).is_ok_and(|current| current == content) {
        return Ok(());
    }
    fs::write(path, content)
}

fn literal(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''"))
}

pub fn proxy_example(url: &str, catalog: &Catalog) -> String {
    include_str!("templates/proxy-pac.guard.ps1")
        .replace("{{url}}", &literal(url))
        .replace("{{name}}", &literal(catalog.get("example.proxy.name")))
        .replace("{{reason}}", catalog.get("example.proxy.reason"))
}

/// Creates `new-guard.guard.ps1` (or `new-guard-2…`) from the template and returns its path.
pub fn new_guard(directory: &Path) -> io::Result<PathBuf> {
    fs::create_dir_all(directory)?;
    for number in 1.. {
        let id = match number {
            1 => "new-guard".to_owned(),
            _ => format!("new-guard-{number}"),
        };
        let path = directory.join(format!("{id}{}", crate::engine::SUFFIX));
        if path.exists() {
            continue;
        }
        let script = include_str!("templates/new.guard.ps1").replace("{{id}}", &id);
        fs::write(&path, format!("{BOM}{script}"))?;
        return Ok(path);
    }
    unreachable!()
}

pub fn open(path: &Path) -> Result<(), String> {
    platform::open(path)
}

#[cfg(windows)]
mod platform {
    use std::{ffi::OsStr, os::windows::ffi::OsStrExt, path::Path, ptr};
    use windows_sys::Win32::{
        Foundation::ERROR_SUCCESS,
        System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_SZ, RegGetValueW},
        UI::{
            Shell::{SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW, ShellExecuteExW},
            WindowsAndMessaging::SW_SHOWNORMAL,
        },
    };

    fn wide(value: &OsStr) -> Vec<u16> {
        value.encode_wide().chain(Some(0)).collect()
    }

    /// `AutoConfigURL`, the address behind "Use setup script" in the proxy settings.
    pub fn proxy_setup_script() -> Option<String> {
        let key = wide(OsStr::new(
            r"Software\Microsoft\Windows\CurrentVersion\Internet Settings",
        ));
        let value = wide(OsStr::new("AutoConfigURL"));
        let mut buffer = vec![0u16; 2048];
        let mut size = (buffer.len() * 2) as u32;
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                value.as_ptr(),
                RRF_RT_REG_SZ,
                ptr::null_mut(),
                buffer.as_mut_ptr().cast(),
                &mut size,
            )
        };
        if status != ERROR_SUCCESS {
            return None;
        }
        buffer.truncate((size as usize / 2).saturating_sub(1));
        let url = String::from_utf16_lossy(&buffer).trim().to_owned();
        (!url.is_empty()).then_some(url)
    }

    /// Opens a file or folder as a double-click would (a script opens in its editor).
    pub fn open(path: &Path) -> Result<(), String> {
        let file = wide(path.as_os_str());
        let verb = wide(OsStr::new("open"));
        let mut info = SHELLEXECUTEINFOW {
            cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_FLAG_NO_UI | SEE_MASK_NOASYNC,
            lpVerb: verb.as_ptr(),
            lpFile: file.as_ptr(),
            nShow: SW_SHOWNORMAL,
            ..Default::default()
        };
        if unsafe { ShellExecuteExW(&mut info) } == 0 {
            return Err(std::io::Error::last_os_error().to_string());
        }
        Ok(())
    }
}

#[cfg(not(windows))]
mod platform {
    use std::path::Path;

    pub fn proxy_setup_script() -> Option<String> {
        None
    }

    pub fn open(path: &Path) -> Result<(), String> {
        let opener = if cfg!(target_os = "macos") {
            "open"
        } else {
            "xdg-open"
        };
        std::process::Command::new(opener)
            .arg(path)
            .spawn()
            .map(|_| ())
            .map_err(|error| error.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_proxy_example_quotes_the_address() {
        let catalog = Catalog::from_json(
            r#"{"example.proxy.name":"Proxy's script","example.proxy.reason":"wrong: $url"}"#,
            "{}",
        )
        .unwrap();
        let script = proxy_example("http://pac/it's.pac", &catalog);
        assert!(script.contains("$expected = 'http://pac/it''s.pac'"));
        assert!(script.contains("Name     = 'Proxy''s script'"));
        assert!(script.contains("Unhealthy \"wrong: $url\""));
        assert!(!script.contains("{{"));
    }

    #[test]
    fn new_guards_get_unused_names() {
        let directory =
            std::env::temp_dir().join(format!("mytools-sentinel-new-{}", std::process::id()));
        let _ = fs::remove_dir_all(&directory);
        let first = new_guard(&directory).unwrap();
        let second = new_guard(&directory).unwrap();
        assert!(first.ends_with("new-guard.guard.ps1"));
        assert!(second.ends_with("new-guard-2.guard.ps1"));
        let text = fs::read_to_string(second).unwrap();
        assert!(text.starts_with(BOM) && text.contains("Id       = 'new-guard-2'"));
    }
}
