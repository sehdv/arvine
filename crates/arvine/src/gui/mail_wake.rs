//! Types a fixed nudge into idle panes that opted in to mail wake.

use arvine_mux::workspace::{PaneId, WorkspaceManager};
use arvine_pty::PtySession;
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

pub(super) const MAIL_WAKE_SETTLE: Duration = Duration::from_secs(2);

/// Fixed text: never carries mail content.
pub(super) fn nudge_text(n: usize) -> String {
    format!("arvine: {n} unread message(s). Run: arvine mail inbox --unread")
}

fn is_idle(last: Option<Instant>, now: Instant) -> bool {
    // shortcut: output silence is the only idle signal, so a silent long-running command looks idle; upgrade if a real idle signal exists.
    last.is_some_and(|t| now.saturating_duration_since(t) >= MAIL_WAKE_SETTLE)
}

/// Caller holds the manager and pty locks, so write to the session directly.
pub(super) fn fire(
    mgr: &mut WorkspaceManager,
    ptys: &BTreeMap<PaneId, PtySession>,
    last_activity: &BTreeMap<PaneId, Instant>,
    now: Instant,
) {
    let idle =
        |pid: PaneId| ptys.contains_key(&pid) && is_idle(last_activity.get(&pid).copied(), now);
    for (_, pid, n) in mgr.mail_wake_due(&idle) {
        if let Some(s) = ptys.get(&pid) {
            if s.exit_code().is_none() {
                let mut bytes = nudge_text(n).into_bytes();
                bytes.push(b'\r');
                let _ = s.write_input(&bytes);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nudge_is_fixed_text() {
        assert_eq!(
            nudge_text(3),
            "arvine: 3 unread message(s). Run: arvine mail inbox --unread"
        );
    }

    #[test]
    fn idle_rules() {
        let now = Instant::now();
        assert!(!is_idle(None, now));
        assert!(!is_idle(Some(now), now));
        assert!(!is_idle(Some(now - Duration::from_millis(1900)), now));
        assert!(is_idle(Some(now - MAIL_WAKE_SETTLE), now));
        // a last-activity stamp in the future is not idle
        assert!(!is_idle(Some(now + Duration::from_secs(5)), now));
    }
}
