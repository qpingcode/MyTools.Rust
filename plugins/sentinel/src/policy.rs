//! Whether a check is followed by a fix: the guard's mode, and for `Auto` its cooldown.
use crate::guard::Mode;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Health {
    Healthy,
    Unhealthy(String),
    /// The check itself failed (threw, timed out), so nothing is known and nothing is fixed.
    Unknown(String),
}

#[derive(Debug, PartialEq, Eq)]
pub enum Next {
    Done,
    /// `Confirm`: the user chooses Fix.
    Confirm,
    /// `Auto`, fixed too recently; it may fix again from `until`.
    Cooldown {
        until: u64,
    },
    Fix,
}

pub fn after_check(
    mode: Mode,
    has_fix: bool,
    health: &Health,
    last_fix: Option<u64>,
    cooldown: u64,
    now: u64,
) -> Next {
    if !has_fix || !matches!(health, Health::Unhealthy(_)) {
        return Next::Done;
    }
    match mode {
        Mode::Watch => Next::Done,
        Mode::Confirm => Next::Confirm,
        Mode::Auto => match last_fix
            .map(|at| at.saturating_add(cooldown))
            .filter(|until| *until > now)
        {
            Some(until) => Next::Cooldown { until },
            None => Next::Fix,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unhealthy() -> Health {
        Health::Unhealthy("PAC".into())
    }

    #[test]
    fn healthy_or_unknown_results_are_never_fixed() {
        for health in [Health::Healthy, Health::Unknown("timeout".into())] {
            assert_eq!(
                after_check(Mode::Auto, true, &health, None, 600, 1000),
                Next::Done
            );
        }
    }

    #[test]
    fn modes_decide_what_follows_a_problem() {
        let health = unhealthy();
        assert_eq!(
            after_check(Mode::Watch, true, &health, None, 600, 1000),
            Next::Done
        );
        assert_eq!(
            after_check(Mode::Confirm, true, &health, None, 600, 1000),
            Next::Confirm
        );
        assert_eq!(
            after_check(Mode::Auto, true, &health, None, 600, 1000),
            Next::Fix
        );
        // Without a Fix block there is nothing to do or confirm.
        assert_eq!(
            after_check(Mode::Auto, false, &health, None, 600, 1000),
            Next::Done
        );
        assert_eq!(
            after_check(Mode::Confirm, false, &health, None, 600, 1000),
            Next::Done
        );
    }

    #[test]
    fn auto_waits_for_the_cooldown_after_a_fix() {
        let health = unhealthy();
        assert_eq!(
            after_check(Mode::Auto, true, &health, Some(900), 600, 1000),
            Next::Cooldown { until: 1500 }
        );
        assert_eq!(
            after_check(Mode::Auto, true, &health, Some(400), 600, 1000),
            Next::Fix
        );
    }
}
