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


## App icon legibility (2026-12-27)

`crates/arvine/assets/arvine.ico` holds six PNG-compressed images (16, 24, 32, 48, 64 and 256 px, 47695 bytes). The strip below draws each image on a dark and a light background.

![The six icon sizes on dark and light backgrounds](assets/icon-sizes.png)

- The dark letter `A` on the light tile is readable at every size, on both backgrounds.
- The tile is solid and fills the image: 95 % of the pixels are opaque at 16 px and 90 % at 256 px. The glass tile before it had 43 % at 256 px, and its letters could not be read below 48 px.
- The lit edges and the shadow are left out below 48 px, where they would only blur the letter.

Seen in the Windows 11 taskbar and in Alt+Tab at 100 % scaling: the letter and its hole are sharp in both. Not checked at 200 % scaling.

## Not verified

- The paste checks above were made on Windows only; the `sh` branch of the PTY test ran only in CI.
- Pasting into a real agent CLI (Claude Code, Codex) rather than a test script.
