//! `run` and `run_batch`: built-ins run in process, anything else is started by argv, never a shell.

use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::Duration;

use arvine_runner::builtins::run_builtin;
use arvine_runner::cache::RamCache;
use arvine_runner::exec::{self, Job};
use serde_json::{json, Map, Value};

use crate::mcp::{abs_dir, cap_bytes, tool_result, MAX_OUT};

pub const RUN_TOOLS: [&str; 2] = ["run", "run_batch"];

const DEFAULT_TIMEOUT_MS: u64 = 60_000;
const MAX_TIMEOUT_MS: u64 = 600_000;
const MAX_BATCH: usize = 64;

/// One cache for the life of the mcp process.
static CACHE: LazyLock<RamCache> =
    LazyLock::new(|| RamCache::new(64 << 20, Duration::from_secs(300)));

struct Cmd {
    program: String,
    args: Vec<String>,
    cwd: PathBuf,
    timeout: Duration,
}

pub(crate) fn tools() -> [(&'static str, &'static str, Value); 2] {
    let command = json!({
        "type": "object",
        "properties": {
            "program": {"type": "string", "description": "built-in (rg, fd, outline, slice, cat, ls, diff) or program name"},
            "args": {"type": "array", "items": {"type": "string"}},
            "cwd": {"type": "string", "description": "existing directory, default the server's"},
            "timeout_ms": {"type": "integer", "description": "default 60000, max 600000; ignored by built-ins"}
        },
        "required": ["program"]
    });
    [
        (
            "run",
            "Run one program with arguments (no shell), or a faster in-process built-in of the same name.",
            command.clone(),
        ),
        (
            "run_batch",
            "Run several commands in parallel; results are in input order.",
            json!({
                "type": "object",
                "properties": {"commands": {"type": "array", "items": command, "maxItems": MAX_BATCH}},
                "required": ["commands"]
            }),
        ),
    ]
}

fn parse(a: &Map<String, Value>) -> Result<Cmd, String> {
    let program = match a.get("program") {
        Some(Value::String(s)) if !s.is_empty() => s.clone(),
        _ => return Err("program must be a non-empty string".to_string()),
    };
    let args = match a.get("args") {
        None | Some(Value::Null) => Vec::new(),
        Some(v) => serde_json::from_value(v.clone())
            .map_err(|_| "args must be an array of strings".to_string())?,
    };
    let cwd = match a.get("cwd") {
        None | Some(Value::Null) => abs_dir(".")?,
        Some(Value::String(s)) => abs_dir(s)?,
        Some(_) => return Err("cwd must be a string".to_string()),
    };
    let ms = match a.get("timeout_ms") {
        None | Some(Value::Null) => DEFAULT_TIMEOUT_MS,
        Some(v) => v
            .as_u64()
            .filter(|n| (1..=MAX_TIMEOUT_MS).contains(n))
            .ok_or_else(|| format!("timeout_ms must be 1 to {MAX_TIMEOUT_MS}"))?,
    };
    Ok(Cmd {
        program,
        args,
        cwd,
        timeout: Duration::from_millis(ms),
    })
}

fn parse_all(name: &str, a: &Map<String, Value>) -> Result<Vec<Cmd>, String> {
    if name == "run" {
        return Ok(vec![parse(a)?]);
    }
    let list = a
        .get("commands")
        .and_then(Value::as_array)
        .filter(|l| !l.is_empty() && l.len() <= MAX_BATCH)
        .ok_or_else(|| format!("commands must be an array of 1 to {MAX_BATCH} objects"))?;
    list.iter()
        .map(|c| parse(c.as_object().ok_or("each command must be an object")?))
        .collect()
}

/// What one command left, before it is fitted into its share of the reply.
#[derive(Default)]
struct Done {
    stdout: String,
    stderr: String,
    /// The runner already dropped bytes from that stream.
    lost: (bool, bool),
    status: Option<String>,
    failed: bool,
}

fn show(res: std::io::Result<exec::Output>) -> Done {
    let o = match res {
        Ok(o) => o,
        Err(e) => {
            return Done {
                stdout: format!("could not run: {e}"),
                failed: true,
                ..Done::default()
            }
        }
    };
    let status = match o.code {
        _ if o.timed_out => Some("[timed out]".to_string()),
        Some(0) => None,
        Some(c) => Some(format!("[exit {c}]")),
        None => Some("[killed by signal]".to_string()),
    };
    Done {
        stdout: String::from_utf8_lossy(&o.stdout.bytes).into_owned(),
        stderr: String::from_utf8_lossy(&o.stderr.bytes).into_owned(),
        lost: (o.stdout.truncated, o.stderr.truncated),
        status,
        failed: o.code != Some(0),
    }
}

/// Start and end of `s`, together at most `max` bytes, cut at line breaks. The end is dropped
/// rather than started mid-line, where a secret would have lost the name that marks it.
fn ends(s: &str, max: usize) -> (&str, &str) {
    let head = cap_bytes(s, max / 2);
    let head = head.rfind('\n').map_or(head, |i| &head[..i]);
    let mut from = s.len() - max / 2;
    while !s.is_char_boundary(from) {
        from += 1;
    }
    let from = s[from..].find('\n').map_or(s.len(), |i| from + i + 1);
    // nor inside a key block whose opening line is gone
    let open = s[..from]
        .rfind("-----BEGIN ")
        .is_some_and(|i| !s[i..from].contains("-----END "));
    (head, if open { "" } else { &s[from..] })
}

/// Redacted `s` in at most about `max` bytes. Only what can be shown is redacted: the cost of
/// redaction grows with the square of its input.
fn clip(s: &str, max: usize) -> String {
    const CUT: &str = "\n[truncated]\n";
    let out = if s.len() <= max {
        arvine_feed::redact(s)
    } else {
        let lower = s.to_lowercase();
        // redact() blanks the whole text for these names, wherever they are
        if lower.contains("auth.json") || lower.contains(".credentials.json") {
            return arvine_feed::redact("auth.json");
        }
        let (head, tail) = ends(s, max);
        let (head, tail) = (arvine_feed::redact(head), arvine_feed::redact(tail));
        format!("{head}{CUT}{tail}")
    };
    // redaction can lengthen text
    if out.len() <= max + CUT.len() {
        return out;
    }
    let (head, tail) = ends(&out, max);
    format!("{head}{CUT}{tail}")
}

/// Fits one result into `share` bytes of output; the status lines are never cut.
fn render(d: &Done, share: usize) -> String {
    let err_max = (share / 2).max(share.saturating_sub(d.stdout.len()));
    let out_max = share - d.stderr.len().min(err_max);
    let mut s = clip(&d.stdout, out_max);
    if d.lost.0 {
        s.push_str("\n[truncated]");
    }
    if !d.stderr.is_empty() {
        s.push_str("\n[stderr]\n");
        s.push_str(&clip(&d.stderr, err_max));
        if d.lost.1 {
            s.push_str("\n[truncated]");
        }
    }
    if let Some(status) = &d.status {
        s.push('\n');
        s.push_str(status);
    }
    s
}

/// Blocking. One result per command, in order.
fn execute(cmds: &[Cmd], cache: &RamCache) -> Vec<Done> {
    let mut jobs = Vec::new();
    let builtin: Vec<Option<Done>> = cmds
        .iter()
        .map(|c| {
            let done = run_builtin(cache, Path::new(&c.cwd), &c.program, &c.args);
            if done.is_none() {
                jobs.push(Job {
                    program: c.program.clone().into(),
                    args: c.args.iter().map(Into::into).collect(),
                    cwd: c.cwd.clone(),
                    timeout: c.timeout,
                });
            }
            done.map(|r| {
                let failed = r.is_err();
                Done {
                    stdout: r.unwrap_or_else(|e| e),
                    failed,
                    ..Done::default()
                }
            })
        })
        .collect();
    let mut ran = exec::run_batch(&jobs).into_iter().map(show);
    builtin
        .into_iter()
        .filter_map(|b| b.or_else(|| ran.next()))
        .collect()
}

/// Err is an invalid-params message (-32602).
pub(crate) async fn call(name: &str, a: &Map<String, Value>) -> Result<Value, String> {
    let cmds = parse_all(name, a)?;
    let batch = name == "run_batch";
    // each result gets an equal share, so one noisy command cannot hide the others
    let share = MAX_OUT / cmds.len() - 150;
    let done = tokio::task::spawn_blocking(move || {
        let res = execute(&cmds, &CACHE);
        let failed = res.iter().any(|r| r.failed);
        let text: Vec<String> = res
            .iter()
            .zip(&cmds)
            .enumerate()
            .map(|(i, (done, c))| {
                let out = render(done, share);
                if batch {
                    let program = arvine_feed::redact(cap_bytes(&c.program, 200));
                    format!("## {} {}\n{out}", i + 1, cap_bytes(&program, 30))
                } else {
                    out
                }
            })
            .collect();
        (text.join("\n"), failed)
    })
    .await;
    Ok(match done {
        Ok((text, failed)) => tool_result(cap_bytes(&text, MAX_OUT), failed),
        Err(e) => tool_result(&format!("run failed: {e}"), true),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cut_never_starts_inside_a_secret() {
        let pad = "line\n".repeat(100);
        let line = format!("{pad}password={}\n", "q".repeat(300));
        assert!(!clip(&line, 200).contains("qqqq"));
        let key = format!(
            "{pad}-----BEGIN KEY-----\n{}-----END KEY-----\n",
            "qqqq\n".repeat(90)
        );
        assert!(!clip(&key, 200).contains("qqqq"));
        assert!(clip(&format!("{pad}last\n"), 200).ends_with("last\n"));
    }
}
