//! Where shell prompts begin (OSC 133;A). A mark is a tag on the cell of the first char printed
//! after the sequence, so it goes where that cell goes and is gone when the cell is.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use alacritty_terminal::event::EventListener;
use alacritty_terminal::grid::{Dimensions, Row};
use alacritty_terminal::index::{Column, Line, Point};
use alacritty_terminal::term::cell::{Cell, Flags};
use alacritty_terminal::term::{Term, TermMode};
use alacritty_terminal::vte::ansi::{Color, NamedColor, Processor};
use alacritty_terminal::vte::{Parser, Perform};

use super::row_text;

// shortcut: a prompt stays marked while its first char is there, also when the rest of its row is
// written over; compare the row's text if that ever leads a jump astray.

/// An underline colour no program can ask for (they set indexed and RGB ones), and none is drawn.
const TAG: Color = Color::Named(NamedColor::Cursor);
/// The tag of a wide first char. It counts only while the cell still holds a wide char: writing
/// over its second half blanks it and leaves the tag.
const WIDE_TAG: Color = Color::Named(NamedColor::DimForeground);

/// Output after a mark within which the prompt must print, else the mark is dropped.
const REACH: usize = 4096;

const START: &[u8] = b"\x1b]133;A";

/// The longest sequence of a repaint header that is followed.
const SEQUENCE: usize = 32;

/// How much of the sequence has been read, which may be over several reads.
#[derive(Clone, Copy)]
enum Read {
    /// This many bytes of `START`.
    Start(usize),
    /// All of `START`: the end or parameters must follow.
    Named,
    Parameters,
    /// The first byte of the two that close it, ESC and a backslash.
    Closing,
}

pub(super) struct Marks {
    read: Read,
    /// Bytes left in which to find the first char of the prompt; 0 when none is awaited.
    reach: usize,
    /// Tells which of those bytes prints a char.
    parser: Parser,
    repaint: Repaint,
    /// Set when input is sent. Without the emulator's lock, which a resize holds for as long as
    /// the console takes: typing must not wait for that.
    input: Arc<AtomicBool>,
}

impl Default for Marks {
    fn default() -> Self {
        Self {
            read: Read::Start(0),
            reach: 0,
            parser: Parser::new(),
            repaint: Repaint::default(),
            input: Arc::default(),
        }
    }
}

/// What a console repaint after a resize needs to give the marks back. Some consoles write the
/// whole screen again and do not repeat the shell's marks.
// shortcut: a program that sends the same header and writes the prompt's text again, after a
// resize and before the line after input, gets the mark; bytes cannot tell it from the console.
#[derive(Default)]
struct Repaint {
    /// A resize happened, and no new prompt or line after input since.
    armed: bool,
    /// The escape sequence being read.
    sequence: Vec<u8>,
    /// The cursor was just hidden, as a repaint starts.
    hidden: bool,
    /// The marked rows as they were when a repaint began.
    taken: Vec<Taken>,
    /// The line feeds the repaint going on may still hold; 0 outside one.
    lines: usize,
}

/// A marked screen row: the `nth` of the `of` rows that read `text`, tagged in `column`.
struct Taken {
    text: String,
    nth: usize,
    of: usize,
    column: usize,
    tag: Color,
}

enum Event {
    /// Hidden cursor, maybe the window size, then home: a repaint starts.
    Header,
    /// The cursor shows again: the repaint is over.
    Shown,
    /// A line feed after input, outside a repaint: what follows is the program's.
    Line,
}

impl Repaint {
    /// The number of bytes up to the end of the next event in `bytes`, and the event.
    fn find(&mut self, bytes: &[u8], typed: bool) -> (usize, Option<Event>) {
        let mut at = 0;
        while at < bytes.len() {
            if self.sequence.is_empty() && !self.hidden {
                let stop = |&byte: &u8| byte == 0x1b || (typed && byte == b'\n');
                let Some(next) = bytes[at..].iter().position(stop) else {
                    break;
                };
                at += next;
            }
            at += 1;
            if typed && bytes[at - 1] == b'\n' {
                if self.lines == 0 {
                    return (at, Some(Event::Line));
                }
                self.lines -= 1;
            }
            if let Some(event) = self.step(bytes[at - 1]) {
                return (at, Some(event));
            }
        }
        (bytes.len(), None)
    }

    fn step(&mut self, byte: u8) -> Option<Event> {
        if byte == 0x1b {
            self.sequence.clear();
        } else if self.sequence.is_empty() {
            self.hidden = false;
            return None;
        }
        self.sequence.push(byte);
        let event = match self.sequence[..] {
            [_] | [_, b'['] => return None,
            [_, b'[', .., 0x40..=0x7e] => match &self.sequence[2..] {
                b"?25l" => {
                    self.hidden = true;
                    None
                }
                b"?25h" => Some(Event::Shown),
                b"H" => std::mem::take(&mut self.hidden).then_some(Event::Header),
                [.., b't'] => None,
                _ => {
                    self.hidden = false;
                    None
                }
            },
            [_, b'[', .., 0x20..=0x3f] if self.sequence.len() < SEQUENCE => return None,
            _ => {
                self.hidden = false;
                None
            }
        };
        self.sequence.clear();
        event
    }

    fn take<T>(&mut self, term: &Term<T>) {
        // One line feed between each two rows. A repaint that stays hidden ends with them.
        self.lines = term.grid().screen_lines() - 1;
        // A repaint that never ended has already written over the rows.
        if !self.taken.is_empty() {
            return;
        }
        let rows = screen(term);
        for (at, (row, text)) in rows.iter().enumerate() {
            let mark = (0..row.len()).find_map(|column| {
                let tag = tag_of(&row[Column(column)])?;
                Some((column, tag))
            });
            let Some((column, tag)) = mark else {
                continue;
            };
            if text.is_empty() {
                continue;
            }
            let alike =
                |rows: &[(&Row<Cell>, String)]| rows.iter().filter(|r| r.1 == *text).count();
            self.taken.push(Taken {
                text: text.clone(),
                nth: alike(&rows[..at]),
                of: alike(&rows),
                column,
                tag,
            });
        }
    }

    fn give_back<T>(&mut self, term: &mut Term<T>) {
        self.lines = 0;
        if self.taken.is_empty() {
            return;
        }
        let texts: Vec<String> = screen(term).into_iter().map(|(_, text)| text).collect();
        for taken in self.taken.drain(..) {
            let alike: Vec<usize> = (0..texts.len())
                .filter(|&line| texts[line] == taken.text)
                .collect();
            // Another number of such rows: which one is which is unknown.
            if alike.len() != taken.of {
                continue;
            }
            let row: &mut Row<Cell> = &mut term.grid_mut()[Line(alike[taken.nth] as i32)];
            if !begins_prompt(row) {
                row[Column(taken.column)].set_underline_color(Some(taken.tag));
            }
        }
    }
}

/// The rows of the screen with the text they show.
fn screen<T>(term: &Term<T>) -> Vec<(&Row<Cell>, String)> {
    let grid = term.grid();
    (0..grid.screen_lines())
        .map(|line| {
            let row = &grid[Line(line as i32)];
            (row, row_text(row))
        })
        .collect()
}

impl Marks {
    /// A resize of the primary screen: the console may repaint it.
    pub(super) fn resized(&mut self) {
        // Input sent before the resize does not count, unless it came after an earlier one
        // whose memory is still open.
        if !self.repaint.armed {
            self.input.store(false, Ordering::SeqCst);
        }
        self.repaint.armed = true;
    }

    /// To set when input is sent: a repaint may still follow, before the line the input ends in.
    pub(super) fn input(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.input)
    }

    /// Ends what a repaint needs.
    fn forget(&mut self) {
        self.repaint = Repaint::default();
    }

    /// Feeds `bytes` to the emulator, marks the prompts that begin in them and gives the marks
    /// back that a repaint took.
    pub(super) fn advance<T: EventListener>(
        &mut self,
        processor: &mut Processor,
        term: &mut Term<T>,
        mut bytes: &[u8],
    ) {
        while !bytes.is_empty() {
            let (end, event) = if self.repaint.armed {
                self.repaint.find(bytes, self.input.load(Ordering::SeqCst))
            } else {
                (bytes.len(), None)
            };
            self.feed(processor, term, &bytes[..end]);
            bytes = &bytes[end..];
            if processor.sync_timeout().sync_timeout().is_some()
                || term.mode().contains(TermMode::ALT_SCREEN)
            {
                self.forget();
            }
            // A new prompt in those bytes ends the memory.
            match event.filter(|_| self.repaint.armed) {
                Some(Event::Header) => self.repaint.take(term),
                Some(Event::Shown) => self.repaint.give_back(term),
                Some(Event::Line) => self.forget(),
                None => {}
            }
        }
    }

    /// Feeds `bytes` to the emulator and marks the prompts that begin in them.
    fn feed<T: EventListener>(
        &mut self,
        processor: &mut Processor,
        term: &mut Term<T>,
        mut bytes: &[u8],
    ) {
        while !bytes.is_empty() {
            // One byte at a time while a prompt's first char is awaited, else up to the next
            // mark.
            let (end, marked) = if self.reach > 0 {
                self.reach -= 1;
                let marked = self.step(bytes[0]);
                self.print(processor, term, bytes[0]);
                (1, marked)
            } else {
                let found = self.find(bytes);
                let end = found.unwrap_or(bytes.len());
                processor.advance(term, &bytes[..end]);
                (end, found.is_some())
            };
            bytes = &bytes[end..];
            if marked {
                self.forget();
            }
            // A synchronized update holds the output back, so there is no cursor to go by.
            if processor.sync_timeout().sync_timeout().is_some()
                || term.mode().contains(TermMode::ALT_SCREEN)
            {
                self.reach = 0;
            } else if marked {
                self.reach = REACH;
                self.parser = Parser::new();
            }
        }
    }

    /// Feeds one byte and tags what it prints.
    fn print<T: EventListener>(&mut self, processor: &mut Processor, term: &mut Term<T>, byte: u8) {
        let mut prints = Prints(false);
        self.parser.advance(&mut prints, &[byte]);
        if !prints.0 {
            processor.advance(term, &[byte]);
            return;
        }
        let own = term.grid().cursor.template.underline_color();
        let before = place(term);
        term.grid_mut()
            .cursor
            .template
            .set_underline_color(Some(TAG));
        processor.advance(term, &[byte]);
        term.grid_mut().cursor.template.set_underline_color(own);
        // A char that takes no cell, such as a zero-width one, leaves the cursor where it was.
        if place(term) != before {
            self.reach = 0;
            tag_wide(term, own);
        }
    }

    /// The number of bytes up to the end of the first mark in `bytes`.
    fn find(&mut self, bytes: &[u8]) -> Option<usize> {
        let mut at = 0;
        while at < bytes.len() {
            if matches!(self.read, Read::Start(0)) {
                at += bytes[at..].iter().position(|&byte| byte == START[0])?;
            }
            at += 1;
            if self.step(bytes[at - 1]) {
                return Some(at);
            }
        }
        None
    }

    /// Reads one byte; true when it ends a mark.
    fn step(&mut self, byte: u8) -> bool {
        self.read = match (self.read, byte) {
            (Read::Closing, b'\\') | (Read::Named | Read::Parameters, 0x07) => {
                self.read = Read::Start(0);
                return true;
            }
            // That ESC began another sequence.
            (Read::Closing, _) => {
                self.read = Read::Start(1);
                return self.step(byte);
            }
            (Read::Named | Read::Parameters, 0x1b) => Read::Closing,
            (Read::Named, b';') => Read::Parameters,
            (Read::Parameters, 0x20..) => Read::Parameters,
            (Read::Start(n), _) if byte == START[n] => {
                if n + 1 == START.len() {
                    Read::Named
                } else {
                    Read::Start(n + 1)
                }
            }
            _ => Read::Start(usize::from(byte == START[0])),
        };
        false
    }
}

fn place<T>(term: &Term<T>) -> (Point, bool) {
    let cursor = &term.grid().cursor;
    (cursor.point, cursor.input_needs_wrap)
}

/// A wide char just printed also tagged its second half, and the filler on the row above if it
/// did not fit there. Those give the tag back: it belongs to the first cell alone.
fn tag_wide<T>(term: &mut Term<T>, own: Option<Color>) {
    let (cursor, wraps) = place(term);
    let second = cursor.column.0.saturating_sub(usize::from(!wraps));
    let top = term.grid().topmost_line();
    let grid = term.grid_mut();
    let row: &mut Row<Cell> = &mut grid[cursor.line];
    if second == 0 || !row[Column(second)].flags.contains(Flags::WIDE_CHAR_SPACER) {
        return;
    }
    row[Column(second)].set_underline_color(own);
    row[Column(second - 1)].set_underline_color(Some(WIDE_TAG));
    if second == 1 && cursor.line > top {
        let above: &mut Row<Cell> = &mut grid[cursor.line - 1];
        let last = Column(above.len() - 1);
        if above[last].flags.contains(Flags::LEADING_WIDE_CHAR_SPACER) {
            above[last].set_underline_color(own);
        }
    }
}

struct Prints(bool);

impl Perform for Prints {
    fn print(&mut self, _: char) {
        self.0 = true;
    }
}

/// The tag that marks a prompt on this cell.
fn tag_of(cell: &Cell) -> Option<Color> {
    cell.underline_color().filter(|&colour| {
        colour == TAG || (colour == WIDE_TAG && cell.flags.contains(Flags::WIDE_CHAR))
    })
}

/// True for the row a prompt begins in.
pub(super) fn begins_prompt(row: &Row<Cell>) -> bool {
    (0..row.len()).any(|col| tag_of(&row[Column(col)]).is_some())
}
