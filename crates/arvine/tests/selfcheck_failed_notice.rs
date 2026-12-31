//! A launch that ends with an error, or cannot start, gets one "failed" notice.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use arvine::gui::refresh::{could_not_start, failed_body, sweep_launches, tick_needed};
use arvine_mux::workspace::{
    LaunchSpec, NoticeKind, Notification, PaneId, SplitAxis, WorkspaceId, WorkspaceManager,
};
use arvine_pty::{PtyConfig, PtySession};

const SECRET: &str = "s3cret-token";

/// A real program that ends with `code`; `None` keeps running.
fn program(code: Option<i32>) -> PtySession {
    let line = match code {
        Some(code) => format!("exit {code}"),
        None if cfg!(windows) => "ping -n 60 127.0.0.1".to_string(),
        None => "sleep 60".to_string(),
    };
    let (shell, flag) = if cfg!(windows) {
        ("cmd.exe", "/C")
    } else {
        ("sh", "-c")
    };
    let session = PtySession::spawn(PtyConfig {
        program: Some(shell.into()),
        args: vec![flag.into(), line],
        cols: 80,
        rows: 24,
        ..Default::default()
    })
    .expect("spawn");
    let end = Instant::now() + Duration::from_secs(20);
    while code.is_some() && session.exit_code().is_none() {
        assert!(Instant::now() < end, "program did not end");
        std::thread::sleep(Duration::from_millis(20));
    }
    session
}

fn spec(program: &str, keep_open: bool) -> LaunchSpec {
    LaunchSpec {
        program: program.into(),
        args: vec!["--token".into(), SECRET.into()],
        env: BTreeMap::from([("API_KEY".into(), SECRET.into())]),
        keep_open,
    }
}

struct Panes {
    mgr: WorkspaceManager,
    ptys: BTreeMap<PaneId, PtySession>,
    seen: BTreeSet<PaneId>,
    ws: WorkspaceId,
    pane: PaneId,
}

impl Panes {
    fn new(launch: Option<LaunchSpec>, code: Option<i32>) -> Self {
        let mut mgr = WorkspaceManager::new();
        let (ws, pane) = mgr.create_workspace("w", PathBuf::from("."));
        if let Some(launch) = launch {
            mgr.set_pane_launch(ws, pane, launch).expect("launch");
        }
        Panes {
            mgr,
            ptys: BTreeMap::from([(pane, program(code))]),
            seen: BTreeSet::new(),
            ws,
            pane,
        }
    }

    fn sweep(&mut self) -> (Vec<(WorkspaceId, PaneId)>, bool) {
        sweep_launches(&mut self.mgr, &self.ptys, &mut self.seen)
    }

    fn notice(&self, pane: PaneId) -> Option<Notification> {
        self.mgr.workspace(self.ws)?.panes[&pane]
            .notification
            .clone()
    }

    fn wakes(&self) -> bool {
        tick_needed(&self.mgr, &self.ptys, &self.seen)
    }
}

fn failed(title: &str, body: &str) -> Option<Notification> {
    Some(Notification {
        title: Some(title.into()),
        body: body.into(),
        kind: NoticeKind::Failed,
    })
}

#[test]
fn which_codes_are_failures() {
    let ctrl_c = 0xC000_013A_u32 as i32;
    for code in [1, 2, 3, 127, 129, 131, 255, -1, i32::MIN, i32::MAX] {
        let body = format!("ended with code {code}");
        assert_eq!(failed_body(code), Some(body), "{code}");
    }
    for code in [0, 130, ctrl_c] {
        assert_eq!(failed_body(code), None, "{code}");
    }
}

#[test]
fn only_a_launch_that_failed_raises() {
    let stopped = if cfg!(windows) {
        0xC000_013A_u32 as i32
    } else {
        130
    };
    // (launch keep_open, None for a plain shell; exit code, None while running; raises)
    let table = [
        (Some(false), Some(3), true),
        (Some(true), Some(3), true),
        (Some(false), Some(1), true),
        (Some(false), Some(0), false),
        (Some(true), Some(0), false),
        (Some(false), Some(stopped), false),
        (Some(true), Some(stopped), false),
        (Some(false), None, false),
        (Some(true), None, false),
        (None, Some(3), false),
        (None, Some(0), false),
    ];
    for (keep_open, code, raises) in table {
        let mut p = Panes::new(keep_open.map(|k| spec("tool", k)), code);
        let (shells, raised) = p.sweep();
        let row = format!("{keep_open:?} {code:?}");
        assert_eq!(raised, raises, "{row}");
        let want = code.filter(|_| raises);
        let want = want.and_then(|c| failed("tool", &format!("ended with code {c}")));
        assert_eq!(p.notice(p.pane), want, "{row}");
        // an ended launch without keep_open becomes a shell, whatever its code
        let due = keep_open == Some(false) && code.is_some();
        assert_eq!(shells.contains(&(p.ws, p.pane)), due, "{row}");
    }
}

#[test]
fn the_text_names_the_program_and_never_its_arguments_or_environment() {
    let sep = std::path::MAIN_SEPARATOR;
    let table = [
        ("tool".to_string(), "tool"),
        (format!("{sep}opt{sep}bin{sep}tool.exe"), "tool.exe"),
        (format!("{sep}my programs{sep}a tool"), "a tool"),
        ("dir/tool".to_string(), "tool"),
    ];
    for (path, name) in table {
        let mut p = Panes::new(Some(spec(&path, true)), Some(3));
        p.sweep();
        assert_eq!(
            p.notice(p.pane),
            failed(name, "ended with code 3"),
            "{path}"
        );

        let launch = spec(&path, false);
        let why = format!("could not start {path}: {SECRET}");
        could_not_start(&mut p.mgr, p.ws, p.pane, Some(&launch), why);
        assert_eq!(
            p.notice(p.pane),
            failed(name, "could not be started"),
            "{path}"
        );
    }
}

#[test]
fn a_shell_that_cannot_start_keeps_its_notice() {
    let mut mgr = WorkspaceManager::new();
    let (ws, pane) = mgr.create_workspace("w", PathBuf::from("."));
    let why = "could not start shell: not found".to_string();
    could_not_start(&mut mgr, ws, pane, None, why.clone());
    let want = Notification {
        title: Some("could not start".into()),
        body: why,
        kind: NoticeKind::NeedsInput,
    };
    let got = mgr.workspace(ws).expect("ws").panes[&pane]
        .notification
        .clone();
    assert_eq!(got, Some(want));
}

#[test]
fn once_per_run_also_after_the_user_cleared_it() {
    for keep_open in [false, true] {
        let mut p = Panes::new(Some(spec("tool", keep_open)), Some(3));
        assert!(p.sweep().1);
        p.mgr.clear_notice(p.ws, p.pane);
        let revision = p.mgr.revision();
        for _ in 0..3 {
            assert!(!p.sweep().1, "{keep_open}");
        }
        assert_eq!(p.notice(p.pane), None, "{keep_open}");
        assert_eq!(p.mgr.revision(), revision, "{keep_open}");

        // a new run in the same pane
        p.ptys.insert(p.pane, program(None));
        assert!(!p.sweep().1, "{keep_open}");
        p.ptys.insert(p.pane, program(Some(5)));
        assert!(p.sweep().1, "{keep_open}");
        assert_eq!(p.notice(p.pane), failed("tool", "ended with code 5"));
    }
}

#[test]
fn panes_count_alone_and_a_closed_one_raises_nothing() {
    let mut p = Panes::new(Some(spec("first", true)), Some(3));
    assert!(p.sweep().1);
    p.mgr.clear_notice(p.ws, p.pane);
    let split = |p: &mut Panes, name: &str| {
        let pane = p.mgr.split_pane(p.ws, p.pane, SplitAxis::Horizontal);
        let pane = pane.expect("split");
        p.mgr
            .set_pane_launch(p.ws, pane, spec(name, true))
            .expect("launch");
        p.ptys.insert(pane, program(Some(4)));
        pane
    };
    let second = split(&mut p, "second");
    let closed = split(&mut p, "closed");
    p.mgr.close_pane(p.ws, closed).expect("close");
    assert!(p.sweep().1);
    assert_eq!(p.notice(p.pane), None);
    assert_eq!(p.notice(second), failed("second", "ended with code 4"));
    assert!(!p.sweep().1);
}

#[test]
fn a_minimised_window_looks_only_while_there_is_news() {
    // (launch keep_open, None for a shell; code; wakes before the sweep; wakes after it)
    let table = [
        (Some(true), Some(3), true, false),
        (Some(true), Some(0), true, false),
        // still due to become a shell until the caller takes its session away
        (Some(false), Some(3), true, true),
        (Some(true), None, false, false),
        (Some(false), None, false, false),
        (None, Some(3), false, false),
    ];
    for (keep_open, code, before, after) in table {
        let mut p = Panes::new(keep_open.map(|k| spec("tool", k)), code);
        let row = format!("{keep_open:?} {code:?}");
        assert_eq!(p.wakes(), before, "{row}");
        p.sweep();
        assert_eq!(p.wakes(), after, "{row}");
    }
}

/// A program started the way a pane starts a launch.
fn start(program: &str, args: &[String]) -> Result<PtySession, String> {
    PtySession::spawn(PtyConfig {
        program: Some(program.into()),
        args: args.to_vec(),
        cols: 120,
        rows: 30,
        ..Default::default()
    })
}

/// Types Ctrl+C once, when `ready` is on the screen, and waits for the program to end.
fn stop_with_ctrl_c(session: &PtySession, ready: &str) -> Option<i32> {
    let shows = |text: &str| session.snapshot().lines.iter().any(|l| l.contains(text));
    let until = |done: &dyn Fn() -> bool| {
        let end = Instant::now() + Duration::from_secs(20);
        while !done() && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(100));
        }
        done()
    };
    assert!(until(&|| shows(ready)), "{ready} never shown");
    session.write_input(b"\x03").expect("ctrl-c");
    until(&|| session.exit_code().is_some());
    session.exit_code()
}

#[test]
fn a_real_program_stopped_with_ctrl_c_is_no_failure() {
    let words = |w: &[&str]| w.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    let table = if cfg!(windows) {
        vec![
            ("ping.exe", words(&["-n", "60", "127.0.0.1"]), "TTL="),
            ("cmd.exe", words(&["/C", "ping -n 60 127.0.0.1"]), "TTL="),
        ]
    } else {
        // a shell reports the stop as 130; a bare signal death arrives as 1
        let trap = "trap 'exit 130' INT; echo ready; while :; do sleep 1; done";
        vec![("sh", words(&["-c", trap]), "ready")]
    };
    let mut wrong = Vec::new();
    for (program, args, ready) in &table {
        let session = start(program, args).expect("spawn");
        let code = stop_with_ctrl_c(&session, ready);
        if code.map_or(true, |c| failed_body(c).is_some()) {
            wrong.push(format!("{program} {args:?}: {code:?}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn a_real_failed_start_tells_no_secret() {
    let program = if cfg!(windows) {
        "C:\\no\\such\\place\\missing tool.exe"
    } else {
        "/no/such/place/missing tool.exe"
    };
    let launch = spec(program, true);
    let why = start(program, &launch.args).err().expect("must not start");
    let mut mgr = WorkspaceManager::new();
    let (ws, pane) = mgr.create_workspace("w", PathBuf::from("."));
    could_not_start(&mut mgr, ws, pane, Some(&launch), why);
    let got = mgr.workspace(ws).expect("ws").panes[&pane]
        .notification
        .clone();
    assert_eq!(got, failed("missing tool.exe", "could not be started"));
}

#[test]
fn every_code_but_the_three_quiet_ones_is_a_failure() {
    let quiet = [0, 130, 0xC000_013A_u32 as i32];
    let near = quiet.iter().flat_map(|c| (c - 300)..=(c + 300));
    let mut checked = 0;
    for code in near.chain([i32::MIN, i32::MAX]) {
        let want = (!quiet.contains(&code)).then(|| format!("ended with code {code}"));
        assert_eq!(failed_body(code), want, "{code}");
        checked += 1;
    }
    assert_eq!(checked, 3 * 601 + 2);
}

#[test]
fn odd_program_names_are_titles_without_their_folder() {
    let sep = std::path::MAIN_SEPARATOR;
    let long = "x".repeat(4000);
    let names = [
        "ツール.exe",
        "a b  c",
        "-tool",
        ".hidden",
        long.as_str(),
        "needs input",
    ];
    for name in names {
        for program in [
            name.to_string(),
            format!("{sep}{SECRET}-dir{sep}{name}"),
            format!("é{sep}{name}"),
        ] {
            let mut mgr = WorkspaceManager::new();
            let (ws, pane) = mgr.create_workspace("w", PathBuf::from("."));
            // a pane in a tab that is not the current one raises too
            mgr.create_workspace("other", PathBuf::from("."));
            let launch = spec(&program, false);
            could_not_start(&mut mgr, ws, pane, Some(&launch), SECRET.into());
            let got = mgr.workspace(ws).expect("ws").panes[&pane]
                .notification
                .clone();
            assert_eq!(got, failed(name, "could not be started"), "{program}");
        }
    }
}

#[test]
fn many_panes_in_many_tabs_each_count_once() {
    let ctrl_c = if cfg!(windows) {
        0xC000_013A_u32 as i32
    } else {
        130
    };
    let mut mgr = WorkspaceManager::new();
    let (mut ptys, mut seen) = (BTreeMap::new(), BTreeSet::new());
    let (mut want_shells, mut want_notices) = (Vec::new(), Vec::new());
    for keep_open in [None, Some(false), Some(true)] {
        for code in [Some(0), Some(1), Some(7), Some(ctrl_c), None] {
            let (ws, pane) = mgr.create_workspace("w", PathBuf::from("."));
            if let Some(keep_open) = keep_open {
                mgr.set_pane_launch(ws, pane, spec("tool", keep_open))
                    .expect("launch");
            }
            ptys.insert(pane, program(code));
            if keep_open == Some(false) && code.is_some() {
                want_shells.push((ws, pane));
            }
            if keep_open.is_some() && matches!(code, Some(1 | 7)) {
                want_notices.push((ws, pane, format!("ended with code {}", code.unwrap_or(0))));
            }
        }
    }
    let notices = |mgr: &WorkspaceManager| {
        let mut found = Vec::new();
        for ws in mgr.workspaces() {
            for (&pane, state) in &ws.panes {
                if let Some(n) = &state.notification {
                    found.push((ws.id, pane, n.body.clone()));
                }
            }
        }
        found
    };
    assert_eq!(want_notices.len(), 4);
    let (shells, raised) = sweep_launches(&mut mgr, &ptys, &mut seen);
    assert!(raised);
    assert_eq!(shells, want_shells);
    assert_eq!(notices(&mgr), want_notices);
    let revision = mgr.revision();
    let (again, raised) = sweep_launches(&mut mgr, &ptys, &mut seen);
    assert!(!raised);
    assert_eq!(again, want_shells, "still due until the session is gone");
    assert_eq!(mgr.revision(), revision);
    // the caller takes the due sessions away: nothing is left to wake for
    for (_, pane) in shells {
        ptys.remove(&pane);
    }
    assert!(!tick_needed(&mgr, &ptys, &seen));
    assert_eq!(
        sweep_launches(&mut mgr, &ptys, &mut seen),
        (Vec::new(), false)
    );
}
