//! Lineage tree of changed files: repository, worktree, folders, file.

use std::collections::{BTreeMap, HashSet};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileStatus {
    Added,
    Modified,
    Deleted,
    Renamed { from: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeFile<T> {
    pub repo: String,
    pub worktree: String,
    pub path: String,
    pub status: FileStatus,
    pub added: usize,
    pub removed: usize,
    pub item: T,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeKind {
    Repo,
    Worktree,
    Folder,
    /// Index into the input slice.
    File(usize),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeRow {
    pub key: String,
    pub depth: usize,
    pub name: String,
    pub kind: NodeKind,
    pub added: usize,
    pub removed: usize,
    /// A file's own status. A folder has the one all files below it share,
    /// else Modified; a renamed file counts as Modified there.
    pub status: FileStatus,
    pub open: bool,
}

/// Sibling order: folders first, then case-insensitive name, exact name, input index.
type Sibling<'a> = (bool, String, &'a str, usize);

#[derive(Default)]
struct Node<'a> {
    kids: BTreeMap<Sibling<'a>, usize>,
    added: usize,
    removed: usize,
    status: Option<FileStatus>,
}

pub fn tree_rows<T>(files: &[TreeFile<T>], closed: &HashSet<String>) -> Vec<TreeRow> {
    // Nodes live in one list, so a very deep path cannot overflow the stack.
    let mut nodes = vec![Node::default()];
    for (index, file) in files.iter().enumerate() {
        let mut parts: Vec<&str> = file
            .path
            .split(['/', '\\'])
            .filter(|part| !part.is_empty() && *part != ".")
            .collect();
        let name = parts.pop().unwrap_or_default();
        let folders = [file.repo.as_str(), file.worktree.as_str()]
            .into_iter()
            .chain(parts)
            .map(|folder| (false, folder.to_lowercase(), folder, 0));
        let leaf = (true, name.to_lowercase(), name, index);
        let shared = match &file.status {
            FileStatus::Renamed { .. } => FileStatus::Modified,
            status => status.clone(),
        };
        let mut at = 0;
        for sibling in folders.chain([leaf]) {
            let is_file = sibling.0;
            let next = nodes.len();
            let Some(parent) = nodes.get_mut(at) else {
                break;
            };
            at = *parent.kids.entry(sibling).or_insert(next);
            if at == next {
                nodes.push(Node::default());
            }
            if let Some(node) = nodes.get_mut(at) {
                node.added = node.added.saturating_add(file.added);
                node.removed = node.removed.saturating_add(file.removed);
                // A file's node is its own: the input index is part of its key.
                node.status = Some(match node.status.take() {
                    _ if is_file => file.status.clone(),
                    Some(status) if status != shared => FileStatus::Modified,
                    _ => shared.clone(),
                });
            }
        }
    }

    let mut rows: Vec<TreeRow> = Vec::new();
    let mut stack = vec![nodes
        .first()
        .map(|root| root.kids.iter())
        .unwrap_or_default()];
    // Keys of the open rows above the current one.
    let mut keys: Vec<String> = Vec::new();
    // Previous file key without its ordinal, and that ordinal.
    let mut last = (String::new(), 0);
    while let Some(siblings) = stack.last_mut() {
        let Some((&(is_file, _, name, index), &id)) = siblings.next() else {
            stack.pop();
            keys.pop();
            continue;
        };
        let Some(node) = nodes.get(id) else {
            continue;
        };
        let depth = keys.len();
        let parent = keys.last().map_or("", String::as_str);
        // NUL cannot occur in a path, so it keeps keys unambiguous.
        let key = if is_file {
            // Duplicates are adjacent; the ordinal tells them apart.
            let base = format!("{parent}\0f{name}");
            let ordinal = if base == last.0 { last.1 + 1 } else { 0 };
            last = (base, ordinal);
            format!("{}\0{ordinal}", last.0)
        } else {
            format!("{parent}\0d{name}")
        };
        let kind = match depth {
            _ if is_file => NodeKind::File(index),
            0 => NodeKind::Repo,
            1 => NodeKind::Worktree,
            _ => NodeKind::Folder,
        };
        let open = !is_file && !closed.contains(&key);
        rows.push(TreeRow {
            key: key.clone(),
            depth,
            name: name.to_string(),
            kind,
            added: node.added,
            removed: node.removed,
            status: node.status.clone().unwrap_or(FileStatus::Modified),
            open,
        });
        if open {
            stack.push(node.kids.iter());
            keys.push(key);
        }
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(repo: &str, worktree: &str, path: &str, added: usize) -> TreeFile<()> {
        TreeFile {
            repo: repo.into(),
            worktree: worktree.into(),
            path: path.into(),
            status: FileStatus::Modified,
            added,
            removed: added * 2,
            item: (),
        }
    }

    fn files(paths: &[&str]) -> Vec<TreeFile<()>> {
        paths.iter().map(|path| file("r", "w", path, 1)).collect()
    }

    fn all(files: &[TreeFile<()>]) -> Vec<TreeRow> {
        tree_rows(files, &HashSet::new())
    }

    fn outline(rows: &[TreeRow]) -> Vec<String> {
        rows.iter()
            .map(|row| format!("{}{}", "  ".repeat(row.depth), row.name))
            .collect()
    }

    fn unique_keys(rows: &[TreeRow]) -> bool {
        rows.iter()
            .map(|row| &row.key)
            .collect::<HashSet<_>>()
            .len()
            == rows.len()
    }

    #[test]
    fn nested_file_gives_its_full_lineage() {
        let rows = all(&files(&["a/b/c.rs"]));
        assert_eq!(
            outline(&rows),
            ["r", "  w", "    a", "      b", "        c.rs"]
        );
        let kinds: Vec<_> = rows.iter().map(|row| row.kind).collect();
        use NodeKind::*;
        assert_eq!(kinds, [Repo, Worktree, Folder, Folder, File(0)]);
        assert!(rows
            .iter()
            .map(|row| row.open)
            .eq([true, true, true, true, false]));
    }

    #[test]
    fn siblings_sort_folders_first_ignoring_case() {
        let mut input = files(&["b.rs", "A.rs", "a.rs", "z/x", "Y/x"]);
        input.push(file("R", "w", "f", 1));
        input.push(file("q", "w2", "f", 1));
        input.push(file("q", "W1", "f", 1));
        assert_eq!(
            outline(&all(&input)),
            [
                "q", "  W1", "    f", "  w2", "    f", "R", "  w", "    f", "r", "  w", "    Y",
                "      x", "    z", "      x", "    A.rs", "    a.rs", "    b.rs",
            ]
        );
    }

    #[test]
    fn parents_carry_the_sums_of_their_files() {
        let input = [
            file("r", "w", "a/one", 1),
            file("r", "w", "a/two", 2),
            file("r", "v", "three", 4),
        ];
        let sums: Vec<_> = all(&input)
            .iter()
            .map(|row| (row.added, row.removed))
            .collect();
        // r, v, three, w, a, one, two
        let added = [7, 4, 4, 3, 3, 1, 2];
        assert_eq!(sums, added.map(|n| (n, n * 2)));
    }

    #[test]
    fn closed_rows_hide_their_children() {
        let input = files(&["a/b/c", "d"]);
        let open = all(&input);
        let close = |name: &str| {
            let row = open.iter().find(|row| row.name == name);
            let closed = row.map(|row| row.key.clone()).into_iter().collect();
            tree_rows(&input, &closed)
        };
        let folder = close("a");
        assert_eq!(outline(&folder), ["r", "  w", "    a", "    d"]);
        assert!(!folder[2].open);
        assert_eq!((folder[2].added, &folder[2].key), (1, &open[2].key));
        assert_eq!(outline(&close("w")), ["r", "  w"]);
        assert_eq!(outline(&close("r")), ["r"]);
    }

    #[test]
    fn separators_are_interchangeable() {
        let rows = all(&files(&[r".\a//b\.\one", "a/b/two"]));
        assert_eq!(
            outline(&rows),
            ["r", "  w", "    a", "      b", "        one", "        two"]
        );
    }

    #[test]
    fn equal_names_keep_distinct_keys() {
        let input = [
            file("one", "main", "src/x", 1),
            file("two", "main", "src/x", 1),
            // A file replaced by a folder.
            file("one", "main", "lib", 1),
            file("one", "main", "lib/x", 1),
        ];
        let rows = all(&input);
        assert_eq!(rows.iter().filter(|row| row.name == "main").count(), 2);
        assert_eq!(rows.iter().filter(|row| row.name == "lib").count(), 2);
        assert!(unique_keys(&rows));
    }

    #[test]
    fn duplicates_both_appear_in_input_order() {
        let rows = all(&files(&["a", "b", "a"]));
        assert_eq!(rows[2].kind, NodeKind::File(0));
        assert_eq!(rows[3].kind, NodeKind::File(2));
        assert!(unique_keys(&rows));
    }

    #[test]
    fn a_file_key_ignores_other_folders() {
        let input = files(&["d/x", "x"]);
        let rows = all(&input);
        let closed = HashSet::from([rows[2].key.clone()]);
        let collapsed = tree_rows(&input, &closed);
        assert_eq!(collapsed.last(), rows.last());
    }

    #[test]
    fn empty_and_degenerate_input() {
        assert!(all(&[]).is_empty());
        assert_eq!(outline(&all(&files(&[""]))), ["r", "  w", "    "]);
        let deep = "d/".repeat(5_000) + "f";
        assert_eq!(all(&files(&[&deep])).len(), 5_003);
    }

    #[test]
    fn five_thousand_files_in_five_hundred_folders() {
        let input: Vec<_> = (0..5_000)
            .map(|n| file("r", "w", &format!("d{}/f{n}", n % 500), 1))
            .collect();
        let rows = all(&input);
        assert_eq!(rows.len(), 2 + 500 + 5_000);
        assert_eq!(rows[0].added, 5_000);
    }
}
