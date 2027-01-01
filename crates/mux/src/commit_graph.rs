//! Lays out the lines of a commit graph. No git and no I/O.

use std::collections::HashMap;

/// A commit as the graph needs it: its id and the ids of its parents, the first parent first.
pub struct Node<'a> {
    pub id: &'a str,
    pub parents: Vec<&'a str>,
}

/// One row. Lanes count from 0 at the left.
///
/// A linked lane in both halves passes by and takes the line of one of the dot's
/// parents with it. When several lanes wait for a commit, its dot is in the
/// leftmost one and the others end there. A commit that names itself as a parent
/// gets no line for that.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    /// The lane of the commit.
    pub dot: usize,
    /// Lanes with a line from the top edge to the middle, ascending.
    pub above: Vec<usize>,
    /// Lanes with a line from the middle to the bottom edge, ascending.
    pub below: Vec<usize>,
    /// Lanes other than the dot joined to it by a line across, ascending.
    pub linked: Vec<usize>,
}

/// The commit a lane waits for.
#[derive(Clone, Copy, PartialEq)]
enum Wait<'a> {
    Row(usize),
    Unlisted(&'a str),
}

/// The rows of `commits`, which stand newest first.
pub fn layout(commits: &[Node]) -> Vec<Row> {
    // The rows of each id, ascending.
    let mut rows_of: HashMap<&str, Vec<usize>> = HashMap::new();
    for (row, commit) in commits.iter().enumerate() {
        rows_of.entry(commit.id).or_default().push(row);
    }
    let mut lanes: Vec<Option<Wait>> = Vec::new();
    let mut rows = Vec::with_capacity(commits.len());
    for (row, commit) in commits.iter().enumerate() {
        let above = taken(&lanes);
        let mut waiting = above
            .iter()
            .copied()
            .filter(|&lane| lanes[lane] == Some(Wait::Row(row)));
        let dot = waiting.next().unwrap_or_else(|| free_lane(&lanes, &above));
        let mut linked: Vec<usize> = waiting.collect();
        for &lane in &linked {
            lanes[lane] = None;
        }
        set(&mut lanes, dot, None);
        for &parent in commit.parents.iter().filter(|&&p| p != commit.id) {
            let wait = match rows_of.get(parent) {
                Some(found) => match found.get(found.partition_point(|&r| r <= row)) {
                    Some(&below) => Wait::Row(below),
                    // Only above its child: no line to it.
                    None => continue,
                },
                None => Wait::Unlisted(parent),
            };
            if lanes[dot].is_none() {
                // The first parent goes on in the commit's own lane.
                lanes[dot] = Some(wait);
            } else if lanes[dot] == Some(wait) {
                // The first parent again.
            } else if let Some(lane) = lanes.iter().position(|&l| l == Some(wait)) {
                linked.push(lane);
            } else {
                let lane = free_lane(&lanes, &above);
                set(&mut lanes, lane, Some(wait));
                linked.push(lane);
            }
        }
        // Free lanes at the right end are dropped, so that later rows skip them.
        while matches!(lanes.last(), Some(None)) {
            lanes.pop();
        }
        linked.sort_unstable();
        linked.dedup();
        rows.push(Row {
            dot,
            above,
            below: taken(&lanes),
            linked,
        });
    }
    rows
}

/// The lanes that wait for a commit, ascending.
fn taken(lanes: &[Option<Wait>]) -> Vec<usize> {
    (0..lanes.len()).filter(|&l| lanes[l].is_some()).collect()
}

/// The smallest lane that is empty and had no line from above in this row.
fn free_lane(lanes: &[Option<Wait>], above: &[usize]) -> usize {
    let mut lane = 0;
    while matches!(lanes.get(lane), Some(Some(_))) || above.binary_search(&lane).is_ok() {
        lane += 1;
    }
    lane
}

/// Puts `wait` in `lane`, which is at most one past the last.
fn set<'a>(lanes: &mut Vec<Option<Wait<'a>>>, lane: usize, wait: Option<Wait<'a>>) {
    match lanes.get_mut(lane) {
        Some(place) => *place = wait,
        None => lanes.push(wait),
    }
}
