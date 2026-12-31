//! Terminal rows as one custom element: each row is a single shaped line, no div per span.
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use arvine_mux::workspace::PaneId;
use arvine_pty::{CellColor, CursorShape, ScreenSnapshot, StyledSpan};
use gpui::{
    point, px, relative, rgba, size, App, Bounds, Element, ElementId, FontStyle, FontWeight,
    GlobalElementId, InspectorElementId, LayoutId, Pixels, Point, Rgba, ShapedLine, SharedString,
    Style, TextAlign, TextRun, UnderlineStyle, Window,
};

use super::ArvineView;
use crate::selection::{cell_width, char_at_col};
use crate::theme::Theme;

/// Where a pane's cells were last painted; hit-testing reads exactly what paint used.
#[derive(Debug, Clone, Copy)]
pub(super) struct Grid {
    pub origin: Point<Pixels>,
    pub cell_w: Pixels,
    pub line_h: Pixels,
}

impl Grid {
    /// Row and cell column under a window point, clamped to the top left.
    pub fn cell_at(&self, at: Point<Pixels>) -> (usize, usize) {
        let index = |d: Pixels, step: Pixels| (f32::from(d) / f32::from(step)).max(0.0) as usize;
        (
            index(at.y - self.origin.y, self.line_h),
            index(at.x - self.origin.x, self.cell_w),
        )
    }
}

pub(super) type Grids = Rc<RefCell<BTreeMap<PaneId, Grid>>>;

/// A stretch of one row that shares a look.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Segment {
    pub(super) text: String,
    pub(super) fg: Rgba,
    pub(super) bg: Option<Rgba>,
    pub(super) bold: bool,
    pub(super) italic: bool,
    pub(super) underline: bool,
}

impl Segment {
    fn plain(text: String, fg: Rgba) -> Self {
        Self {
            text,
            fg,
            bg: None,
            bold: false,
            italic: false,
            underline: false,
        }
    }
}

fn cell_color_to_rgba(color: CellColor, fallback: Rgba, t: &Theme) -> Rgba {
    match color {
        CellColor::Default => fallback,
        CellColor::Ansi(index) => t.ansi(index),
        CellColor::Rgb(r, g, b) => {
            rgba(((u32::from(r)) << 24) | ((u32::from(g)) << 16) | ((u32::from(b)) << 8) | 0xff)
        }
    }
}

/// A program that sets both to one color is hiding the text.
fn hidden(sp: &StyledSpan) -> bool {
    sp.fg == sp.bg && sp.fg != CellColor::Default
}

/// Glyphs that paint their cell like a pixel: block elements, mosaics and solid powerline
/// separators (the thin outline variants stay text).
fn fills_cell(c: char) -> bool {
    matches!(c,
        '\u{2580}'..='\u{259f}'
        | '\u{1fb00}'..='\u{1fb9f}'
        | '\u{e0b0}' | '\u{e0b2}' | '\u{e0b4}' | '\u{e0b6}'
        | '\u{e0b8}' | '\u{e0ba}' | '\u{e0bc}' | '\u{e0be}'
        | '\u{e0c0}' | '\u{e0c2}' | '\u{e0c4}'..='\u{e0c8}' | '\u{e0ca}' | '\u{e0cc}'
        | '\u{e0ce}' | '\u{e0d0}'..='\u{e0d2}' | '\u{e0d4}'
    )
}

/// The span in the colors the program asked for.
fn program_segment(sp: &StyledSpan, t: &Theme) -> Segment {
    let default_bg = rgba(0x00000000);
    let mut fg = cell_color_to_rgba(sp.fg, t.text_primary(), t);
    let mut bg = cell_color_to_rgba(sp.bg, default_bg, t);
    if sp.inverse {
        let next_fg = if bg == default_bg { t.bg_base() } else { bg };
        bg = fg;
        fg = next_fg;
    }
    if sp.dim {
        fg = t.text_muted();
    }
    // Dim must not reveal hidden text on the light background.
    if t.light && hidden(sp) {
        fg = bg;
    }
    Segment {
        text: sp.text.clone(),
        fg,
        bg: (bg != default_bg).then_some(bg),
        bold: sp.bold,
        italic: sp.italic,
        underline: sp.underline,
    }
}

/// The program's segment with its text color made readable (light mode only).
fn styled_segment(sp: &StyledSpan, t: &Theme) -> Segment {
    let mut segment = program_segment(sp, t);
    // Checked last so named, 256, true, inverse and dim colors are all covered.
    if !hidden(sp) {
        segment.fg = t.readable(segment.fg, segment.bg.unwrap_or(t.bg_pane()));
    }
    segment
}

/// Appends one span, split in light mode so cell-filling glyphs keep the program's color.
fn push_segments(sp: &StyledSpan, t: &Theme, out: &mut Vec<Segment>) {
    let text = styled_segment(sp, t);
    if !t.light || !sp.text.contains(fills_cell) {
        out.push(text);
        return;
    }
    let pixel_fg = program_segment(sp, t).fg;
    let mut rest = sp.text.as_str();
    while let Some(first) = rest.chars().next() {
        let fills = fills_cell(first);
        let end = rest.find(|c| fills_cell(c) != fills).unwrap_or(rest.len());
        let (run, tail) = rest.split_at(end);
        out.push(Segment {
            text: run.into(),
            fg: if fills { pixel_fg } else { text.fg },
            ..text.clone()
        });
        rest = tail;
    }
}

/// Plain row split so the selected and link char ranges (end exclusive) stand out.
pub(super) fn highlight_segments(
    line: &str,
    sel: Option<(usize, usize)>,
    link: Option<(usize, usize)>,
    t: &Theme,
) -> Vec<Segment> {
    let in_range =
        |r: Option<(usize, usize)>, i: usize| r.is_some_and(|(a, b)| (a..b).contains(&i));
    let mut runs: Vec<(bool, bool, String)> = Vec::new();
    for (i, ch) in line.chars().enumerate() {
        let look = (in_range(sel, i), in_range(link, i));
        match runs.last_mut() {
            Some((s, u, text)) if (*s, *u) == look => text.push(ch),
            _ => runs.push((look.0, look.1, ch.to_string())),
        }
    }
    runs.into_iter()
        .map(|(selected, underline, text)| {
            let (bg, fg) = t.selection();
            Segment {
                bg: selected.then_some(bg),
                underline,
                ..Segment::plain(text, if selected { fg } else { t.text_primary() })
            }
        })
        .collect()
}

/// `(row, cell column)` of the cursor; none while scrolled back or hidden by the program.
fn cursor_cell(snap: &ScreenSnapshot, show_cursor: bool) -> Option<(usize, usize)> {
    (show_cursor && snap.cursor_visible && snap.scrollback_offset == 0)
        .then(|| (snap.cursor_row.into(), snap.cursor_col.into()))
}

/// Cells the cursor covers: 2 where a wide character starts, else 1.
fn cursor_cells(lines: &[String], row: usize, col: usize) -> usize {
    let wide = lines.get(row).is_some_and(|line| {
        let at = char_at_col(line, col);
        // The next column is still the same character only if `col` is the first of two.
        line.chars().nth(at).is_some() && char_at_col(line, col + 1) == at
    });
    1 + usize::from(wide)
}

/// The part of the cursor's cell that the shape fills.
fn cursor_rect(shape: CursorShape, cell: Bounds<Pixels>, scale: f32) -> Bounds<Pixels> {
    if shape == CursorShape::Block {
        return cell;
    }
    // The device pixels the block covers: the window rounds each edge like this, ties toward
    // zero. A scrolled pane has negative edges.
    let edge = |v: Pixels| {
        let v = f32::from(v) * scale;
        (v.abs() - 0.5).ceil().copysign(v)
    };
    let (left, right) = (edge(cell.left()), edge(cell.right()));
    let (top, bottom) = (edge(cell.top()), edge(cell.bottom()));
    // A tenth of the line height: about 2 px at the usual font size.
    let thick = (f32::from(cell.size.height) * scale / 10.0)
        .round()
        .max(1.0);
    let at = |x: f32, y: f32| point(px(x / scale), px(y / scale));
    if shape == CursorShape::Bar {
        Bounds::from_corners(at(left, top), at((left + thick).min(right), bottom))
    } else {
        Bounds::from_corners(at(left, (bottom - thick).max(top)), at(right, bottom))
    }
}

/// A thin line in the translucent block color is too faint in light mode, so it is solid.
/// shortcut: like the block it vanishes on a cell painted near the text color; pick the color
/// per cell if programs that paint such cells make it a problem.
fn cursor_color(shape: CursorShape, t: &Theme) -> Rgba {
    match shape {
        CursorShape::Block => t.cursor(),
        CursorShape::Bar | CursorShape::Underline => t.text_primary(),
    }
}

/// Segments per row. A highlighted row wins over styled spans.
fn screen_rows(
    snap: &ScreenSnapshot,
    t: &Theme,
    highlight: impl Fn(usize, &str) -> Option<Vec<Segment>>,
) -> Vec<Vec<Segment>> {
    snap.styled_lines
        .iter()
        .enumerate()
        .map(|(row, spans)| {
            let line = snap.lines.get(row).map(String::as_str);
            if let Some(segments) = line.and_then(|l| highlight(row, l)) {
                return segments;
            }
            let mut segments = Vec::with_capacity(spans.len());
            for sp in spans {
                push_segments(sp, t, &mut segments);
            }
            segments
        })
        .collect()
}

/// One line of text plus its runs; run lengths are UTF-8 bytes. A wide char is followed by a
/// filler space so that every cell holds one glyph when the glyphs are forced to the cell width.
fn shaping_input(segments: &[Segment], base: &TextRun) -> (String, Vec<TextRun>) {
    let mut text = String::new();
    let runs = segments
        .iter()
        .filter(|s| !s.text.is_empty())
        .map(|s| {
            let start = text.len();
            for ch in s.text.chars() {
                text.push(ch);
                if cell_width(ch) == 2 {
                    text.push(' ');
                }
            }
            let mut font = base.font.clone();
            if s.bold {
                font.weight = FontWeight::BOLD;
            }
            if s.italic {
                font.style = FontStyle::Italic;
            }
            TextRun {
                len: text.len() - start,
                font,
                color: s.fg.into(),
                background_color: s.bg.map(Into::into),
                underline: s.underline.then(|| UnderlineStyle {
                    thickness: px(1.),
                    ..Default::default()
                }),
                strikethrough: None,
            }
        })
        .collect();
    (text, runs)
}

pub(super) struct TerminalElement {
    rows: Vec<Vec<Segment>>,
    /// Row, column and the number of cells it covers.
    cursor: Option<(usize, usize, usize)>,
    cursor_shape: CursorShape,
    cursor_color: Rgba,
    pid: PaneId,
    grids: Grids,
}

impl ArvineView {
    pub(super) fn terminal_element(
        &self,
        pid: PaneId,
        snap: Option<&ScreenSnapshot>,
        is_focused: bool,
    ) -> TerminalElement {
        let t = self.theme;
        let mut rows = snap.map_or_else(Vec::new, |s| {
            screen_rows(s, &t, |row, line| {
                self.mouse.row_highlight(pid, row, line, &t)
            })
        });
        if let Some(s) = snap {
            self.mark_matches(pid, s, &mut rows);
        }
        let cursor_shape = snap.map_or(CursorShape::Block, |s| s.cursor_shape);
        TerminalElement {
            rows,
            cursor: snap.and_then(|s| {
                cursor_cell(s, is_focused)
                    .map(|(row, col)| (row, col, cursor_cells(&s.lines, row, col)))
            }),
            cursor_shape,
            cursor_color: cursor_color(cursor_shape, &t),
            pid,
            grids: Rc::clone(&self.mouse.bounds),
        }
    }
}

impl Element for TerminalElement {
    /// Shaped rows (`None` when empty), cell width and row height.
    type RequestLayoutState = (Vec<Option<ShapedLine>>, Pixels, Pixels);
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let text_style = window.text_style();
        let font_size = text_style.font_size.to_pixels(window.rem_size());
        let line_height = window.line_height();
        let base = text_style.to_run(0);
        let text_system = window.text_system();
        let cell_w = text_system
            .advance(text_system.resolve_font(&base.font), font_size, 'm')
            .map(|s| s.width)
            .ok()
            .filter(|w| *w > px(1.))
            .unwrap_or(font_size * 0.6);
        let mut width = px(0.);
        let height = line_height * self.rows.len() as f32;
        let lines: Vec<Option<ShapedLine>> = self
            .rows
            .iter()
            .map(|segments| {
                let (text, runs) = shaping_input(segments, &base);
                if text.is_empty() {
                    return None;
                }
                let line = window.text_system().shape_line(
                    SharedString::from(text),
                    font_size,
                    &runs,
                    Some(cell_w),
                );
                width = width.max(cell_w * line.text.chars().count() as f32);
                Some(line)
            })
            .collect();
        let mut style = Style {
            flex_shrink: 0.,
            ..Style::default()
        };
        style.min_size.width = width.into();
        style.size.width = relative(1.).into();
        style.size.height = height.into();
        let id = window.request_layout(style, [], cx);
        (id, (lines, cell_w, line_height))
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        _: &mut Window,
        _: &mut App,
    ) {
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (lines, cell_w, line_height): &mut Self::RequestLayoutState,
        _: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let grid = Grid {
            origin: bounds.origin,
            cell_w: *cell_w,
            line_h: *line_height,
        };
        let old = self.grids.borrow_mut().insert(self.pid, grid);
        // PTY sizes follow these metrics: render once more when they change.
        if old.map(|g| (g.cell_w, g.line_h)) != Some((*cell_w, *line_height)) {
            window.on_next_frame(|window, _| window.refresh());
        }
        let mut origin = bounds.origin;
        for line in lines {
            let Some(line) = line else {
                origin = point(origin.x, origin.y + *line_height);
                continue;
            };
            let row = Bounds::new(origin, size(bounds.size.width, *line_height));
            if row.intersects(&window.content_mask().bounds) {
                let align = TextAlign::Left;
                // A failed glyph paint only loses this row for this frame.
                let _ = line.paint_background(origin, *line_height, align, None, window, cx);
                let _ = line.paint(origin, *line_height, align, None, window, cx);
            }
            origin = point(origin.x, origin.y + *line_height);
        }
        if let Some((row, col, cells)) = self.cursor {
            let at = point(
                bounds.origin.x + *cell_w * col as f32,
                bounds.origin.y + *line_height * row as f32,
            );
            let cell = Bounds::new(at, size(*cell_w * cells as f32, *line_height));
            let area = cursor_rect(self.cursor_shape, cell, window.scale_factor());
            window.paint_quad(gpui::fill(area, self.cursor_color));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::UiPrefs;

    fn theme() -> Theme {
        Theme::from_prefs(UiPrefs::default())
    }

    fn span(text: &str) -> StyledSpan {
        StyledSpan {
            text: text.into(),
            fg: CellColor::Default,
            bg: CellColor::Default,
            bold: false,
            italic: false,
            underline: false,
            dim: false,
            inverse: false,
        }
    }

    fn texts(segments: &[Segment]) -> Vec<&str> {
        segments.iter().map(|s| s.text.as_str()).collect()
    }

    #[test]
    fn span_colors() {
        let t = theme();
        let plain = styled_segment(&span("a"), &t);
        assert_eq!((plain.fg, plain.bg), (t.text_primary(), None));

        let inverse = styled_segment(
            &StyledSpan {
                inverse: true,
                ..span("a")
            },
            &t,
        );
        assert_eq!(
            (inverse.fg, inverse.bg),
            (t.bg_base(), Some(t.text_primary()))
        );

        let colored = styled_segment(
            &StyledSpan {
                fg: CellColor::Rgb(1, 2, 3),
                bg: CellColor::Rgb(4, 5, 6),
                inverse: true,
                ..span("a")
            },
            &t,
        );
        assert_eq!(
            (colored.fg, colored.bg),
            (rgba(0x040506ff), Some(rgba(0x010203ff)))
        );

        let dim = styled_segment(
            &StyledSpan {
                dim: true,
                fg: CellColor::Rgb(1, 2, 3),
                ..span("a")
            },
            &t,
        );
        assert_eq!(dim.fg, t.text_muted());
    }

    #[test]
    fn highlight_splits_selection_and_link() {
        let t = theme();
        let segs = highlight_segments("abλdef", Some((1, 4)), Some((3, 5)), &t);
        assert_eq!(texts(&segs), ["a", "bλ", "d", "e", "f"]);
        assert_eq!(
            (segs[1].fg, segs[1].bg),
            (t.bg_base(), Some(t.border_focus()))
        );
        assert!(segs[2].underline && segs[2].bg.is_some());
        assert!(segs[3].underline && segs[3].bg.is_none());
        assert!(highlight_segments("", Some((0, 1)), None, &t).is_empty());
    }

    #[test]
    fn row_priority_and_cursor() {
        let t = theme();
        let mut snap = ScreenSnapshot {
            cols: 10,
            rows: 3,
            lines: vec!["one".into(), "two".into(), String::new()],
            styled_lines: vec![vec![span("o"), span("ne")], vec![span("two")], vec![]],
            wrapped: vec![false; 3],
            cursor_row: 1,
            cursor_col: 1,
            cursor_visible: true,
            cursor_shape: arvine_pty::CursorShape::Block,
            scrollback_offset: 0,
            alive: true,
        };
        let none = |_: usize, _: &str| None;
        let rows = screen_rows(&snap, &t, none);
        assert_eq!(texts(&rows[0]), ["o", "ne"]);
        assert_eq!(texts(&rows[1]), ["two"]);
        assert!(rows[2].is_empty());
        let marked = screen_rows(&snap, &t, |row, _| {
            (row == 1).then(|| vec![Segment::plain("hl".into(), t.text_primary())])
        });
        assert_eq!(texts(&marked[1]), ["hl"]);

        assert_eq!(cursor_cell(&snap, true), Some((1, 1)));
        assert_eq!(cursor_cell(&snap, false), None);
        snap.cursor_visible = false;
        assert_eq!(cursor_cell(&snap, true), None);
        snap.cursor_visible = true;
        snap.scrollback_offset = 2;
        assert_eq!(cursor_cell(&snap, true), None);
    }

    /// The rows as the emulator stores them for `ansi`, the text of each row in one string.
    fn emulated(ansi: &str) -> Vec<String> {
        arvine_pty::render_ansi_spans(ansi.as_bytes(), 8, 2)
            .iter()
            .map(|spans| spans.iter().map(|s| s.text.as_str()).collect())
            .collect()
    }

    #[test]
    fn cursor_is_as_wide_as_a_wide_character() {
        assert_eq!(cursor_cells(&emulated("a界b"), 0, 0), 1);
        assert_eq!(cursor_cells(&emulated("a界b"), 0, 1), 2);
        assert_eq!(cursor_cells(&emulated("a界b"), 0, 2), 1);
        assert_eq!(cursor_cells(&emulated("a界b"), 0, 3), 1);
    }

    #[test]
    fn cursor_width_in_every_kind_of_row() {
        // What is printed on an 8 by 2 screen, and the columns of row 0 that start a wide one.
        let cases: [(&str, &[usize]); 14] = [
            ("", &[]),
            ("plain", &[]),
            ("界面", &[0, 2]),
            // Combining marks and selectors take no column.
            ("e\u{301}界x", &[1]),
            ("e\u{301}\u{302}o\u{308}界", &[2]),
            ("\u{2764}\u{fe0f}界", &[1]),
            ("界\u{301}a面", &[0, 3]),
            ("\u{1F469}\u{200D}\u{1F4BB}|", &[0, 2]),
            // Several spans, the wide character at the start of the second one.
            ("ab\x1b[31m界c\x1b[0m\u{3000}", &[2, 5]),
            ("a\tb界", &[]),
            // The last two columns, also with the next character waiting to wrap.
            ("abcdef界", &[6]),
            // No room in the last column: it moves to the next row.
            ("abcdefg界", &[]),
            // The other half is overwritten.
            ("界\x1b[1;2Hz", &[]),
            ("界\x1b[1;1Hz", &[]),
        ];
        for (ansi, wide) in cases {
            let lines = emulated(ansi);
            // Past the last column (8) as well, and far beyond the text.
            for col in (0..=9).chain([500]) {
                let want = if wide.contains(&col) { 2 } else { 1 };
                assert_eq!(cursor_cells(&lines, 0, col), want, "{ansi:?} column {col}");
            }
        }
        // Another row than the first, and rows that are not there.
        let lines = emulated("abcdefg界");
        assert_eq!(cursor_cells(&lines, 1, 0), 2);
        assert_eq!(cursor_cells(&lines, 1, 1), 1);
        assert_eq!(cursor_cells(&lines, 2, 0), 1);
        assert_eq!(cursor_cells(&[], 0, 0), 1);
    }

    #[test]
    fn cursor_width_follows_how_the_emulator_lays_out_any_row() {
        // What is printed, and the width of each character it puts on the screen.
        let tokens: [(&str, &[usize]); 12] = [
            ("a", &[1]),
            (" ", &[1]),
            ("é", &[1]),
            ("e\u{301}", &[1]),
            ("\u{2764}\u{fe0f}", &[1]),
            ("界", &[2]),
            ("\u{3000}", &[2]),
            ("\u{1F680}", &[2]),
            ("\u{1F469}\u{200D}\u{1F4BB}", &[2, 2]),
            ("\u{200B}", &[]),
            ("\x1b[31m", &[]),
            ("\x1b[0;7m", &[]),
        ];
        let mut inputs = vec![(String::new(), Vec::new())];
        let mut last = 0;
        for _ in 0..4 {
            let end = inputs.len();
            for i in last..end {
                for (text, widths) in tokens {
                    let (mut ansi, mut all): (String, Vec<usize>) = inputs[i].clone();
                    ansi.push_str(text);
                    all.extend(widths);
                    inputs.push((ansi, all));
                }
            }
            last = end;
        }
        assert_eq!(inputs.len(), 1 + 12 + 144 + 1728 + 20736);
        for (ansi, widths) in &inputs {
            for cols in [2, 3, 8] {
                let (mut row, mut col, mut wide) = (0, 0, Vec::new());
                for &width in widths {
                    if col + width > cols {
                        (row, col) = (row + 1, 0);
                    }
                    if width == 2 {
                        wide.push((row, col));
                    }
                    col += width;
                }
                let lines: Vec<String> =
                    arvine_pty::render_ansi_spans(ansi.as_bytes(), cols as u16, 20)
                        .iter()
                        .map(|spans| spans.iter().map(|s| s.text.as_str()).collect())
                        .collect();
                for r in 0..=row + 1 {
                    for c in 0..=cols + 1 {
                        let want = if wide.contains(&(r, c)) { 2 } else { 1 };
                        let got = cursor_cells(&lines, r, c);
                        assert_eq!(got, want, "{ansi:?} on {cols} columns at {r},{c}");
                    }
                }
            }
        }
    }

    #[test]
    fn cursor_width_matches_what_is_painted_after_edits() {
        let t = theme();
        let base = gpui::TextStyle::default().to_run(0);
        let rows = [
            "界面界面",
            "a界面界b",
            "e\u{301}界x面\u{301}",
            "abcdefg界",
            "ab\t界",
        ];
        // Over half of a wide character: print, erase, delete and insert.
        let edits = [
            "z", "漢", "\u{301}", "\t", "\x1b[K", "\x1b[1K", "\x1b[X", "\x1b[P", "\x1b[@",
            "\x1b[4hz",
        ];
        let (mut cases, mut hits) = (0, 0);
        for row in rows {
            for at in 1..=8 {
                for edit in edits {
                    let ansi = format!("{row}\x1b[1;{at}H{edit}");
                    let lines = emulated(&ansi);
                    let segment = Segment::plain(lines[0].clone(), t.text_primary());
                    // Paint gives every cell one character; marks sit on top of theirs.
                    let painted: Vec<char> = shaping_input(&[segment], &base)
                        .0
                        .chars()
                        .filter(|&c| cell_width(c) > 0)
                        .collect();
                    assert!(painted.len() <= 8, "{ansi:?}");
                    for col in 0..=9 {
                        let wide = painted.get(col).is_some_and(|&c| cell_width(c) == 2);
                        let got = cursor_cells(&lines, 0, col);
                        assert_eq!(got, 1 + usize::from(wide), "{ansi:?} column {col}");
                        assert!(col + got <= 8 || got == 1, "{ansi:?} column {col}");
                        cases += 1;
                        hits += usize::from(wide);
                    }
                }
            }
        }
        assert_eq!(cases, 5 * 8 * 10 * 10);
        assert!(hits > 500, "{hits}");
    }

    #[test]
    fn cursor_bar_stays_the_same_on_a_wide_character() {
        for scale in [1., 1.25, 1.5, 2.] {
            let (one, two) = (rect(16., 40., 8., 20.), rect(16., 40., 16., 20.));
            let bar = |cell| cursor_rect(CursorShape::Bar, cell, scale);
            assert_eq!(bar(two), bar(one), "{scale}");
            assert_eq!(cursor_rect(CursorShape::Block, two, scale), two);
            let under = cursor_rect(CursorShape::Underline, two, scale);
            assert_eq!((under.left(), under.right()), (two.left(), two.right()));
        }
    }

    fn rect(x: f32, y: f32, w: f32, h: f32) -> Bounds<Pixels> {
        Bounds::new(point(px(x), px(y)), size(px(w), px(h)))
    }

    #[test]
    fn cursor_shapes_at_the_usual_size() {
        use CursorShape::{Bar, Block, Underline};
        let cell = rect(10., 40., 8., 20.);
        for (shape, scale, want) in [
            (Block, 1., cell),
            (Bar, 1., rect(10., 40., 2., 20.)),
            (Underline, 1., rect(10., 58., 8., 2.)),
            (Bar, 1.5, rect(10., 40., 2., 20.)),
            (Underline, 2., rect(10., 58., 8., 2.)),
        ] {
            assert_eq!(
                cursor_rect(shape, cell, scale),
                want,
                "{shape:?} at {scale}"
            );
        }
        // The lines grow with the font.
        let large = rect(0., 0., 40., 100.);
        assert_eq!(cursor_rect(Bar, large, 1.), rect(0., 0., 10., 100.));
        assert_eq!(cursor_rect(Underline, large, 1.), rect(0., 90., 40., 10.));
    }

    #[test]
    fn cursor_lines_stay_on_the_device_pixels_of_their_cell() {
        let cells = [
            (0.4, 0.4),
            (1., 1.),
            (1., 30.),
            (3.3, 6.7),
            (7.8, 17.),
            (8.4, 21.04),
            (15.5, 33.3),
            (90., 200.),
        ];
        let cols = 80;
        for (w, h) in cells {
            for scale in [1., 1.25, 1.5, 1.75, 2.] {
                for col in [0, 1, 41, cols - 1, cols] {
                    for row in [0, 7] {
                        let cell = rect(3.3 + w * col as f32, 29.7 + h * row as f32, w, h);
                        let [left, right] = [cell.left(), cell.right()].map(|v| painted(v, scale));
                        let [top, bottom] = [cell.top(), cell.bottom()].map(|v| painted(v, scale));
                        let thick = (h * scale / 10.).round().max(1.);
                        let at = format!("{w}x{h} at {scale}, row {row} col {col}");
                        assert_eq!(cursor_rect(CursorShape::Block, cell, scale), cell, "{at}");
                        for (shape, want) in [
                            (
                                CursorShape::Bar,
                                [left, top, (left + thick).min(right), bottom],
                            ),
                            (
                                CursorShape::Underline,
                                [left, (bottom - thick).max(top), right, bottom],
                            ),
                        ] {
                            let got = cursor_rect(shape, cell, scale);
                            let got = [got.left(), got.top(), got.right(), got.bottom()]
                                .map(|v| f32::from(v) * scale);
                            for (g, want) in got.iter().zip(want) {
                                assert!((g - want).abs() < 0.01, "{shape:?} {at}: {got:?}");
                            }
                        }
                    }
                }
            }
        }
    }

    /// Where the window paints a logical edge: the nearest device pixel, ties toward zero.
    fn painted(v: Pixels, scale: f32) -> f32 {
        let v = f32::from(v) * scale;
        let whole = v.trunc();
        if (v - whole).abs() > 0.5 {
            whole + v.signum()
        } else {
            whole
        }
    }

    /// Scrolled panes give negative origins, and halves are where roundings disagree.
    #[test]
    fn cursor_lines_paint_inside_the_block_at_any_origin() {
        let origins = [
            -10000.5, -1000.5, -37.5, -20.25, -2.5, -1.5, -0.5, 0., 0.5, 2.5, 10.5, 233.4, 10000.5,
        ];
        let sizes = [0.4, 1., 2.5, 5., 8.4, 17., 100.];
        let mut cases = 0;
        for x in origins {
            for y in origins {
                for w in sizes {
                    for h in sizes {
                        for scale in [0.5, 0.75, 1., 1.1, 1.25, 1.5, 1.75, 2., 2.25, 3.] {
                            let cell = rect(x, y, w, h);
                            let [left, right] =
                                [cell.left(), cell.right()].map(|v| painted(v, scale));
                            let [top, bottom] =
                                [cell.top(), cell.bottom()].map(|v| painted(v, scale));
                            let thick = (h * scale / 10.).round().max(1.);
                            for (shape, want) in [
                                (
                                    CursorShape::Bar,
                                    [left, top, (left + thick).min(right), bottom],
                                ),
                                (
                                    CursorShape::Underline,
                                    [left, (bottom - thick).max(top), right, bottom],
                                ),
                            ] {
                                let line = cursor_rect(shape, cell, scale);
                                let got = [line.left(), line.top(), line.right(), line.bottom()]
                                    .map(|v| painted(v, scale));
                                assert_eq!(got, want, "{shape:?} {cell:?} at {scale}");
                                cases += 1;
                            }
                        }
                    }
                }
            }
        }
        assert_eq!(cases, 13 * 13 * 7 * 7 * 10 * 2);
    }

    #[test]
    fn cursor_colors_in_every_look() {
        use crate::theme::{Appearance, GlassStyle};
        use gpui::WindowAppearance::{Dark, Light, VibrantDark, VibrantLight};
        for appearance in [Appearance::Dark, Appearance::Light, Appearance::Auto] {
            for system in [Dark, Light, VibrantDark, VibrantLight] {
                for frosted in [false, true] {
                    for glass_style in [GlassStyle::FrostedLiquid, GlassStyle::Liquid] {
                        for opacity_pct in 0..=100 {
                            let mut t = Theme::from_prefs(UiPrefs {
                                appearance,
                                frosted,
                                glass_style,
                                opacity_pct,
                                ..UiPrefs::default()
                            });
                            t.resolve(system);
                            let at = format!(
                                "{appearance:?} {system:?} {frosted} {glass_style:?} {opacity_pct}"
                            );
                            assert_eq!(cursor_color(CursorShape::Block, &t), t.cursor(), "{at}");
                            let pane = t.bg_pane();
                            let over_black = Rgba {
                                r: pane.r * pane.a,
                                g: pane.g * pane.a,
                                b: pane.b * pane.a,
                                a: 1.0,
                            };
                            for shape in [CursorShape::Bar, CursorShape::Underline] {
                                let line = cursor_color(shape, &t);
                                assert_eq!(line.a, 1.0, "{at}");
                                // Selected cells carry the cursor too.
                                // A frosted selection is translucent: what shows is its mix with the pane.
                                let selected = t.selection().0;
                                let mix = |s: f32, p: f32| s * selected.a + p * (1. - selected.a);
                                let selected = Rgba {
                                    r: mix(selected.r, over_black.r),
                                    g: mix(selected.g, over_black.g),
                                    b: mix(selected.b, over_black.b),
                                    a: 1.0,
                                };
                                for behind in [pane, over_black, selected] {
                                    let ratio = contrast(line, behind);
                                    assert!(ratio >= 3.0, "{shape:?} {at}: {ratio}");
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn one_char_per_cell() {
        let t = theme();
        let base = gpui::TextStyle::default().to_run(0);
        for line in [
            "ab|",
            "界面|",
            "a🎉b漢|",
            "─é|",
            "\u{1F680}\u{2705}\u{2B50}|",
        ] {
            let segment = Segment::plain(line.into(), t.text_primary());
            let (text, runs) = shaping_input(&[segment], &base);
            let cells: usize = line.chars().map(cell_width).sum();
            assert_eq!(text.chars().count(), cells, "{line}");
            assert_eq!(runs[0].len, text.len(), "{line}");
        }
    }

    #[test]
    fn cell_at_follows_painted_metrics() {
        for (cell_w, line_h) in [(6.6, 19.0), (13.2, 38.0)] {
            let grid = Grid {
                origin: point(px(10.), px(20.)),
                cell_w: px(cell_w),
                line_h: px(line_h),
            };
            for (row, col) in [(0, 0), (9, 3), (40, 120)] {
                for inset in [0.1, 0.9] {
                    let at = point(
                        px(10. + (col as f32 + inset) * cell_w),
                        px(20. + (row as f32 + inset) * line_h),
                    );
                    assert_eq!(grid.cell_at(at), (row, col));
                }
            }
            assert_eq!(grid.cell_at(point(px(0.), px(0.))), (0, 0));
        }
    }

    #[test]
    fn runs_cover_text_in_bytes() {
        let t = theme();
        let base = gpui::TextStyle::default().to_run(0);
        let segments = [
            Segment {
                bold: true,
                underline: true,
                ..Segment::plain("λ界".into(), t.text_primary())
            },
            Segment::plain(String::new(), t.text_primary()),
            Segment {
                italic: true,
                bg: Some(t.border_focus()),
                ..Segment::plain("x".into(), t.text_muted())
            },
        ];
        let (text, runs) = shaping_input(&segments, &base);
        assert_eq!(text, "λ界 x");
        assert_eq!(runs.iter().map(|r| r.len).collect::<Vec<_>>(), [6, 1]);
        assert_eq!(runs[0].font.weight, FontWeight::BOLD);
        assert!(runs[0].underline.is_some() && runs[0].background_color.is_none());
        assert_eq!(runs[1].font.style, FontStyle::Italic);
        assert!(runs[1].background_color.is_some());
    }

    fn contrast(a: Rgba, b: Rgba) -> f32 {
        let luminance = |c: Rgba| {
            let lin = |v: f32| {
                if v <= 0.04045 {
                    v / 12.92
                } else {
                    ((v + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * lin(c.r) + 0.7152 * lin(c.g) + 0.0722 * lin(c.b)
        };
        let (a, b) = (luminance(a), luminance(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn only_light_mode_replaces_unreadable_cell_colors() {
        let light = Theme::from_prefs(UiPrefs {
            appearance: crate::theme::Appearance::Light,
            ..UiPrefs::default()
        });
        let channels = [0u8, 64, 118, 160, 200, 255];
        let colors: Vec<CellColor> = channels
            .into_iter()
            .flat_map(|r| channels.map(|g| channels.map(|b| CellColor::Rgb(r, g, b))))
            .flatten()
            .collect();
        for (&fg, &bg) in colors
            .iter()
            .flat_map(|f| colors.iter().map(move |b| (f, b)))
        {
            let sp = StyledSpan {
                fg,
                bg,
                ..span("a")
            };
            let drawn = styled_segment(&sp, &light);
            let ratio = contrast(drawn.fg, drawn.bg.expect("colored background"));
            assert!(fg == bg || ratio >= 3.0, "{fg:?} on {bg:?}: {ratio}");

            let dark = styled_segment(&sp, &theme());
            let raw = |c| cell_color_to_rgba(c, rgba(0), &theme());
            assert_eq!((dark.fg, dark.bg), (raw(fg), Some(raw(bg))));
        }
    }

    #[test]
    fn light_mode_keeps_hidden_text_hidden() {
        let light = Theme::from_prefs(UiPrefs {
            appearance: crate::theme::Appearance::Light,
            ..UiPrefs::default()
        });
        let indexed = (0..=255).map(|i| format!("38;5;{i};48;5;{i}"));
        let named = (0..8).flat_map(|i| [(30 + i, 40 + i), (90 + i, 100 + i)]);
        let sgrs = indexed
            .chain(named.map(|(fg, bg)| format!("{fg};{bg}")))
            .chain(["38;2;9;9;9;48;2;9;9;9".to_string()]);
        for sgr in sgrs {
            for extra in ["", "7;", "2;"] {
                let input = format!("\x1b[{extra}{sgr}mX\x1b[0m");
                let rows = arvine_pty::render_ansi_spans(input.as_bytes(), 10, 1);
                let drawn = styled_segment(&rows[0][0], &light);
                assert_eq!(Some(drawn.fg), drawn.bg, "{extra}{sgr}");
            }
        }
    }

    #[test]
    fn only_light_mode_splits_spans_at_cell_filling_glyphs() {
        let light = Theme::from_prefs(UiPrefs {
            appearance: crate::theme::Appearance::Light,
            ..UiPrefs::default()
        });
        let yellow = CellColor::Rgb(250, 220, 120);
        let sp = StyledSpan {
            fg: yellow,
            ..span("ab\u{2588}\u{2580}\u{2500}")
        };
        let mut drawn = Vec::new();
        push_segments(&sp, &light, &mut drawn);
        assert_eq!(texts(&drawn), ["ab", "\u{2588}\u{2580}", "\u{2500}"]);
        let program = rgba(0xfadc78ff);
        assert_eq!(drawn[1].fg, program);
        // Letters and box-drawing lines still get the readable color.
        assert!(drawn[0].fg != program && drawn[2].fg == drawn[0].fg);

        let mut dark = Vec::new();
        push_segments(&sp, &theme(), &mut dark);
        assert_eq!(dark, [styled_segment(&sp, &theme())]);
        assert_eq!(dark[0].fg, program);
    }

    #[test]
    fn solid_separators_and_mosaics_fill_their_cell() {
        let solid = "\u{e0b4}\u{e0b6}\u{e0b8}\u{e0ba}\u{e0bc}\u{e0be}\u{e0c0}\u{e0c2}\
                     \u{e0c4}\u{e0c5}\u{e0c6}\u{e0c7}\u{e0c8}\u{e0ca}\u{e0cc}\u{e0ce}\
                     \u{e0d0}\u{e0d1}\u{e0d2}\u{e0d4}";
        for c in solid.chars().chain('\u{1fb00}'..='\u{1fb9f}') {
            assert!(fills_cell(c), "{:x}", u32::from(c));
        }
        let outline = "\u{e0b1}\u{e0b3}\u{e0b5}\u{e0b7}\u{e0b9}\u{e0c1}\u{e0c3}\u{e0cd}\
                       \u{e0cf}\u{2500}\u{1fba0}a";
        for c in outline.chars() {
            assert!(!fills_cell(c), "{:x}", u32::from(c));
        }
    }

    /// Contrast of the text a program prints with this SGR, as the pane draws it.
    fn drawn_contrast(sgr: &str, appearance: crate::theme::Appearance) -> f32 {
        let t = Theme::from_prefs(UiPrefs {
            appearance,
            ..UiPrefs::default()
        });
        let rows = arvine_pty::render_ansi_spans(format!("\x1b[{sgr}mX\x1b[0m").as_bytes(), 10, 1);
        let segment = styled_segment(&rows[0][0], &t);
        assert_eq!(segment.text, "X", "{sgr}");
        contrast(segment.fg, segment.bg.unwrap_or(t.bg_pane()))
    }

    /// Status bars and badges: black on white, white on black, white on red, white on dark gray.
    #[test]
    fn light_mode_keeps_common_colored_backgrounds_readable() {
        let bad: Vec<_> = ["30;47", "37;40", "97;41", "37;48;5;236"]
            .into_iter()
            .map(|sgr| (sgr, drawn_contrast(sgr, crate::theme::Appearance::Light)))
            .filter(|(_, ratio)| *ratio < 3.0)
            .collect();
        assert!(bad.is_empty(), "unreadable in light mode: {bad:?}");
    }

    /// Any named text color that reads well on a background in dark mode must read in light mode.
    #[test]
    fn light_mode_keeps_every_dark_readable_color_pair_readable() {
        use crate::theme::Appearance::{Dark, Light};
        let named = |base: u8, bright: u8| {
            (0..8).flat_map(move |i| [format!("{}", base + i), format!("{}", bright + i)])
        };
        let backgrounds: Vec<String> = named(40, 100)
            .chain((232..=255).map(|i| format!("48;5;{i}")))
            .collect();
        let mut pairs: Vec<String> = named(40, 100).map(|bg| format!("39;{bg}")).collect();
        for fg in named(30, 90) {
            for bg in &backgrounds {
                pairs.push(format!("{fg};{bg}"));
                pairs.push(format!("7;{fg};{bg}"));
            }
        }
        let bad: Vec<_> = pairs
            .iter()
            .filter(|sgr| drawn_contrast(sgr, Dark) >= 4.5 && drawn_contrast(sgr, Light) < 3.0)
            .collect();
        assert!(
            bad.is_empty(),
            "{} of {} pairs unreadable in light mode, first: {:?}",
            bad.len(),
            pairs.len(),
            &bad[..bad.len().min(12)]
        );
    }
}

#[cfg(test)]
mod cell_filling_glyphs {
    use super::*;
    use crate::theme::{Appearance, UiPrefs};

    fn light() -> Theme {
        Theme::from_prefs(UiPrefs {
            appearance: Appearance::Light,
            ..UiPrefs::default()
        })
    }

    /// Each non-blank character of one printed row with the colors the pane draws it in.
    fn drawn_cells(ansi: &str) -> Vec<(char, Rgba, Option<Rgba>)> {
        let snap = ScreenSnapshot {
            cols: 40,
            rows: 1,
            lines: vec![String::new()],
            styled_lines: arvine_pty::render_ansi_spans(ansi.as_bytes(), 40, 1),
            wrapped: vec![false],
            cursor_row: 0,
            cursor_col: 0,
            cursor_visible: true,
            cursor_shape: arvine_pty::CursorShape::Block,
            scrollback_offset: 0,
            alive: true,
        };
        let rows = screen_rows(&snap, &light(), |_, _| None);
        rows[0]
            .iter()
            .flat_map(|s| s.text.chars().map(move |c| (c, s.fg, s.bg)))
            .filter(|(c, ..)| *c != ' ')
            .collect()
    }

    /// Images in a terminal are half blocks: the text color is the upper pixel, not text.
    #[test]
    fn light_mode_keeps_half_block_pixels() {
        let cells = drawn_cells("\x1b[38;2;90;160;220;48;2;80;150;210m\u{2580}\x1b[0m");
        let want = ('\u{2580}', rgba(0x5aa0dcff), Some(rgba(0x5096d2ff)));
        assert_eq!(cells, [want]);
    }

    /// Glyphs that fill their cell with color (block elements, solid powerline separators) keep
    /// the program's color in every encoding, also beside letters, which must stay readable.
    #[test]
    fn light_mode_keeps_every_cell_filling_glyph_color() {
        let looks = [
            ("38;2;250;220;120", rgba(0xfadc78ff)),
            ("38;2;90;160;220;48;2;80;150;210", rgba(0x5aa0dcff)),
            ("38;5;236;48;5;238", rgba(0x303030ff)),
            ("38;5;153", rgba(0xafd7ffff)),
            ("31;42", light().ansi(1)),
            ("7;38;2;80;150;210;48;2;90;160;220", rgba(0x5aa0dcff)),
        ];
        let mut bad = Vec::new();
        for glyph in ('\u{2580}'..='\u{259f}').chain(['\u{e0b0}', '\u{e0b2}']) {
            for (sgr, want) in looks {
                for text in [format!("{glyph}"), format!("a{glyph}b")] {
                    let cells = drawn_cells(&format!("\x1b[{sgr}m{text}\x1b[0m"));
                    assert_eq!(cells.len(), text.chars().count());
                    for (ch, fg, _) in cells {
                        if ch == glyph && fg != want {
                            bad.push(format!("{text} {sgr}: {fg:?}"));
                        } else if ch != glyph && fg == want {
                            bad.push(format!("{ch} in {text} {sgr}: unreadable"));
                        }
                    }
                }
            }
        }
        assert!(
            bad.is_empty(),
            "{} wrong cells, first: {:?}",
            bad.len(),
            &bad[..bad.len().min(4)]
        );
    }
}
