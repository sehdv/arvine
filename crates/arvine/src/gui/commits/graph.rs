//! The commit graph at the left of the rows of the Commits section.

use std::collections::HashMap;

use arvine_mux::commit_graph::{layout, Node, Row};
use arvine_mux::history::{recent_with_parents, Commit};
use gpui::{div, prelude::*, px, relative, AnyElement, Div, Rgba};

use super::{Commits, Job, Line, Loaded, Patch, LIMIT};
use crate::theme::{Space, Theme};

const LANE_PX: f32 = 10.0;
/// What lies right of these is not drawn.
const LANES: usize = 6;
const DOT_PX: f32 = 6.0;

/// The graph's row of each listed commit, by id.
pub type Graph = HashMap<String, Row>;

/// The column beside the shown rows.
pub(super) struct Column<'a> {
    width: f32,
    /// For each shown row, whether it is a commit's, and that commit's graph row.
    rows: Vec<(bool, &'a Row)>,
}

fn graph_of(found: &[(Commit, Vec<String>)]) -> Graph {
    let nodes: Vec<Node> = found
        .iter()
        .map(|(commit, parents)| Node {
            id: &commit.id,
            parents: parents.iter().map(String::as_str).collect(),
        })
        .collect();
    let ids = found.iter().map(|(commit, _)| commit.id.clone());
    ids.zip(layout(&nodes)).collect()
}

impl Job {
    /// Blocking. [`Job::run_and_split`]; the list comes with its graph.
    pub(super) fn run_with_graph(&self) -> (Loaded, Option<Patch>, Graph) {
        let Self::List { cwd, .. } = self else {
            let (loaded, patch) = self.run_and_split();
            return (loaded, patch, Graph::new());
        };
        match recent_with_parents(cwd, LIMIT) {
            Ok(found) => {
                let graph = graph_of(&found);
                let list = found.into_iter().map(|(commit, _)| commit).collect();
                (Loaded::List(Ok(list)), None, graph)
            }
            Err(why) => (Loaded::List(Err(why)), None, Graph::new()),
        }
    }
}

impl Commits {
    /// Keeps the graph of the list `job` loaded, after [`Commits::finish`].
    pub(super) fn keep_graph(&mut self, job: &Job, graph: Graph) {
        if matches!(job, Job::List { epoch, .. } if *epoch == self.epoch) {
            self.graph = graph;
        }
    }

    /// The column for `lines`; none for search hits, a history in one lane, or
    /// a commit the graph does not have.
    pub(super) fn column(&self, lines: &[Line]) -> Option<Column<'_>> {
        if self.shows_hits() {
            return None;
        }
        let (mut current, mut furthest) = (None, 0);
        let mut rows = Vec::with_capacity(lines.len());
        for line in lines {
            let commit = match line {
                Line::Commit(shown) => {
                    let row = self.graph.get(&shown.id)?;
                    let lanes = row.above.iter().chain(&row.below).chain(&row.linked);
                    furthest = lanes.fold(furthest.max(row.dot), |a, &b| a.max(b));
                    current = Some(row);
                    true
                }
                _ => false,
            };
            rows.push((commit, current?));
        }
        let width = (furthest + 1).min(LANES) as f32 * LANE_PX;
        (furthest > 0).then_some(Column { width, rows })
    }
}

impl Column<'_> {
    pub(super) fn width(&self) -> f32 {
        self.width
    }

    /// Shown row `n` with its part of the graph over its left padding.
    pub(super) fn beside(&self, n: usize, element: AnyElement, t: Theme) -> AnyElement {
        let Some(&(commit, row)) = self.rows.get(n) else {
            return element;
        };
        let last = n + 1 == self.rows.len();
        // Muted text is opaque, so lines that overlap do not darken, and it is
        // readable in light and dark, which the border colours hardly are.
        let marks = boxes(commit, row, self.width, last, t.text_muted(), t.icon());
        div()
            .relative()
            .child(element)
            .children(marks)
            .into_any_element()
    }
}

fn centre(lane: usize) -> f32 {
    lane as f32 * LANE_PX + LANE_PX / 2.0
}

/// The boxes of one row, placed against its top left corner. A row that is not
/// the last also covers the gap to the next one.
fn boxes(commit: bool, row: &Row, width: f32, last: bool, line: Rgba, dot: Rgba) -> Vec<Div> {
    // shortcut: the gap of the section's column in overview.rs; change both.
    let below_end = px(if last { 0.0 } else { -Space::XS });
    let middle = relative(0.5);
    let vertical = |lanes: &[usize]| {
        let shown = lanes.iter().filter(|&&lane| lane < LANES);
        shown
            .map(|&lane| {
                let left = px(centre(lane) - 0.5);
                div().absolute().left(left).w(px(1.)).bg(line)
            })
            .collect::<Vec<_>>()
    };
    let below = vertical(&row.below).into_iter();
    if !commit {
        return below.map(|el| el.top(px(0.)).bottom(below_end)).collect();
    }
    let above = vertical(&row.above).into_iter();
    let mut marks: Vec<Div> = above.map(|el| el.top(px(0.)).bottom(middle)).collect();
    marks.extend(below.map(|el| el.top(middle).bottom(below_end)));
    if let (Some(&first), Some(&furthest)) = (row.linked.first(), row.linked.last()) {
        let left = centre(first.min(row.dot)) - 0.5;
        let right = (centre(furthest.max(row.dot)) + 0.5).min(width);
        if left < right {
            let across = div().absolute().left(px(left)).w(px(right - left));
            marks.push(across.top(middle).mt(px(-0.5)).h(px(1.)).bg(line));
        }
    }
    if row.dot < LANES {
        let left = px(centre(row.dot) - DOT_PX / 2.0);
        let mark = div().absolute().left(left).w(px(DOT_PX)).h(px(DOT_PX));
        let mark = mark.top(middle).mt(px(-DOT_PX / 2.0));
        marks.push(mark.rounded_full().bg(dot));
    }
    marks
}

#[cfg(test)]
#[path = "../../../tests/unit/selfcheck_commit_graph_view.rs"]
mod selfcheck;
