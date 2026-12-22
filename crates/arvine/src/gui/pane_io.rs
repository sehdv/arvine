//! The GUI's implementation of `PaneIo`: typing into and reading the tail of live pane ptys.
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use arvine_mux::pane_io::{PaneIo, PaneTail};
use arvine_mux::workspace::{LaunchSpec, PaneId};
use arvine_pty::{PtyConfig, PtySession};

pub(super) struct GuiPaneIo {
    pub ptys: Arc<Mutex<BTreeMap<PaneId, PtySession>>>,
    /// pane id -> why its program did not start.
    pub failures: Arc<Mutex<BTreeMap<PaneId, String>>>,
}

impl GuiPaneIo {
    fn failure(&self, pane: PaneId) -> Option<String> {
        self.failures.lock().ok()?.get(&pane).cloned()
    }
}

impl PaneIo for GuiPaneIo {
    fn send(&self, pane: PaneId, text: &str, enter: bool) -> Result<(), String> {
        let ptys = self.ptys.lock().map_err(|e| e.to_string())?;
        let Some(s) = ptys.get(&pane) else {
            return Err(if self.failure(pane).is_some() {
                format!("pane {pane} has ended")
            } else {
                format!("pane {pane} has no terminal")
            });
        };
        if s.exit_code().is_some() {
            return Err(format!("pane {pane} has ended"));
        }
        let mut bytes = text.as_bytes().to_vec();
        if enter {
            bytes.push(b'\r');
        }
        s.write_input(&bytes)
    }

    fn tail(&self, pane: PaneId, max_lines: usize) -> Result<PaneTail, String> {
        let ptys = self.ptys.lock().map_err(|e| e.to_string())?;
        let Some(s) = ptys.get(&pane) else {
            let why = self
                .failure(pane)
                .ok_or_else(|| format!("pane {pane} has no terminal"))?;
            let text: String = arvine_feed::redact(&why).chars().take(500).collect();
            return Ok(PaneTail {
                lines: vec![text],
                alive: false,
                exit_code: Some(127),
            });
        };
        let exit_code = s.exit_code();
        Ok(PaneTail {
            lines: s
                .tail(max_lines)
                .iter()
                .map(|l| arvine_feed::redact(l))
                .collect(),
            alive: exit_code.is_none(),
            exit_code,
        })
    }
}

/// Apply a pane's launch spec to its pty config; spec env values override existing keys.
pub(super) fn apply_launch(cfg: &mut PtyConfig, spec: Option<&LaunchSpec>) {
    if let Some(spec) = spec {
        cfg.program = Some(spec.program.clone());
        cfg.args = spec.args.clone();
        cfg.env
            .extend(spec.env.iter().map(|(k, v)| (k.clone(), v.clone())));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn spec(env: BTreeMap<String, String>) -> LaunchSpec {
        LaunchSpec {
            program: "prog".into(),
            args: vec!["-x".into()],
            env,
            keep_open: false,
        }
    }

    fn io_with(cmd: &str) -> GuiPaneIo {
        #[cfg(windows)]
        let (program, args) = (
            "cmd.exe".to_string(),
            vec!["/C".to_string(), cmd.to_string()],
        );
        #[cfg(not(windows))]
        let (program, args) = ("sh".to_string(), vec!["-c".to_string(), cmd.to_string()]);
        let s = PtySession::spawn(PtyConfig {
            program: Some(program),
            args,
            cols: 120,
            rows: 30,
            ..Default::default()
        })
        .unwrap();
        let mut m = BTreeMap::new();
        m.insert(1, s);
        GuiPaneIo {
            ptys: Arc::new(Mutex::new(m)),
            failures: Default::default(),
        }
    }

    fn wait_for(io: &GuiPaneIo, pred: impl Fn(&PaneTail) -> bool) -> PaneTail {
        let end = Instant::now() + Duration::from_secs(10);
        loop {
            let t = io.tail(1, 50).unwrap();
            if pred(&t) || Instant::now() > end {
                return t;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    #[test]
    fn apply_launch_none_leaves_config() {
        let mut cfg = PtyConfig::default();
        cfg.env.insert("A".into(), "1".into());
        apply_launch(&mut cfg, None);
        assert_eq!(cfg.program, PtyConfig::default().program);
        assert!(cfg.args.is_empty());
        assert_eq!(cfg.env.len(), 1);
    }

    #[test]
    fn apply_launch_sets_program_args_and_overrides_env() {
        let mut cfg = PtyConfig::default();
        cfg.env.insert("A".into(), "old".into());
        cfg.env.insert("B".into(), "keep".into());
        let mut env = BTreeMap::new();
        env.insert("A".to_string(), "new".to_string());
        apply_launch(&mut cfg, Some(&spec(env)));
        assert_eq!(cfg.program.as_deref(), Some("prog"));
        assert_eq!(cfg.args, vec!["-x".to_string()]);
        assert_eq!(cfg.env["A"], "new");
        assert_eq!(cfg.env["B"], "keep");
    }

    #[test]
    fn tail_shows_output_then_send_to_ended_pane_errs() {
        let io = io_with("echo hello-tail");
        let t = wait_for(&io, |t| t.lines.iter().any(|l| l.contains("hello-tail")));
        assert!(t.lines.iter().any(|l| l.contains("hello-tail")), "{t:?}");
        let t = wait_for(&io, |t| t.exit_code.is_some());
        assert!(!t.alive);
        let e = io.send(1, "x", true).unwrap_err();
        assert!(e.contains("ended"), "{e}");
    }

    #[test]
    fn unknown_pane_errs() {
        let io = GuiPaneIo {
            ptys: Arc::new(Mutex::new(BTreeMap::new())),
            failures: Default::default(),
        };
        assert!(io.tail(9, 5).is_err());
        assert!(io.send(9, "x", false).unwrap_err().contains("no terminal"));
    }

    fn failed_io(why: &str) -> GuiPaneIo {
        let io = GuiPaneIo {
            ptys: Default::default(),
            failures: Default::default(),
        };
        io.failures.lock().unwrap().insert(3, why.to_string());
        io
    }

    #[test]
    fn failed_spawn_reads_as_ended_and_redacted() {
        let tok = format!("sk-{}", "abcdefghijklmnop1234");
        let io = failed_io(&format!("cannot start {tok}"));
        let t = io.tail(3, 5).unwrap();
        assert!(!t.alive);
        assert_eq!(t.exit_code, Some(127));
        assert!(t.lines[0].contains("cannot start"), "{t:?}");
        assert!(!t.lines[0].contains("abcdefghijklmnop1234"), "{t:?}");
        assert!(io.send(3, "x", true).unwrap_err().contains("ended"));
        assert!(io.tail(4, 5).unwrap_err().contains("no terminal"));
    }

    #[test]
    fn failure_text_capped_at_500() {
        let t = failed_io(&"x".repeat(900)).tail(3, 5).unwrap();
        assert_eq!(t.lines[0].chars().count(), 500);
    }

    #[test]
    fn live_session_ignores_stale_failure() {
        let io = io_with("echo alive-ok");
        io.failures.lock().unwrap().insert(1, "stale".into());
        let t = wait_for(&io, |t| t.lines.iter().any(|l| l.contains("alive-ok")));
        assert!(t.lines.iter().any(|l| l.contains("alive-ok")), "{t:?}");
        assert!(!t.lines.iter().any(|l| l.contains("stale")));
    }

    #[test]
    fn tail_redacts_secrets() {
        let io = io_with("echo token sk-abcdefghijklmnop1234");
        let t = wait_for(&io, |t| t.lines.iter().any(|l| l.contains("[redacted]")));
        assert!(t.lines.iter().any(|l| l.contains("[redacted]")), "{t:?}");
        assert!(!t.lines.iter().any(|l| l.contains("abcdefghijklmnop1234")));
    }
}
