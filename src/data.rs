use std::collections::HashMap;
use std::thread;

use starship_battery::Manager as BatteryManager;
use starship_battery::State as ChargeState;
use starship_battery::units::ratio::percent;
use sysinfo::{Disks, ProcessesToUpdate, System};

pub struct Hog {
    pub key: String,
    pub name: String,
    pub pids: Vec<u32>,
    pub cpu_pct: f32,
    pub mem_pct: f64,
    pub mem_mb: f64,
    pub score: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SortKey {
    Score,
    Cpu,
    Mem,
    Name,
}

impl SortKey {
    pub fn next(self) -> SortKey {
        match self {
            SortKey::Score => SortKey::Cpu,
            SortKey::Cpu => SortKey::Mem,
            SortKey::Mem => SortKey::Name,
            SortKey::Name => SortKey::Score,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            SortKey::Score => "score",
            SortKey::Cpu => "cpu",
            SortKey::Mem => "mem",
            SortKey::Name => "name",
        }
    }
}

pub fn sort_hogs(hogs: &mut [Hog], sort: SortKey) {
    match sort {
        SortKey::Score => hogs.sort_by(|a, b| b.score.total_cmp(&a.score)),
        SortKey::Cpu => hogs.sort_by(|a, b| b.cpu_pct.total_cmp(&a.cpu_pct)),
        SortKey::Mem => hogs.sort_by(|a, b| b.mem_pct.total_cmp(&a.mem_pct)),
        SortKey::Name => hogs.sort_by(|a, b| a.key.cmp(&b.key)),
    }
}

pub struct DiskInfo {
    pub mount: String,
    pub total: u64,
    pub avail: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BatteryState {
    Charging,
    Discharging,
    Full,
    Unknown,
}

pub struct BatteryInfo {
    pub percent: f32,
    pub state: BatteryState,
}

pub struct Snapshot {
    pub hogs: Vec<Hog>,
    pub global_cpu: f32,
    pub cores: Vec<f32>,
    pub cpu_count: usize,
    pub load: (f64, f64, f64),
    pub ram_total: u64,
    pub ram_used: u64,
    pub swap_total: u64,
    pub swap_used: u64,
    pub disks: Vec<DiskInfo>,
    pub proc_count: usize,
    pub uptime: u64,
    pub battery: Option<BatteryInfo>,
}

pub struct Collector {
    pub sys: System,
    disks: Option<Disks>,
    battery: Option<BatteryManager>,
    cpu_count: usize,
}

impl Collector {
    pub fn new() -> Option<Self> {
        let mut sys = System::new().ok()?;
        let cpu_count = thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(1)
            .max(1);

        sys.refresh_processes(ProcessesToUpdate::All, true);
        sys.refresh_memory();
        sys.refresh_cpu_usage();
        thread::sleep(sysinfo::MINIMUM_CPU_UPDATE_INTERVAL);
        sys.refresh_processes(ProcessesToUpdate::All, true);
        sys.refresh_memory();
        sys.refresh_cpu_usage();

        let disks = Disks::new_with_refreshed_list().ok();
        let battery = BatteryManager::new().ok();

        Some(Self {
            sys,
            disks,
            battery,
            cpu_count,
        })
    }

    pub fn refresh(&mut self) -> Snapshot {
        self.sys.refresh_processes(ProcessesToUpdate::All, true);
        self.sys.refresh_memory();
        self.sys.refresh_cpu_usage();
        if let Some(disks) = &mut self.disks {
            disks.refresh(true);
        }
        self.snapshot()
    }

    pub fn snapshot(&self) -> Snapshot {
        let cpu_count_f = self.cpu_count as f32;
        let total_mem = self.sys.total_memory() as f64;

        let mut grouped: HashMap<String, Hog> = HashMap::new();
        for process in self.sys.processes().values() {
            let name = app_name(process);
            let key = name.to_lowercase();
            let mem_bytes = process.memory() as f64;
            let cpu_pct = process.cpu_usage() / cpu_count_f;
            let mem_pct = if total_mem > 0.0 {
                mem_bytes / total_mem * 100.0
            } else {
                0.0
            };

            let hog = grouped.entry(key.clone()).or_insert_with(|| Hog {
                key,
                name: name.clone(),
                pids: Vec::new(),
                cpu_pct: 0.0,
                mem_pct: 0.0,
                mem_mb: 0.0,
                score: 0.0,
            });

            hog.pids.push(process.pid().as_u32());
            hog.cpu_pct += cpu_pct;
            hog.mem_pct += mem_pct;
            hog.mem_mb += mem_bytes / (1024.0 * 1024.0);
        }

        let mut hogs: Vec<Hog> = grouped.into_values().collect();
        for hog in &mut hogs {
            hog.score = hog.cpu_pct + hog.mem_pct as f32;
            hog.pids.sort_unstable();
        }
        sort_hogs(&mut hogs, SortKey::Score);

        let ram_total = self.sys.total_memory();
        let ram_used = ram_total.saturating_sub(self.sys.available_memory());

        let mut disks: Vec<DiskInfo> = self
            .disks
            .iter()
            .flat_map(|disks| disks.iter())
            .filter(|disk| disk.total_space() > 0)
            .map(|disk| DiskInfo {
                mount: disk.mount_point().to_string_lossy().into_owned(),
                total: disk.total_space(),
                avail: disk.available_space(),
            })
            .collect();
        disks.sort_by_key(|disk| std::cmp::Reverse(disk.total));
        disks.dedup_by(|a, b| a.total == b.total && a.avail == b.avail);

        let load = System::load_average()
            .map(|l| (l.one, l.five, l.fifteen))
            .unwrap_or_default();

        let battery = self.battery.as_ref().and_then(|manager| {
            let mut batteries = manager.batteries().ok()?;
            let bat = batteries.next()?.ok()?;
            let state = match bat.state() {
                ChargeState::Charging => BatteryState::Charging,
                ChargeState::Discharging | ChargeState::Empty => BatteryState::Discharging,
                ChargeState::Full | ChargeState::Paused => BatteryState::Full,
                ChargeState::Unknown => BatteryState::Unknown,
            };
            Some(BatteryInfo {
                percent: bat.state_of_charge().get::<percent>(),
                state,
            })
        });

        Snapshot {
            hogs,
            global_cpu: self.sys.global_cpu_usage(),
            cores: self.sys.cpus().iter().map(|cpu| cpu.usage()).collect(),
            cpu_count: self.cpu_count,
            load,
            ram_total,
            ram_used,
            swap_total: self.sys.total_swap(),
            swap_used: self.sys.used_swap(),
            disks,
            proc_count: self.sys.processes().len(),
            uptime: System::uptime().unwrap_or(0),
            battery,
        }
    }
}

pub fn app_name(process: &sysinfo::Process) -> String {
    if let Some(exe) = process.exe() {
        let exe = exe.to_string_lossy();
        if let Some(bundle_start) = exe.find(".app/") {
            let before = &exe[..bundle_start];
            let name = before.rsplit('/').next().unwrap_or(before);
            if !name.is_empty() {
                return name.to_string();
            }
        }
    }

    let original = process.name().to_string_lossy();
    let lower = original.to_lowercase();
    if lower.len() != original.len() {
        return original.trim().to_string();
    }
    let mut end = lower.len();
    if let Some(idx) = lower.find(" helper") {
        end = idx;
    }
    if let Some(idx) = lower[..end].find(" (") {
        end = idx;
    }
    original[..end].trim().to_string()
}

pub fn human(bytes: f64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut value = bytes;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    format!("{value:.1} {}", UNITS[unit])
}

pub fn short_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "K", "M", "G", "T"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{value:.0}B")
    } else if value >= 100.0 {
        format!("{value:.0}{}", UNITS[unit])
    } else {
        format!("{value:.1}{}", UNITS[unit])
    }
}

pub fn format_uptime(seconds: u64) -> String {
    let days = seconds / 86_400;
    let hours = seconds % 86_400 / 3_600;
    let mins = seconds % 3_600 / 60;
    if days > 0 {
        format!("{days}d {hours}h")
    } else if hours > 0 {
        format!("{hours}h {mins}m")
    } else {
        format!("{mins}m")
    }
}

pub fn fit(text: &str, width: usize) -> String {
    if width == 0 {
        return String::new();
    }
    if text.chars().count() <= width {
        text.to_string()
    } else {
        let mut shortened: String = text.chars().take(width - 1).collect();
        shortened.push('…');
        shortened
    }
}
