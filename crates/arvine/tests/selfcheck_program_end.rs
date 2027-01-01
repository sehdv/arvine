//! A pane whose program or shell has ended counts as ended: `ls` and `events` read `Pane.alive`.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use arvine::events::changes;
use arvine::gui::refresh::{alive_stale, sync_alive};
use arvine_mux::workspace::{
    LaunchSpec, MoveTarget, PaneId, SplitAxis, Workspace, WorkspaceManager,
};
use arvine_pty::{PtyConfig, PtySession};

type Sessions = BTreeMap<PaneId, PtySession>;

/// A pane's program: the default shell, or one command run by the system's shell.
fn session(command: Option<&str>) -> PtySession {
    let (program, flag) = if cfg!(windows) {
        ("cmd.exe", "/c")
    } else {
        ("/bin/sh", "-c")
    };
    let mut config = PtyConfig {
        cwd: std::env::temp_dir(),
        ..Default::default()
    };
    if let Some(command) = command {
        config.program = Some(program.to_string());
        config.args = vec![flag.to_string(), command.to_string()];
    }
    PtySession::spawn(config).unwrap()
}

fn wait_for_end(session: &PtySession) {
    let deadline = Instant::now() + Duration::from_secs(60);
    while session.exit_code().is_none() {
        assert!(Instant::now() < deadline, "the program did not end");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn look(mgr: &WorkspaceManager) -> Vec<Workspace> {
    mgr.workspaces().into_iter().cloned().collect()
}

/// What `arvine events` prints between two looks, as (event, pane).
fn lines(before: &[Workspace], mgr: &WorkspaceManager) -> Vec<(String, PaneId)> {
    changes(before, &look(mgr), None)
        .iter()
        .map(|l| {
            let event = l["event"].as_str().unwrap().to_string();
            (event, l["pane"].as_u64().unwrap() as PaneId)
        })
        .collect()
}

fn alive(mgr: &WorkspaceManager, pane: PaneId) -> bool {
    mgr.workspaces()
        .iter()
        .find_map(|ws| ws.panes.get(&pane))
        .unwrap()
        .alive
}

/// One step of the app: true if it found something, and nothing is left to do after it.
fn step(mgr: &mut WorkspaceManager, ptys: &Sessions, want: bool, case: &str) {
    assert_eq!(alive_stale(mgr, ptys), want, "{case}");
    assert_eq!(sync_alive(mgr, ptys), want, "{case}");
    assert!(!alive_stale(mgr, ptys), "{case}");
}

#[test]
fn an_ended_program_is_reported_once_and_a_new_one_starts_the_pane_again() {
    // (command, typed into the shell, keep-open of the launch)
    let table = [
        (Some("exit 0"), None, Some(true)),
        (Some("exit 3"), None, Some(true)),
        (Some("exit 0"), None, Some(false)),
        (Some("exit 3"), None, None),
        (None, Some("exit\r"), None),
        (None, Some("exit 3\r"), None),
    ];
    for (command, typed, keep_open) in table {
        let case = format!("{command:?} {typed:?} keep-open {keep_open:?}");
        let mut mgr = WorkspaceManager::new();
        let (ws, pane) = mgr.create_workspace("a", std::env::temp_dir());
        if let Some(keep_open) = keep_open {
            let spec = LaunchSpec {
                program: "x".to_string(),
                args: Vec::new(),
                env: BTreeMap::new(),
                keep_open,
            };
            mgr.set_pane_launch(ws, pane, spec).unwrap();
        }
        // A neighbour that keeps running, and a pane whose program never started.
        let other = mgr.split_pane(ws, pane, SplitAxis::Horizontal).unwrap();
        let (_, bare) = mgr.create_workspace("b", std::env::temp_dir());
        let mut ptys = Sessions::new();
        ptys.insert(pane, session(command));
        ptys.insert(other, session(None));

        if let Some(typed) = typed {
            step(&mut mgr, &ptys, false, &case);
            ptys[&pane].write_input(typed.as_bytes()).unwrap();
        }
        wait_for_end(&ptys[&pane]);
        let before = look(&mgr);
        step(&mut mgr, &ptys, true, &case);
        assert!(!alive(&mgr, pane), "{case}");
        assert!(alive(&mgr, other) && alive(&mgr, bare), "{case}");
        assert_eq!(
            lines(&before, &mgr),
            [("exited".to_string(), pane)],
            "{case}"
        );

        let ended = look(&mgr);
        step(&mut mgr, &ptys, false, &case);
        assert_eq!(lines(&ended, &mgr), [], "{case}");

        ptys.insert(pane, session(None));
        step(&mut mgr, &ptys, true, &case);
        assert!(alive(&mgr, pane), "{case}");
        assert_eq!(
            lines(&ended, &mgr),
            [("started".to_string(), pane)],
            "{case}"
        );
    }
}

#[test]
fn a_program_that_made_way_for_a_shell_before_the_step_leaves_the_pane_running() {
    let mut mgr = WorkspaceManager::new();
    let (_, pane) = mgr.create_workspace("a", std::env::temp_dir());
    let mut ptys = Sessions::new();
    ptys.insert(pane, session(Some("exit 0")));
    wait_for_end(&ptys[&pane]);
    let before = look(&mgr);
    ptys.insert(pane, session(None));
    step(&mut mgr, &ptys, false, "replaced");
    assert!(alive(&mgr, pane));
    assert_eq!(lines(&before, &mgr), []);
}

/// The background program holds the terminal open, so no end of output is seen.
#[cfg(unix)]
#[test]
fn an_ended_program_counts_while_the_terminal_is_still_open() {
    let mut mgr = WorkspaceManager::new();
    let (_, pane) = mgr.create_workspace("a", std::env::temp_dir());
    let mut ptys = Sessions::new();
    ptys.insert(pane, session(Some("trap '' HUP; sleep 30 & exit 0")));
    wait_for_end(&ptys[&pane]);
    step(&mut mgr, &ptys, true, "background program");
    assert!(!alive(&mgr, pane));
}

/// Every mix of running, ended and never started panes, before each with either flag.
#[test]
fn only_panes_that_differ_from_their_session_change() {
    const PANES: usize = 4;
    let mut running: Vec<PtySession> = (0..PANES).map(|_| session(None)).collect();
    let mut ended: Vec<PtySession> = (0..PANES).map(|_| session(Some("exit 1"))).collect();
    ended.iter().for_each(wait_for_end);

    let mut mgr = WorkspaceManager::new();
    let (first, a) = mgr.create_workspace("a", std::env::temp_dir());
    let b = mgr.split_pane(first, a, SplitAxis::Horizontal).unwrap();
    let (second, c) = mgr.create_workspace("b", std::env::temp_dir());
    let d = mgr.split_pane(second, c, SplitAxis::Vertical).unwrap();
    let panes: [(_, PaneId); PANES] = [(first, a), (first, b), (second, c), (second, d)];

    let mut cases = 0;
    // Per pane: 0 running, 1 ended, 2 no session; times 2 for the flag before.
    for mix in 0..6usize.pow(PANES as u32) {
        let states: Vec<usize> = (0..PANES).map(|i| mix / 6usize.pow(i as u32) % 6).collect();
        let case = format!("{states:?}");
        let mut ptys = Sessions::new();
        let mut want = Vec::new();
        let mut stale = false;
        for (&(ws, pane), &state) in panes.iter().zip(&states) {
            let (kind, before) = (state / 2, state % 2 == 1);
            let entry = mgr.workspace_mut(ws).unwrap().panes.get_mut(&pane);
            entry.unwrap().alive = before;
            let after = match kind {
                0 => true,
                1 => false,
                _ => before,
            };
            stale |= after != before;
            want.push(after);
            match kind {
                0 => ptys.insert(pane, running.pop().unwrap()),
                1 => ptys.insert(pane, ended.pop().unwrap()),
                _ => None,
            };
        }
        step(&mut mgr, &ptys, stale, &case);
        for (&(_, pane), &want) in panes.iter().zip(&want) {
            assert_eq!(alive(&mgr, pane), want, "{case} pane {pane}");
        }
        for (&(_, pane), &state) in panes.iter().zip(&states) {
            match state / 2 {
                0 => running.push(ptys.remove(&pane).unwrap()),
                1 => ended.push(ptys.remove(&pane).unwrap()),
                _ => {}
            }
        }
        cases += 1;
    }
    assert_eq!(cases, 1296);
}

/// Looks from the start of a program on: one change, at its end, and never back.
#[test]
fn the_flag_turns_once_for_every_way_of_ending() {
    let mut commands = vec![
        "exit 0",
        "exit 1",
        "exit 2",
        "exit 255",
        "exit 258",
        "echo done",
        "no-such-program-here",
    ];
    if cfg!(windows) {
        // A negative code, and a program left behind that still holds the terminal.
        commands.push("exit -1");
        commands.push("start /b ping -n 5 127.0.0.1 >nul & exit 0");
    } else {
        commands.push("kill -9 $$");
        commands.push("kill -TERM $$");
        commands.push("trap '' HUP; sleep 5 & exit 0");
    }
    for command in commands {
        let mut mgr = WorkspaceManager::new();
        let (_, pane) = mgr.create_workspace("a", std::env::temp_dir());
        let mut ptys = Sessions::new();
        ptys.insert(pane, session(Some(command)));
        let deadline = Instant::now() + Duration::from_secs(60);
        let mut changes = 0;
        while ptys[&pane].exit_code().is_none() {
            assert!(Instant::now() < deadline, "{command} did not end");
            changes += usize::from(sync_alive(&mut mgr, &ptys));
            std::thread::yield_now();
        }
        for _ in 0..1000 {
            changes += usize::from(sync_alive(&mut mgr, &ptys));
        }
        assert_eq!(changes, 1, "{command}");
        assert!(!alive(&mgr, pane), "{command}");
    }
}

#[test]
fn a_program_stopped_with_ctrl_c_ends_its_pane() {
    let mut mgr = WorkspaceManager::new();
    let (_, pane) = mgr.create_workspace("a", std::env::temp_dir());
    let command = if cfg!(windows) {
        "ping -n 60 127.0.0.1"
    } else {
        "echo 127.0.0.1; exec sleep 60"
    };
    let mut ptys = Sessions::new();
    ptys.insert(pane, session(Some(command)));
    let deadline = Instant::now() + Duration::from_secs(30);
    // Its first output shows that it runs and takes keys.
    while !ptys[&pane].tail(50).iter().any(|l| l.contains("127.0.0.1")) {
        assert!(Instant::now() < deadline, "no output");
        std::thread::sleep(Duration::from_millis(20));
    }
    step(&mut mgr, &ptys, false, "running");
    ptys[&pane].write_input(b"\x03").unwrap();
    wait_for_end(&ptys[&pane]);
    step(&mut mgr, &ptys, true, "stopped");
    assert!(!alive(&mgr, pane));
}

#[test]
fn an_ended_pane_moved_to_another_tab_is_not_reported_again() {
    let mut mgr = WorkspaceManager::new();
    let (ws, first) = mgr.create_workspace("a", std::env::temp_dir());
    let pane = mgr.split_pane(ws, first, SplitAxis::Horizontal).unwrap();
    let mut ptys = Sessions::new();
    ptys.insert(pane, session(Some("exit 0")));
    wait_for_end(&ptys[&pane]);
    step(&mut mgr, &ptys, true, "ended");
    let before = look(&mgr);
    let (other, _) = mgr.create_workspace("b", std::env::temp_dir());
    mgr.move_pane(ws, pane, MoveTarget::Workspace(other))
        .unwrap();
    step(&mut mgr, &ptys, false, "moved");
    let events: Vec<String> = lines(&before, &mgr).into_iter().map(|l| l.0).collect();
    assert!(
        !events.iter().any(|e| e == "exited" || e == "started"),
        "{events:?}"
    );
}
