//! The right-click menu of a file row in the Edits rail. Paths are untrusted: files are only shown
//! as text or in the file manager, never executed, and nothing that could act as a key is typed.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use arvine_mux::pane_io::PaneIo;
use arvine_mux::workspace::PaneId;
use gpui::{
    anchored, deferred, div, point, prelude::*, px, AnyElement, ClipboardItem, Context,
    KeyDownEvent, MouseButton, Pixels, Point, Size, Window,
};

use super::Edits;
use crate::gui::pane_io::GuiPaneIo;
use crate::gui::ArvineView;
use crate::opener::{
    has_editor, on_disk, open_text, resolve_repo_file, reveal, shell_path, show_folder, text_file,
};
use crate::theme::{Radius, Space};
use crate::window_controls::Os;

const MENU_W: f32 = 180.;
const ITEM_H: f32 = 24.;
/// At most four items, the divider with its margins, padding and border.
const MENU_H: f32 = 4. * ITEM_H + 9. + 8. + 2.;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Item {
    Open,
    Reveal,
    CopyPath,
    Chat,
}

pub(super) struct FileMenu {
    id: String,
    path: PathBuf,
    at: Point<Pixels>,
    items: Vec<(Item, bool)>,
}

impl Edits {
    /// Closes the menu when its entry is no longer in the shown list.
    pub(super) fn drop_gone_menu(&mut self) {
        let files = self.review.files();
        self.menu
            .take_if(|menu| !files.iter().any(|f| f.item.id == menu.id));
    }
}

/// The nearest folder of a deleted file that is still there, at most up to `root`.
fn folder_left(root: &Path, path: &Path) -> Option<PathBuf> {
    if path.symlink_metadata().is_ok() {
        return None; // not deleted: refused by `on_disk`
    }
    let folders = path.strip_prefix(root).ok()?.ancestors().skip(1);
    folders
        .filter_map(|dir| resolve_repo_file(root, Path::new(".").join(dir).to_str()?))
        .find(|dir| dir.is_dir())
}

/// What to type for a path: quoted if it needs to be, with a space after it. None if a character
/// would act as a key, or if no quote is left to put around it.
fn chat_text(path: &Path) -> Option<String> {
    let path = shell_path(path);
    let text = path.to_str()?;
    if text.chars().any(char::is_control) {
        return None;
    }
    let quotes = ['"', '\''];
    if !text.contains(|c: char| c.is_whitespace() || quotes.contains(&c)) {
        return Some(format!("{text} "));
    }
    let quote = quotes.into_iter().find(|q| !text.contains(*q))?;
    Some(format!("{quote}{text}{quote} "))
}

/// The items in order, and whether each can be used.
fn items(root: &Path, path: &Path, pane: bool, os: Os) -> Vec<(Item, bool)> {
    let shown = on_disk(root, path).is_ok() || folder_left(root, path).is_some();
    let mut items = vec![
        (Item::Reveal, shown),
        (Item::CopyPath, true),
        (Item::Chat, pane && chat_text(path).is_some()),
    ];
    // Without an editor, opening is the same as revealing.
    if has_editor(os) {
        items.insert(0, (Item::Open, text_file(root, path).is_ok()));
    }
    items
}

/// What the button that opens a file does.
pub(in crate::gui) fn open_label(os: Os) -> &'static str {
    match has_editor(os) {
        true => label(Item::Open, os),
        false => label(Item::Reveal, os),
    }
}

fn label(item: Item, os: Os) -> &'static str {
    match (item, os) {
        (Item::Open, _) => "Open File",
        (Item::Reveal, Os::Windows) => "Reveal in Explorer",
        (Item::Reveal, Os::MacOs) => "Reveal in Finder",
        (Item::Reveal, Os::Linux) => "Show in file manager",
        (Item::CopyPath, _) => "Copy Path",
        (Item::Chat, _) => "Add to agent chat",
    }
}

/// Moves the menu's corner so that all of it is inside the window.
fn inside(at: Point<Pixels>, window: Size<Pixels>) -> Point<Pixels> {
    let max = |window: Pixels, menu: f32| (window - px(menu)).max(px(0.));
    point(
        at.x.min(max(window.width, MENU_W)),
        at.y.min(max(window.height, MENU_H)),
    )
}

impl ArvineView {
    /// The active pane, if its program still runs.
    fn chat_pane(&self) -> Option<PaneId> {
        let pane = {
            let mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
            mgr.workspace(mgr.active_workspace_id()?)?.active_pane
        };
        let ptys = self.ptys.lock().unwrap_or_else(|e| e.into_inner());
        ptys.get(&pane)?.exit_code().is_none().then_some(pane)
    }

    pub(in crate::gui) fn open_file_menu(
        &mut self,
        id: &str,
        at: Point<Pixels>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let pane = self.chat_pane().is_some();
        let edits = &mut self.wiring.edits;
        let file = edits.review.files().iter().find(|f| f.item.id == id);
        edits.menu = file.map(|file| FileMenu {
            id: id.into(),
            path: file.item.path.clone(),
            at: inside(at, window.viewport_size()),
            items: items(&file.item.root, &file.item.path, pane, Os::current()),
        });
        cx.notify();
    }

    /// Any key closes the menu; true for Escape, which then does nothing else.
    pub(super) fn key_closes_file_menu(
        &mut self,
        event: &KeyDownEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.wiring.edits.menu.take().is_none() {
            return false;
        }
        cx.notify();
        event.keystroke.key.eq_ignore_ascii_case("escape")
    }

    pub(in crate::gui) fn open_file(&mut self, root: &Path, path: &Path, cx: &mut Context<Self>) {
        let result = open_text(cx, root, path);
        self.say_file(path, result, cx);
    }

    /// Shows why an action on a file failed; one that worked clears the last message.
    fn say_file(&mut self, path: &Path, result: Result<(), &str>, cx: &mut Context<Self>) {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let said = result.err().map(|why| format!("{name}: {why}"));
        self.wiring.edits.review.say(said.unwrap_or_default());
        cx.notify();
    }

    fn run_file_item(&mut self, item: Item, cx: &mut Context<Self>) {
        cx.notify();
        let Some(menu) = self.wiring.edits.menu.take() else {
            return;
        };
        let path = &menu.path;
        let files = self.wiring.edits.review.files();
        let Some(file) = files.iter().find(|f| f.item.id == menu.id) else {
            return;
        };
        let root = &file.item.root;
        let result = match item {
            Item::Open => open_text(cx, root, path),
            Item::Reveal => match folder_left(root, path) {
                Some(folder) => {
                    show_folder(cx, &folder);
                    Ok(())
                }
                None => reveal(cx, root, path),
            },
            Item::CopyPath => {
                let text = shell_path(path).to_string_lossy().into_owned();
                cx.write_to_clipboard(ClipboardItem::new_string(text));
                Ok(())
            }
            Item::Chat => match (self.chat_pane(), chat_text(path)) {
                (Some(pane), Some(text)) => {
                    let io = GuiPaneIo {
                        ptys: Arc::clone(&self.ptys),
                        failures: Arc::clone(&self.spawn_failures),
                    };
                    let sent = io.send(pane, &text, false);
                    sent.map_err(|_| "it could not be added to the agent chat")
                }
                (None, _) => Err("the agent's pane has ended"),
                (_, None) => Err("its path cannot be typed into a chat"),
            },
        };
        self.say_file(path, result, cx);
    }

    pub(in crate::gui) fn render_file_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let menu = self.wiring.edits.menu.as_ref()?;
        let t = self.theme;
        let mut panel = div()
            .occlude()
            .w(px(MENU_W))
            .py(Space::xs())
            .rounded(Radius::md())
            .bg(t.bg_dropdown())
            .shadow_lg()
            .border_1()
            .border_color(t.border_focus())
            .text_xs()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.wiring.edits.menu = None;
                cx.notify();
            }));
        for &(item, on) in &menu.items {
            if item == Item::Chat {
                panel = panel.child(div().my(Space::xs()).h(px(1.)).bg(t.border()));
            }
            let row = div()
                .h(px(ITEM_H))
                .px(Space::md())
                .flex()
                .items_center()
                .text_color(t.text_muted())
                .child(label(item, Os::current()));
            panel = panel.child(row.when(on, |row| {
                row.text_color(t.text_primary())
                    .cursor_pointer()
                    .hover(move |s| s.bg(t.bg_card_active()))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.run_file_item(item, cx);
                        }),
                    )
            }));
        }
        // Snapping keeps it inside when the window shrinks under the open menu.
        let panel = anchored().position(menu.at).snap_to_window().child(panel);
        Some(deferred(panel).into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use gpui::size;

    use super::*;

    /// A repository `root` with `src/a.rs`, and a file beside the repository.
    fn repo() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(dir.path()).unwrap().join("repo");
        fs::create_dir_all(root.join("src")).unwrap();
        fs::write(root.join("src/a.rs"), "").unwrap();
        fs::write(root.with_file_name("outside.rs"), "").unwrap();
        (dir, root)
    }

    fn on(root: &Path, path: &Path, pane: bool) -> Vec<Item> {
        let items = items(root, path, pane, Os::Windows).into_iter();
        items.filter(|(_, on)| *on).map(|(item, _)| item).collect()
    }

    #[test]
    fn chat_text_quotes_when_needed_and_never_carries_keys() {
        for (path, want) in [
            ("dir-a.rs", Some("dir-a.rs ")),
            ("my file.rs", Some("\"my file.rs\" ")),
            ("it's.rs", Some("\"it's.rs\" ")),
            ("a\"b.rs", Some("'a\"b.rs' ")),
            ("a\"b'c.rs", None),
            (r"\\?\C:\repo\a.rs", Some("C:\\repo\\a.rs ")),
            (r"\\?\C:\my repo\a.rs", Some("\"C:\\my repo\\a.rs\" ")),
            ("a\nb.rs", None),
            ("a\rb.rs", None),
            ("a\u{1b}[A.rs", None),
            ("a\u{7f}.rs", None),
            ("a\u{9b}A.rs", None),
        ] {
            assert_eq!(chat_text(Path::new(path)).as_deref(), want, "{path:?}");
        }
    }

    #[test]
    fn a_file_on_disk_offers_everything_and_chat_needs_a_pane() {
        let (_dir, root) = repo();
        let file = root.join("src").join("a.rs");
        let all = [Item::Open, Item::Reveal, Item::CopyPath, Item::Chat];
        assert_eq!(on(&root, &file, true), all);
        assert_eq!(on(&root, &file, false), all[..3]);
    }

    #[test]
    fn a_binary_file_is_not_offered_as_text() {
        let (_dir, root) = repo();
        let file = root.join("src").join("a.rs");
        fs::write(&file, b"a\0b").unwrap();
        assert_eq!(on(&root, &file, false), [Item::Reveal, Item::CopyPath]);
    }

    #[test]
    fn a_system_without_an_editor_only_offers_the_file_manager() {
        let (_dir, root) = repo();
        let file = root.join("src").join("a.rs");
        for (os, first, button) in [
            (
                Os::Windows,
                vec!["Open File", "Reveal in Explorer"],
                "Open File",
            ),
            (
                Os::MacOs,
                vec!["Open File", "Reveal in Finder"],
                "Open File",
            ),
            (
                Os::Linux,
                vec!["Show in file manager"],
                "Show in file manager",
            ),
        ] {
            let items = items(&root, &file, true, os).into_iter();
            let labels: Vec<_> = items.map(|(item, _)| label(item, os)).collect();
            let rest = vec!["Copy Path", "Add to agent chat"];
            assert_eq!(labels, [first, rest].concat());
            assert_eq!(open_label(os), button);
        }
    }

    #[test]
    fn a_deleted_file_reveals_the_nearest_folder_left() {
        let (_dir, root) = repo();
        for (path, folder) in [
            ("src/gone.rs", root.join("src")),
            ("src/old/deep/gone.rs", root.join("src")),
            ("gone.rs", root.clone()),
        ] {
            let path: PathBuf = root.join(path).components().collect();
            assert_eq!(on(&root, &path, false), [Item::Reveal, Item::CopyPath]);
            assert_eq!(folder_left(&root, &path), Some(folder));
        }
    }

    #[test]
    fn nothing_outside_the_root_is_opened_or_revealed() {
        let (_dir, root) = repo();
        let outside = root.with_file_name("outside.rs");
        for path in [&outside, &root.join("..").join("outside.rs"), &root] {
            assert_eq!(on(&root, path, false), [Item::CopyPath], "{path:?}");
        }
        fs::remove_dir_all(&root).unwrap();
        let file = root.join("src").join("a.rs");
        assert_eq!(on(&root, &file, false), [Item::CopyPath]);
    }

    #[cfg(unix)]
    #[test]
    fn a_link_out_of_the_root_is_refused() {
        let (_dir, root) = repo();
        let link = root.join("link.rs");
        std::os::unix::fs::symlink(root.with_file_name("outside.rs"), &link).unwrap();
        assert_eq!(on(&root, &link, false), [Item::CopyPath]);
    }

    #[test]
    fn the_menu_stays_inside_the_window() {
        let window = size(px(800.), px(600.));
        let at = |x, y| inside(point(px(x), px(y)), window);
        assert_eq!(at(10., 20.), point(px(10.), px(20.)));
        let corner = point(px(800. - MENU_W), px(600. - MENU_H));
        assert_eq!(at(799., 599.), corner);
        let tiny = size(px(50.), px(50.));
        assert_eq!(inside(point(px(40.), px(40.)), tiny), point(px(0.), px(0.)));
    }
}
