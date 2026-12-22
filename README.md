<!-- Icon slot: drop assets/arvine-icon-256.png and uncomment: <p align="center"><img src="assets/arvine-icon-256.png" alt="arvine" width="160"></p> -->

# arvine

Terminal multiplexer for running Claude, Codex and agy side by side, with a hook-fed workspace barn, mailbox and live tool-use feed.

Each workspace holds split panes that run any CLI (Claude Code, Codex, agy or a plain shell), and the panes talk to each other through a shared mailbox; the barn logs their tool use. It is written in Rust on [GPUI](https://crates.io/crates/gpui), with no embedded browser.

Account switching, credential handling and API failover are not part of this app; they live in the separate tool `zen` (a Windows command-line tool that pools Claude Code logins and shows usage with `zen status`; see its README for setup).

## Status

Early and in active development. CI builds and tests on Windows and Ubuntu; macOS is expected to work but is not covered by CI. The app has been exercised by hand on Windows only.

## What it does

- **Workspaces and panes**: vertical workspaces in a sidebar, each with split panes. Split right adds a full-height column; split down stacks panes inside a column, at most 3 per column. Drag the dividers to resize (double-click a divider to reset it), zoom one pane to the full canvas, or hide everything else in zen mode.
- **Git-aware**: one-click isolated git worktree workspaces, live branch and `+insertions / -deletions` counters in the sidebar, and a Git Diff drawer for staged and unstaged changes. Panes that report their directory (OSC 7, see `arvine shell-init`) keep the workspace and its git status in step with where the shell actually is.
- **Agents that talk to each other**: an in-memory mailbox (`arvine mail`) and a per-workspace barn, the hook-fed log of tool use (inspect with `arvine barn ls`, prune with `barn rm` and `barn clear`). Notifications mark panes that need attention, and Ctrl+Space `i` jumps to the next one. `arvine skill` prints agent-ready instructions for using both.
- **Tool-use feed**: an opt-in hook posts every tool call an agent makes to the barn, with credentials redacted (see below).
- **Scriptable**: a loopback IPC server and the CLI below let any shell or agent create workspaces, split and close panes, rename workspaces, send and read mail, and read and prune the barn.
- **Terminal comfort**: mouse selection with word and line clicks, wheel scrolling of pane history, a right-click menu, clickable links, bracketed paste, and broadcast input to every pane in a workspace.
- **Look**: black and neutral grey, with an optional frosted-glass window (`Ctrl+Shift+T`, remembered in `$ARVINE_HOME/ui.json`), window controls in the title bar and hover tooltips.

### Mouse

| Action | Result |
|---|---|
| Drag in a pane | Select text; double-click selects a word, triple-click a line |
| `Ctrl`+click on an `http(s)` link | Open it (links underline on hover) |
| Mouse wheel over a pane | Scroll that pane's history |
| Right-click in a pane | Menu: Copy, Paste, Select All, Clear Selection, Split Right, Split Down, Close Pane |
| Middle-click in a pane | Paste the clipboard |
| Double-click a workspace in the sidebar | Rename it |
| Drag a divider between panes | Resize the split |

Pasting wraps the text in `ESC[200~ … ESC[201~` only in panes whose program turned on bracketed-paste mode, and strips any marker sequences from the pasted text first. Other panes receive the text unchanged.

## Keyboard Shortcuts

| Shortcut | Action |
|---|---|
| `Ctrl+Shift+N` | New workspace |
| `Ctrl+Shift+D` | Split active pane right |
| `Ctrl+Shift+E` | Split active pane down |
| `Ctrl+Shift+W` | Close active pane (or workspace if last pane) |
| `Ctrl+Shift+G` | Toggle Git Diff drawer |
| `Ctrl+Shift+B` | Toggle Workspace Barn drawer |
| `Ctrl+Shift+P` | Open fuzzy Command Palette |
| `Ctrl+Shift+S` | Toggle Broadcast Sync Input (type into all panes at once) |
| `Ctrl+Shift+Z` | Toggle Zen Focus Mode |
| `Ctrl+Shift+T` | Toggle frosted/transparent glass mode |
| `Shift+PageUp` / `PageDown` | Scroll active terminal history |
| `Ctrl+Shift+C` | Copy the selection, or the whole buffer when nothing is selected |
| `Ctrl+Shift+Y` | Paste clipboard into active terminal |
| `Shift+Insert` | Paste clipboard into active terminal |

`Ctrl+Shift+V` is not used for paste because terminals send it to other tools and Windows utilities such as PowerToys Advanced Paste take it system-wide. Paste with `Ctrl+Shift+Y`, `Shift+Insert`, the right-click menu, or `Ctrl+Space` then `v`.

### Leader (Ctrl+Space, then a key)

Press `Ctrl+Space`, then one key. `Esc` or any other key cancels, and the leader disarms by itself after 2 seconds. Pressing `Ctrl+Space` twice sends one NUL to the terminal; `Ctrl+@` also still sends NUL.

| Keys | Action |
|---|---|
| `Ctrl+Space` `h` / `l` | Shrink / grow split ratio |
| `Ctrl+Space` `i` | Jump to next unread notification pane |
| `Ctrl+Space` `m` | Toggle Pane Zoom (100% canvas without losing splits) |
| `Ctrl+Space` `v` | Paste clipboard into active terminal |

## Known issues


## Install and run

Needs a recent stable Rust toolchain. There are no prebuilt releases yet.

```bash
git clone https://github.com/sehdv/arvine.git && cd arvine
cargo run -p arvine --release          # launch the GUI
cargo install --path crates/arvine     # or install the `arvine` binary
```

State lives under `$ARVINE_HOME` (default `~/.arvine`). Workspaces, mailbox, barn and feed are in memory and are gone when arvine exits and are never written to disk. Settings such as the glass toggle are saved in `ui.json`.

## CLI Commands

```bash
arvine                                                              # Launch native GPUI multiplexer
arvine new [name] [--worktree <slug>] [--cwd <dir>]                 # Create a workspace (optionally in a git worktree)
arvine split [--right|--down]                                       # Split the active pane
arvine ls [--json]                                                  # List workspaces & panes
arvine pane run [--workspace <ws>] [--pane <pane>] [--right|--down] [--keep-open] [--env K=V] -- <program> [args]   # Split a pane and run a program in it
arvine pane send [--workspace <ws>] [--enter] <pane> <text>        # Type text into a pane
arvine pane wake [--workspace <ws>] 2 on                            # Opt pane 2 in to mail wake (also: off)
arvine pane tail [--workspace <ws>] [--lines N] [--json] <pane>      # Last lines of a pane's output (redacted)
arvine focus <ws> <pane>                                            # Focus a workspace and pane
arvine close <ws> <pane>                                            # Close a pane
arvine move <ws> <pane> --to <ws>                                   # Move a pane to another workspace (its program keeps running)
arvine detach <ws> <pane> [--name <n>]                              # Move a pane into its own new workspace
arvine rename <ws> <name>                                           # Rename a workspace (trimmed, at most 48 characters)
arvine notify [--workspace <ws>] [--pane <pane>] [--title <t>] <body>
arvine mail send [--workspace <ws>] [--from <pane>] --to <pane> [--subject <t>] <body>   # --pane works like --from; --to also takes all
arvine mail inbox [--workspace <ws>] [--pane <pane>] [--unread] [--json]
arvine mail ack [--workspace <ws>] [--pane <pane>] ID
arvine barn ls [--workspace <ws>] [--json]
arvine barn rm [--workspace <ws>] <key>
arvine barn clear [--workspace <ws>]
arvine board set [--workspace <ws>] [--pane <pane>] [--pin] <key> <text> # Whiteboard: shared notes and discussion that agents write and read; not the tool-use log
arvine board reply [--workspace <ws>] [--pane <pane>] <key> <text>   # Reply on a whiteboard note
arvine board show [--workspace <ws>] [--json] <key>                  # Show a note and its replies
arvine board ls [--workspace <ws>] [--json]                          # List notes
arvine board rm [--workspace <ws>] <key>                             # Remove a note
arvine board clear [--workspace <ws>]                                # Remove all notes
arvine board digest [--workspace <ws>]                               # Print the whiteboard digest
arvine hook --gate --check <command> [--wait N] [--json]          # Let a command allow or deny a tool call: it gets the hook JSON on stdin, exit 0 allows, any other exit denies with its output as the reason; a timeout or error allows
arvine hook --mail                                                   # Agent hook: hand this pane's unread mail to the agent (prompt-submit, session-start and stop hooks)
arvine hook --digest                                                 # Agent session-start hook: inject the whiteboard digest
arvine mcp [--tools base|read|layout] [--max-panes N] [--max-depth N] # Run a stdio MCP server exposing mail, whiteboard and pane tools; --tools picks the tool tier; --allow lists a program an agent may launch (repeatable); --max-panes (default 8) and --max-depth (default 3) bound the panes an agent may spawn
arvine mcp --tools launch --allow <cmd> # Launch tier (also --tools all): --allow is repeatable and lists each program an agent may start; the GUI asks you before the first launch of each
arvine diff [path]                                                  # Inspect git diff without requiring GUI
arvine hook [--json]                                                # Agent hook: post a tool use from stdin to the barn (always exits 0; --json prints {})
arvine skill                                                        # Print agent-ready SKILL.md for mail & barn tools
arvine shell-init zsh                                               # Print a prompt snippet that reports the directory (also: bash, fish, powershell)
```

Two stores, both in memory only: the barn is the hook-fed log of tool use; the whiteboard (`arvine board`) holds notes and discussion that agents write on purpose, and its digest is injected at session start by the Claude Code and Codex templates.

### MCP server

`arvine mcp` runs a stdio MCP server with eight tools: `mail_send`, `mail_inbox`, `mail_ack`, `board_set`, `board_reply`, `board_list`, `board_digest` and `pane_tail`. The sender and the inbox owner come from `ARVINE_WORKSPACE` and `ARVINE_PANE`. It opens no network port. At the default `base` tier it has no tool that types into or launches a pane; the `layout` tier adds `pane_split` and `pane_close`, which act only on the caller's own workspace and (for close) only on panes the caller spawned. The `launch` and `all` tiers add `pane_run` and `pane_send`, described below.

Tiers (`--tools`, fixed by the registration):

- `base` (default): the 8 tools above.
- `read`: base plus `ws_list`, `pane_list`.
- `layout`: read plus `ws_new` (with optional worktree), `pane_split`, `pane_close` (only panes the caller itself spawned), `pane_focus`, `ws_rename`.
- `launch`: layout plus `pane_run` and `pane_send`.
- `all`: every tool (currently the same as `launch`).

`pane_split` and `pane_close` are scoped by lineage: an agent can close only panes it spawned, and spawning is limited by `--max-panes` and `--max-depth` (hard ceilings 32 and 6).

### Launch tier

`pane_run`, `pane_send` and `pane_close` let an agent start other agents in new panes and talk to them.

- `pane_run {program, prompt?}`: splits a new pane and runs an allowlisted program in it. `program` must equal the name (first word) of an `--allow` entry. The arguments are the entry's fixed prefix, plus `prompt` as exactly one argument if the entry contains the `{prompt}` token. No shell is involved, so a prompt can never add flags or commands. A prompt that starts with `-` is refused, because the program would read it as an option.
- `pane_send {pane_id, text, enter?}`: types text into a pane. Only descendants of the calling pane are accepted. Text is at most 8192 bytes, is redacted, has ESC and other control bytes (except newline and tab) stripped, and is sent as a bracketed paste. Enter is pressed only if `enter` is true.
- `pane_close {pane_id}`: closes a pane the caller spawned.

Allowlist entries, one `--allow` each:

```
arvine mcp --tools launch --allow 'claude --model haiku' --allow 'codex exec {prompt}'
```

Every `pane_run` is confirmed in the GUI: a modal shows the full command line and the requesting workspace and pane. Enter or A allows once, S allows that entry for the session, Esc or D denies. No answer within 60 seconds is a deny, and so is a GUI with no approver. `--max-panes` and `--max-depth` default to 8 and 3, with ceilings of 32 and 6.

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

Each call is posted to the workspace barn as `feed/<pane>/<seq>` with the tool name, a one-line summary, the outcome and a timestamp, and shows in the barn drawer's Feed section, grouped by pane with a pane filter. Credentials in the summary (API keys, bearer tokens, cookies, `auth.json` contents, secret-named variables) are redacted before posting. Entries live only in memory and are gone when Arvine exits. The hook never blocks the agent: it always exits 0.

### Codex and agy

The same hook works for other agents through template files in `plugins/arvine-feed`.

- Codex: copy `codex/hooks.json` to `$CODEX_HOME/hooks.json` (or `~/.codex/hooks.json`), merging it if one exists, then trust the hooks with `/hooks` inside Codex. The Codex PostToolUse payload is documented but has not been captured from a real session yet; only PreToolUse is verified.

The arvine-feed plugin templates for Claude Code and Codex also register `arvine hook --mail` on UserPromptSubmit and Stop, so unread pane mail reaches the agent on its next prompt or when it tries to stop. agy is not wired, because its hook format is not verified.

Mail wake is opt-in per pane (`arvine pane wake <pane> on`): once per unread batch it types a fixed one-line nudge plus Enter into that pane when the pane is idle. The nudge carries no mail content.
- agy: put `agy/hooks.json` at `.agents/hooks.json`. It runs `arvine hook --json`, which prints `{}` on stdout because agy requires a JSON object from hook commands.

`arvine setup` will automate these steps later.

## Gate

`arvine hook --gate --check <command>` lets a command allow or deny a tool call. The command gets the hook JSON on stdin; exit 0 allows, any other exit denies with its output as the reason. A timeout (`--wait`) or an error allows. Example, as a Claude Code PreToolUse hook command:

```bash
arvine hook --gate --check "node ~/.arvine/check.mjs"
```

The check can itself run an agent headless (`claude -p`, `codex exec`, `agy --print`) and turn its answer into the exit code.

A pane started without `--keep-open` is replaced by a plain shell when its program ends. Interactive agents (claude, codex, agy) may show a trust or hooks prompt on first start in a folder.

## Not built yet

- **`arvine setup`**: automatic install of the Codex and agy hooks.
- **Releases**: prebuilt binaries and package-manager installs.

Non-goals: an embedded browser, multiplayer or remote collaboration, and saving workspaces, mail or the barn to disk.

## Documentation

- [Benchmarks](docs/benchmarks.md): idle CPU and memory, with the script to reproduce them.
- [Live verification](docs/verification.md): what has been checked in the running app, and what failed.

## Development

```bash
node scripts/gate-secrets.mjs  # Push gate: no leaked secret in the commits being pushed
node scripts/gate-files.mjs    # Push gate: each changed file lints clean (rustfmt --check, node --check, JSON parse)
node scripts/lint-commit-tests.mjs --range main..HEAD  # Push gate: code commits carry tests
# .githooks/pre-push runs one file per gate from .githooks/pre-push.d; everything else runs in CI
```

## License

MIT, see [LICENSE](LICENSE).
