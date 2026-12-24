//! A hook gets half a second to take the store, and every other pane waits while it has it. So
//! what a hook reads must not grow with the changes of other files that are still listed.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::fs;
use std::time::Duration;

use arvine_mux::edits::{EditContext, EditStore};

thread_local! {
    static ALLOCATED: Cell<usize> = const { Cell::new(0) };
}

/// Counts the bytes a thread asks for: a measure of what it reads that, unlike time, is the same
/// on every machine.
struct Counting;

// SAFETY: every call goes to the system allocator as it came.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let _ = ALLOCATED.try_with(|sum| sum.set(sum.get() + layout.size()));
        System.alloc(layout)
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        System.dealloc(ptr, layout);
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

fn cost(work: impl FnOnce()) -> usize {
    let before = ALLOCATED.get();
    work();
    ALLOCATED.get() - before
}

type Decide = fn(&EditStore, &str);

/// What the hook before an edit and the one after it cost while `others` changes are listed.
fn hooks(others: usize, decide: Decide) -> [usize; 2] {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    fs::create_dir_all(repo.join(".git")).unwrap();
    let store = EditStore::new(&dir.path().join("home"), Duration::from_secs(20));
    let pane = EditContext {
        agent: "agent".into(),
        workspace: 1,
        pane: 1,
    };
    let edit = |name: &str| {
        let path = repo.join(name);
        fs::write(&path, "old\n").unwrap();
        let mut id = String::new();
        let begin = cost(|| id = store.begin_edit(&pane, &path).unwrap());
        fs::write(&path, "new\n").unwrap();
        let finish = cost(|| drop(store.finish_edit(&pane, &path).unwrap()));
        (id, [begin, finish])
    };
    for n in 0..others {
        decide(&store, &edit(&format!("{n:03}")).0);
    }
    edit("this").1
}

#[test]
fn a_hook_does_not_read_the_changes_of_other_files() {
    let ([few, _], [many, _]) = (hooks(5, |_, _| ()), hooks(50, |_, _| ()));
    assert!(many < few * 4, "{few} bytes with 5 files, {many} with 50");
}

#[test]
fn no_hook_costs_more_for_what_is_listed_in_any_tab() {
    let decisions: [(&str, Decide); 3] = [
        ("pending", |_, _| ()),
        ("accepted", |store, id| store.accept(id, None).unwrap()),
        ("rejected", |store, id| {
            drop(store.reject(id, false).unwrap());
        }),
    ];
    let mut grown = Vec::new();
    for (state, decide) in decisions {
        let (few, many) = (hooks(5, decide), hooks(50, decide));
        for (hook, (few, many)) in ["begin", "finish"].iter().zip(few.into_iter().zip(many)) {
            if many >= few * 4 {
                grown.push((state, hook, few, many));
            }
        }
    }
    assert!(grown.is_empty(), "bytes with 5 and 50 files: {grown:?}");
}
