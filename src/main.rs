mod app;
mod data;
mod ui;

use std::io::{self, IsTerminal, Write};
use std::time::{Duration, Instant};

use ratatui::DefaultTerminal;
use ratatui::crossterm::event::{self, Event, KeyEventKind};
use sysinfo::{Pid, System};

use app::{App, Outcome};
use data::{BatteryState, Collector, Hog, SortKey, fit, human, sort_hogs};

fn main() {
    let mut once = false;
    let mut top: Option<usize> = None;

    for arg in std::env::args().skip(1) {
        match arg.as_str() {
            "--once" | "-o" => once = true,
            "--help" | "-h" => {
                print_help();
                return;
            }
            "--version" | "-V" => {
                println!("resource-hogs {}", env!("CARGO_PKG_VERSION"));
                return;
            }
            other => {
                if let Ok(n) = other.parse::<usize>()
                    && n >= 1
                {
                    top = Some(n);
                } else {
                    eprintln!("unknown argument: {other}\n");
                    print_help();
                    std::process::exit(2);
                }
            }
        }
    }

    let interactive = !once && io::stdout().is_terminal() && io::stdin().is_terminal();

    let Some(collector) = Collector::new() else {
        eprintln!("failed to initialize system information");
        std::process::exit(1);
    };

    if interactive {
        let mut app = App::new(collector, top);
        let mut terminal = match ratatui::try_init() {
            Ok(terminal) => terminal,
            Err(err) => {
                eprintln!("failed to initialize terminal: {err}");
                std::process::exit(1);
            }
        };
        let result = run_tui(&mut terminal, &mut app);
        ratatui::restore();
        if let Err(err) = result {
            eprintln!("terminal error: {err}");
            std::process::exit(1);
        }
    } else {
        run_once(collector, top.unwrap_or(10));
    }
}

fn print_help() {
    println!(
        "\
resource-hogs - btop-style resource monitor, grouped by app

USAGE:
    resource-hogs [N]          live TUI (N limits the groups listed)
    resource-hogs --once [N]   print a plain table and prompt to kill (default 10)
    resource-hogs -h | --help
    resource-hogs -V | --version

TUI KEYS:
    up/down, j/k   select a row
    PgUp / PgDn    page through rows
    g / G          jump to top / bottom
    s              cycle sort: score, cpu, mem, name
    space          pause / resume sampling
    r              refresh now
    x or Delete    kill selected app (asks for confirmation)
    q or Esc       quit

The plain mode is also used automatically when output is piped."
    );
}

fn run_tui(terminal: &mut DefaultTerminal, app: &mut App) -> io::Result<()> {
    loop {
        terminal.draw(|frame| ui::render(frame, app))?;

        let now = Instant::now();
        let timeout = if app.paused {
            Duration::from_millis(250)
        } else {
            app.last_refresh
                .checked_add(app.refresh_every)
                .map(|at| at.saturating_duration_since(now))
                .unwrap_or(Duration::ZERO)
                .min(Duration::from_millis(250))
        };

        if event::poll(timeout)? {
            loop {
                match event::read()? {
                    Event::Key(key) if key.kind == KeyEventKind::Press => {
                        if matches!(app.handle_key(key), Outcome::Quit) {
                            return Ok(());
                        }
                    }
                    Event::Resize(_, _) => {}
                    _ => {}
                }
                if !event::poll(Duration::from_millis(0))? {
                    break;
                }
            }
        }

        app.tick();
    }
}

fn run_once(collector: Collector, top_n: usize) {
    let snapshot = collector.snapshot();
    let mut hogs = snapshot.hogs;
    sort_hogs(&mut hogs, SortKey::Score);
    hogs.truncate(top_n.max(1));

    let ram_total = snapshot.ram_total as f64;
    let ram_used = snapshot.ram_used as f64;
    let ram_avail = ram_total - ram_used;
    let ram_used_pct = if ram_total > 0.0 {
        ram_used / ram_total * 100.0
    } else {
        0.0
    };
    println!(
        "RAM   total {:>10}  avail {:>10}  used {:>10} ({:>5.1}%)",
        human(ram_total),
        human(ram_avail),
        human(ram_used),
        ram_used_pct
    );

    if let Some(disk) = snapshot.disks.first() {
        let disk_total = disk.total as f64;
        let disk_avail = disk.avail as f64;
        let disk_used = disk_total - disk_avail;
        let disk_used_pct = if disk_total > 0.0 {
            disk_used / disk_total * 100.0
        } else {
            0.0
        };
        println!(
            "DISK  total {:>10}  avail {:>10}  used {:>10} ({:>5.1}%)",
            human(disk_total),
            human(disk_avail),
            human(disk_used),
            disk_used_pct
        );
    }

    println!(
        "CPU   {:>3} cores  usage {:>5.1}%",
        snapshot.cpu_count, snapshot.global_cpu
    );

    if let Some(bat) = &snapshot.battery {
        let state = match bat.state {
            BatteryState::Charging => "  charging",
            BatteryState::Discharging => "  discharging",
            BatteryState::Full => "  full",
            BatteryState::Unknown => "",
        };
        println!("BAT   charge {:>5.1}%{state}", bat.percent);
    }

    println!();

    println!(
        "{:>5}  {:<30}  {:>5}  {:>6}  {:>6}  {:>9}  {:>6}",
        "#", "APP", "PIDS", "CPU%", "MEM%", "MEM(MB)", "SCORE"
    );
    println!("{}", "-".repeat(78));
    for (i, hog) in hogs.iter().enumerate() {
        println!(
            "{:>5}  {:<30}  {:>5}  {:>6.1}  {:>6.1}  {:>9.1}  {:>6.1}",
            i + 1,
            fit(&hog.name, 30),
            hog.pids.len(),
            hog.cpu_pct,
            hog.mem_pct,
            hog.mem_mb,
            hog.score
        );
    }

    if let Err(err) = prompt_kill(&collector.sys, &hogs) {
        eprintln!("failed to read input: {err}");
        std::process::exit(1);
    }
}

fn prompt_kill(sys: &System, hogs: &[Hog]) -> io::Result<()> {
    let self_pid = std::process::id();

    loop {
        print!("\nPIDs or #app to kill (space or comma separated, empty to quit): ");
        io::stdout().flush()?;

        let mut line = String::new();
        if io::stdin().read_line(&mut line)? == 0 {
            println!();
            return Ok(());
        }

        if line.trim().is_empty() {
            return Ok(());
        }

        let mut targets: Vec<Target> = Vec::new();
        for part in line
            .split(|c: char| c.is_whitespace() || c == ',' || c == ';')
            .filter(|part| !part.is_empty())
        {
            let parsed = if let Some(index) = part.strip_prefix('#') {
                index
                    .parse::<usize>()
                    .ok()
                    .filter(|i| *i >= 1 && *i <= hogs.len())
                    .map(Target::App)
            } else {
                part.parse::<u32>().ok().map(Target::Pid)
            };

            match parsed {
                Some(target) => targets.push(target),
                None => eprintln!("ignoring invalid target: {part}"),
            }
        }

        if targets.is_empty() {
            eprintln!("no valid targets given");
            continue;
        }

        for target in targets {
            match target {
                Target::App(index) => kill_app(sys, &hogs[index - 1], self_pid),
                Target::Pid(pid) => kill_pid(sys, hogs, pid, self_pid),
            }
        }
    }
}

enum Target {
    Pid(u32),
    App(usize),
}

fn kill_app(sys: &System, hog: &Hog, self_pid: u32) {
    let mut killed = 0;
    let mut failed = 0;

    for &pid in &hog.pids {
        if let Some((.., ok)) = kill_one(sys, pid, self_pid) {
            if ok {
                killed += 1;
            } else {
                failed += 1;
            }
        }
    }

    let suffix = if failed > 0 {
        format!(" ({failed} failed)")
    } else {
        String::new()
    };
    println!("killed {killed} pid(s) of {}{suffix}", hog.name);
}

fn kill_pid(sys: &System, hogs: &[Hog], pid: u32, self_pid: u32) {
    let Some((name, ok)) = kill_one(sys, pid, self_pid) else {
        return;
    };

    let listed = hogs.iter().any(|hog| hog.pids.contains(&pid));
    let suffix = if listed { "" } else { " (not in list)" };

    if ok {
        println!("{pid:>6}  killed {name}{suffix}");
    } else {
        eprintln!("{pid:>6}  failed to kill {name}{suffix}");
    }
}

fn kill_one(sys: &System, pid: u32, self_pid: u32) -> Option<(String, bool)> {
    if pid == self_pid {
        eprintln!("{pid:>6}  skipped (this is resource-hogs)");
        return None;
    }
    if pid == 1 {
        eprintln!("{pid:>6}  skipped (init)");
        return None;
    }

    let Some(process) = sys.process(Pid::from_u32(pid)) else {
        eprintln!("{pid:>6}  no such process (maybe already gone)");
        return None;
    };
    let name = process.name().to_string_lossy().into_owned();
    Some((name, process.kill()))
}
