//! Where shell prompts begin (OSC 133;A). A mark is a tag on the cell of the first char printed
//! after the sequence, so it goes where that cell goes and is gone when the cell is.

use alacritty_terminal::event::EventListener;
use alacritty_terminal::grid::{Dimensions, Row};
use alacritty_terminal::index::{Column, Point};
use alacritty_terminal::term::cell::{Cell, Flags};
use alacritty_terminal::term::{Term, TermMode};
use alacritty_terminal::vte::ansi::{Color, NamedColor, Processor};
use alacritty_terminal::vte::{Parser, Perform};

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
}

impl Default for Marks {
    fn default() -> Self {
        Self {
            read: Read::Start(0),
            reach: 0,
            parser: Parser::new(),
        }
    }
}

impl Marks {
    /// Feeds `bytes` to the emulator and marks the prompts that begin in them.
    pub(super) fn advance<T: EventListener>(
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

/// True for the row a prompt begins in.
pub(super) fn begins_prompt(row: &Row<Cell>) -> bool {
    (0..row.len()).any(|col| {
        let cell = &row[Column(col)];
        match cell.underline_color() {
            Some(TAG) => true,
            Some(WIDE_TAG) => cell.flags.contains(Flags::WIDE_CHAR),
            _ => false,
        }
    })
}
