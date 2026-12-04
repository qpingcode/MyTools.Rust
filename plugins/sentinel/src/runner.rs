//! Runs one action of a guard script in a fresh PowerShell through `runner.ps1`, which prints
//! the result as a marked JSON line. Each run is its own process, so a hung script is ended
//! without affecting other guards.
use crate::guard::Described;
use serde::Deserialize;
use std::{
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

pub const SCRIPT: &str = include_str!("runner.ps1");
const MARKER: &str = "@@sentinel ";
const DETAIL_LIMIT: usize = 300;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Describe,
    Check,
    Fix,
}

impl Action {
    fn name(self) -> &'static str {
        match self {
            Self::Describe => "describe",
            Self::Check => "check",
            Self::Fix => "fix",
        }
    }
}

#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(tag = "status", rename_all = "lowercase")]
pub enum Reply {
    Described(Described),
    Healthy,
    Unhealthy {
        reason: String,
    },
    Fixed,
    /// The script threw, or broke the guard format.
    Error {
        message: String,
    },
}

/// The run itself went wrong, before the script could answer.
#[derive(Debug, PartialEq, Eq)]
pub enum Failure {
    NoPowerShell,
    Start(String),
    Timeout(u64),
    NoResult(String),
}

pub trait Run: Send + Sync {
    fn run(&self, guard: &Path, action: Action, timeout: u64) -> Result<Reply, Failure>;
}

pub struct PowerShell {
    pub runner: PathBuf,
}

impl Run for PowerShell {
    fn run(&self, guard: &Path, action: Action, timeout: u64) -> Result<Reply, Failure> {
        let executable = executable().ok_or(Failure::NoPowerShell)?;
        run_with(&executable, &self.runner, guard, action, timeout)
    }
}

fn run_with(
    executable: &Path,
    runner: &Path,
    guard: &Path,
    action: Action,
    timeout: u64,
) -> Result<Reply, Failure> {
    let mut command = Command::new(executable);
    command
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
        ])
        .arg("-File")
        .arg(runner)
        .arg("-SentinelGuard")
        .arg(guard)
        .arg("-SentinelAction")
        .arg(action.name())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(directory) = guard.parent() {
        command.current_dir(directory);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = command
        .spawn()
        .map_err(|error| Failure::Start(error.to_string()))?;
    let stdout = collect(child.stdout.take());
    let stderr = collect(child.stderr.take());
    let deadline = Instant::now() + Duration::from_secs(timeout);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(Failure::Timeout(timeout));
            }
            Ok(None) => thread::sleep(Duration::from_millis(50)),
            Err(error) => return Err(Failure::Start(error.to_string())),
        }
    }
    let stdout = stdout.join().unwrap_or_default();
    let stderr = stderr.join().unwrap_or_default();
    parse(&stdout, &stderr)
}

fn collect(pipe: Option<impl Read + Send + 'static>) -> JoinHandle<String> {
    thread::spawn(move || {
        let mut bytes = Vec::new();
        if let Some(mut pipe) = pipe {
            let _ = pipe.read_to_end(&mut bytes);
        }
        String::from_utf8_lossy(&bytes).into_owned()
    })
}

/// The last marked line; anything else the script printed is ignored.
pub fn parse(stdout: &str, stderr: &str) -> Result<Reply, Failure> {
    let marked = stdout
        .lines()
        .map(|line| line.trim_start_matches('\u{feff}').trim_end())
        .filter_map(|line| line.strip_prefix(MARKER))
        .next_back();
    match marked {
        Some(json) => serde_json::from_str(json)
            .map_err(|error| Failure::NoResult(clip(&format!("{error}: {json}")))),
        None => {
            let detail = if stderr.trim().is_empty() {
                stdout
            } else {
                stderr
            };
            Err(Failure::NoResult(clip(detail.trim())))
        }
    }
}

fn clip(text: &str) -> String {
    match text.char_indices().nth(DETAIL_LIMIT) {
        Some((index, _)) => format!("{}…", &text[..index]),
        None => text.into(),
    }
}

/// PowerShell 7 where its installer puts it, else Windows PowerShell; never one found
/// through `PATH`.
fn executable() -> Option<PathBuf> {
    candidates().into_iter().find(|path| path.is_file())
}

#[cfg(windows)]
fn candidates() -> Vec<PathBuf> {
    let mut paths = Vec::new();
    if let Some(files) = std::env::var_os("ProgramFiles") {
        paths.push(PathBuf::from(files).join(r"PowerShell\7\pwsh.exe"));
    }
    if let Some(root) = std::env::var_os("SystemRoot") {
        paths.push(PathBuf::from(root).join(r"System32\WindowsPowerShell\v1.0\powershell.exe"));
    }
    paths
}

#[cfg(not(windows))]
fn candidates() -> Vec<PathBuf> {
    [
        "/usr/local/bin/pwsh",
        "/opt/homebrew/bin/pwsh",
        "/usr/bin/pwsh",
    ]
    .into_iter()
    .map(PathBuf::from)
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs real guard scripts in every installed PowerShell (7 and Windows PowerShell 5.1).
    #[test]
    fn runs_guard_scripts_in_each_installed_powershell() {
        let directory =
            std::env::temp_dir().join(format!("mytools-sentinel-runner-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        std::fs::create_dir_all(&directory).unwrap();
        let runner = directory.join("runner.ps1");
        let bom = "\u{feff}";
        std::fs::write(&runner, format!("{bom}{SCRIPT}")).unwrap();
        let guard = |name: &str, body: &str| {
            let path = directory.join(format!("{name}.guard.ps1"));
            std::fs::write(&path, format!("{bom}{body}")).unwrap();
            path
        };
        let flag = directory.join("flag.txt");
        let fixable = guard(
            "fixable",
            &format!(
                "$flag = '{}'\nWrite-Host 'noise'\n@{{\n  Id = 'fixable'; Name = '代理'; Interval = '5m'; Mode = 'Auto'\n  \
                 Check = {{ if (Test-Path $flag) {{ Healthy }} else {{ Write-Output 'more noise'; Unhealthy \"缺少 $flag\" }} }}\n  \
                 Fix = {{ Set-Content -Path $flag -Value ok }}\n}}\n",
                flag.display()
            ),
        );
        let throws = guard(
            "throws",
            "@{ Id = 'throws'; Check = { throw 'access denied' } }",
        );
        let silent = guard("silent", "@{ Id = 'silent'; Check = { } }");
        let hangs = guard("hangs", "@{ Id = 'hangs'; Check = { Start-Sleep 30 } }");
        let not_a_guard = guard("plain", "'just text'");
        let installed: Vec<PathBuf> = candidates()
            .into_iter()
            .filter(|path| path.is_file())
            .collect();
        if installed.is_empty() {
            eprintln!("no PowerShell installed; skipped");
            return;
        }
        for executable in installed {
            let run = |guard: &Path, action, timeout| {
                run_with(&executable, &runner, guard, action, timeout)
            };
            let _ = std::fs::remove_file(&flag);
            let Ok(Reply::Described(described)) = run(&fixable, Action::Describe, 20) else {
                panic!("{executable:?}: describe failed");
            };
            assert_eq!(described.name.as_deref(), Some("代理"), "{executable:?}");
            assert_eq!(described.interval.as_deref(), Some("5m"));
            assert!(described.has_check && described.has_fix);
            assert_eq!(
                run(&fixable, Action::Check, 20),
                Ok(Reply::Unhealthy {
                    reason: format!("缺少 {}", flag.display())
                }),
                "{executable:?}"
            );
            assert_eq!(run(&fixable, Action::Fix, 20), Ok(Reply::Fixed));
            assert_eq!(run(&fixable, Action::Check, 20), Ok(Reply::Healthy));
            assert_eq!(
                run(&throws, Action::Check, 20),
                Ok(Reply::Error {
                    message: "access denied".into()
                })
            );
            assert!(matches!(
                run(&silent, Action::Check, 20),
                Ok(Reply::Error { .. })
            ));
            assert!(matches!(
                run(&not_a_guard, Action::Describe, 20),
                Ok(Reply::Error { .. })
            ));
            assert_eq!(run(&hangs, Action::Check, 3), Err(Failure::Timeout(3)));
        }
    }

    #[test]
    fn reads_the_last_marked_line() {
        let stdout = "hello\r\n@@sentinel {\"status\":\"unhealthy\",\"reason\":\"old\"}\r\nnoise\r\n\
                      @@sentinel {\"status\":\"unhealthy\",\"reason\":\"PAC 地址为空\"}\r\n";
        assert_eq!(
            parse(stdout, ""),
            Ok(Reply::Unhealthy {
                reason: "PAC 地址为空".into()
            })
        );
        assert_eq!(
            parse("@@sentinel {\"status\":\"healthy\"}", ""),
            Ok(Reply::Healthy)
        );
    }

    #[test]
    fn reads_a_description() {
        let reply = parse(
            r#"@@sentinel {"status":"described","id":"proxy","name":null,"interval":"5m","hasCheck":true,"hasFix":false}"#,
            "",
        )
        .unwrap();
        let Reply::Described(described) = reply else {
            panic!("{reply:?}")
        };
        assert_eq!(described.id.as_deref(), Some("proxy"));
        assert_eq!(described.interval.as_deref(), Some("5m"));
        assert!(described.has_check && !described.has_fix);
    }

    #[test]
    fn reports_output_when_there_is_no_result() {
        assert_eq!(
            parse(
                "",
                "  cannot be loaded because running scripts is disabled\r\n"
            ),
            Err(Failure::NoResult(
                "cannot be loaded because running scripts is disabled".into()
            ))
        );
        assert!(matches!(
            parse("@@sentinel {broken", ""),
            Err(Failure::NoResult(_))
        ));
        assert_eq!(
            clip(&"字".repeat(DETAIL_LIMIT + 5)).chars().count(),
            DETAIL_LIMIT + 1
        );
    }
}
