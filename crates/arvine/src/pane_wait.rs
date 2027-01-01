//! `arvine pane wait`: asks for a pane's tail again and again until a condition holds.
//!
//! Known limits of `--text`: it sees the screen rows after redaction, so a text that wraps over two
//! rows or was redacted never matches, and a text already on screen (an echoed command too) matches
//! at once.
//!
//! Known limit of every condition: a pane that `pane run` started without `--keep-open` turns into a
//! plain shell under the same id when its program ends. A wait that does not ask in between sees
//! only the new shell, so `--ended` runs into the timeout.

use std::future::Future;
use std::time::{Duration, Instant};

use arvine_mux::ipc::{IpcClient, IpcCommand, IpcResponse};
use arvine_mux::workspace::{PaneId, WorkspaceId};

const POLL: Duration = Duration::from_millis(250);
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(600);
/// One year: the largest number of seconds a flag takes.
const MAX_SECS: f64 = 31_536_000.0;
const LINES: usize = 200;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Condition {
    Ended,
    Text(String),
    Quiet(Duration),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaneWait {
    pub workspace_id: Option<WorkspaceId>,
    pub pane_id: PaneId,
    pub condition: Condition,
    /// `None` waits for ever.
    pub timeout: Option<Duration>,
}

/// One answer about the pane.
#[derive(Debug, Clone)]
pub struct Look {
    pub lines: Vec<String>,
    pub alive: bool,
    pub exit_code: Option<i32>,
}

fn seconds(word: &str) -> Option<Duration> {
    // A negative number too small to measure parses as -0, which the range would let through.
    if word.starts_with('-') {
        return None;
    }
    let n: f64 = word.parse().ok()?;
    (0.0..=MAX_SECS)
        .contains(&n)
        .then(|| Duration::from_secs_f64(n))
}

/// The words after `pane wait`; `None` is a usage error.
pub fn parse(rest: &[&str]) -> Option<PaneWait> {
    let (mut workspace_id, mut pane_id, mut condition, mut timeout) = (None, None, None, None);
    let mut words = rest.iter().copied();
    while let Some(word) = words.next() {
        let repeated = match word {
            "--workspace" => workspace_id.replace(words.next()?.parse().ok()?).is_some(),
            "--timeout" => timeout.replace(words.next()?).is_some(),
            "--ended" => condition.replace(Condition::Ended).is_some(),
            "--text" => {
                let text = words.next().filter(|t| !t.is_empty())?;
                condition
                    .replace(Condition::Text(text.to_string()))
                    .is_some()
            }
            "--quiet" => {
                let quiet = seconds(words.next()?)?;
                condition.replace(Condition::Quiet(quiet)).is_some()
            }
            _ if word.starts_with('-') => return None,
            _ => pane_id.replace(word.parse().ok()?).is_some(),
        };
        if repeated {
            return None;
        }
    }
    let timeout = match timeout {
        None => Some(DEFAULT_TIMEOUT),
        Some(word) => {
            let limit = seconds(word)?;
            // Only a written 0 means no timeout, not a number too small to measure.
            let digits = word.split(['e', 'E']).next()?;
            digits
                .bytes()
                .any(|b| matches!(b, b'1'..=b'9'))
                .then_some(limit)
        }
    };
    Some(PaneWait {
        workspace_id,
        pane_id: pane_id?,
        condition: condition?,
        timeout,
    })
}

fn timed_out(w: &PaneWait) -> String {
    let what = match &w.condition {
        Condition::Ended => "to end".to_string(),
        Condition::Text(text) => format!("to show \"{text}\""),
        Condition::Quiet(quiet) => format!("to be quiet for {} s", quiet.as_secs_f64()),
    };
    format!(
        "timed out after {} s waiting for pane {} {what}",
        w.timeout.unwrap_or_default().as_secs_f64(),
        w.pane_id
    )
}

/// The waiting loop. `now` is the time since the start, `ask` is one question about the pane.
pub async fn wait<A, S>(
    w: &PaneWait,
    mut ask: impl FnMut() -> A,
    mut now: impl FnMut() -> Duration,
    mut sleep: impl FnMut(Duration) -> S,
) -> Result<String, String>
where
    A: Future<Output = Result<Look, String>>,
    S: Future<Output = ()>,
{
    // The lines of the last answer and since when they are the same.
    let mut same: Option<(Vec<String>, Duration)> = None;
    let mut ended_before = false;
    loop {
        let look = match w.timeout {
            None => ask().await?,
            // The last question, at the deadline, still gets the time of one round.
            Some(limit) => tokio::time::timeout(limit.saturating_sub(now()).max(POLL), ask())
                .await
                .map_err(|_| timed_out(w))??,
        };
        let at = now();
        // `--text` asks once more after the end, also when the time is up.
        let mut once_more = false;
        match &w.condition {
            Condition::Ended if !look.alive => {
                return Ok(look
                    .exit_code
                    .map_or_else(|| "?".to_string(), |c| c.to_string()));
            }
            Condition::Ended => {}
            Condition::Text(text) => {
                if let Some(line) = look.lines.iter().rev().find(|l| l.contains(text)) {
                    return Ok(line.clone());
                }
                if !look.alive {
                    if ended_before {
                        return Err(format!("pane {} has ended", w.pane_id));
                    }
                    ended_before = true;
                    once_more = true;
                }
            }
            Condition::Quiet(quiet) => {
                let since = match &same {
                    Some((lines, since)) if *lines == look.lines => *since,
                    _ => at,
                };
                if !look.alive || at.saturating_sub(since) >= *quiet {
                    return Ok(String::new());
                }
                same = Some((look.lines, since));
            }
        }
        let left = w.timeout.map_or(POLL, |limit| limit.saturating_sub(at));
        if left.is_zero() && !once_more {
            return Err(timed_out(w));
        }
        sleep(left.min(POLL)).await;
    }
}

/// The workspace that holds the pane. Pane ids are unique over all workspaces.
async fn find_workspace(client: &IpcClient, pane: PaneId) -> Result<WorkspaceId, String> {
    match client.send(&IpcCommand::ListWorkspaces).await? {
        IpcResponse::Workspaces { workspaces } => workspaces
            .iter()
            .find(|ws| ws.panes.contains_key(&pane))
            .map(|ws| ws.id)
            .ok_or_else(|| format!("pane {pane} not found")),
        other => Err(format!("unexpected response: {other:?}")),
    }
}

/// Waits on a pane of the running window.
pub(crate) async fn run(client: &IpcClient, w: &PaneWait) -> Result<String, String> {
    // Looked up once: without an id the window would ask the active workspace, which a tab switch
    // changes. With an id it also follows a pane that is moved.
    let workspace = tokio::sync::OnceCell::new_with(w.workspace_id);
    let workspace = &workspace;
    let start = Instant::now();
    let ask = || async move {
        let id = *workspace
            .get_or_try_init(|| find_workspace(client, w.pane_id))
            .await?;
        let command = IpcCommand::PaneTail {
            workspace_id: Some(id),
            pane_id: w.pane_id,
            lines: LINES,
        };
        match client.send(&command).await? {
            IpcResponse::PaneTail {
                lines,
                alive,
                exit_code,
            } => Ok(Look {
                lines,
                alive,
                exit_code,
            }),
            other => Err(format!("unexpected response: {other:?}")),
        }
    };
    wait(w, ask, || start.elapsed(), tokio::time::sleep).await
}
