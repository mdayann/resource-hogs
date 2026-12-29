# resource-hogs

[![Check](https://github.com/mdayann/resource-hogs/actions/workflows/check.yml/badge.svg)](https://github.com/mdayann/resource-hogs/actions/workflows/check.yml)

A btop-style live terminal monitor that lists the top resource-consuming apps on this
machine, ranked by a combined CPU + RAM score. Processes are grouped per app, so e.g. all
of Brave Browser's helper/renderer processes appear as a single row.

<img width="1498" height="878" alt="image" src="https://github.com/user-attachments/assets/f0e2df4e-bff1-4e2d-a13a-24b6942c11ce" />


## Usage

```sh
resource-hogs            # live TUI
resource-hogs 20         # live TUI, limit the list to 20 groups
resource-hogs --once     # plain table + kill prompt (top 10)
resource-hogs --once 20  # plain table, top 20
```

Install the binary:

```sh
cargo install --path .
resource-hogs
```

## Live TUI

The TUI shows gradient meters and history graphs for CPU, memory, and disks above the
ranked app list. When a battery is present, the header also shows its charge level (`+`
while charging). It refreshes every second. When stdout/stdin is not a terminal (for
example, output is piped), `resource-hogs` automatically falls back to the plain
`--once` output.

| Key           | Action                                              |
| ------------- | --------------------------------------------------- |
| `↑`/`↓`, `j`/`k` | Select a row                                     |
| `PgUp`/`PgDn` | Page through rows                                   |
| `g` / `G`     | Jump to top / bottom                                |
| `s`           | Cycle sort: score → cpu → mem → name                |
| `space`       | Pause / resume sampling                             |
| `r`           | Refresh now                                         |
| `x` / `Delete` | Kill the selected app (asks for `y`/`n` confirmation) |
| `q` / `Esc`   | Quit                                                |

The CPU panel shows overall usage, load average, a history graph, and per-core meters.
Killing an app terminates every process in that group. `resource-hogs` itself and PID 1
are never killed. The layout adapts to narrower terminals and needs at least 60×16 to
render the full UI.

## Plain mode (`--once`)

The summary lines above the table show RAM, disk, CPU, and battery (when present) usage.
After the table is printed, enter one or more PIDs or `#app` row numbers (space or comma
separated) to kill them, for example:

```
PIDs or #app to kill (space or comma separated, empty to quit): #1 5678
```

`#1` kills every process belonging to row 1. Plain numbers are treated as PIDs. Press
Enter on an empty line (or Ctrl-D) to exit. `resource-hogs` itself and PID 1 are never
killed.

## Grouping

On macOS each process is mapped to its enclosing `.app` bundle, so
`Brave Browser Helper (Renderer)` and friends roll up into `Brave Browser`. Binaries
outside a bundle are grouped by name with ` helper` and ` (...)` suffixes stripped.

## Columns

| Column    | Meaning                                                               |
| --------- | --------------------------------------------------------------------- |
| `#`       | Row number, usable as `#N` in the plain-mode kill prompt.             |
| `APP`     | App name (grouped).                                                   |
| `PIDS`    | How many processes are in this group.                                 |
| `CPU%`    | Summed share of the whole machine's CPU (all cores = 100%).           |
| `MEM%`    | Summed resident memory as a percentage of total RAM.                  |
| `MEM`     | Summed resident memory (human-readable in TUI, MiB in plain mode).    |
| `SCORE`   | `CPU% + MEM%` — the ranking key.                                      |

Narrow terminals drop `PIDS` and `MEM` from the TUI table so the app name and scores stay
readable. CPU usage is sampled twice ~200 ms apart at startup because the first reading is
always 0; afterwards it is computed between refreshes.
