# scripts/ui: UI test kit for arvine

Windows only (PowerShell 5.1, System.Windows.Forms, user32). Lets a subagent launch arvine, send real
mouse and keyboard input, capture the window to a PNG, and assert on pixels. Nothing here runs on
macOS or Linux.

## Scripts

| Script | Usage | Output / exit |
|---|---|---|
| `ui-launch.ps1` | `-Exe <arvine.exe> [-ArvineHome <dir>] [-Cwd <dir>] [-WaitSeconds 15]` | prints only the pid; exit 2 if no window in time |
| `ui-input.ps1` | `-TargetPid <pid> -Actions "<a>;<b>;..."` | exit 3 and `ABORT: foreground pid X is not Y` if the guard fails |
| `ui-shot.ps1` | `-TargetPid <pid> -Out <png>` | prints the PNG path; creates the folder; does not change focus; exit 3 and no PNG if another window covers it |
| `ui-pixel.ps1` | `-Image <png> -Points "x,y;x,y"` | `x,y=rrggbb` per point, lowercase hex; exit 2 if image missing or point outside |
| `ui-focus.ps1` | `-Image <png> -Xs 500,1100 [-YMin 28] [-YMax 52] [-Y N] [-FocusColor 5c5c5c] [-IdleColor 2a2a2a] [-Tolerance 12]` (per channel) | `x=focused`, `x=idle` or `x=unknown(rrggbb)` (pixel at the first scanned row); exit 2 if image missing or an x is outside the image |
| `ui-kill.ps1` | `-TargetPid <pid>` | `killed <pid>` or `not running`; exit 5 if the process is not named arvine |

ui-focus defaults are theme.rs `BORDER_FOCUS_HEX` 0x5c5c5c and `BORDER_HEX` 0x2a2a2a, read at the top
border of the panes, scanning rows YMin..YMax (default 28..52); `-Y N` scans only that row.

### ui-input actions

Separated by `;`. Coordinates are relative to the visible window frame, the same pixels as a `ui-shot` PNG.

- `move X Y`: smooth move (12 steps) plus a 1 px jiggle; rejected (exit 2) when X,Y fall outside the window
- `leave`: move the pointer just outside the window (hover only)
- `down`, `up`: left button; `down` and the wheels abort (exit 3) if the window under the cursor is not the target
- `dblclick`: left double-click at the pointer, behind the same guards as `down`
- `wheel N`, `hwheel N`: vertical or horizontal wheel, also behind the foreground guard
- `wait MS`
- `key CHORD`: modifiers `ctrl`, `shift`, `alt` then one key (letters, digits, enter, tab, esc, space,
  arrows); all modifiers are validated before any is pressed, e.g. `ctrl+shift+d`, `ctrl+space`, `enter`, `a`
- `type TEXT`: the rest of the action text, sent through SendKeys with its metacharacters escaped

## Scenario format

A scenario is a numbered list. Each step is one of:

1. launch: `ui-launch`, keep the pid
2. input: `ui-input` actions
3. shot: `ui-shot` to `<evidence>/<NN>-<name>.png`
4. assert: `ui-focus` or `ui-pixel` on that shot, compare to the expected value
5. kill: `ui-kill` the pid from step 1

## Evidence

Put everything in one folder: `<evidence>/<NN>-<name>.png` for each shot (NN is the zero-padded step
order) and `<evidence>/results.md` with one row per step: step, action, expected, actual, pass or fail.

## Rules

- Foreground guard: ui-input brings the target window forward and checks the foreground pid equals
  `-TargetPid` (3 tries, 1 s apart), and re-checks before every key, type, down and up. On
  `ABORT` (exit 3) stop, report it, and never send input anywhere else.
- Kill only the pid you launched. ui-kill refuses any process not named arvine. Never touch other arvine
  processes.
- Use a throwaway `-ArvineHome` (the default is a new temp folder), never the real one.

## Worked example

Release arvine, split, hover the first pane, check which pane is focused.

```powershell
$ev = "evidence"
$arvinePid = & .\scripts\ui\ui-launch.ps1 -Exe .\target\release\arvine.exe
& .\scripts\ui\ui-input.ps1 -TargetPid $arvinePid -Actions "key ctrl+shift+d;move 500 400;wait 500"
& .\scripts\ui\ui-shot.ps1 -TargetPid $arvinePid -Out "$ev\01-split-hover.png"
& .\scripts\ui\ui-focus.ps1 -Image "$ev\01-split-hover.png" -Xs 500,1100   # expect: 500=focused 1100=idle
& .\scripts\ui\ui-kill.ps1 -TargetPid $arvinePid
```

Record the expected and actual line in `$ev\results.md`.
