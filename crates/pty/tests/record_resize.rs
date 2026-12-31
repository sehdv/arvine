//! TEMPORARY, never to be merged: records what the console sends around a resize, then fails so
//! that CI shows it.
#![allow(dead_code)]
use std::io::{Read, Write};
use std::time::{Duration, Instant};

use alacritty_terminal::index::{Column, Line};
use arvine_pty::{CellColor, ScreenSnapshot, StyledSpan};
use portable_pty::{native_pty_system, CommandBuilder, PtySize};

#[path = "../src/emulator.rs"]
mod emulator;
use emulator::Emulator;

fn xterm256_to_rgb(_: u8) -> (u8, u8, u8) {
    (0, 0, 0)
}

/// The screen rows that carry a mark, with their text.
fn marked(emu: &Emulator) -> Vec<(i32, String)> {
    let lines = emu.snapshot(true).lines;
    let grid = emu.term.grid();
    (0..lines.len())
        .filter(|&row| {
            grid[Line(row as i32)][Column(0)]
                .underline_color()
                .is_some()
        })
        .map(|row| {
            (
                row as i32,
                lines[row]
                    .chars()
                    .rev()
                    .take(20)
                    .collect::<Vec<_>>()
                    .into_iter()
                    .rev()
                    .collect(),
            )
        })
        .collect()
}

#[test]
fn record_what_the_console_sends_around_a_resize() {
    let size = |cols| PtySize {
        rows: 10,
        cols,
        pixel_width: 0,
        pixel_height: 0,
    };
    let mut report = String::new();
    for attempt in 0..3 {
        let pair = native_pty_system().openpty(size(200)).unwrap();
        let mut cmd = CommandBuilder::new("cmd.exe");
        let dir = tempfile::tempdir().unwrap();
        cmd.cwd(dir.path());
        cmd.env("PROMPT", r"$E]133;A$E\$E]9;9;$P$E\$P$G");
        let mut child = pair.slave.spawn_command(cmd).unwrap();
        drop(pair.slave);
        let mut reader = pair.master.try_clone_reader().unwrap();
        let mut writer = pair.master.take_writer().unwrap();
        let (tx, rx) = std::sync::mpsc::channel::<Vec<u8>>();
        std::thread::spawn(move || {
            let mut buf = [0u8; 65536];
            while let Ok(n) = reader.read(&mut buf) {
                if n == 0 || tx.send(buf[..n].to_vec()).is_err() {
                    break;
                }
            }
        });
        let mut emu = Emulator::new(200, 10, 4000);
        let mut log: Vec<String> = Vec::new();
        macro_rules! pump {
            ($ms:expr) => {
                while let Ok(chunk) = rx.recv_timeout(Duration::from_millis($ms)) {
                    let replies = emu.advance(&chunk);
                    writer.write_all(replies.as_bytes()).unwrap();
                    let text = String::from_utf8_lossy(&chunk);
                    log.push(format!("read {text:?} marked {:?}", marked(&emu)));
                }
            };
        }
        macro_rules! run {
            ($cmd:expr, $mark:expr) => {{
                writer.write_all(format!("{}\r", $cmd).as_bytes()).unwrap();
                log.push(format!("typed {}", $cmd));
                let end = Instant::now() + Duration::from_secs(30);
                loop {
                    pump!(30);
                    let t = emu.tail(usize::MAX);
                    if t.iter().any(|l| l == $mark) && t.last().is_some_and(|l| l.ends_with('>')) {
                        break;
                    }
                    assert!(Instant::now() < end, "{t:#?}");
                }
                pump!(300);
            }};
        }
        pump!(1000);
        run!("echo one", "one");
        run!("echo two", "two");
        run!("for /L %i in (1,1,60) do @echo row%i", "row60");
        run!("echo three", "three");
        run!("for /L %i in (1,1,5) do @echo quick%i", "quick5");
        run!("for /L %i in (1,1,30) do @echo last%i", "last30");
        for (turn, cols) in [150u16, 220].into_iter().enumerate() {
            report += &format!(
                "\nattempt {attempt}: before resize to {cols}: marked {:?}\n",
                marked(&emu)
            );
            log.clear();
            pair.master.resize(size(cols)).unwrap();
            emu.resize(cols, 10);
            report += &format!("after our resize: marked {:?}\n", marked(&emu));
            pump!(1000);
            run!(format!("echo size{turn}"), &format!("size{turn}"));
            for line in &log {
                report += &format!("  {}\n", line.chars().take(900).collect::<String>());
            }
            run!(
                format!("for /L %i in (1,1,30) do @echo p{turn}_%i"),
                &format!("p{turn}_30")
            );
            let mut found = false;
            while emu.previous_prompt() {
                found |= emu.snapshot(true).lines[0].ends_with(&format!("echo size{turn}"));
            }
            emu.scroll_to_bottom();
            report += &format!(
                "attempt {attempt} cols {cols}: prompt typed at after the resize found: {found}\n"
            );
        }
        let _ = child.kill();
    }
    panic!("{report}");
}
