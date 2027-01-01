//! The commit graph layout: graphs drawn by hand, and random histories that are
//! read back by walking the drawn lines.

use arvine_mux::commit_graph::{layout, Node, Row};
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// An id and the ids of its parents.
type Commit = (&'static str, &'static [&'static str]);
/// dot, above, below, linked.
type Drawn = (usize, &'static [usize], &'static [usize], &'static [usize]);
/// A name, the commits and their rows.
type Case = (&'static str, &'static [Commit], &'static [Drawn]);

const CASES: &[Case] = &[
    ("empty", &[], &[]),
    (
        "linear",
        &[("c", &["b"]), ("b", &["a"]), ("a", &[])],
        &[
            (0, &[], &[0], &[]),
            (0, &[0], &[0], &[]),
            (0, &[0], &[], &[]),
        ],
    ),
    (
        "one merge",
        &[("m", &["x", "y"]), ("y", &["b"]), ("x", &["b"]), ("b", &[])],
        &[
            (0, &[], &[0, 1], &[1]),
            (1, &[0, 1], &[0, 1], &[]),
            (0, &[0, 1], &[0, 1], &[]),
            (0, &[0, 1], &[], &[1]),
        ],
    ),
    (
        "nested merges",
        &[
            ("m", &["f", "s"]),
            ("s", &["c", "d"]),
            ("c", &["e"]),
            ("d", &["e"]),
            ("f", &["e"]),
            ("e", &[]),
        ],
        &[
            (0, &[], &[0, 1], &[1]),
            (1, &[0, 1], &[0, 1, 2], &[2]),
            (1, &[0, 1, 2], &[0, 1, 2], &[]),
            (2, &[0, 1, 2], &[0, 1, 2], &[]),
            (0, &[0, 1, 2], &[0, 1, 2], &[]),
            (0, &[0, 1, 2], &[], &[1, 2]),
        ],
    ),
    (
        "two children of one parent",
        &[("a", &["p"]), ("b", &["p"]), ("p", &[])],
        &[
            (0, &[], &[0], &[]),
            (1, &[0], &[0, 1], &[]),
            (0, &[0, 1], &[], &[1]),
        ],
    ),
    (
        "a further parent joins a lane that waits for it",
        &[("a", &["p"]), ("m", &["q", "p"]), ("q", &[]), ("p", &[])],
        &[
            (0, &[], &[0], &[]),
            (1, &[0], &[0, 1], &[0]),
            (1, &[0, 1], &[0], &[]),
            (0, &[0], &[], &[]),
        ],
    ),
    (
        "octopus, roots, freed lanes and no moving",
        &[
            ("o", &["a", "b", "c"]),
            ("a", &[]),
            ("h", &[]),
            ("b", &[]),
            ("c", &[]),
        ],
        &[
            (0, &[], &[0, 1, 2], &[1, 2]),
            (0, &[0, 1, 2], &[1, 2], &[]),
            (0, &[1, 2], &[1, 2], &[]),
            (1, &[1, 2], &[2], &[]),
            (2, &[2], &[], &[]),
        ],
    ),
    (
        "a lane that ends in a row is not used again in it",
        &[
            ("a", &["m"]),
            ("b", &["m"]),
            ("m", &["p", "q"]),
            ("p", &[]),
            ("q", &[]),
        ],
        &[
            (0, &[], &[0], &[]),
            (1, &[0], &[0, 1], &[]),
            (0, &[0, 1], &[0, 2], &[1, 2]),
            (0, &[0, 2], &[2], &[]),
            (2, &[2], &[], &[]),
        ],
    ),
    (
        "unlisted parents",
        &[("a", &["x"]), ("b", &["y", "x"]), ("c", &[])],
        &[
            (0, &[], &[0], &[]),
            (1, &[0], &[0, 1], &[0]),
            (2, &[0, 1], &[0, 1], &[]),
        ],
    ),
    (
        "a parent above its child",
        &[("a", &[]), ("b", &["a"])],
        &[(0, &[], &[], &[]), (0, &[], &[], &[])],
    ),
    (
        "its own parent, also with the id again below",
        &[("a", &["a"]), ("a", &[])],
        &[(0, &[], &[], &[]), (0, &[], &[], &[])],
    ),
    (
        "the same parent twice",
        &[("m", &["p", "p"]), ("p", &[])],
        &[(0, &[], &[0], &[]), (0, &[0], &[], &[])],
    ),
];

#[test]
fn draws_small_graphs() {
    for (name, commits, drawn) in CASES {
        let nodes: Vec<Node> = commits
            .iter()
            .map(|&(id, parents)| Node {
                id,
                parents: parents.to_vec(),
            })
            .collect();
        let expected: Vec<Row> = drawn
            .iter()
            .map(|&(dot, above, below, linked)| Row {
                dot,
                above: above.to_vec(),
                below: below.to_vec(),
                linked: linked.to_vec(),
            })
            .collect();
        assert_eq!(layout(&nodes), expected, "{name}");
    }
}

/// Where the line in `lane` below row `from` leads: a row, or the last edge.
fn follow(rows: &[Row], from: usize, lane: usize) -> Option<usize> {
    for (at, row) in rows.iter().enumerate().skip(from + 1) {
        assert!(row.above.contains(&lane), "gap in lane {lane} at {at}");
        let ends = row.linked.contains(&lane) && !row.below.contains(&lane);
        if row.dot == lane || ends {
            return Some(at);
        }
        assert!(row.below.contains(&lane), "lane {lane} stops at {at}");
    }
    None
}

/// The edge lanes of one row, and its unlisted parents.
type Wanted<'a> = (Vec<usize>, Vec<&'a str>);

/// Whether every edge lane can wait for one commit, so that each row's lanes
/// stand for exactly its unlisted parents. Fills from lane `m` of row `k` on.
fn one_commit_per_lane<'a>(
    wanted: &[Wanted<'a>],
    names: &mut HashMap<usize, &'a str>,
    k: usize,
    m: usize,
) -> bool {
    let Some((lanes, parents)) = wanted.get(k) else {
        return true;
    };
    let Some(&lane) = lanes.get(m) else {
        return one_commit_per_lane(wanted, names, k + 1, 0);
    };
    let used: Vec<&str> = lanes[..m].iter().map(|l| names[l]).collect();
    if let Some(&name) = names.get(&lane) {
        return parents.contains(&name)
            && !used.contains(&name)
            && one_commit_per_lane(wanted, names, k, m + 1);
    }
    for &name in parents.iter().filter(|name| !used.contains(name)) {
        names.insert(lane, name);
        if one_commit_per_lane(wanted, names, k, m + 1) {
            return true;
        }
        names.remove(&lane);
    }
    false
}

/// Checks every rule of the meaning on the rows of one history.
fn check(nodes: &[Node], seed: u64) {
    let mut wanted: Vec<Wanted> = Vec::new();
    let rows = layout(nodes);
    assert_eq!(rows.len(), nodes.len(), "seed {seed}");
    let mut edge: &[usize] = &[];
    for (at, (row, node)) in rows.iter().zip(nodes).enumerate() {
        let context = || format!("seed {seed} row {at}: {row:?}");
        for lanes in [&row.above, &row.below, &row.linked] {
            assert!(lanes.windows(2).all(|w| w[0] < w[1]), "{}", context());
        }
        assert_eq!(row.above, edge, "{}", context());
        edge = &row.below;
        assert!(!row.linked.contains(&row.dot), "{}", context());
        for lane in &row.linked {
            let drawn = row.above.contains(lane) || row.below.contains(lane);
            assert!(drawn, "{}", context());
            // Of several lanes for one commit the leftmost has the dot.
            let ends = !row.below.contains(lane);
            assert!(!ends || *lane > row.dot, "{}", context());
        }
        for lane in &row.above {
            let goes_on = *lane == row.dot || row.linked.contains(lane);
            assert!(goes_on || row.below.contains(lane), "{}", context());
        }

        // New lanes take the smallest free places.
        let free = (0..).filter(|lane| !row.above.contains(lane));
        if !row.above.contains(&row.dot) {
            assert_eq!(Some(row.dot), free.clone().next(), "{}", context());
        }
        let opened: Vec<usize> = row
            .below
            .iter()
            .copied()
            .filter(|lane| !row.above.contains(lane) && *lane != row.dot)
            .collect();
        let smallest: Vec<usize> = free
            .filter(|lane| *lane != row.dot)
            .take(opened.len())
            .collect();
        assert_eq!(opened, smallest, "{}", context());

        // The lines from the dot reach the parents, and nothing else.
        let mut listed = Vec::new();
        let mut unlisted: Vec<&str> = Vec::new();
        let mut first = None;
        for parent in node.parents.iter().filter(|&&p| p != node.id) {
            let below = (at + 1..nodes.len()).find(|&r| nodes[r].id == *parent);
            if let Some(r) = below {
                listed.push(r);
            } else if nodes.iter().all(|n| n.id != *parent) {
                unlisted.push(parent);
            } else {
                continue;
            }
            first.get_or_insert(below);
        }
        listed.sort_unstable();
        listed.dedup();
        unlisted.sort_unstable();
        unlisted.dedup();

        let mut reached = Vec::new();
        let mut edges = Vec::new();
        for &lane in &row.below {
            if lane == row.dot || row.linked.contains(&lane) {
                match follow(&rows, at, lane) {
                    Some(r) => reached.push(r),
                    None => edges.push(lane),
                }
            }
        }
        reached.sort_unstable();
        assert_eq!(reached, listed, "{}", context());
        assert_eq!(edges.len(), unlisted.len(), "{}", context());

        wanted.push((edges, unlisted));

        // The first parent stays in the dot's lane unless one waits for it.
        if let Some(Some(parent)) = first {
            let waited = row
                .above
                .iter()
                .filter(|&&l| l != row.dot && row.below.contains(&l))
                .any(|&l| follow(&rows, at, l) == Some(parent));
            if !waited {
                assert!(row.below.contains(&row.dot), "{}", context());
                assert_eq!(follow(&rows, at, row.dot), Some(parent), "{}", context());
            }
        }
    }
    let fits = one_commit_per_lane(&wanted, &mut HashMap::new(), 0, 0);
    assert!(fits, "seed {seed}: a lane waits for two commits: {rows:?}");
}

#[test]
fn random_histories_read_back() {
    for seed in 1..=1000u64 {
        let mut state = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15);
        let mut random = move |below: usize| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state % below as u64) as usize
        };
        // Every third history is damaged: repeated ids and lines upwards.
        let damaged = seed % 3 == 0;
        let count = random(25);
        let ids: Vec<String> = (0..count)
            .map(|i| format!("c{}", if damaged { random(count) } else { i }))
            .collect();
        let parents: Vec<Vec<String>> = (0..count)
            .map(|i| {
                let many = if random(20) == 0 { 20 } else { random(4) };
                (0..many)
                    .map(|_| match random(10) {
                        0 => format!("unlisted{}", random(3)),
                        1 if damaged => ids[i].clone(),
                        2 if damaged => ids[random(count)].clone(),
                        _ if i + 1 < count => ids[i + 1 + random((count - i - 1).min(5))].clone(),
                        _ => "unlisted0".to_string(),
                    })
                    .collect()
            })
            .collect();
        let nodes: Vec<Node> = ids
            .iter()
            .zip(&parents)
            .map(|(id, parents)| Node {
                id,
                parents: parents.iter().map(String::as_str).collect(),
            })
            .collect();
        check(&nodes, seed);
    }
}

#[test]
fn an_octopus_of_twenty_parents() {
    let ids: Vec<String> = (0..20).map(|i| format!("p{i}")).collect();
    let mut nodes = vec![Node {
        id: "o",
        parents: ids.iter().map(String::as_str).collect(),
    }];
    nodes.extend(ids.iter().map(|id| Node {
        id,
        parents: Vec::new(),
    }));
    let rows = layout(&nodes);
    assert_eq!(rows[0].below, (0..20).collect::<Vec<_>>());
    assert_eq!(rows[0].linked, (1..20).collect::<Vec<_>>());
    check(&nodes, 0);
}

#[test]
fn five_thousand_commits_take_under_a_second() {
    // Blocks of a merge, its two sides and their base.
    let ids: Vec<String> = (0..5001).map(|i| format!("c{i}")).collect();
    let nodes: Vec<Node> = (0..5000)
        .map(|i| {
            let parents: &[usize] = match i % 4 {
                0 => &[1, 2],
                1 => &[2],
                _ => &[1],
            };
            Node {
                id: &ids[i],
                parents: parents.iter().map(|step| ids[i + step].as_str()).collect(),
            }
        })
        .collect();
    let start = Instant::now();
    let rows = layout(&nodes);
    let took = start.elapsed();
    assert_eq!(rows.len(), 5000);
    assert!(rows.iter().all(|row| row.below.len() <= 2));
    assert!(took < Duration::from_secs(1), "{took:?}");
}

/// Every list of at most `most` names, repeats included.
fn lists(names: &[&'static str], most: usize) -> Vec<Vec<&'static str>> {
    let mut all = vec![Vec::new()];
    let mut from = 0;
    for _ in 0..most {
        let to = all.len();
        for at in from..to {
            for name in names {
                let mut longer: Vec<&str> = all[at].clone();
                longer.push(name);
                all.push(longer);
            }
        }
        from = to;
    }
    all
}

/// Checks every history of these ids with these parent lists; the count of them.
fn check_all(ids: &[&str], lists: &[Vec<&str>]) -> usize {
    let count = lists.len().pow(ids.len() as u32);
    for number in 0..count {
        let mut rest = number;
        let nodes: Vec<Node> = ids
            .iter()
            .map(|&id| {
                let parents = lists[rest % lists.len()].clone();
                rest /= lists.len();
                Node { id, parents }
            })
            .collect();
        check(&nodes, number as u64);
    }
    count
}

#[test]
fn every_history_of_four_commits_with_two_parents_each() {
    let lists = lists(&["b", "c", "x"], 2);
    assert_eq!(check_all(&["a", "b", "c", "d"], &lists), 28_561);
}

#[test]
fn every_history_of_three_commits_with_three_parents_each() {
    // With and without a repeated id.
    let lists = lists(&["b", "c", "x"], 3);
    for ids in [["a", "b", "c"], ["a", "b", "a"]] {
        assert_eq!(check_all(&ids, &lists), 64_000, "{ids:?}");
    }
}

#[test]
fn odd_ids() {
    let ids = [
        "",
        "a",
        "aa",
        "A",
        "a ",
        "\u{e9}",
        "e\u{301}",
        "\n",
        "\u{1f600}",
    ];
    let nodes: Vec<Node> = ids
        .iter()
        .enumerate()
        .map(|(at, &id)| Node {
            id,
            parents: ids[at + 1..].to_vec(),
        })
        .collect();
    check(&nodes, 0);
    assert_eq!(layout(&nodes)[0].below, (0..8).collect::<Vec<_>>());
}
