//! Attacks on holding the current match while output arrives.

use super::*;
use arvine_pty::PtyConfig;

/// Commands end with Enter: `l<n>` prints n hit lines, `b<n>` the same with the newest one on the
/// bottom row, `o<n>` n lines without a hit, `c` clears, `r` resets, `a` and `p` enter and leave
/// the alternate screen.
const PROGRAM: &str = r#"
let n = 0, m = 0, input = '';
const lines = (k, make) => Array.from({ length: k }, make).join('');
const run = (c, k) => {
  if (c === 'l') return lines(k, () => 'hit ' + n++ + '.\r\n');
  if (c === 'b') return lines(k, () => '\r\nhit ' + n++ + '.');
  if (c === 'o') return lines(k, () => '\r\nfill ' + m++ + '.');
  if (c === 'c') return '\x1b[3J\x1b[2J\x1b[Hcleared';
  if (c === 'r') return '\x1bcreset';
  if (c === 'a') return '\x1b[?1049h\x1b[Hhit alt.';
  if (c === 'p') return '\x1b[?1049lback';
  return '';
};
process.stdin.setRawMode(true);
process.stdin.on('data', d => {
  input += d;
  for (let end; (end = input.indexOf('\r')) >= 0; input = input.slice(end + 1))
    process.stdout.write(run(input[0], parseInt(input.slice(1, end)) || 0));
});
process.stdout.write('ready\r\n');
setTimeout(() => process.exit(), 120000);
"#;

struct Pane {
    session: PtySession,
    hits: usize,
    fills: usize,
}

impl Pane {
    fn new(scrollback_lines: usize) -> Self {
        let session = PtySession::spawn(PtyConfig {
            program: Some("node".to_string()),
            args: vec!["-e".to_string(), PROGRAM.to_string()],
            cols: 40,
            rows: 10,
            scrollback_lines,
            ..Default::default()
        })
        .expect("the session must work");
        let pane = Self {
            session,
            hits: 0,
            fills: 0,
        };
        pane.wait_for("ready");
        pane
    }

    fn wait_for(&self, text: &str) {
        let until = Instant::now() + Duration::from_secs(30);
        let seen = || self.session.tail(20).iter().any(|l| l.contains(text));
        while !seen() {
            let tail = self.session.tail(20);
            assert!(Instant::now() < until, "no {text:?}: {tail:?}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn send(&self, command: &str) {
        let input = format!("{command}\r");
        self.session
            .write_input(input.as_bytes())
            .expect("the session must work");
    }

    fn hits(&mut self, kind: char, n: usize) {
        self.send(&format!("{kind}{n}"));
        self.hits += n;
        self.wait_for(&format!("hit {}.", self.hits - 1));
        // The break after the last line may arrive after its text.
        let until = Instant::now() + Duration::from_secs(30);
        while kind == 'l' && self.session.snapshot().cursor_col != 0 {
            assert!(Instant::now() < until, "no line break");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn fill(&mut self, n: usize) {
        self.send(&format!("o{n}"));
        self.fills += n;
        self.wait_for(&format!("fill {}.", self.fills - 1));
    }

    /// True when the view is held: only then do the pushed lines get counted.
    fn is_held(&mut self) -> bool {
        let before = self.session.find("").pushed;
        self.fill(20);
        self.session.find("").pushed != before
    }
}

/// The text of the line the view marks as the current match.
fn marked(bar: &FindBar, session: &PtySession, fresh: bool) -> Option<String> {
    let snap = session.snapshot();
    let marks = bar.current_marks(&snap, fresh);
    marks.first().map(|p| snap.lines[p.row].clone())
}

fn jumped(pane: &Pane, older: usize) -> FindBar {
    let mut bar = FindBar::new(1, "hit".into());
    bar.search(&pane.session, Go::Newest);
    for _ in 0..older {
        bar.search(&pane.session, Go::Older);
    }
    bar
}

#[test]
fn a_hit_on_any_row_of_the_live_screen_stays() {
    let mut cases = 0;
    for kind in ['l', 'b'] {
        // No history, a history of a few lines, a long one.
        for first in [3, 11, 40] {
            for older in 0..first.min(9) {
                let mut pane = Pane::new(1000);
                pane.hits(kind, first);
                let mut bar = jumped(&pane, older);
                let want = Some(format!("hit {}.", first - 1 - older));
                let case = format!("{kind} {first} {older}");
                assert_eq!(marked(&bar, &pane.session, true), want, "{case}");
                for lines in [1, 1, 30] {
                    pane.hits(kind, lines);
                    let stale = marked(&bar, &pane.session, false);
                    assert_eq!(stale, want, "{case}: before the search");
                    bar.search(&pane.session, Go::Stay);
                    assert_eq!(marked(&bar, &pane.session, true), want, "{case}");
                }
                cases += 1;
            }
        }
    }
    assert_eq!(cases, 2 * (3 + 9 + 9));
}

#[test]
fn a_full_history_keeps_the_line_and_counts_its_new_position() {
    for older in [0, 1, 5, 20, 35] {
        let mut pane = Pane::new(40);
        pane.hits('l', 200);
        let mut bar = jumped(&pane, older);
        let want = format!("hit {}.", 199 - older);
        for lines in [1, 1, 3, 1, 7] {
            pane.hits('l', lines);
            bar.search(&pane.session, Go::Stay);
            let all = pane.session.tail(usize::MAX);
            let found: Vec<_> = all.iter().filter(|l| l.starts_with("hit ")).collect();
            let Some(at) = found.iter().position(|&l| *l == want) else {
                continue; // past the limit
            };
            let case = format!("{older} after {}", pane.hits);
            let counter = format!("{} of {}", at + 1, found.len());
            assert_eq!(bar.counter(), counter, "{case}");
            assert_eq!(
                marked(&bar, &pane.session, true),
                Some(want.clone()),
                "{case}"
            );
        }
    }
}

#[test]
fn a_hit_that_is_gone_is_let_go_without_a_jump() {
    for (limit, how) in [(20, "limit"), (1000, "c"), (1000, "r")] {
        let mut pane = Pane::new(limit);
        pane.hits('l', 30);
        let mut bar = jumped(&pane, 3);
        match how {
            "limit" => pane.hits('l', 100),
            _ => {
                pane.send(how);
                pane.wait_for(if how == "c" { "cleared" } else { "reset" });
            }
        }
        let offset = pane.session.scrollback_offset();
        bar.search(&pane.session, Go::Stay);
        assert_eq!(pane.session.scrollback_offset(), offset, "{how}");
        assert_eq!(bar.held, None, "{how}");
        assert!(bar.shown.is_empty(), "{how}");
        assert!(!pane.is_held(), "{how}");
        if how != "limit" {
            assert_eq!(pane.session.scrollback_offset(), 0, "{how}");
        }
    }
}

#[test]
fn the_users_own_scroll_or_a_resize_ends_the_hold() {
    type Move = fn(&PtySession);
    let moves: [(&str, Move); 4] = [
        ("up", |s| {
            s.scroll_up(3);
        }),
        ("down", |s| {
            s.scroll_down(3);
        }),
        ("live", PtySession::scroll_to_bottom),
        ("resize", |s| {
            s.resize(30, 8).expect("the session must work")
        }),
    ];
    for (name, act) in moves {
        let mut pane = Pane::new(1000);
        pane.hits('l', 40);
        let mut bar = jumped(&pane, 2);
        pane.hits('l', 12);
        act(&pane.session);
        let offset = pane.session.scrollback_offset();
        bar.search(&pane.session, Go::Stay);
        assert_eq!(pane.session.scrollback_offset(), offset, "{name}");
        assert_eq!(bar.held, None, "{name}");
        assert!(!pane.is_held(), "{name}");
    }
}

#[test]
fn nothing_is_held_without_a_hit_or_on_the_alternate_screen() {
    for (text, alternate) in [("", false), ("absent", false), ("hit", true)] {
        let mut pane = Pane::new(1000);
        pane.hits('l', 20);
        let mut bar = jumped(&pane, 1);
        if alternate {
            pane.send("a");
            pane.wait_for("hit alt.");
        }
        bar.field.text = text.into();
        bar.search(&pane.session, Go::Newest);
        assert_eq!(bar.held, None, "{text:?}");
        if alternate {
            assert_eq!(bar.current, Some(0));
            pane.send("p");
            pane.wait_for("back");
        }
        assert!(!pane.is_held(), "{text:?}");
    }
}

#[test]
fn an_idle_pane_is_left_alone() {
    let states: [(&str, usize); 4] = [("hit", 0), ("hit", 8), ("hit", 30), ("absent", 0)];
    for (text, older) in states {
        let mut pane = Pane::new(1000);
        pane.hits('l', 40);
        let mut bar = jumped(&pane, older);
        bar.field.text = text.into();
        bar.search(&pane.session, Go::Newest);
        pane.hits('l', 5);
        bar.search(&pane.session, Go::Stay);
        let state = |bar: &FindBar| {
            (
                pane.session.generation(),
                pane.session.scrollback_offset(),
                pane.session.find("").pushed,
                bar.current,
                bar.held,
                bar.shown.clone(),
            )
        };
        let before = state(&bar);
        for _ in 0..20 {
            bar.search(&pane.session, Go::Stay);
            assert_eq!(state(&bar), before, "{text} {older}");
        }
    }
}

#[test]
fn a_jump_finds_its_hit_while_output_never_pauses() {
    // A hit line every 500 lines, 50 lines every few milliseconds without a pause: fast enough to
    // move rows during a search, slow enough for a hit to stay in the short history.
    let js = "let n=0;const f=()=>{let s='';for(let i=0;i<50;i++,n++)\
              s+=(n%500?'x ':'needle ')+n+'\\r\\n';process.stdout.write(s)};\
              setInterval(f,2);setTimeout(()=>process.exit(),60000)";
    for limit in [4000, 100_000] {
        let session = PtySession::spawn(PtyConfig {
            program: Some("node".to_string()),
            args: vec!["-e".to_string(), js.to_string()],
            cols: 40,
            rows: 10,
            scrollback_lines: limit,
            ..Default::default()
        })
        .expect("the session must work");
        let until = Instant::now() + Duration::from_secs(30);
        while !session.tail(20).iter().any(|l| l.len() > 6) {
            assert!(Instant::now() < until, "no output");
            std::thread::sleep(Duration::from_millis(5));
        }
        let mut bar = FindBar::new(1, "needle".into());
        for round in 0..5 {
            bar.search(&session, Go::Newest);
            let case = format!("{limit} round {round}");
            let line = marked(&bar, &session, false);
            assert!(
                line.as_ref().is_some_and(|l| l.starts_with("needle ")),
                "{case} {line:?} cur {:?} {:?} held {:?} shown {:?} off {} pushed {} {:?}",
                bar.current,
                bar.current_pieces(),
                bar.held,
                bar.shown,
                session.scrollback_offset(),
                session.find("").pushed,
                session.snapshot().lines
            );
            bar.search(&session, Go::Stay);
            let line = marked(&bar, &session, false);
            assert!(line.iter().all(|l| l.starts_with("needle ")), "{case}");
        }
    }
}
