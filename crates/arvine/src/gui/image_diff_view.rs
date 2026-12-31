//! The picture of a changed image file, before and after, under the diff in the Git diff panel.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use arvine_mux::git::repo_toplevel;
use arvine_mux::workspace::Workspace;
use gpui::{
    canvas, div, fill, img, point, prelude::*, px, relative, size, Bounds, Context, Div,
    ImageFrame, ObjectFit, Pixels, RenderImage, Stateful, StyledImage, Window,
};
use image::RgbaImage;

use super::diff_view::{parse_unified_diff, DiffTab, FileDiffSection};
use super::overview::{overview_panel_width, overview_visible, OverviewPage};
use super::ArvineView;
use crate::image_diff::{self, is_image, ImageDiff, Picture, Side};
use crate::theme::{Radius, Space, Theme};

const ROW_FROM: f32 = 420.0;
const MAX_HEIGHT: f32 = 320.0;
const CHECK: f32 = 8.0;
const UNREAD: &str = "The file could not be read.";

/// What a load is for. The section's text changes whenever the picture does.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Key {
    cwd: PathBuf,
    path: String,
    text: String,
}

impl Key {
    fn same_file(&self, other: &Key) -> bool {
        self.cwd == other.cwd && self.path == other.path
    }
}

enum Shown {
    Absent,
    Picture {
        image: Arc<RenderImage>,
        width: u32,
        height: u32,
        bytes: u64,
    },
    Unreadable(String),
}

struct Pair {
    before: Shown,
    after: Shown,
}

impl Pair {
    /// Neither side exists: there is nothing to show.
    fn is_empty(&self) -> bool {
        matches!((&self.before, &self.after), (Shown::Absent, Shown::Absent))
    }

    /// What has to be taken out of graphics memory when the pair goes.
    fn images(&self) -> Vec<Arc<RenderImage>> {
        [&self.before, &self.after]
            .into_iter()
            .filter_map(|side| match side {
                Shown::Picture { image, .. } => Some(image.clone()),
                _ => None,
            })
            .collect()
    }
}

/// One for the window: what is wanted, the one load that runs and the pair that is loaded.
#[derive(Default)]
pub(super) struct ImageDiffs {
    wanted: Option<Key>,
    loading: Option<Key>,
    shown: Option<(Key, Pair)>,
}

impl ImageDiffs {
    /// Notes what is wanted now. Returns the pictures to drop and the load to start.
    fn want(&mut self, wanted: Option<Key>) -> (Vec<Arc<RenderImage>>, Option<Key>) {
        self.wanted = wanted;
        let stale = self
            .shown
            .as_ref()
            .is_some_and(|(shown, _)| !self.wanted.as_ref().is_some_and(|w| w.same_file(shown)));
        let dropped = if stale {
            self.take_images()
        } else {
            Vec::new()
        };
        let loaded = self.shown.as_ref().map(|(key, _)| key);
        let start = match &self.wanted {
            Some(wanted) if self.loading.is_none() && loaded != Some(wanted) => Some(wanted),
            _ => None,
        }
        .cloned();
        if start.is_some() {
            self.loading.clone_from(&start);
        }
        (dropped, start)
    }

    /// Takes in an ended load. Returns the pictures of the pair it replaces.
    fn finish(&mut self, key: &Key, diff: ImageDiff) -> Vec<Arc<RenderImage>> {
        self.loading = None;
        if after_load(key, self.wanted.as_ref()) != Next::Use {
            return Vec::new();
        }
        let pair = Pair {
            before: shown_side(diff.before),
            after: shown_side(diff.after),
        };
        let dropped = self.take_images();
        self.shown = Some((key.clone(), pair));
        dropped
    }

    /// The strip under the diff: the file's name and its pictures. With nothing to show there
    /// is no strip, and the panel is as it is without pictures.
    pub(super) fn strip(&self, t: Theme) -> Option<Stateful<Div>> {
        let wanted = self.wanted.as_ref()?;
        let loaded = self.shown.as_ref().filter(|(key, _)| key.same_file(wanted));
        let pictures = match loaded {
            None => muted(t, "Loading picture…").py(Space::sm()),
            Some((_, pair)) if pair.is_empty() => return None,
            Some((_, pair)) => {
                let card = card_width();
                let column = side_width(card);
                sides_box(side_by_side(card))
                    .child(side_box(t, &pair.before, false, column))
                    .child(side_box(t, &pair.after, true, column))
            }
        };
        let name = wanted.path.rsplit('/').next().unwrap_or_default();
        let title = div()
            .flex_shrink_0()
            .pt(Space::sm())
            .truncate()
            .font_family("Consolas")
            .text_color(t.text_primary())
            .child(name.to_string());
        Some(strip_box(t).child(title).child(pictures))
    }

    fn take_images(&mut self) -> Vec<Arc<RenderImage>> {
        self.shown
            .take()
            .map(|(_, pair)| pair.images())
            .unwrap_or_default()
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Next {
    Use,
    Discard,
    /// Another key is wanted; the next render starts its load.
    Again,
}

fn after_load(loaded: &Key, wanted: Option<&Key>) -> Next {
    match wanted {
        Some(wanted) if wanted == loaded => Next::Use,
        Some(_) => Next::Again,
        None => Next::Discard,
    }
}

fn wanted_key(
    panel_shown: bool,
    cwd: &Path,
    selected: Option<&str>,
    sections: &[FileDiffSection],
) -> Option<Key> {
    let path = selected.filter(|path| panel_shown && is_image(path))?;
    // A file that changed its kind, a link into a file, has two sections.
    let lines: Vec<&str> = sections
        .iter()
        .filter(|s| s.path == path)
        .flat_map(|s| &s.lines)
        .map(|l| l.text.as_str())
        .collect();
    if lines.is_empty() {
        return None;
    }
    // shortcut: a renamed or copied picture has no "before" under its new name, so it gets no
    // pictures; pass the old path to the load to show them.
    let moved = |l: &&str| l.starts_with("rename from ") || l.starts_with("copy from ");
    if lines.iter().any(moved) {
        return None;
    }
    Some(Key {
        cwd: cwd.to_path_buf(),
        path: path.to_string(),
        text: lines.join("\n"),
    })
}

/// A panic in a load ends it like any other failure, so the next one can start.
fn guarded(load: impl FnOnce() -> ImageDiff) -> ImageDiff {
    catch_unwind(AssertUnwindSafe(load)).unwrap_or_else(|_| ImageDiff {
        before: Side::Unreadable(UNREAD.to_string()),
        after: Side::Unreadable(UNREAD.to_string()),
    })
}

fn bgra(image: &RgbaImage) -> Vec<u8> {
    let mut bytes = image.as_raw().clone();
    for pixel in bytes.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    bytes
}

fn shown_side(side: Side) -> Shown {
    match side {
        Side::Absent => Shown::Absent,
        Side::Unreadable(why) => Shown::Unreadable(why),
        Side::Picture(Picture {
            width,
            height,
            bytes,
            shown,
        }) => {
            let (w, h) = shown.dimensions();
            match ImageFrame::from_bgra(w, h, bgra(&shown), Duration::ZERO) {
                Ok(frame) => Shown::Picture {
                    image: Arc::new(RenderImage::from_frames([frame])),
                    width,
                    height,
                    bytes,
                },
                Err(_) => Shown::Unreadable(UNREAD.to_string()),
            }
        }
    }
}

fn size_text(bytes: u64) -> String {
    let kilobytes = (bytes + 512) / 1024;
    if bytes < 1024 {
        format!("{bytes} B")
    } else if kilobytes < 1024 {
        format!("{kilobytes} KB")
    } else {
        format!("{:.1} MB", bytes as f64 / 1_048_576.0)
    }
}

fn caption(width: u32, height: u32, bytes: u64) -> String {
    format!("{width} × {height} · {}", size_text(bytes))
}

fn absent_text(after: bool) -> &'static str {
    if after {
        "Deleted"
    } else {
        "Not in the last commit"
    }
}

/// The width for the pictures: the panel less its borders and the strip's padding, and a
/// little to spare.
fn card_width() -> f32 {
    overview_panel_width(OverviewPage::Diff) - 4.0 - 2.0 * f32::from(Space::md())
}

fn side_by_side(card: f32) -> bool {
    card >= ROW_FROM
}

/// The width one picture may take.
fn side_width(card: f32) -> f32 {
    let inside = card - 2.0 * f32::from(Space::sm());
    let width = if side_by_side(card) {
        (inside - f32::from(Space::sm())) / 2.0
    } else {
        inside
    };
    width.max(1.0)
}

/// The size a picture is drawn at: whole, never enlarged and at least one pixel each way.
fn fitted(width: u32, height: u32, column: f32) -> (f32, f32) {
    let (width, height) = (width as f32, height as f32);
    let scale = (column / width).min(MAX_HEIGHT / height).min(1.0);
    // The bounds again: the division can come back a hair above them.
    let drawn = |side: f32, limit: f32| (side * scale).min(limit).max(1.0);
    (drawn(width, column), drawn(height, MAX_HEIGHT))
}

fn sides_box(row: bool) -> Div {
    let sides = div().flex().flex_shrink_0().p(Space::sm()).gap(Space::sm());
    if row {
        sides.flex_row().items_start()
    } else {
        sides.flex_col()
    }
}

/// At most half the panel; a taller pair scrolls here and not with the diff above.
fn strip_box(t: Theme) -> Stateful<Div> {
    div()
        .id("image-diff-strip")
        .flex()
        .flex_col()
        .flex_shrink_0()
        .max_h(relative(0.5))
        .overflow_y_scroll()
        .px(Space::md())
        .border_t_1()
        .border_color(t.border())
}

fn ground_box(t: Theme, width: f32, height: f32) -> Div {
    div()
        .relative()
        .flex_shrink_0()
        .w(px(width))
        .h(px(height))
        .bg(t.bg_card())
}

/// Every second square of the ground, so that transparency shows.
fn checks(t: Theme) -> impl IntoElement {
    let paint = move |bounds: Bounds<Pixels>, (), window: &mut Window, _: &mut gpui::App| {
        let (width, height) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
        let mut row = 0;
        while (row as f32) * CHECK < height {
            let top = row as f32 * CHECK;
            let mut left = (row % 2) as f32 * CHECK;
            while left < width {
                let square = Bounds::new(
                    bounds.origin + point(px(left), px(top)),
                    size(px(CHECK.min(width - left)), px(CHECK.min(height - top))),
                );
                window.paint_quad(fill(square, t.bg_card_active()));
                left += 2.0 * CHECK;
            }
            row += 1;
        }
    };
    canvas(|_, _, _| (), paint).absolute().size_full()
}

fn muted(t: Theme, text: impl IntoElement) -> Div {
    div().flex_shrink_0().text_color(t.text_muted()).child(text)
}

fn side_box(t: Theme, side: &Shown, after: bool, column: f32) -> Div {
    let title = if after { "After" } else { "Before" };
    let boxed = div()
        .flex()
        .flex_col()
        .flex_shrink_0()
        .w(px(column))
        .gap(Space::xs())
        .child(muted(t, title));
    match side {
        Shown::Absent => boxed.child(muted(t, absent_text(after))),
        Shown::Unreadable(why) => boxed.child(muted(t, why.clone())),
        Shown::Picture {
            image,
            width,
            height,
            bytes,
        } => {
            let (w, h) = fitted(*width, *height, column);
            let picture = img(image.clone())
                .w(px(w))
                .h(px(h))
                .object_fit(ObjectFit::Fill);
            boxed
                .child(
                    ground_box(t, w, h)
                        .rounded(Radius::sm())
                        .overflow_hidden()
                        .child(checks(t))
                        .child(picture),
                )
                .child(muted(t, caption(*width, *height, *bytes)))
        }
    }
}

impl ArvineView {
    /// Called from render: starts the load of the selected picture and drops a stale pair.
    pub(super) fn sync_image_diff(
        &mut self,
        ws: Option<&Workspace>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let panel_shown = overview_visible(self.overview_mode, self.overview_hover)
            && self.overview_page == OverviewPage::Diff
            && self.diff_tab == DiffTab::Changes;
        let selected = self
            .selected_diff_file
            .as_deref()
            .filter(|path| panel_shown && is_image(path));
        // Nothing is parsed unless an image is selected.
        // shortcut: the diff is parsed here and again by the panel; share one parse if a
        // large diff makes renders slow while a picture is shown.
        let wanted = ws.zip(selected).and_then(|(ws, path)| {
            let sections = parse_unified_diff(&ws.git.as_ref()?.unified_diff);
            wanted_key(panel_shown, &ws.cwd, Some(path), &sections)
        });
        let (dropped, start) = self.image_diffs.want(wanted);
        for image in dropped {
            cx.drop_image(image, Some(&mut *window));
        }
        let Some(key) = start else {
            return;
        };
        let (cwd, path) = (key.cwd.clone(), key.path.clone());
        let task = cx.background_executor().spawn(async move {
            guarded(|| {
                let root = repo_toplevel(&cwd).unwrap_or(cwd);
                image_diff::load(&root, &path)
            })
        });
        cx.spawn(async move |view, cx| {
            let diff = task.await;
            let _ = view.update(cx, |this, cx| {
                for image in this.image_diffs.finish(&key, diff) {
                    cx.drop_image(image, None);
                }
                cx.notify();
            });
        })
        .detach();
    }
}

#[cfg(test)]
#[path = "../../tests/unit/selfcheck_image_diff_view.rs"]
mod selfcheck;

#[cfg(test)]
#[path = "../../tests/unit/selfcheck_image_strip.rs"]
mod strip_selfcheck;
