//! `run` and `run_batch`: built-ins run in process, anything else is started by argv, never a shell.

use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::Duration;

use arvine_runner::builtins::run_builtin;
use arvine_runner::cache::RamCache;
use arvine_runner::exec::{self, Captured, Job};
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

fn stream(out: &mut String, c: &Captured) {
    out.push_str(&String::from_utf8_lossy(&c.bytes));
    if c.truncated {
        out.push_str("\n[truncated]");
    }
}

fn show(res: std::io::Result<exec::Output>) -> (String, bool) {
    let o = match res {
        Ok(o) => o,
        Err(e) => return (format!("could not run: {e}"), true),
    };
    let mut s = String::new();
    stream(&mut s, &o.stdout);
    if !o.stderr.bytes.is_empty() {
        s.push_str("\n[stderr]\n");
        stream(&mut s, &o.stderr);
    }
    if o.timed_out {
        s.push_str("\n[timed out]");
    } else if o.code != Some(0) {
        match o.code {
            Some(c) => s.push_str(&format!("\n[exit {c}]")),
            None => s.push_str("\n[killed by signal]"),
        }
    }
    (s, o.code != Some(0))
}

/// Blocking. One (text, failed) per command, in order.
fn execute(cmds: &[Cmd], cache: &RamCache) -> Vec<(String, bool)> {
    let mut jobs = Vec::new();
    let builtin: Vec<Option<(String, bool)>> = cmds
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
            done.map(|r| match r {
                Ok(t) => (t, false),
                Err(e) => (e, true),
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
    let share = MAX_OUT / cmds.len() - 100;
    let done = tokio::task::spawn_blocking(move || {
        let res = execute(&cmds, &CACHE);
        let failed = res.iter().any(|r| r.1);
        let text: Vec<String> = res
            .into_iter()
            .zip(&cmds)
            .enumerate()
            .map(|(i, ((out, _), c))| {
                let out = arvine_feed::redact(&out);
                let out = cap_bytes(&out, share);
                if batch {
                    format!("## {} {}\n{out}", i + 1, arvine_feed::redact(&c.program))
                } else {
                    out.to_string()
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
