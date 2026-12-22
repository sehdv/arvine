use std::collections::BTreeMap;
use std::path::PathBuf;

use arvine::metrics::{format_mib, process_rss_bytes};
use arvine_mux::mailbox::MailRecipient;
use arvine_mux::workspace::{SplitAxis, WorkspaceManager};
use arvine_pty::{PtyConfig, PtySession, DEFAULT_SCROLLBACK_LINES};
use tempfile::tempdir;

#[test]
fn measure_per_pane_ram_efficiency_beats_jcode_ten_mb_per_session_budget() {
    let dir = tempdir().unwrap();
    let base_rss = process_rss_bytes().expect("OS RSS telemetry must work on this platform");
    assert!(base_rss > 0);
    assert!(format_mib(base_rss).ends_with(" MB"));

    let mut mgr = WorkspaceManager::new();
    let (ws1, p1) = mgr.create_workspace("bench-ws", dir.path().to_path_buf());
    let mut sessions = Vec::new();

    // Spawn 8 real PTY sessions + workspace panes + barn + mailbox entries.
    let mut pane_ids = vec![p1];
    for _ in 0..7 {
        let last = *pane_ids.last().unwrap();
        let next = mgr.split_pane(ws1, last, SplitAxis::Horizontal).unwrap();
        pane_ids.push(next);
    }

    for &pid in &pane_ids {
        mgr.feed_post(
            ws1,
            pid,
            format!(r#"{{"tool":"Bash","note":"compact workspace context {pid}"}}"#),
        )
        .unwrap();
        if pid != p1 {
            mgr.send_mail(
                ws1,
                p1,
                MailRecipient::Pane(pid),
                None,
                "ping from bench".into(),
            )
            .unwrap();
        }
        let session = PtySession::spawn(PtyConfig {
            program: None,
            args: Vec::new(),
            cwd: dir.path().to_path_buf(),
            cols: 100,
            rows: 30,
            scrollback_lines: DEFAULT_SCROLLBACK_LINES,
            env: BTreeMap::new(),
            wake: None,
        })
        .unwrap();
        sessions.push(session);
    }

    let after_8_rss = process_rss_bytes().unwrap();
    let delta_bytes = after_8_rss.saturating_sub(base_rss);
    let per_pane_mib = (delta_bytes as f64) / (sessions.len() as f64) / (1024.0 * 1024.0);

    eprintln!(
        "[memory-bench] base={} | 8-panes={} | delta={} | per-pane={:.2} MB (jcode target < 10.0 MB/session)",
        format_mib(base_rss),
        format_mib(after_8_rss),
        format_mib(delta_bytes),
        per_pane_mib,
    );

    // Real measured per-pane host RAM overhead inside arvine must stay well under jcode's ~10 MB/session.
    assert!(
        per_pane_mib < 10.0,
        "per-pane RAM overhead ({per_pane_mib:.2} MB) exceeded 10.0 MB target"
    );

    drop(sessions);
    let _ = mgr.close_workspace(ws1);
    assert!(mgr.workspaces().is_empty());
    assert_eq!(PathBuf::from(dir.path()), dir.path());
}

#[test]
fn format_mib_handles_zero_fractional_and_large_values() {
    assert_eq!(format_mib(0), "0.0 MB");
    assert_eq!(format_mib(512 * 1024), "0.5 MB");
    assert_eq!(format_mib(10 * 1024 * 1024), "10.0 MB");
    assert_eq!(format_mib(1536 * 1024 * 1024), "1536.0 MB");
}
