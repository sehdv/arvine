# Benchmarks

Idle cost of the GUI, measured on Windows 11 with a release build. Reproduce with [`bench/idle-cost.ps1`](bench/idle-cost.ps1).

## Idle CPU and memory

Setup: `cargo build -p arvine --release`, one workspace with three idle `cmd.exe` panes (Ctrl+Shift+D twice), `ARVINE_HOME` pointing at an empty folder, 8 s to settle, then a 30 s sample, three runs per row. CPU is % of one core at the CPU's nominal 2400 MHz.

| Build | Window | Run 1 | Run 2 | Run 3 |
|---|---|---|---|---|
| `main` at `35c3308` (2026-12-18) | minimised | 2.31 % | 1.80 % | 1.79 % |
| `main` at `35c3308` (2026-12-18) | visible | 1.73 % | 1.62 % | 1.92 % |

Memory in the same runs: private 63.9 to 64.0 MB, working set 88.0 to 88.1 MB, 32 to 33 threads.

### Before and after the event-driven redraw

An earlier run (2026-12-16) with the same setup, minimised, compared the old build that redrew on a 16 ms timer and ran `git` every 2.5 s with the event-driven build that replaced it. Private memory was 63.4 MB before and 63.2 MB after.

| Build | Run 1 | Run 2 | Run 3 |
|---|---|---|---|
| 16 ms poll, 2.5 s git loop | 3.89 % | 3.46 % | 2.94 % |
| event-driven | 1.60 % | 1.61 % | 1.76 % |

The redraw is now driven by a wake-up signal (pane output, a change in the multiplexer, or nothing), and git is inspected when the workspace changes, when the window gains focus, and at most every 30 s.

### Where the remaining idle cost comes from

Idle CPU is about half of what it was, but it is **above the 1 % goal**. In the 2026-12-16 run the cost was in two threads: the main thread (about 20 Mcycles/s) and a thread named `VSyncProvider` (about 12 Mcycles/s). Every tokio worker and PTY thread was close to zero. Reading `gpui_platform_windows` 0.3.0 (`platform.rs:466-516`, `events.rs:1374-1425`), that thread runs for the life of the window and invalidates every window on each vertical blank, so a frame callback runs even when nothing changed. arvine's own code has no animation, cursor blink or next-frame request, and turning off its 2 s tick did not move the floor.

This was read from the dependency's source and has not been patched or re-verified on the current build. The fix belongs upstream in GPUI (demand-driven vsync). arvine now builds against a patched copy of GPUI (see `Cargo.toml`), added for its glass effects; whether that copy behaves differently here was not measured.

## Compared with a regular terminal

The same shells hosted by Windows Terminal, by arvine, and (for idle cost only) by the legacy console. Everything under the terminal is counted: the terminal process, its console helpers (`OpenConsole.exe` or `conhost.exe`) and the shells. CPU is a share of one core at the nominal 2400 MHz, so a multi-threaded terminal can read above 100 %. The machine is a 20-thread Intel i7-13700H on Windows 11.

### Short version

| | Windows Terminal | arvine |
|---|---|---|
| Memory, idle shells | grows about 21 MB per added tab or pane in its own process | its own process stays near 65 MB at any pane count; only the shells add memory |
| Idle CPU | about 0.3 to 0.4 % | about 1.7 % |
| Output throughput, busy panes | 33 MB/s with one pane, about 110 MB/s or more across six | 5.7 MB/s with one pane, 17.6 MB/s across six |
| CPU spent per MB/s of output | about 4 to 6 % of a core | about 12 to 17 % of a core |
| Typing latency while other panes flood | 1.5 to 5.1 ms median, flat | 2.8 ms alone, rising to 10 ms median with five panes flooding |
| Scrollback | bounded | bounded |

arvine wins on memory and loses on idle CPU and on how much output it can take. Typing stays responsive in both.

### Idle shells

Two runs per layout (each a 30 s sample after about 10 s of settling). Each cell: process count, private memory, total idle CPU.

| Layout (idle `cmd.exe` shells) | Windows Terminal Preview | arvine |
|---|---|---|
| 1 shell | 3 procs, **66 / 67 MB**, 0.37 / 0.38 % (1 window, 1 tab) | 3 procs, **68 / 68 MB**, 1.65 / 1.64 % (1 workspace, 1 pane) |
| 3 shells, one window | 7 procs, **124 / 124 MB**, 0.37 / 0.37 % (1 window, 3 tabs) | 7 procs, **83 / 80 MB**, 1.74 / 6.69 % (1 workspace, 3 panes) |
| 6 shells, one window (tabs / panes) | 13 procs, **208 / 209 MB**, 0.41 / 0.4 % (1 window, 6 tabs) | 13 procs, **98 / 98 MB**, 1.38 / 1.68 % (1 workspace, 6 panes) |
| 6 shells, one window (split panes) | 13 procs, **208 / 206 MB**, 0.31 / 0.32 % (1 window, 1 tab, 6 split panes) | 13 procs, **98 / 98 MB**, 1.38 / 1.68 % (1 workspace, 6 panes) |
| 6 shells, three windows / workspaces | 13 procs, **215 / 211 MB**, 0.38 / 1.99 % (3 windows, 2 tabs each) | 13 procs, **97 / 97 MB**, 1.69 / 1.85 % (3 workspaces, 2 panes each) |

The two outliers in the earlier version of this table (one arvine run at 6.69 %, one Windows Terminal run at 1.99 %) did not come back when the two most important layouts were repeated five times:

| Layout | Windows Terminal Preview | arvine |
|---|---|---|
| 3 shells, one window | 7 procs, **123.4 MB**, 0.39 % (0.38–0.42) (3 tabs) | 7 procs, **80.7 MB**, 1.68 % (1.67–1.7) (3 panes) |
| 6 shells, one window | 13 procs, **205.5 MB**, 0.32 % (0.32–0.36) (6 split panes) | 13 procs, **98.5 MB**, 1.68 % (1.68–1.71) (6 panes) |

Median of five runs, with the CPU range in brackets. Memory is stable to a few tenths of a MB and the CPU ranges are tight, so the outliers were most likely other activity on the machine.

#### Where the memory goes

Private memory by process, from one run of each layout:

| Layout | Terminal process (MB) | Console helper (MB) | `cmd.exe` shells (MB) |
|---|---|---|---|
| Windows Terminal, 3 tabs | 104.2 | 6.9 | 12.4 |
| arvine, 3 panes | 64.1 | 4.2 | 12.4 |
| Windows Terminal, 6 split panes | 168.1 | 13.5 | 24 |
| arvine, 6 panes | 65.2 | 8.4 | 24.8 |

The shells cost the same in both, and arvine's `conhost.exe` helpers are somewhat smaller than Windows Terminal's `OpenConsole.exe` ones (4.2 against 6.9 MB, and 8.4 against 13.5 MB). Most of the difference is the terminal's own process: Windows Terminal's grows by about 21 MB for each added tab or pane (104 MB at 3, 168 MB at 6), while arvine's stays at 64 to 65 MB.

#### Legacy console windows

For reference, plain `conhost.exe cmd.exe` windows (the classic console, no tabs or panes, one window per shell), two runs each:

| Windows | Memory (private) | Idle CPU | Processes |
|---|---|---|---|
| 1 | 9 / 7 MB | 0.15 / 0.16 % | 2 |
| 3 | 19 / 19 MB | 0.17 / 0.15 % | 6 |
| 6 | 45 / 38 MB | 0.17 / 0.15 % | 12 |

It is the lightest at idle, about 7 MB per window and 0.15 % CPU, because it has no GPU-rendered UI to keep alive. It also has no tabs, panes or any of the features either terminal above offers.

### Busy panes

One flooding program per pane (`bench/flood.js`: it writes about 64 KB at a time as fast as the terminal will take it, and counts the bytes it handed over). Panes were split in one window, 10 s warm-up, then a 30 s window. Throughput is the bytes accepted per second; CPU is the terminal process alone; memory is the whole tree including the flooding programs (about 17 MB each).

| Panes (all flooding) | Windows Terminal Preview | arvine |
|---|---|---|
| 1 | 33.1 MB/s total (33.1 per pane); terminal process 156 % CPU; 94 MB | 5.7 MB/s total (5.7 per pane); terminal process 69 % CPU; 92 MB |
| 2 | 59.9 MB/s total (29.9–30 per pane); terminal process 240 % CPU; 145 MB | 5.6 MB/s total (2.8 per pane); terminal process 94 % CPU; 115 MB |
| 4 | 102.9 MB/s total (23.8–27.6 per pane); terminal process 423 % CPU; 243 MB | 12.3 MB/s total (2.7–3.2 per pane); terminal process 167 % CPU; 166 MB |
| 6 | 111.3 MB/s total (21–24.2 per pane, 5 of 6 panes counted); terminal process 620 % CPU; 343 MB | 17.6 MB/s total (2.6–3 per pane); terminal process 242 % CPU; 218 MB |

- **Output throughput is the largest gap.** With one pane Windows Terminal accepts about six times what arvine does, and with six panes about six to seven times as much in total (the six-pane Windows Terminal figure leaves out one pane that started late, so it is a floor).
- **arvine spends more CPU for each MB it handles**: about 12 to 17 % of a core per MB/s against about 4 to 6 % for Windows Terminal.
- **arvine's per-pane rate falls as panes are added** (5.7, then about 2.8 to 3.2 MB/s per pane) while the total grows. Windows Terminal's per-pane rate falls more gently (33 to about 23).
- **Memory grows with load in both**, mostly from the flooding programs; the terminal processes themselves stayed at 67 to 77 MB (arvine) and 70 to 199 MB (Windows Terminal).
- **This measures how fast output is accepted, not how much is drawn.** A terminal can accept output quickly and skip drawing intermediate frames. Whether either one did was not checked.

### Typing in one pane while the others are busy

This is the "panes within a terminal" case: one pane runs `bench/latency.js` and records when each keystroke reaches the program, the remaining panes flood. A script sends 100 key presses 120 ms apart ([`bench/key-latency.ps1`](bench/key-latency.ps1)), stamping the time (sub-millisecond) just before each one. Latency is the time from that stamp to the program receiving the byte, in milliseconds.

| Panes (1 typing, rest flooding) | Windows Terminal Preview | arvine |
|---|---|---|
| 1 (0 flooding) | median **5.1**, p95 13.9, max 47.9 | median **2.8**, p95 30.2, max 46.4 |
| 2 (1 flooding) | median **1.5**, p95 3.1, max 49.4 | median **5.5**, p95 9.2, max 52.9 |
| 4 (3 flooding) | median **4.3**, p95 5.4, max 59.3 | median **7.7**, p95 11.5, max 46.9 |
| 6 (5 flooding) | median **3.5**, p95 6.5, max 75.6 | median **10**, p95 16.5, max 60.4 |

- **Both stay responsive.** Medians are 10 ms or less in every case and p95 stays under 17 ms once other panes are busy.
- **Windows Terminal's latency is flat** (about 1.5 to 5 ms) however many panes flood. **arvine's grows with the number of busy panes**: 2.8, 5.5, 7.7 and 10 ms medians for 0, 1, 3 and 5 flooding panes.
- **Both show occasional spikes of 46 to 76 ms** (the max column) at every pane count, including with nothing else running, so some of that is the machine or the test script rather than the terminal. The idle one-pane p95 (14 ms and 30 ms) has the same cause.
- This covers the path from the key press to the program reading it. **It does not include drawing the character on screen**, which would need a camera or a GPU capture to measure.

### Scrollback

One pane flooded for 25 s, then the flooding program was stopped and memory read again 8 s later.

| | Output pushed through | Memory while flooding | Memory after, flooder stopped |
|---|---|---|---|
| Windows Terminal | 1654 MB | 95.4 MB | 76.1 MB |
| arvine | 242 MB | 92.2 MB | 72.8 MB |

Neither grows with the amount of output. After 242 MB (arvine) and 1.65 GB (Windows Terminal) of output, memory is within about 5 MB (arvine) and 10 MB (Windows Terminal) of the idle one-shell figure (68 and 66 MB), so scrollback is bounded in both. The "while flooding" column includes the flooding program (about 17 MB).

### How this was measured

- arvine: release build of `main` at `35c3308`, driven with the keyboard (Ctrl+Shift+D to split, Ctrl+Shift+N for a workspace, typing the command into the focused pane), `ARVINE_HOME` pointing at an empty folder.
- Windows Terminal: Preview 1.26.3133.0, started by [`bench/wt-start.ps1`](bench/wt-start.ps1) with one command per pane. Preview runs as its own process, which keeps it separate from any Windows Terminal already open; the stable release hosts every window in one shared process, so its cost cannot be isolated. Preview is a pre-release of the same terminal and this machine's default profile settings applied.
- The legacy console: `conhost.exe cmd.exe`, one process tree per window.
- All: window visible and in front, `cmd.exe` shells, a release build, one machine, run on 2026-12-17 and 2026-12-18.
- Scripts in [`bench/`](bench/): `tree-cost.ps1` (CPU and memory of a whole process tree), `flood.js`, `latency.js`, `key-latency.ps1` and `type-keys.ps1`. Each refuses to send keys unless the terminal window is in the foreground.
- A child process counts as part of a tree only if it started after its parent, because Windows reuses process ids; one run was thrown out and repeated for that reason.

### Limits of the comparison

- arvine has one window. "Windows" in the idle table means three workspaces; arvine cannot open three OS windows.
- Windows Terminal has far more features (profiles, settings UI, tab drag and drop, themes), so this compares running cost only.
- Output was synthetic text at the highest rate the terminal would take. Real agent CLIs print slower, in bursts, with colour and cursor movement; none were run, because that would spend your account quota and the output would not be repeatable.
- Drawing speed and latency to the screen, frame drops, GPU load, startup time and behaviour over many hours were not measured.
- Linux and macOS were not measured: there is only a Windows machine here. CI builds and tests arvine on Ubuntu but does not benchmark it.
- WezTerm, Alacritty, kitty and the stable Windows Terminal were not compared. They are not installed here, and installing software on your machine was not part of the task.
- Latency used 100 samples per case and the throughput and CPU figures are single 30 s windows, so small differences between rows are within noise.

## Re-measurement with the mail wake (2026-12-19)

Same protocol as above (release builds, three idle `cmd.exe` panes, empty `ARVINE_HOME`, 8 s settle, 30 s `idle-cost.ps1` sample, three runs per row, nominal 2400 MHz), same machine, no cargo or rustc running during any sample. Two binaries, kept apart by hash: **main** at `86af474` (after the MCP tiers, before the wake) and **wake** at `a1ea684` (main plus the opt-in mail wake, PR 44). The wake rows have wake on in every pane and mail already sent, so nudges had fired.

### Idle CPU and memory

| Build | Window | Run 1 | Run 2 | Run 3 | Private MB | Working set MB |
|---|---|---|---|---|---|---|
| main | visible | 1.62 % | 1.54 % | 1.57 % | 63.9 | 76.6 |
| main | minimised | 2.42 % | 2.39 % | 2.39 % | 63.9 | 76.7 |
| wake | visible | 1.59 % | 1.60 % | 1.60 % | 65.0 | 78.1 |
| wake | minimised | 2.46 % | 2.47 % | 2.47 % | 64.5 | 77.5 |

Both builds are still **above the 1 % goal**, and minimising raises idle CPU by about 0.8 % on both. The wake adds about 0.0 to 0.1 % CPU and about 1 MB, which is inside run-to-run noise. It adds no timer: it reuses the existing 2 s tick and the mail revision bump.

### Six panes, each running `arvine mcp`

Whole process tree, 10 s settle, two 60 s runs, compared with six idle shells above (about 98 MB, 1.68 %).

| Build | CPU run 1 | CPU run 2 | Private MB | Processes |
|---|---|---|---|---|
| main | 1.63 % | 1.61 % | 114.2 | 20 |
| wake | 1.63 % | 1.64 % | 114.0 | 20 |

Only the GUI process uses CPU (1.71 to 1.75 % in a 20 s per-process sample). The six `arvine mcp` processes, the console helpers and the shells read 0.00 %, so the MCP server does not poll. Each MCP process costs about 2.4 MB private, which accounts for the 16 MB over the idle-shell figure.

### Five-minute soak (wake build, six panes, wake on)

498 loop iterations of mail send, `board set`, `board reply`, `hook --mail`, plus a 2000-line output burst every 10 s. Private memory: 65.0 MB at 0 s, 69.5 at 30 s, 70.6 at 120 s, 72.7 at 270 s, 72.0 at 300 s. Handles (543 to 537) and threads (38 to 35) stayed flat; the mailbox cap held (35 messages on the busiest pane after 498 sends); nudges did not pile up. The memory slope is about +0.4 to +0.6 MB/min, small but positive. Five minutes cannot tell scrollback filling from a leak, so this is **inconclusive**; a 30 to 60 minute soak is needed.

### Typing latency (wake build)

| Panes (1 typing, rest flooding) | Median | p95 | Max | Earlier median |
|---|---|---|---|---|
| 1 | 2.7 ms | 5.7 ms | 32.3 ms | 2.8 ms |
| 4 (3 flooding) | 5.1 ms | 8.0 ms | 37.3 ms | 7.7 ms |

### Checks of known problems

- **`Ctrl+Shift+V` still does not paste** on either build, with CapsLock off and the pane clicked first. The right-click menu Paste works on both. This is the failure already listed in `verification.md`; the cause is not known.
- **bash `arvine shell-init bash`** in Git Bash: the pane's live cwd followed `cd` (to `C:/Users`, then `C:/Windows`) on both builds. zsh and fish were not tested; they are not installed.

### Limits

Windows only, one machine, synthetic load. No real agent CLIs were run (they spend account quota). The soak was five minutes. The mail-wake idle signal is output silence, so a silent long-running command looks idle.

## Not measured

See "Limits of the comparison" above. Beyond that, idle CPU for arvine alone was only measured on Windows.
