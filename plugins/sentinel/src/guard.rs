//! What a guard script says about itself (`runner.ps1 describe`), checked and with the
//! defaults filled in.
use serde::{Deserialize, Serialize};

pub const DEFAULT_COOLDOWN: u64 = 10 * 60;
pub const DEFAULT_TIMEOUT: u64 = 20;
/// A manual fix runs Fix and then Check inside the host's 60-second limit for an action.
pub const MAX_TIMEOUT: u64 = 25;
pub const MIN_INTERVAL: u64 = 30;
const MAX_ID_LEN: usize = 64;

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub enum Mode {
    /// Fix as soon as Check reports a problem, at most once per cooldown.
    Auto,
    /// Report the problem and wait for the user to choose Fix.
    Confirm,
    /// Report only.
    Watch,
}

/// The script's fields as PowerShell printed them, before they are checked.
#[derive(Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Described {
    pub id: Option<String>,
    pub name: Option<String>,
    pub interval: Option<String>,
    pub mode: Option<String>,
    pub cooldown: Option<String>,
    pub timeout: Option<String>,
    #[serde(default)]
    pub has_check: bool,
    #[serde(default)]
    pub has_fix: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Definition {
    pub id: String,
    pub name: String,
    /// Seconds between checks; `None` checks only when the plugin starts.
    pub interval: Option<u64>,
    pub mode: Mode,
    pub cooldown: u64,
    pub timeout: u64,
    pub has_fix: bool,
}

/// Why a description was rejected: a catalog key and the offending value.
#[derive(Debug, PartialEq, Eq)]
pub struct Problem {
    pub key: &'static str,
    pub field: &'static str,
    pub value: String,
}

impl Problem {
    fn new(key: &'static str, field: &'static str, value: &str) -> Self {
        Self {
            key,
            field,
            value: value.into(),
        }
    }
}

pub fn validate(described: Described) -> Result<Definition, Problem> {
    let id = described.id.unwrap_or_default().trim().to_owned();
    if !valid_id(&id) {
        return Err(Problem::new("invalid.id", "Id", &id));
    }
    if !described.has_check {
        return Err(Problem::new("invalid.check", "Check", ""));
    }
    let interval = optional_duration(described.interval, "Interval")?;
    if let Some(seconds) = interval
        && seconds < MIN_INTERVAL
    {
        return Err(Problem::new(
            "invalid.interval",
            "Interval",
            &format!("{seconds}s"),
        ));
    }
    let timeout = optional_duration(described.timeout, "Timeout")?
        .unwrap_or(DEFAULT_TIMEOUT)
        .clamp(1, MAX_TIMEOUT);
    let cooldown = optional_duration(described.cooldown, "Cooldown")?.unwrap_or(DEFAULT_COOLDOWN);
    let mode = match described.mode.as_deref().map(str::trim) {
        None | Some("") => Mode::Confirm,
        Some(text) => {
            parse_mode(text).ok_or_else(|| Problem::new("invalid.field", "Mode", text))?
        }
    };
    let name = described
        .name
        .map(|name| name.trim().to_owned())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| id.clone());
    Ok(Definition {
        id,
        name,
        interval,
        mode,
        cooldown,
        timeout,
        has_fix: described.has_fix,
    })
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_ID_LEN
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn parse_mode(text: &str) -> Option<Mode> {
    match text.to_ascii_lowercase().as_str() {
        "auto" => Some(Mode::Auto),
        "confirm" => Some(Mode::Confirm),
        "watch" => Some(Mode::Watch),
        _ => None,
    }
}

fn optional_duration(text: Option<String>, field: &'static str) -> Result<Option<u64>, Problem> {
    match text.as_deref().map(str::trim) {
        None | Some("") => Ok(None),
        Some(text) => parse_duration(text)
            .map(Some)
            .ok_or_else(|| Problem::new("invalid.field", field, text)),
    }
}

/// `90`, `90s`, `5m` or `1h`, in seconds.
pub fn parse_duration(text: &str) -> Option<u64> {
    let text = text.trim().to_ascii_lowercase();
    let (number, unit) = match text.char_indices().find(|(_, c)| !c.is_ascii_digit()) {
        Some((index, _)) => text.split_at(index),
        None => (text.as_str(), "s"),
    };
    let multiplier = match unit.trim() {
        "s" => 1,
        "m" => 60,
        "h" => 3600,
        _ => return None,
    };
    let seconds = number.parse::<u64>().ok()?.checked_mul(multiplier)?;
    (seconds > 0).then_some(seconds)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn described(id: &str) -> Described {
        Described {
            id: Some(id.into()),
            has_check: true,
            ..Default::default()
        }
    }

    #[test]
    fn parses_durations_in_seconds_minutes_and_hours() {
        assert_eq!(parse_duration("90"), Some(90));
        assert_eq!(parse_duration("30s"), Some(30));
        assert_eq!(parse_duration(" 5M "), Some(300));
        assert_eq!(parse_duration("1h"), Some(3600));
        for bad in ["", "0", "5d", "m", "-5m", "1.5m"] {
            assert_eq!(parse_duration(bad), None, "{bad}");
        }
    }

    #[test]
    fn fills_in_defaults() {
        let definition = validate(described("proxy-pac")).unwrap();
        assert_eq!(definition.name, "proxy-pac");
        assert_eq!(definition.interval, None);
        assert_eq!(definition.mode, Mode::Confirm);
        assert_eq!(definition.cooldown, DEFAULT_COOLDOWN);
        assert_eq!(definition.timeout, DEFAULT_TIMEOUT);
        assert!(!definition.has_fix);
    }

    #[test]
    fn reads_every_field() {
        let definition = validate(Described {
            id: Some("proxy".into()),
            name: Some("代理".into()),
            interval: Some("5m".into()),
            mode: Some("auto".into()),
            cooldown: Some("1h".into()),
            timeout: Some("2m".into()),
            has_check: true,
            has_fix: true,
        })
        .unwrap();
        assert_eq!(definition.name, "代理");
        assert_eq!(definition.interval, Some(300));
        assert_eq!(definition.mode, Mode::Auto);
        assert_eq!(definition.cooldown, 3600);
        assert_eq!(definition.timeout, MAX_TIMEOUT, "capped to fit an action");
        assert!(definition.has_fix);
    }

    #[test]
    fn rejects_bad_fields() {
        assert_eq!(
            validate(described("has space")).unwrap_err().key,
            "invalid.id"
        );
        assert_eq!(validate(described("")).unwrap_err().key, "invalid.id");
        let mut no_check = described("a");
        no_check.has_check = false;
        assert_eq!(validate(no_check).unwrap_err().key, "invalid.check");
        let mut fast = described("a");
        fast.interval = Some("5s".into());
        assert_eq!(validate(fast).unwrap_err().key, "invalid.interval");
        let mut mode = described("a");
        mode.mode = Some("Sometimes".into());
        let problem = validate(mode).unwrap_err();
        assert_eq!(
            (problem.field, problem.value.as_str()),
            ("Mode", "Sometimes")
        );
    }
}
