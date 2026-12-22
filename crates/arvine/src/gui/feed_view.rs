//! Drawer "Feed" section: tool-use entries (`feed/<pane>/<seq>`) shown in the Barn drawer.

use std::collections::BTreeMap;

use arvine_mux::barn::BarnEntry;
use gpui::{div, prelude::*, px, Context, Div, MouseButton};

use crate::gui::{icons, ArvineView};
use crate::theme::{Radius, Space, Theme};

pub const FEED_PREFIX: &str = "feed/";
pub const MAX_SUMMARY_CHARS: usize = 120;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FeedOutcome {
    Requested,
    Ok,
    Failed,
    Unknown,
}

impl FeedOutcome {
    pub fn icon(self) -> &'static str {
        match self {
            Self::Requested => icons::ELLIPSIS,
            Self::Ok => icons::CHECK,
            Self::Failed => icons::CLOSE,
            Self::Unknown => icons::DOT,
        }
    }

    pub fn color(self, t: Theme) -> gpui::Rgba {
        match self {
            Self::Requested => t.warm_yellow(0xff),
            Self::Ok => t.diff_add(),
            Self::Failed => t.diff_del(),
            Self::Unknown => t.text_muted(),
        }
    }

    fn from_str(s: &str) -> Self {
        match s {
            "requested" => Self::Requested,
            "ok" => Self::Ok,
            "failed" => Self::Failed,
            _ => Self::Unknown,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FeedRow {
    pub pane: u64,
    pub seq: u64,
    pub tool: String,
    pub summary: String,
    pub outcome: FeedOutcome,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    pub pane: u64,
    pub rows: Vec<FeedRow>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chip {
    pub label: String,
    pub pane: Option<u64>,
    pub selected: bool,
}

pub fn is_feed_key(key: &str) -> bool {
    key.starts_with(FEED_PREFIX)
}

pub fn truncate_display(s: &str) -> String {
    if s.chars().count() <= MAX_SUMMARY_CHARS {
        return s.to_string();
    }
    let mut out: String = s.chars().take(MAX_SUMMARY_CHARS).collect();
    out.push('…');
    out
}

fn parse_row(e: &BarnEntry) -> FeedRow {
    let mut parts = e.key[FEED_PREFIX.len()..].splitn(2, '/');
    let pane = parts.next().and_then(|p| p.parse().ok());
    let seq = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    let pane = pane.or(e.author_pane).unwrap_or(0);
    let v: Option<serde_json::Value> = serde_json::from_str(&e.value).ok();
    let tool = v.as_ref().and_then(|v| v.get("tool")?.as_str());
    match tool {
        Some(tool) => {
            let field = |k| v.as_ref().and_then(|v| v.get(k)?.as_str()).unwrap_or("");
            FeedRow {
                pane,
                seq,
                tool: tool.to_string(),
                summary: truncate_display(field("summary")),
                outcome: FeedOutcome::from_str(field("outcome")),
            }
        }
        None => FeedRow {
            pane,
            seq,
            tool: e.key.clone(),
            summary: String::new(),
            outcome: FeedOutcome::Unknown,
        },
    }
}

pub fn parse_feed_entries(entries: &[BarnEntry]) -> Vec<FeedRow> {
    entries
        .iter()
        .filter(|e| is_feed_key(&e.key))
        .map(parse_row)
        .collect()
}

pub fn group_by_pane(rows: &[FeedRow], filter: Option<u64>) -> Vec<Group> {
    let mut map: BTreeMap<u64, Vec<FeedRow>> = BTreeMap::new();
    for r in rows.iter().filter(|r| filter.is_none_or(|p| p == r.pane)) {
        map.entry(r.pane).or_default().push(r.clone());
    }
    map.into_iter()
        .map(|(pane, mut rows)| {
            rows.sort_by_key(|r| std::cmp::Reverse(r.seq));
            Group { pane, rows }
        })
        .collect()
}

pub fn chips(rows: &[FeedRow], filter: Option<u64>) -> Vec<Chip> {
    let mut panes: Vec<u64> = rows.iter().map(|r| r.pane).collect();
    panes.sort_unstable();
    panes.dedup();
    let all = Chip {
        label: "all".to_string(),
        pane: None,
        selected: filter.is_none(),
    };
    std::iter::once(all)
        .chain(panes.into_iter().map(|p| Chip {
            label: format!("pane {p}"),
            pane: Some(p),
            selected: filter == Some(p),
        }))
        .collect()
}

/// Clicking the selected chip, or `all`, clears the filter.
pub fn toggle_filter(current: Option<u64>, clicked: Option<u64>) -> Option<u64> {
    if current == clicked {
        None
    } else {
        clicked
    }
}

/// The drawer's "Feed" section; `None` when there is nothing to show.
/// A long (MCP) tool name ellipsizes here so the row's summary keeps its width.
fn tool_chip(t: Theme, tool: String) -> Div {
    div()
        .max_w(px(110.))
        .truncate()
        .px(px(4.))
        .rounded(Radius::sm())
        .bg(t.bg_base())
        .text_color(t.warm_orange(0xff))
        .child(tool)
}

pub(super) fn render_feed_section(
    t: Theme,
    rows: &[FeedRow],
    filter: Option<u64>,
    cx: &mut Context<ArvineView>,
) -> Option<gpui::AnyElement> {
    if rows.is_empty() {
        return None;
    }
    let chip_row = chips(rows, filter).into_iter().enumerate().map(|(i, c)| {
        let target = c.pane;
        div()
            .id(("feed-chip", i))
            .px(Space::sm())
            .py(px(3.))
            .rounded(Radius::sm())
            .bg(if c.selected {
                t.bg_card_active()
            } else {
                t.bg_card()
            })
            .border_1()
            .border_color(if c.selected {
                t.border_focus()
            } else {
                t.border()
            })
            .text_color(if c.selected {
                t.text_primary()
            } else {
                t.text_muted()
            })
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    this.feed_filter = toggle_filter(this.feed_filter, target);
                    cx.notify();
                }),
            )
            .child(c.label)
    });
    let groups = group_by_pane(rows, filter).into_iter().map(|g| {
        let count = g.rows.len();
        div()
            .p(Space::sm())
            .rounded(Radius::md())
            .bg(t.bg_card())
            .border_1()
            .border_color(t.border())
            .flex()
            .flex_col()
            .gap(Space::xs())
            .child(
                div()
                    .pb(px(2.))
                    .border_b_1()
                    .border_color(t.border())
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(t.text_primary())
                            .child(format!("Pane {}", g.pane)),
                    )
                    .child(
                        div()
                            .px(px(5.))
                            .py(px(1.))
                            .rounded(Radius::pill())
                            .bg(t.bg_base())
                            .border_1()
                            .border_color(t.border())
                            .text_size(px(10.))
                            .text_color(t.text_muted())
                            .child(format!("{count}")),
                    ),
            )
            .children(g.rows.into_iter().map(|r| {
                div()
                    .flex()
                    .flex_row()
                    .items_start()
                    .gap(Space::xs())
                    .font_family("Consolas")
                    .child(icons::icon(r.outcome.icon(), 12., r.outcome.color(t)))
                    .child(tool_chip(t, r.tool))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .overflow_hidden()
                            .text_color(t.text_secondary())
                            .child(r.summary),
                    )
            }))
    });
    Some(
        div()
            .flex()
            .flex_col()
            .gap(Space::sm())
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(10.))
                            .text_color(t.text_muted())
                            .child(format!("TOOL FEED ({})", rows.len())),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .gap(Space::xs())
                    .children(chip_row),
            )
            .children(groups)
            .into_any_element(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(key: &str, value: &str) -> BarnEntry {
        BarnEntry {
            key: key.to_string(),
            value: value.to_string(),
            author_pane: None,
            revision: 1,
            order_seq: 0,
        }
    }

    fn ev(key: &str, tool: &str, outcome: &str) -> BarnEntry {
        let v = format!(r#"{{"tool":"{tool}","summary":"s","outcome":"{outcome}","at_ms":1}}"#);
        entry(key, &v)
    }

    #[test]
    fn long_tool_names_are_capped_and_ellipsized() {
        let t = Theme::from_frosted(false);
        let mut chip = tool_chip(t, "mcp__server__a_very_long_tool_name".into());
        let style = chip.style();
        assert_eq!(style.max_size.width, Some(px(110.).into()));
        assert!(style.text.text_overflow.is_some());
    }

    #[test]
    fn non_feed_keys_are_ignored() {
        let rows = parse_feed_entries(&[entry("note", "hi"), entry("feedback/1/2", "x")]);
        assert!(rows.is_empty());
        assert!(is_feed_key("feed/1/0000000001"));
        assert!(!is_feed_key("feedback"));
    }

    #[test]
    fn parses_fields_and_outcomes() {
        let rows = parse_feed_entries(&[
            ev("feed/2/0000000003", "Bash", "failed"),
            ev("feed/2/0000000004", "Edit", "requested"),
            ev("feed/2/0000000005", "Read", "ok"),
            ev("feed/2/0000000006", "X", "weird"),
        ]);
        assert_eq!(rows[0].pane, 2);
        assert_eq!(rows[0].seq, 3);
        assert_eq!(rows[0].tool, "Bash");
        assert_eq!(rows[0].summary, "s");
        let o: Vec<_> = rows.iter().map(|r| r.outcome).collect();
        assert_eq!(
            o,
            [
                FeedOutcome::Failed,
                FeedOutcome::Requested,
                FeedOutcome::Ok,
                FeedOutcome::Unknown
            ]
        );
        let g: Vec<_> = o.iter().map(|o| o.icon()).collect();
        assert_eq!(g, [icons::CLOSE, icons::ELLIPSIS, icons::CHECK, icons::DOT]);
    }

    #[test]
    fn groups_by_pane_ascending_and_newest_first() {
        let rows = parse_feed_entries(&[
            ev("feed/3/0000000001", "a", "ok"),
            ev("feed/1/0000000009", "b", "ok"),
            ev("feed/1/0000000010", "c", "ok"),
            ev("feed/1/0000000002", "d", "ok"),
        ]);
        let g = group_by_pane(&rows, None);
        assert_eq!(g.iter().map(|g| g.pane).collect::<Vec<_>>(), [1, 3]);
        let seqs: Vec<_> = g[0].rows.iter().map(|r| r.seq).collect();
        assert_eq!(seqs, [10, 9, 2]);
    }

    #[test]
    fn filter_keeps_one_pane() {
        let rows = parse_feed_entries(&[
            ev("feed/1/0000000001", "a", "ok"),
            ev("feed/3/0000000001", "b", "ok"),
        ]);
        let g = group_by_pane(&rows, Some(3));
        assert_eq!(g.len(), 1);
        assert_eq!(g[0].pane, 3);
        assert!(group_by_pane(&rows, Some(9)).is_empty());
    }

    #[test]
    fn empty_feed_is_empty() {
        assert!(group_by_pane(&[], None).is_empty());
        let c = chips(&[], None);
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].label, "all");
        assert!(c[0].selected);
    }

    #[test]
    fn chips_list_all_then_panes_and_mark_selection() {
        let rows = parse_feed_entries(&[
            ev("feed/2/0000000001", "a", "ok"),
            ev("feed/1/0000000001", "b", "ok"),
            ev("feed/2/0000000002", "c", "ok"),
        ]);
        let c = chips(&rows, Some(2));
        let labels: Vec<_> = c.iter().map(|c| c.label.as_str()).collect();
        assert_eq!(labels, ["all", "pane 1", "pane 2"]);
        let sel: Vec<_> = c.iter().map(|c| c.selected).collect();
        assert_eq!(sel, [false, false, true]);
        assert_eq!(c[2].pane, Some(2));
    }

    #[test]
    fn toggle_selects_and_clears() {
        assert_eq!(toggle_filter(None, Some(2)), Some(2));
        assert_eq!(toggle_filter(Some(1), Some(2)), Some(2));
        assert_eq!(toggle_filter(Some(2), Some(2)), None);
        assert_eq!(toggle_filter(Some(2), None), None);
    }

    #[test]
    fn malformed_value_still_shows_raw_key() {
        for bad in ["not json", "", "[1]", "{\"tool\":5}", "null"] {
            let rows = parse_feed_entries(&[entry("feed/4/0000000007", bad)]);
            assert_eq!(rows.len(), 1, "{bad:?}");
            assert_eq!(rows[0].tool, "feed/4/0000000007");
            assert_eq!(rows[0].pane, 4);
            assert_eq!(rows[0].outcome, FeedOutcome::Unknown);
        }
    }

    #[test]
    fn odd_keys_do_not_panic() {
        let rows = parse_feed_entries(&[entry("feed/", "x"), entry("feed/x/y/z", "{}")]);
        assert_eq!(rows.len(), 2);
    }

    #[test]
    fn long_summaries_are_truncated_on_char_boundaries() {
        let long = "é".repeat(500);
        let t = truncate_display(&long);
        assert_eq!(t.chars().count(), MAX_SUMMARY_CHARS + 1);
        assert!(t.ends_with('…'));
        assert_eq!(truncate_display("short"), "short");
        let v = format!(r#"{{"tool":"t","summary":"{long}","outcome":"ok","at_ms":1}}"#);
        let rows = parse_feed_entries(&[entry("feed/1/0000000001", &v)]);
        assert_eq!(rows[0].summary.chars().count(), MAX_SUMMARY_CHARS + 1);
    }

    #[test]
    fn outcome_colors_distinguish_ok_failed_and_requested() {
        let t = Theme::from_frosted(false);
        assert_eq!(FeedOutcome::Ok.color(t), t.diff_add());
        assert_eq!(FeedOutcome::Failed.color(t), t.diff_del());
        assert_eq!(FeedOutcome::Requested.color(t), t.warm_yellow(0xff));
        assert_eq!(FeedOutcome::Unknown.color(t), t.text_muted());
    }
}
