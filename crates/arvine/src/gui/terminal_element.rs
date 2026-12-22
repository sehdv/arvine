//! Terminal rows as one custom element: each row is a single shaped line, no div per span.
use arvine_mux::workspace::PaneId;
use arvine_pty::{CellColor, ScreenSnapshot, StyledSpan};
use gpui::{
    point, px, relative, rgba, size, App, Bounds, Element, ElementId, FontStyle, FontWeight,
    GlobalElementId, InspectorElementId, LayoutId, Pixels, Rgba, ShapedLine, SharedString, Style,
    TextAlign, TextRun, UnderlineStyle, Window,
};

use super::ArvineView;
use crate::terminal_input::insert_cursor_marker;
use crate::theme::Theme;

/// Height of a row that has no text.
const EMPTY_ROW_PX: f32 = 15.0;

/// A stretch of one row that shares a look.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Segment {
    text: String,
    fg: Rgba,
    bg: Option<Rgba>,
    bold: bool,
    italic: bool,
    underline: bool,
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

fn cell_color_to_rgba(color: CellColor, fallback: Rgba) -> Rgba {
    match color {
        CellColor::Default => fallback,
        CellColor::Rgb(r, g, b) => {
            rgba(((u32::from(r)) << 24) | ((u32::from(g)) << 16) | ((u32::from(b)) << 8) | 0xff)
        }
    }
}

fn styled_segment(sp: &StyledSpan, t: &Theme) -> Segment {
    let default_bg = rgba(0x00000000);
    let mut fg = cell_color_to_rgba(sp.fg, t.text_primary());
    let mut bg = cell_color_to_rgba(sp.bg, default_bg);
    if sp.inverse {
        let next_fg = if bg == default_bg { t.bg_base() } else { bg };
        bg = fg;
        fg = next_fg;
    }
    if sp.dim {
        fg = t.text_muted();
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
        .map(|(selected, underline, text)| Segment {
            bg: selected.then(|| t.border_focus()),
            underline,
            ..Segment::plain(
                text,
                if selected {
                    t.bg_base()
                } else {
                    t.text_primary()
                },
            )
        })
        .collect()
}

/// Segments per row. A highlighted row wins over the cursor row, which wins over styled spans.
fn screen_rows(
    snap: &ScreenSnapshot,
    show_cursor: bool,
    t: &Theme,
    highlight: impl Fn(usize, &str) -> Option<Vec<Segment>>,
) -> Vec<Vec<Segment>> {
    let cursor_row = (show_cursor && snap.scrollback_offset == 0).then_some(snap.cursor_row);
    snap.styled_lines
        .iter()
        .enumerate()
        .map(|(row, spans)| {
            let line = snap.lines.get(row).map(String::as_str);
            if let Some(segments) = line.and_then(|l| highlight(row, l)) {
                return segments;
            }
            if cursor_row.is_some_and(|c| usize::from(c) == row) {
                let text =
                    insert_cursor_marker(line.unwrap_or_default(), usize::from(snap.cursor_col));
                return vec![Segment::plain(text, t.text_primary())];
            }
            spans.iter().map(|sp| styled_segment(sp, t)).collect()
        })
        .collect()
}

/// One line of text plus its runs; run lengths are UTF-8 bytes.
fn shaping_input(segments: &[Segment], base: &TextRun) -> (String, Vec<TextRun>) {
    let mut text = String::new();
    let runs = segments
        .iter()
        .filter(|s| !s.text.is_empty())
        .map(|s| {
            text.push_str(&s.text);
            let mut font = base.font.clone();
            if s.bold {
                font.weight = FontWeight::BOLD;
            }
            if s.italic {
                font.style = FontStyle::Italic;
            }
            TextRun {
                len: s.text.len(),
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
}

impl ArvineView {
    pub(super) fn terminal_element(
        &self,
        pid: PaneId,
        snap: Option<&ScreenSnapshot>,
        is_focused: bool,
    ) -> TerminalElement {
        let t = self.theme;
        let rows = snap.map_or_else(Vec::new, |s| {
            screen_rows(s, is_focused, &t, |row, line| {
                self.mouse.row_highlight(pid, row, line, &t)
            })
        });
        TerminalElement { rows }
    }
}

impl Element for TerminalElement {
    /// Shaped rows (`None` when empty) and the row height for text rows.
    type RequestLayoutState = (Vec<Option<ShapedLine>>, Pixels);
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
        let mut width = px(0.);
        let mut height = px(0.);
        let lines: Vec<Option<ShapedLine>> = self
            .rows
            .iter()
            .map(|segments| {
                let (text, runs) = shaping_input(segments, &base);
                if text.is_empty() {
                    height += px(EMPTY_ROW_PX);
                    return None;
                }
                let line = window.text_system().shape_line(
                    SharedString::from(text),
                    font_size,
                    &runs,
                    None,
                );
                width = width.max(line.width());
                height += line_height;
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
        (id, (lines, line_height))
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
        (lines, line_height): &mut Self::RequestLayoutState,
        _: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let mut origin = bounds.origin;
        for line in lines {
            let Some(line) = line else {
                origin = point(origin.x, origin.y + px(EMPTY_ROW_PX));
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
            scrollback_offset: 0,
            alive: true,
        };
        let none = |_: usize, _: &str| None;
        let rows = screen_rows(&snap, true, &t, none);
        assert_eq!(texts(&rows[0]), ["o", "ne"]);
        assert_eq!(texts(&rows[1]), ["t█wo"]);
        assert!(rows[2].is_empty());

        assert_eq!(texts(&screen_rows(&snap, false, &t, none)[1]), ["two"]);
        let marked = screen_rows(&snap, true, &t, |row, _| {
            (row == 1).then(|| vec![Segment::plain("hl".into(), t.text_primary())])
        });
        assert_eq!(texts(&marked[1]), ["hl"]);
        snap.scrollback_offset = 2;
        assert_eq!(texts(&screen_rows(&snap, true, &t, none)[1]), ["two"]);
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
        assert_eq!(text, "λ界x");
        assert_eq!(runs.iter().map(|r| r.len).collect::<Vec<_>>(), [5, 1]);
        assert_eq!(runs[0].font.weight, FontWeight::BOLD);
        assert!(runs[0].underline.is_some() && runs[0].background_color.is_none());
        assert_eq!(runs[1].font.style, FontStyle::Italic);
        assert!(runs[1].background_color.is_some());
    }
}
