<p align="center"><picture><source media="(prefers-reduced-motion: reduce)" srcset="assets/arvine-icon-256.png"><img src="assets/arvine-logo.svg" alt="arvine" width="160"></picture></p>

# arvine

Terminal multiplexer for running Claude, Codex and agy side by side, with git worktrees, pull request status, a diff view and a live tool-use feed.

Each tab holds split panes that run any CLI (Claude Code, Codex, agy or a plain shell), and an opt-in hook logs their tool use. It is written in Rust on [GPUI](https://crates.io/crates/gpui), built from a [patched copy](https://github.com/sehdv/vi-gpui), with no embedded browser.

Account switching, credential handling and API failover are not part of this app; they live in the separate tool `zen` (a Windows command-line tool that pools Claude Code logins and shows usage with `zen status`; see its README for setup).

## Status

Early and in active development. CI builds and tests on Windows and Ubuntu; macOS is expected to work but is not covered by CI. The app has been exercised by hand on Windows only.

## What it does

- **Tabs and panes**: a row of tabs in the top bar, each with split panes and an icon for its active pane (agent or shell) with a count of the others. Double-click a tab to rename it, middle-click to close it. Split right adds a full-height column; split down stacks panes inside a column, at most 3 per column. Drag the dividers to resize (double-click a divider to reset it), drag a pane by its header to a side of another pane (or onto its middle to swap the two), zoom one pane to the full canvas, or hide everything else in zen mode.
- **Overview panel**: a floating panel with sections for Worktrees, Pull Requests (each lists its changed files; hover one to peek at its diff, read through `gh`) and the barn, and a list of panes (click one to focus it). Rest the pointer at the window's right edge to reveal it.
- **Recent commits**: the Overview panel lists the last commits of the open tab; click one to see its message and the files it changed, and rest the pointer on a file to see its diff.
- **Worktree manager**: create an isolated git worktree in a tab of its own, list the repository's worktrees, open one or remove one. New worktrees are made from the app menu. Each pane is matched to the worktree its current directory is in, and a worktree's tooltip in the list shows its path and the agents in it.
- **Pull requests**: the open pull requests of the active tab's repository, each with its check state (passing, failing, pending or none) and draft flag; click one to open it in the browser. This needs GitHub's command-line tool installed and signed in.
- **Git diff**: the branch in each tab's tooltip, live `+insertions / -deletions` counters in the pane headers, and a diff view of changed files, each with a file type icon, a button that shows a file in your file explorer and a box that marks it as reviewed until its diff changes. Panes that report their directory (OSC 7, see `arvine shell-init`) keep the tab and its git status in step with where the shell actually is.
- **Staging**: the switch above the diff page (All changes / Staging) lists staged and unstaged files and stages, unstages or discards a file, a hunk or marked lines (click a line, Shift+click a range); discarding asks first. Below the lists a commit message field and a Commit button commit what is staged (Enter makes a new line, Ctrl+Enter commits); each tab keeps its own message.
- **Agent activity**: a barn per tab, the hook-fed log of tool use. Notifications mark panes that need attention, and Ctrl+Space `i` jumps to the next one. `arvine skill` prints agent-ready instructions for the CLI.
- **Tab status**: a dot on each tab shows, most urgent first, that a pane needs input (amber), a program failed (red), a review is waiting (purple), a pane finished (green) or a pane is working (blue); no dot means idle. The tooltip says the state in words.
- **Pane pages**: when pane columns overflow the window, dots at the bottom of the canvas jump between pages.
- **View and review**: the View button at the bottom left opens View Settings, a searchable window. Its pages set the look (Appearance: Dark by default, Light or Auto to follow the system, surface material and opacity), the review mode and opening the next file by itself (Review) and whether cleared sessions are kept (Edit history), and list the shortcuts (Keyboard). The app menu's Review entry also picks the [Code Peek](#code-peek-review-gate) mode: No review, Light review or Heavy review.
- **Command palette**: `Ctrl+Shift+P` fuzzy-searches commands, tabs and panes.
- **Image paste**: pasting when the clipboard holds an image and no text saves it as a PNG in the system temp directory and types its path into the pane.
- **Tool-use feed and gate**: an opt-in hook posts every tool call an agent makes to the barn, with credentials redacted (see [Tool-use feed](#tool-use-feed)), and `arvine hook --gate` lets your own command allow or deny a call (see [Gate](#gate)).
- **Scriptable**: a loopback IPC server and the CLI below let any shell or agent create tabs, split and close panes, rename tabs and read pane output. The commands call a tab a workspace.
- **Terminal comfort**: mouse selection with word and line clicks that holds the picture still, wheel scrolling of pane history, a cursor drawn as a block, bar or underline as the program asks, a right-click menu, clickable links, bracketed paste, and broadcast input to every pane in a tab.
- **Look**: black and neutral grey or warm off-white, with an optional frosted-glass window (`Ctrl+Shift+T`, remembered in `$ARVINE_HOME/ui.json`), window controls in the title bar and hover tooltips.

### Mouse

| Action | Result |
|---|---|
| Drag in a pane | Select text; double-click selects a word, triple-click a line |
| `Ctrl`+click on an `http(s)` link | Open it (links underline on hover) |
| Mouse wheel over a pane | Scroll that pane's history |
| Right-click in a pane | Menu: Copy, Paste, Select All, Clear Selection, Split Right, Split Down, Close Pane |
| Middle-click in a pane | Paste the clipboard |
| Double-click a tab | Rename it |
| Drag a divider between panes | Resize the split |

While text is selected the pane's picture stands still, even as the program prints; the pane header says **Paused** while output waits. The program keeps running and its output is kept. Copying, typing, pasting, a click, scrolling the history or Clear Selection ends the selection.

A clipboard image is pasted as a file path (see **Image paste** above).

Pasting wraps the text in `ESC[200~ … ESC[201~` only in panes whose program turned on bracketed-paste mode, and strips any marker sequences from the pasted text first. In other panes each line break is sent as Enter, so a shell runs each complete line. Arvine asks before it pastes such lines: `Ctrl+Enter` (`Cmd+Enter` on macOS) pastes, `Enter` or `Esc` cancels.

## Code Peek review gate

Code Peek lets you look over an agent's commit or pull request merge before it runs. Pick the review mode under Review in the app menu or in View Settings. It is off (No review) by default.

| Mode | Held for review |
|---|---|
| No review | nothing |
| Light review | `gh pr merge` |
| Heavy review | `git commit` and `gh pr merge` |

At start the app puts `git` and `gh` shims in `$ARVINE_HOME/shims` and puts that folder first on each pane's `PATH`. A held command prints `arvine: Review #N queued` and exits 75 and **has NOT executed**. Open the review in the [Code Peek tab](#code-peek-tab), compare each file, and approve or deny it. A command that would be held but reads its message from stdin (`-F -` and the like) is refused up front; use `-m` (`--body` for `gh`) or a message file.

- Once every file is approved, the app runs the command with the real program. If the changes moved since review, the command is not run.
- If any file is denied, the command is not run and the reasons are typed into the pane that asked, without pressing Enter. A denial needs a reason.
- The review queue is kept in memory only.

### Code Peek tab

`Ctrl+Shift+R`, the app menu, the command palette or the status bar button opens it on the agents' edits (**Edits**); **PR** switches to pull requests and held reviews. Once opened it has its own tab; the tab's `x` removes it. PR lists the pending reviews and the selected review's files (added, modified, deleted or renamed, with their verdict), and shows a held review's selected file old and new side by side, read-only, with wrapped lines. **Accept all** approves every file that has no verdict yet. A held review's file shows at most 2000 rows and 20000 characters per line, and says when it is cut. A pull request whose commits are not in the local repository shows only the lines around each change, read through `gh pr diff`. While it is shown, typing and pane shortcuts do not reach any terminal; selecting another tab leaves it.

**Edits** holds what Claude Code's `Edit`, `Write`, `MultiEdit` and `NotebookEdit` tools change. It needs the [arvine-feed plugin](#tool-use-feed) and Claude Code running in an arvine pane; changes made by shell commands, or by Codex and agy, do not appear.

- Each changed file waits under **Pending**. **Accept** keeps it; **Reject** puts back the content from before the edit and keeps the proposal. A file over 10 MiB cannot be rejected.
- If the file changed in the meantime, nothing is written: you can compare, cancel or go ahead anyway. A forced Reject or Re-apply keeps a copy of what it replaces.
- **Review all** shows every pending file in one scroll. **Accepted** files can be reverted to pending and **Rejected** ones re-applied. **Clear session** moves the log to **History**, or deletes it when history is off.
- The originals and proposals are stored on disk, unredacted, under `$ARVINE_HOME/review` and `$ARVINE_HOME/history`.

A text diff of an agent's edit or a pull request file has two views: **Changes only**, the first one, and **Whole file**, every line of the new file in one column with removed lines in red above their replacements. The open button on a file row shows that file whole at its first change, also from Review All; press it again for the changes.
You can comment on a line, removed ones too: on a pending edit in Whole file, and in a held review's diff. Comments go with your **Accept** or **Reject** of an edit, or with **Approve** or **Deny** once a whole held review is decided, as text into the input of the agent's pane, not submitted: press Enter there to send it. A plain shell gets the text at its prompt and runs nothing. If the pane is closed or its program has ended, the edit is from before the last start, or the file or review is no longer waiting, the message stays above the diff with **Copy** and **Dismiss**. Comments not sent yet are saved in `comments.json` in the Arvine home folder for up to 30 days and come back at the next start; messages still above the diff are not saved. With two windows on one home, the last one to save wins.

**This is a workflow aid, not a security boundary.** Git and `gh` aliases (such as `git ci`) pass through, and so does anything that calls the real program by its full path or changes `PATH`. With the app not running, commands run as usual.

## Keyboard Shortcuts

| Shortcut | Action |
|---|---|
| `Ctrl+Shift+N` | New tab |
| `Ctrl+Shift+O` | Reopen the tab closed last |
| `Ctrl+Tab` / `Ctrl+Shift+Tab` | Go to the next / previous tab, Code Peek's included |
| `Ctrl+Shift+D` | Split active pane right |
| `Ctrl+Shift+E` | Split active pane down |
| `Ctrl+Shift+W` | Close active pane (or the tab if it is the last pane) |
| `Ctrl+Shift+G` | Toggle the Git Diff page of the Overview panel |
| `Ctrl+Shift+R` | Open or focus the Code Peek tab |
| `Ctrl+Shift+B` | Toggle the Barn page of the Overview panel |
| `Ctrl+Shift+P` | Open fuzzy Command Palette |
| `Ctrl+Shift+S` | Toggle Broadcast Sync Input (type into all panes of the tab at once) |
| `Ctrl+Shift+Z` | Toggle Zen Focus Mode |
| `Ctrl+Shift+T` | Toggle frosted/transparent glass mode |
| `Shift+PageUp` / `PageDown` | Scroll active terminal history |
| `Ctrl+Shift+C` | Copy the selection, or the whole buffer when nothing is selected |
| `Ctrl+Shift+Y` | Paste clipboard into active terminal |
| `Ctrl+Shift+F` | Find text in the focused pane: `Enter` older match, `Shift+Enter` newer, `Esc` closes |
| `Ctrl+Shift+Up` / `Ctrl+Shift+Down` | Go to the previous / next shell prompt; a full-screen program gets the arrow instead |
| `Shift+Insert` | Paste clipboard into active terminal |
| `Ctrl+Enter` / `Ctrl+Backspace` | In Code Peek's Edits: accept / reject the selected pending file |

In a comment or a denial reason, `Enter` saves the comment or sends the denial, `Esc` cancels and `Ctrl+Backspace` deletes a word. `Ctrl+C` goes to the program, also with text selected.

`Ctrl+Shift+V` is not used for paste because terminals send it to other tools and Windows utilities such as PowerToys Advanced Paste take it system-wide. Paste with `Ctrl+Shift+Y`, `Shift+Insert`, the right-click menu, or `Ctrl+Space` then `v`.

### Leader (Ctrl+Space, then a key)

Press `Ctrl+Space`, then one key. `Esc` or any other key cancels, and the leader disarms by itself after 2 seconds. Pressing `Ctrl+Space` twice sends one NUL to the terminal; `Ctrl+@` also still sends NUL.

| Keys | Action |
|---|---|
| `Ctrl+Space` `h` / `l` | Shrink / grow split ratio |
| `Ctrl+Space` `i` | Jump to next unread notification pane (the dot and number in the top bar lists them all) |
| `Ctrl+Space` `m` | Toggle Pane Zoom (100% canvas without losing splits) |
| `Ctrl+Space` `v` | Paste clipboard into active terminal |

## Install and run

Needs a recent stable Rust toolchain. There are no prebuilt releases yet.

```bash
git clone https://github.com/sehdv/arvine.git && cd arvine
cargo run -p arvine --release          # launch the GUI
cargo install --path crates/arvine     # or install the `arvine` binary
```

State lives under `$ARVINE_HOME` (default `~/.arvine`). Workspaces, barn and feed are in memory and are gone when arvine exits and are never written to disk. Settings such as the glass toggle are saved in `ui.json`.

## CLI Commands

```bash
arvine                                                              # Launch native GPUI multiplexer
arvine new [name] [--worktree <slug>] [--cwd <dir>]                 # Create a workspace (optionally in a git worktree)
arvine split [--right|--down]                                       # Split the active pane
arvine ls [--json]                                                  # List workspaces & panes
arvine pane run [--workspace <ws>] [--pane <pane>] [--right|--down] [--keep-open] [--env K=V] -- <program> [args]   # Split a pane and run a program in it
arvine pane send [--workspace <ws>] [--enter] <pane> <text>        # Type text into a pane
arvine pane tail [--workspace <ws>] [--lines N] [--json] <pane>      # Last lines of a pane's output (redacted)
arvine pane wait [--workspace <ws>] [--timeout N] --ended <pane>   # Wait until the program ends; or --text <text>, --quiet <seconds> (after pane run: use --keep-open)
arvine pane key [--workspace <ws>] <pane> enter|esc|ctrl+c         # Press one or more keys in a pane; also up, shift+tab, alt+b, ...
arvine events [--pane <pane>]                                       # One JSON line per pane change (a change that comes and goes between two looks is not seen)
arvine focus <ws> <pane>                                            # Focus a workspace and pane
arvine close <ws> <pane>                                            # Close a pane
arvine move <ws> <pane> --to <ws>                                   # Move a pane to another workspace (its program keeps running)
arvine move <ws> <pane> --left-of|--right-of|--above|--below|--swap-with <pane>  # Move a pane beside another pane of the same workspace, or swap the two
arvine detach <ws> <pane> [--name <n>]                              # Move a pane into its own new workspace
arvine rename <ws> <name>                                           # Rename a workspace (trimmed, at most 48 characters)
arvine notify [--workspace <ws>] [--pane <pane>] [--title <t>] [--kind needs-input|finished] <body>
arvine hook --gate --check <command> [--wait N] [--json]          # Let a command allow or deny a tool call: it gets the hook JSON on stdin, exit 0 allows, any other exit denies with its output as the reason; a timeout or error allows
arvine mcp [--tools base|read|layout|launch|all] [--max-panes N] [--max-depth N] # Run a stdio MCP server exposing pane tools; --tools picks the tool tier; --allow lists a program an agent may launch (repeatable); --max-panes (default 8) and --max-depth (default 3) bound the panes an agent may spawn
arvine mcp --tools launch --allow <cmd> # Launch tier (also --tools all, which adds run and run_batch): --allow is repeatable and lists each program an agent may start; the GUI asks you before the first launch of each
arvine diff [path]                                                  # Inspect git diff without requiring GUI
arvine open [--] <file>                                             # Show a file in the window; "file:12" opens it at line 12
arvine hook [--json]                                                # Agent hook: post a tool use from stdin to the barn (always exits 0; --json prints {})
arvine skill                                                        # Print agent-ready SKILL.md for the arvine CLI
arvine shell-init zsh                                               # Print a prompt snippet that reports the directory (also: bash, fish, powershell)
```


### Agent notifications

`arvine notify` marks the calling pane (`ARVINE_WORKSPACE` and `ARVINE_PANE` are already set). Without `--kind`, and for terminal notification sequences, wording such as "permission", "approve" or "waiting for your input" counts as `needs-input`; anything else is `finished`. To wire an agent's notification and stop hooks, add to its settings (Claude Code shown):

```json
{
  "hooks": {
    "Notification": [{ "hooks": [{ "type": "command", "command": "arvine notify --kind needs-input \"Claude needs input\"" }] }],
    "Stop": [{ "hooks": [{ "type": "command", "command": "arvine notify --kind finished \"Claude finished\"" }] }]
  }
}
```

### MCP server

`arvine mcp` runs a stdio MCP server with one tool at the default tier: `pane_tail`. The calling workspace comes from `ARVINE_WORKSPACE` and `ARVINE_PANE`. It opens no network port. At the default `base` tier it has no tool that types into or launches a pane; the `layout` tier adds `pane_split` and `pane_close`, which act only on the caller's own workspace and (for close) only on panes the caller spawned. The `launch` and `all` tiers add `pane_run` and `pane_send`, described below; `all` alone adds `run` and `run_batch`.

Tiers (`--tools`, fixed by the registration):

- `base` (default): `pane_tail`.
- `read`: base plus `ws_list`, `pane_list`.
- `layout`: read plus `ws_new` (with optional worktree), `pane_split`, `pane_close` (only panes the caller itself spawned), `pane_focus`, `ws_rename`.
- `launch`: layout plus `pane_run` and `pane_send`.
- `all`: launch plus `run {program, args?, cwd?, timeout_ms?}` and `run_batch {commands}`. They start any program directly (no shell), with no allowlist and no GUI confirmation, so register `all` only for an agent you would let run anything. `rg`, `fd`, `outline`, `slice`, `cat`, `ls` and `diff` run in process.

`pane_split` and `pane_close` are scoped by lineage: an agent can close only panes it spawned, and spawning is limited by `--max-panes` and `--max-depth` (hard ceilings 32 and 6).

### Launch tier

`pane_run`, `pane_send` and `pane_close` let an agent start other agents in new panes and talk to them.

- `pane_run {program, prompt?, direction?, from_pane?}`: splits a new pane and runs an allowlisted program in it. `direction` is `right` (default) or `down`; `from_pane` is the pane to split: the calling one (default) or one it launched. `program` must equal the name (first word) of an `--allow` entry. The arguments are the entry's fixed prefix, plus `prompt` as exactly one argument if the entry contains the `{prompt}` token. No shell is involved, so a prompt can never add flags or commands. A prompt that starts with `-` is refused, because the program would read it as an option.
- `pane_send {pane, text, enter?}`: types text into a pane. Only descendants of the calling pane are accepted. Text is at most 8192 bytes, is redacted, has ESC and other control bytes (except newline and tab) stripped, and is sent as a bracketed paste. Enter is pressed only if `enter` is true.
- `pane_close {pane}`: closes a pane the caller spawned.

Allowlist entries, one `--allow` each:

```
arvine mcp --tools launch --allow 'claude --model haiku' --allow 'codex exec {prompt}'
```

Every `pane_run` is confirmed in the GUI: a modal shows the full command line and the requesting tab and pane. Enter or A allows once, S allows that entry for the session, Esc or D denies. No answer within 60 seconds is a deny, and so is a GUI with no approver. `--max-panes` and `--max-depth` default to 8 and 3, with ceilings of 32 and 6.

Warning: an allowlisted agent runs with your user rights. Allowlist only programs you trust. Sending is limited to descendants of the caller, and every run, send and close raises a pane notice.

Identity still comes from `ARVINE_WORKSPACE` and `ARVINE_PANE`. The examples below use the base tier; the layout variant is an optional line after each.

Claude Code:

```
claude mcp add --transport stdio arvine -- arvine mcp
```

or in `.mcp.json`:

```json
{"mcpServers":{"arvine":{"command":"arvine","args":["mcp"],"env":{"ARVINE_WORKSPACE":"${ARVINE_WORKSPACE}","ARVINE_PANE":"${ARVINE_PANE}","ARVINE_HOME":"${ARVINE_HOME:-}"}}}}
```

Optional layout tier for Claude Code `.mcp.json`: `"args":["mcp","--tools","layout"]`

Codex, in `~/.codex/config.toml`:

```toml
[mcp_servers.arvine]
command = "arvine"
args = ["mcp"]
env_vars = ["ARVINE_WORKSPACE","ARVINE_PANE","ARVINE_HOME"]
```

Optional layout tier for Codex: `args = ["mcp","--tools","layout"]`

The agent must receive those variables; neither agent documents default inheritance, and agy is not covered.

Moving a pane keeps its running program and appends it as a column in the target workspace. A workspace's last pane cannot be moved. The moved pane's shell still has the old `ARVINE_WORKSPACE`, and arvine commands run from it still work.

## Tool-use feed

Install the opt-in Claude Code plugin in `plugins/arvine-feed` (for example `claude plugin install` from a marketplace that lists it, or `claude --plugin-dir plugins/arvine-feed`). It runs `arvine hook` before and after every tool call.

Each call is posted to the workspace barn as `feed/<pane>/<seq>` with the tool name, a one-line summary, the outcome and a timestamp, and shows on the Barn page's Feed section, grouped by pane with a pane filter. Credentials in the summary (API keys, bearer tokens, cookies, `auth.json` contents, secret-named variables) are redacted before posting. Entries live only in memory and are gone when Arvine exits. The hook never blocks the agent: it always exits 0.

### Codex and agy

The same hook works for other agents through template files in `plugins/arvine-feed`.

- Codex: copy `codex/hooks.json` to `$CODEX_HOME/hooks.json` (or `~/.codex/hooks.json`), merging it if one exists, then trust the hooks with `/hooks` inside Codex. The Codex PostToolUse payload is documented but has not been captured from a real session yet; only PreToolUse is verified.


- agy: put `agy/hooks.json` at `.agents/hooks.json`. It runs `arvine hook --json`, which prints `{}` on stdout because agy requires a JSON object from hook commands.

`arvine setup` will automate these steps later.

## Gate

`arvine hook --gate --check <command>` lets a command allow or deny a tool call. The command gets the hook JSON on stdin; exit 0 allows, any other exit denies with its output as the reason. A timeout (`--wait`) or an error allows. Example, as a Claude Code PreToolUse hook command:

```bash
arvine hook --gate --check "node ~/.arvine/check.mjs"
```

The check can itself run an agent headless (`claude -p`, `codex exec`, `agy --print`) and turn its answer into the exit code.

A pane started without `--keep-open` is replaced by a plain shell when its program ends. A program that ends with an error, or cannot be started, leaves a "failed" notice on its pane. A pane whose program or shell cannot be started also shows the reason in the pane itself. Interactive agents (claude, codex, agy) may show a trust or hooks prompt on first start in a folder.

## Not built yet

- **`arvine setup`**: automatic install of the Codex and agy hooks.
- **Releases**: prebuilt binaries and package-manager installs.

Non-goals: an embedded browser, multiplayer or remote collaboration, and saving workspaces or the barn to disk.

## Documentation

- [Benchmarks](docs/benchmarks.md): idle CPU and memory, with the script to reproduce them.
- [Live verification](docs/verification.md): what has been checked in the running app, and what failed.

## Development

```bash
node scripts/lint-commits.mjs --range main..HEAD  # Push gate: Conventional Commits headers
node scripts/gate-secrets.mjs  # Push gate: no leaked secret in the commits being pushed
node scripts/gate-files.mjs    # Push gate: each changed file lints clean (rustfmt --check, node --check, JSON parse)
node scripts/lint-commit-tests.mjs --range main..HEAD  # Push gate: code commits carry tests
# .githooks/pre-push runs one file per gate from .githooks/pre-push.d; everything else runs in CI
```

## License

MIT, see [LICENSE](LICENSE).
