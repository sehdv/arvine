//! The Edits rail: tabs, the tree of changed files or the archives, and what acts on all of them.

use std::time::{Duration, SystemTime};

use arvine_mux::file_tree::NodeKind;
use gpui::{div, prelude::*, px, AnyElement, Context, SharedString};

use super::edits::{action_button, acts};
use super::tooltips::tip;
use super::{icons, ArvineView};
use crate::edit_review::{Act, Action, EditReview, Tab};
use crate::theme::{Space, Theme};

fn act_icon(act: Act) -> &'static str {
    match act {
        Act::Accept => icons::CHECK,
        Act::Reject => icons::CLOSE,
        Act::Reapply => icons::ARROW_RIGHT,
        Act::Revert => icons::ARROW_LEFT,
    }
}

fn ago(ms: u64) -> String {
    let then = SystemTime::UNIX_EPOCH + Duration::from_millis(ms);
    let minutes = then.elapsed().unwrap_or_default().as_secs() / 60;
    match minutes {
        0 => "Just now".into(),
        1..=59 => format!("{minutes} min ago"),
        60..=1439 => format!("{} h ago", minutes / 60),
        _ => format!("{} d ago", minutes / 1440),
    }
}

pub(super) fn render(state: &EditReview, t: Theme, cx: &mut Context<ArvineView>) -> AnyElement {
    let line = || div().flex().items_center().gap(Space::xs()).px(Space::sm());
    let note = |text: &'static str| div().p(Space::sm()).text_color(t.text_muted()).child(text);
    let tabs = [
        ("Pending", Tab::Pending, state.pending.len()),
        ("Accepted", Tab::Accepted, state.accepted.len()),
        ("Rejected", Tab::Rejected, state.rejected.len()),
        ("History", Tab::History, state.archives.len()),
    ];
    let tabs = tabs.map(|(name, tab, count)| {
        let label = format!("{name} {count}");
        action_button(t, name, label, Action::Tab(tab), cx)
            .when(state.tab == tab, |el| el.bg(t.bg_header()))
    });
    let mut out = div().flex().flex_col().child(line().children(tabs));

    let archives = state.tab == Tab::History && state.archive.is_none();
    if archives {
        for archive in &state.archives {
            let id = &archive.id;
            let open = SharedString::from(format!("edit-archive-{id}"));
            let delete = SharedString::from(format!("edit-archive-del-{id}"));
            let label = format!("{} · {} file(s)", ago(archive.cleared_ms), archive.entries);
            let close = icons::icon(icons::CLOSE, 12., t.icon());
            out = out.child(
                line()
                    .child(
                        action_button(t, open, label, Action::OpenArchive(id.clone()), cx).flex_1(),
                    )
                    .child(
                        action_button(t, delete, close, Action::DeleteArchive(id.clone()), cx)
                            .tooltip(tip(t, "Delete this archive".into())),
                    ),
            );
        }
    } else if state.archive.is_some() {
        let back = action_button(t, "edit-back", "Back", Action::CloseArchive, cx);
        out = out.child(line().child(back).child("view only"));
    }

    let files = state.files();
    for row in state.rows() {
        let indent = Space::sm() + px(11.) * row.depth as f32;
        let file = match row.kind {
            NodeKind::File(index) => files.get(index),
            _ => None,
        };
        let Some(file) = file else {
            let id = SharedString::from(format!("edit-folder-{}", row.key));
            let icon = if row.open {
                icons::FOLDER_OPEN
            } else {
                icons::FOLDER
            };
            out = out.child(
                line()
                    .pl(indent)
                    .child(icons::icon(icon, 12., t.icon()))
                    .child(action_button(
                        t,
                        id,
                        row.name,
                        Action::ToggleFolder(row.key),
                        cx,
                    )),
            );
            continue;
        };
        let id = &file.item.id;
        let select = SharedString::from(format!("edit-file-{id}"));
        let buttons = acts(state.tab).map(|act| {
            let button = SharedString::from(format!("edit-{act:?}-{id}"));
            let icon = icons::icon(act_icon(act), 12., t.icon());
            action_button(t, button, icon, Action::Act(act, id.clone()), cx)
                .tooltip(tip(t, act.label().into()))
        });
        let buttons: Vec<_> = buttons.collect();
        out = out.child(
            line()
                .pl(indent)
                .when(state.selected.as_ref() == Some(id), |el| {
                    el.bg(t.bg_header())
                })
                .child(icons::file_icon(t, &file.path))
                .child(
                    action_button(t, select, row.name, Action::Select(id.clone()), cx)
                        .flex_1()
                        .min_w(px(0.))
                        .overflow_hidden()
                        .whitespace_nowrap(),
                )
                .child(format!("+{} -{}", file.added, file.removed))
                .children(buttons),
        );
    }

    let empty = match state.tab {
        // The status line above the diff says why there may be more than is listed.
        _ if !state.status().is_empty() => None,
        Tab::Pending if files.is_empty() => Some(
            "Nothing to review. Files an agent edits appear here. Changes made by shell commands \
             are not captured.",
        ),
        Tab::Accepted if files.is_empty() => Some("Files you accept appear here."),
        Tab::Rejected if files.is_empty() => {
            Some("Files you reject appear here, so you can re-apply them.")
        }
        Tab::History if archives && state.archives.is_empty() => Some(if state.keep_history {
            "No archives yet. Clearing a session saves one here."
        } else {
            "History is off. Turn it on in View Settings."
        }),
        _ => None,
    };
    let mut all = line().py(Space::sm());
    if state.tab == Tab::History {
        if !state.archives.is_empty() {
            let delete = Action::DeleteAllArchives;
            all = all.child(action_button(t, "edit-del-all", "Delete all", delete, cx));
        }
    } else {
        if !state.pending.is_empty() {
            let label = if state.review_all {
                "Close review all".to_string()
            } else {
                format!("Review all ({})", state.pending.len())
            };
            let toggle = Action::ToggleReviewAll;
            all = all.child(action_button(t, "edit-all", label, toggle, cx));
        }
        if state.pending.len() + state.accepted.len() + state.rejected.len() > 0 {
            let clear = Action::ClearSession;
            all = all.child(action_button(t, "edit-clear", "Clear session", clear, cx));
        }
    }
    out.children(empty.map(note)).child(all).into_any_element()
}
