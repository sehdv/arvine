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

    /// The pane's session while its program runs, else why it cannot take input.
    fn live<'a>(
        &self,
        ptys: &'a BTreeMap<PaneId, PtySession>,
        pane: PaneId,
    ) -> Result<&'a PtySession, String> {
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
        Ok(s)
    }

    /// Puts `text` into the pane's input without submitting it.
    #[allow(dead_code)] // no caller until review comments are sent
    pub fn paste(&self, pane: PaneId, text: &str) -> Result<(), String> {
        let ptys = self.ptys.lock().map_err(|e| e.to_string())?;
        let s = self.live(&ptys, pane)?;
        s.write_input(&message_bytes(text, s.bracketed_paste()))
    }
}

/// The bytes of a pasted message. No control character gets through but the line breaks of a
/// bracketed paste, so nothing acts as a key and the text cannot close the paste early.
fn message_bytes(text: &str, bracketed: bool) -> Vec<u8> {
    let text = text
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .replace('\t', " ");
    let mut text: String = text
        .chars()
        .filter(|&c| c == '\n' || !c.is_control())
        .collect();
    if !bracketed {
        text = text.trim_end_matches('\n').replace('\n', " | ");
    }
    crate::paste::paste_bytes(&text, bracketed)
}

impl PaneIo for GuiPaneIo {
    fn send(&self, pane: PaneId, text: &str, enter: bool) -> Result<(), String> {
        let ptys = self.ptys.lock().map_err(|e| e.to_string())?;
        let s = self.live(&ptys, pane)?;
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
        let e = io.paste(1, "x").unwrap_err();
        assert!(e.contains("ended"), "{e}");
    }

    #[test]
    fn message_bytes_in_both_modes() {
        // (text, one line without bracketed paste, body inside the paste markers)
        let cases = [
            ("", "", ""),
            ("plain", "plain", "plain"),
            ("a\nb", "a | b", "a\nb"),
            ("a\rb", "a | b", "a\nb"),
            ("a\r\nb", "a | b", "a\nb"),
            ("a\n\nb", "a |  | b", "a\n\nb"),
            ("a\n\r\n\r", "a", "a\n\n\n"),
            ("\r\n", "", "\n"),
            ("\tif x:\ty", " if x: y", " if x: y"),
            ("a\x1b[Ab\x03\x04\x7f\u{9b}c\0", "a[Abc", "a[Abc"),
            (
                "a\x1b[201~\rrm -rf x",
                "a[201~ | rm -rf x",
                "a[201~\nrm -rf x",
            ),
            ("a\u{9b}201~b", "a201~b", "a201~b"),
            ("\x1b[2\x1b[201~01~", "[2[201~01~", "[2[201~01~"),
            (
                "h\u{e9} \u{4e16}\u{1f600}\nz",
                "h\u{e9} \u{4e16}\u{1f600} | z",
                "h\u{e9} \u{4e16}\u{1f600}\nz",
            ),
        ];
        for (text, line, body) in cases {
            assert_eq!(message_bytes(text, false), line.as_bytes(), "{text:?}");
            let wrapped = format!("\x1b[200~{body}\x1b[201~");
            assert_eq!(message_bytes(text, true), wrapped.as_bytes(), "{text:?}");
        }
    }

    #[test]
    fn paste_reaches_a_live_pane_without_submitting() {
        // The program ends on Enter, so it is still running only if none arrived.
        let io = io_with(if cfg!(windows) {
            "set /p x=ready"
        } else {
            "printf ready; read x"
        });
        wait_for(&io, |t| t.lines.iter().any(|l| l.contains("ready")));
        io.paste(1, "hello\r\nworld\n").unwrap();
        let t = wait_for(&io, |t| t.lines.iter().any(|l| l.contains("hello | world")));
        assert!(t.lines.iter().any(|l| l.contains("hello | world")), "{t:?}");
        assert!(t.alive, "{t:?}");
    }

    #[test]
    fn unknown_pane_errs() {
        let io = GuiPaneIo {
            ptys: Arc::new(Mutex::new(BTreeMap::new())),
            failures: Default::default(),
        };
        assert!(io.tail(9, 5).is_err());
        assert!(io.send(9, "x", false).unwrap_err().contains("no terminal"));
        assert!(io.paste(9, "x").unwrap_err().contains("no terminal"));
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
        assert!(io.paste(3, "x").unwrap_err().contains("ended"));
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
