# Live verification

Checks made by running the real GUI (a release or debug build of `arvine`) and observing it, as opposed to unit tests. Dates are when the check was made.

## Bracketed paste (2026-12-17, Windows 11, `main` at `bec3de6`)

Method: a small Node script put the pane in bracketed-paste mode (`ESC[?2004h`), switched stdin to raw mode and printed every byte it received. Text was put on the clipboard and pasted through each route in turn.

| Route | Clipboard | Bytes the pane received |
|---|---|---|
| Right-click menu, Paste | `HELLO` | `ESC[200~HELLO ESC[201~` |
| Right-click menu, Paste | `A ESC[201~ B ESC[200~ C` | `ESC[200~ABC ESC[201~` (embedded markers stripped) |
| Middle click | `MIDDLE-CLICK` | `ESC[200~MIDDLE-CLICK ESC[201~` |
| Right-click menu, Paste, pane **not** in bracketed mode | `UNBRACKETED-OK` | `UNBRACKETED-OK` (no markers) |

### Known failure

`Ctrl+Shift+V` did not paste in this test. The same injected key events did trigger `Ctrl+Shift+N` (a new workspace), so the test input was reaching the window. The Ctrl+Space then `v` route was also tried but is inconclusive because CapsLock was on. The key mapping and the paste function read correctly in the source.

### Cause of the failure, and the fix (2026-12-19, `main` at `27f35b8`)

Not a arvine bug on this machine. A throwaway build that appended every key event reaching `handle_key_down` to a file recorded `Ctrl+Shift+N`, `Ctrl+Shift+D`, `Ctrl+V` and `Shift+Insert`, and recorded **nothing** for `Ctrl+Shift+V` in five attempts with three injection methods (the repo's `ui-input.ps1`, `SendInput` scancodes, `keybd_event`). PowerToys Advanced Paste was running, and its settings bind `advanced-paste-ui-hotkey` to `Ctrl+Shift+V` (virtual key 86). A system-wide hotkey takes the key before the window sees it. Other paste routes work: the right-click menu, middle click, and `Ctrl+Space` then `v`. `Shift+Insert` arrived as `key="insert" shift=true` and was ignored until it was mapped to paste. Not tested: running with PowerToys Advanced Paste's hotkey disabled, so the attribution is from the settings file and the missing key event, not from a with-and-without run.

Fix: paste is now `Ctrl+Shift+Y` (a free letter, so no other tool owns it), and `Shift+Insert` also pastes. `Ctrl+Shift+V` is no longer mapped by arvine. Live check of the new chord in the running GUI: not yet done.


## App icon legibility (2026-12-18)

`crates/arvine/assets/arvine.ico` holds six PNG-compressed images (16, 24, 32, 48, 64 and 256 px). The header was parsed directly: the entries are contiguous and the last one ends at the file length (7272 bytes). The strip below draws each image on a dark and a light background.

![The six icon sizes on dark and light backgrounds](assets/icon-sizes.png)

- The Z stays recognisable at every size.
- At 16 px the orange diagonal is only a couple of pixels thick, so the three strokes start to merge into one blob.
- On a dark background the icon's dark rounded tile disappears and only the Z remains; on a light background the tile shows.

Not checked: how Windows renders the icon in the taskbar and Alt+Tab at 100 % and 200 % scaling.

## Not verified

- The paste checks above were made on Windows only; the `sh` branch of the PTY test ran only in CI.
- Pasting into a real agent CLI (Claude Code, Codex) rather than a test script.
