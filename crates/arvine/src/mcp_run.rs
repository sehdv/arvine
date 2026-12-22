//! `run` and `run_batch`: built-ins run in process, anything else is started by argv, never a shell.

use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::Duration;

use arvine_runner::builtins::{decode, is_credentials_file, run_builtin};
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
        stdout: text(&o.stdout, o.timed_out),
        stderr: text(&o.stderr, o.timed_out),
        lost: (o.stdout.truncated, o.stderr.truncated),
        status,
        failed: o.code != Some(0),
    }
}

/// A stream the runner cut loses its partial last line: what marks a secret in it may be gone.
fn text(captured: &exec::Captured, timed_out: bool) -> String {
    let mut s = decode(&captured.bytes).into_owned();
    if captured.truncated || timed_out {
        s.truncate(s.rfind('\n').map_or(0, |end| end + 1));
    }
    s
}

/// Whether what `c` prints comes out of a credentials file. `ls` and `fd` only print names,
/// and the first operand of `rg` is its pattern.
fn reads_credentials(c: &Cmd) -> bool {
    let skip = match c.program.as_str() {
        "ls" | "fd" => return false,
        "rg" => 1,
        _ => 0,
    };
    // split so that shell scripts and `rev:path` are seen too
    let breaks = |ch: char| ch.is_whitespace() || "\"'=:<>|;&()".contains(ch);
    c.args
        .iter()
        .filter(|a| !a.starts_with('-'))
        .skip(skip)
        .any(|a| a.split(breaks).any(is_credentials_file))
}

/// Start and end of already redacted `s`, about `max` bytes; redacted text is safe to cut anywhere.
fn clip(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_string();
    }
    let mut from = s.len() - max / 2;
    while !s.is_char_boundary(from) {
        from += 1;
    }
    format!("{}\n[truncated]\n{}", cap_bytes(s, max / 2), &s[from..])
}

/// Fits one result into `share` bytes of output; the status lines are never cut.
fn render(d: &Done, share: usize) -> String {
    // the whole capture is redacted before any cut, or a secret could lose the name that marks it
    let stdout = arvine_feed::redact_output(&d.stdout);
    let stderr = arvine_feed::redact_output(&d.stderr);
    let err_max = (share / 2).max(share.saturating_sub(stdout.len()));
    let out_max = share - stderr.len().min(err_max);
    let mut s = clip(&stdout, out_max);
    if d.lost.0 {
        s.push_str("\n[truncated]");
    }
    if !stderr.is_empty() {
        s.push_str("\n[stderr]\n");
        s.push_str(&clip(&stderr, err_max));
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
        .zip(cmds)
        .map(|(mut done, c)| {
            if reads_credentials(c) {
                for s in [&mut done.stdout, &mut done.stderr] {
                    if !s.is_empty() {
                        *s = "[redacted]".to_string();
                    }
                }
            }
            done
        })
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
                    let program = arvine_feed::redact(&c.program);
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

    fn shown(stdout: &str) -> String {
        let done = Done {
            stdout: stdout.to_string(),
            ..Done::default()
        };
        render(&done, 200)
    }

    #[test]
    fn only_reading_a_credentials_file_blanks_output() {
        let cmd = |program: &str, args: &[&str]| Cmd {
            program: program.to_string(),
            args: args.iter().map(ToString::to_string).collect(),
            cwd: PathBuf::new(),
            timeout: Duration::ZERO,
        };
        for (program, args) in [
            ("cat", &["a/auth.json"][..]),
            ("rg", &["x", ".credentials.json"]),
            ("git", &["show", "HEAD:auth.json"]),
            ("sh", &["-c", "cat 'auth.json';true"]),
            ("cmd", &["/c", "type x\\AUTH.JSON."]),
        ] {
            assert!(reads_credentials(&cmd(program, args)), "{program} {args:?}");
        }
        for (program, args) in [
            ("fd", &["auth.json"][..]),
            ("ls", &["auth.json"]),
            ("rg", &["auth.json", "src"]),
            ("cat", &["oauth.json"]),
        ] {
            assert!(
                !reads_credentials(&cmd(program, args)),
                "{program} {args:?}"
            );
        }
    }

    #[test]
    fn a_cut_stream_drops_its_partial_last_line() {
        let cut = |bytes: &[u8], truncated| {
            let captured = exec::Captured {
                bytes: bytes.to_vec(),
                truncated,
            };
            text(&captured, false)
        };
        assert_eq!(cut(b"a\ndb://u:pa", true), "a\n");
        assert_eq!(cut(b"db://u:pa", true), "");
        assert_eq!(cut(b"a\nb", false), "a\nb");
        assert_eq!(cut(b"\xff\xfea\0\n\0b\0", true), "a\n");
    }

    #[test]
    fn a_cut_never_shows_part_of_a_secret() {
        let pad = "line\n".repeat(100);
        let line = format!("{pad}password={}\n", "q".repeat(300));
        assert!(!shown(&line).contains("qqqq"));
        let key = format!(
            "{pad}-----BEGIN KEY-----\n{}-----END KEY-----\n",
            "qqqq\n".repeat(90)
        );
        assert!(!shown(&key).contains("qqqq"));
        let cut = shown(&format!("{pad}last\n"));
        assert!(cut.contains("[truncated]") && cut.ends_with("last\n"));
    }
}
