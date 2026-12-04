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

/// A template with comments in the plugin's language.
fn template(english: &'static str, chinese: &'static str) -> &'static str {
    if mytools_plugin_api::i18n::language() == "zh-CN" {
        chinese
    } else {
        english
    }
}

fn proxy_template() -> &'static str {
    template(
        include_str!("templates/proxy-pac.guard.ps1"),
        include_str!("templates/proxy-pac.guard.zh-CN.ps1"),
    )
}

fn new_template() -> &'static str {
    template(
        include_str!("templates/new.guard.ps1"),
        include_str!("templates/new.guard.zh-CN.ps1"),
    )
}

pub fn proxy_example(url: &str, catalog: &Catalog) -> String {
    render_proxy(proxy_template(), url, catalog)
}

fn render_proxy(template: &str, url: &str, catalog: &Catalog) -> String {
    template
        .replace("{{id}}", &crate::ids::new_id())
        .replace("{{url}}", &literal(url))
        .replace("{{name}}", &literal(catalog.get("example.proxy.name")))
        .replace("{{reason}}", catalog.get("example.proxy.reason"))
}

/// Creates `new-guard.guard.ps1` (or `new-guard-2…`) from the template and returns its path.
pub fn new_guard(directory: &Path) -> io::Result<PathBuf> {
    fs::create_dir_all(directory)?;
    for number in 1.. {
        let name = match number {
            1 => "new-guard".to_owned(),
            _ => format!("new-guard-{number}"),
        };
        let path = directory.join(format!("{name}{}", crate::engine::SUFFIX));
        if path.exists() {
            continue;
        }
        let script = new_template()
            .replace("{{id}}", &crate::ids::new_id())
            .replace("{{name}}", &name);
        fs::write(&path, format!("{BOM}{script}"))?;
        return Ok(path);
    }
    unreachable!()
}

/// Opens a folder in the file manager.
pub fn open(path: &Path) -> Result<(), String> {
    platform::open(path)
}

/// Opens a guard script in an editor. Never the script's default action: on Windows that
/// may be to run it in PowerShell.
pub fn edit(path: &Path) -> Result<(), String> {
    platform::edit(path)
}

#[cfg(windows)]
mod platform {
    use std::{
        ffi::OsStr,
        os::windows::ffi::OsStrExt,
        path::{Path, PathBuf},
        ptr,
    };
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

    pub fn open(path: &Path) -> Result<(), String> {
        shell_open(path.as_os_str(), None)
    }

    /// VS Code where its installers put it, else Notepad.
    pub fn edit(path: &Path) -> Result<(), String> {
        let variable = |name: &str| std::env::var_os(name).map(PathBuf::from);
        let editor = [
            variable("LOCALAPPDATA").map(|p| p.join(r"Programs\Microsoft VS Code\Code.exe")),
            variable("ProgramFiles").map(|p| p.join(r"Microsoft VS Code\Code.exe")),
            variable("ProgramFiles(x86)").map(|p| p.join(r"Microsoft VS Code\Code.exe")),
            variable("SystemRoot").map(|p| p.join(r"System32\notepad.exe")),
        ]
        .into_iter()
        .flatten()
        .find(|editor| editor.is_file())
        .ok_or_else(|| "no editor found".to_owned())?;
        let parameters = format!("\"{}\"", path.display());
        shell_open(editor.as_os_str(), Some(&parameters))
    }

    /// The shell starts the program, so it does not inherit this plugin's stdin and stdout,
    /// which carry the host protocol.
    fn shell_open(file: &OsStr, parameters: Option<&str>) -> Result<(), String> {
        let file = wide(file);
        let parameters = parameters.map(|text| wide(OsStr::new(text)));
        let verb = wide(OsStr::new("open"));
        let mut info = SHELLEXECUTEINFOW {
            cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_FLAG_NO_UI | SEE_MASK_NOASYNC,
            lpVerb: verb.as_ptr(),
            lpFile: file.as_ptr(),
            lpParameters: parameters
                .as_ref()
                .map_or(ptr::null(), |text| text.as_ptr()),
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
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .spawn()
            .map(|_| ())
            .map_err(|error| error.to_string())
    }

    /// The default text editor: on macOS `open -t`, never the script's default app.
    pub fn edit(path: &Path) -> Result<(), String> {
        let mut command = if cfg!(target_os = "macos") {
            let mut command = std::process::Command::new("open");
            command.arg("-t");
            command
        } else {
            std::process::Command::new("xdg-open")
        };
        command
            .arg(path)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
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

    /// Every template, in both languages, loads and checks in the installed PowerShell.
    #[test]
    fn templates_are_valid_guards() {
        use crate::runner::{Action, PowerShell, Reply, Run};
        let directory =
            std::env::temp_dir().join(format!("mytools-sentinel-templates-{}", std::process::id()));
        let _ = fs::remove_dir_all(&directory);
        fs::create_dir_all(&directory).unwrap();
        let runner = PowerShell {
            runner: directory.join("runner.ps1"),
        };
        fs::write(&runner.runner, format!("{BOM}{}", crate::runner::SCRIPT)).unwrap();
        let catalog = Catalog::from_json(include_str!("../locales/zh-CN.json"), "{}").unwrap();
        let scripts = [
            ("new-en", include_str!("templates/new.guard.ps1")),
            ("new-zh", include_str!("templates/new.guard.zh-CN.ps1")),
        ]
        .map(|(name, text)| {
            let text = text
                .replace("{{id}}", &crate::ids::new_id())
                .replace("{{name}}", name);
            (name, text, true)
        });
        let proxies = [
            ("proxy-en", include_str!("templates/proxy-pac.guard.ps1")),
            (
                "proxy-zh",
                include_str!("templates/proxy-pac.guard.zh-CN.ps1"),
            ),
        ]
        .map(|(name, text)| {
            (
                name,
                render_proxy(text, "http://pac.invalid/proxy.pac", &catalog),
                false,
            )
        });
        for (name, text, healthy) in scripts.into_iter().chain(proxies) {
            assert!(!text.contains("{{"), "{name}");
            let file = directory.join(format!("{name}.guard.ps1"));
            fs::write(&file, format!("{BOM}{text}")).unwrap();
            let reply = match runner.run(&file, Action::Describe, 20) {
                Err(crate::runner::Failure::NoPowerShell) => return,
                other => other.unwrap(),
            };
            let Reply::Described(described) = reply else {
                panic!("{name}: {reply:?}");
            };
            crate::guard::validate(described)
                .unwrap_or_else(|problem| panic!("{name}: {problem:?}"));
            let check = runner.run(&file, Action::Check, 20).unwrap();
            if healthy {
                assert_eq!(check, Reply::Healthy, "{name}");
            } else {
                assert!(
                    matches!(check, Reply::Healthy | Reply::Unhealthy { .. }),
                    "{name}: {check:?}"
                );
            }
        }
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
        assert!(text.starts_with(BOM) && text.contains("Name     = 'new-guard-2'"));
        assert!(!text.contains("{{"));
    }
}
