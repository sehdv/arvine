//! Every row of the changed-files tree carries a status, folders included.

use std::collections::HashSet;

use arvine_mux::file_tree::{tree_rows, FileStatus, NodeKind, TreeFile, TreeRow};
use FileStatus::{Added as A, Deleted as D, Modified as M};

fn renamed(from: &str) -> FileStatus {
    FileStatus::Renamed { from: from.into() }
}

fn files(input: &[(&str, FileStatus)]) -> Vec<TreeFile<()>> {
    input
        .iter()
        .map(|(path, status)| TreeFile {
            repo: "r".into(),
            worktree: "w".into(),
            path: (*path).into(),
            status: status.clone(),
            added: 1,
            removed: 1,
            item: (),
        })
        .collect()
}

fn statuses(rows: &[TreeRow]) -> Vec<(&str, FileStatus)> {
    rows.iter()
        .map(|row| (row.name.as_str(), row.status.clone()))
        .collect()
}

#[test]
fn a_folder_shares_its_files_status_or_is_modified() {
    let r = renamed("x");
    // Input files, then every row in drawing order.
    let cases = [
        (vec![("f", A)], vec![("r", A), ("w", A), ("f", A)]),
        (vec![("f", D)], vec![("r", D), ("w", D), ("f", D)]),
        (
            vec![("a/b/one", A), ("a/two", A)],
            vec![
                ("r", A),
                ("w", A),
                ("a", A),
                ("b", A),
                ("one", A),
                ("two", A),
            ],
        ),
        (
            vec![("a/b/one", D), ("a/two", D)],
            vec![
                ("r", D),
                ("w", D),
                ("a", D),
                ("b", D),
                ("one", D),
                ("two", D),
            ],
        ),
        // A difference deep down reaches every folder above it, not the ones beside it.
        (
            vec![("a/b/new", A), ("a/b/old", D), ("a/c/new", A)],
            vec![
                ("r", M),
                ("w", M),
                ("a", M),
                ("b", M),
                ("new", A),
                ("old", D),
                ("c", A),
                ("new", A),
            ],
        ),
        // Sub folders that differ, each uniform inside.
        (
            vec![("a/x/one", A), ("a/y/two", D)],
            vec![
                ("r", M),
                ("w", M),
                ("a", M),
                ("x", A),
                ("one", A),
                ("y", D),
                ("two", D),
            ],
        ),
        // A differing file stays different however many like ones follow.
        (
            vec![("a", A), ("b", D), ("c", A), ("d", A)],
            vec![("r", M), ("w", M), ("a", A), ("b", D), ("c", A), ("d", A)],
        ),
        // A rename keeps its own status and counts as a change for its folders,
        // also when every file is renamed from the same path.
        (
            vec![("a/one", r.clone())],
            vec![("r", M), ("w", M), ("a", M), ("one", r.clone())],
        ),
        (
            vec![("a/one", r.clone()), ("a/two", r.clone())],
            vec![
                ("r", M),
                ("w", M),
                ("a", M),
                ("one", r.clone()),
                ("two", r.clone()),
            ],
        ),
        (
            vec![("a/new", A), ("a/to", r.clone())],
            vec![("r", M), ("w", M), ("a", M), ("new", A), ("to", r.clone())],
        ),
        // A file replaced by a folder of the same name.
        (
            vec![("lib", D), ("lib/x", A)],
            vec![("r", M), ("w", M), ("lib", A), ("x", A), ("lib", D)],
        ),
    ];
    for (input, want) in cases {
        let rows = tree_rows(&files(&input), &HashSet::new());
        assert_eq!(statuses(&rows), want, "{input:?}");
    }
}

#[test]
fn every_mix_of_statuses_follows_the_rule_on_every_folder_row() {
    let kinds = [A, D, M, renamed("x")];
    let layouts = [
        ["a", "b", "c", "d"],
        ["a/b/c/d", "a/b/e", "a/f", "g"],
        ["a/x", r"a\y", "./b//x", "b/y"],
        ["a", "a", "a/a", "A/a"],
        ["é/ü", "é/ü", "é", ""],
    ];
    let mut cases = 0;
    for paths in layouts {
        for mix in 0..256_usize {
            let input: Vec<_> = (0..4)
                .map(|at| (paths[at], kinds[mix >> (2 * at) & 3].clone()))
                .collect();
            let rows = tree_rows(&files(&input), &HashSet::new());
            for (at, row) in rows.iter().enumerate() {
                let want = match row.kind {
                    NodeKind::File(index) => input[index].1.clone(),
                    _ => {
                        // The files below, a rename counting as a change.
                        let mut below = rows[at + 1..]
                            .iter()
                            .take_while(|under| under.depth > row.depth)
                            .filter_map(|under| match under.kind {
                                NodeKind::File(index) => Some(match &input[index].1 {
                                    FileStatus::Renamed { .. } => M,
                                    status => status.clone(),
                                }),
                                _ => None,
                            });
                        let first = below.next().expect("a folder holds a file");
                        if below.all(|next| next == first) {
                            first
                        } else {
                            M
                        }
                    }
                };
                assert_eq!(row.status, want, "row {at} of {input:?}");
            }
            cases += 1;
        }
    }
    assert_eq!(cases, 5 * 256);
}

#[test]
fn a_closed_folder_keeps_the_status_of_its_hidden_files() {
    let input = files(&[("a/one", A), ("a/two", D), ("b/three", A)]);
    let open = tree_rows(&input, &HashSet::new());
    let closed = open
        .iter()
        .filter(|row| row.name == "a" || row.name == "b")
        .map(|row| row.key.clone())
        .collect();
    let rows = tree_rows(&input, &closed);
    assert_eq!(statuses(&rows), [("r", M), ("w", M), ("a", M), ("b", A)]);
}

#[test]
fn repositories_and_worktrees_fold_only_their_own_files() {
    let mut input = files(&[("f", A), ("f", D), ("f", A)]);
    input[1].worktree = "v".into();
    input[2].repo = "q".into();
    let rows = tree_rows(&input, &HashSet::new());
    assert_eq!(
        statuses(&rows),
        [
            ("q", A),
            ("w", A),
            ("f", A),
            ("r", M),
            ("v", D),
            ("f", D),
            ("w", A),
            ("f", A),
        ]
    );
}
