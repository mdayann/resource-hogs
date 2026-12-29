use std::time::{Duration, Instant};

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::widgets::TableState;
use sysinfo::Pid;

use crate::data::{Collector, Hog, Snapshot, SortKey, sort_hogs};

const HISTORY_CAP: usize = 300;
const STATUS_TTL: Duration = Duration::from_secs(5);

pub enum Outcome {
    Continue,
    Quit,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum StatusKind {
    Success,
    Error,
    Info,
}

pub struct PendingKill {
    pub name: String,
    pub pids: Vec<u32>,
}

pub struct App {
    pub collector: Collector,
    pub snapshot: Snapshot,
    pub total_groups: usize,
    pub selected: usize,
    pub table_state: TableState,
    pub sort: SortKey,
    pub cpu_history: Vec<f32>,
    pub paused: bool,
    pub confirm: Option<PendingKill>,
    pub status: Option<(String, StatusKind, Instant)>,
    pub host: String,
    pub last_refresh: Instant,
    pub refresh_every: Duration,
    max_rows: Option<usize>,
}

impl App {
    pub fn new(collector: Collector, max_rows: Option<usize>) -> Self {
        let mut snapshot = collector.snapshot();
        let total_groups = snapshot.hogs.len();
        sort_hogs(&mut snapshot.hogs, SortKey::Score);
        if let Some(max) = max_rows {
            snapshot.hogs.truncate(max.max(1));
        }
        let initial_cpu = snapshot.global_cpu;
        let host = sysinfo::System::host_name().unwrap_or_else(|_| "localhost".to_string());

        let mut table_state = TableState::default();
        if !snapshot.hogs.is_empty() {
            table_state.select(Some(0));
        }

        Self {
            collector,
            snapshot,
            total_groups,
            selected: 0,
            table_state,
            sort: SortKey::Score,
            cpu_history: vec![initial_cpu; HISTORY_CAP],
            paused: false,
            confirm: None,
            status: None,
            host,
            last_refresh: Instant::now(),
            refresh_every: Duration::from_secs(1),
            max_rows,
        }
    }

    pub fn selected_hog(&self) -> Option<&Hog> {
        self.snapshot.hogs.get(self.selected)
    }

    fn set_status(&mut self, text: impl Into<String>, kind: StatusKind) {
        self.status = Some((text.into(), kind, Instant::now()));
    }

    pub fn expire_status(&mut self) {
        if let Some((_, _, at)) = &self.status
            && at.elapsed() >= STATUS_TTL
        {
            self.status = None;
        }
    }

    pub fn refresh(&mut self) {
        let selected_key = self.selected_hog().map(|hog| hog.key.clone());
        let snapshot = self.collector.refresh();
        self.apply_snapshot(snapshot, selected_key);
        self.last_refresh = Instant::now();
    }

    fn apply_snapshot(&mut self, mut snapshot: Snapshot, selected_key: Option<String>) {
        self.total_groups = snapshot.hogs.len();
        sort_hogs(&mut snapshot.hogs, self.sort);
        if let Some(max) = self.max_rows {
            snapshot.hogs.truncate(max.max(1));
        }

        self.cpu_history.push(snapshot.global_cpu);
        if self.cpu_history.len() > HISTORY_CAP {
            let overflow = self.cpu_history.len() - HISTORY_CAP;
            self.cpu_history.drain(..overflow);
        }

        self.snapshot = snapshot;
        self.sync_selection(selected_key);
    }

    fn sync_selection(&mut self, key: Option<String>) {
        let len = self.snapshot.hogs.len();
        if len == 0 {
            self.selected = 0;
            self.table_state.select(None);
            return;
        }
        let found = key.and_then(|key| self.snapshot.hogs.iter().position(|hog| hog.key == key));
        self.selected = found.unwrap_or_else(|| self.selected.min(len - 1));
        self.table_state.select(Some(self.selected));
    }

    pub fn tick(&mut self) {
        self.expire_status();
        if !self.paused && self.last_refresh.elapsed() >= self.refresh_every {
            self.refresh();
        }
    }

    fn move_selection(&mut self, delta: i64) {
        let len = self.snapshot.hogs.len();
        if len == 0 {
            return;
        }
        let next = (self.selected as i64 + delta).clamp(0, len as i64 - 1) as usize;
        self.selected = next;
        self.table_state.select(Some(next));
    }

    fn cycle_sort(&mut self) {
        let key = self.selected_hog().map(|hog| hog.key.clone());
        self.sort = self.sort.next();
        sort_hogs(&mut self.snapshot.hogs, self.sort);
        if let Some(max) = self.max_rows {
            self.snapshot.hogs.truncate(max.max(1));
        }
        self.sync_selection(key);
        self.set_status(format!("sorted by {}", self.sort.label()), StatusKind::Info);
    }

    fn toggle_pause(&mut self) {
        self.paused = !self.paused;
        if self.paused {
            self.set_status("paused", StatusKind::Info);
        } else {
            self.refresh();
            self.set_status("resumed", StatusKind::Info);
        }
    }

    fn request_kill(&mut self) {
        if let Some(hog) = self.selected_hog() {
            if hog.pids.is_empty() {
                return;
            }
            self.confirm = Some(PendingKill {
                name: hog.name.clone(),
                pids: hog.pids.clone(),
            });
        }
    }

    fn confirm_kill(&mut self) {
        let Some(pending) = self.confirm.take() else {
            return;
        };
        let self_pid = std::process::id();
        let mut killed = 0usize;
        let mut failed = 0usize;

        for &pid in &pending.pids {
            if pid == self_pid || pid == 1 {
                continue;
            }
            if let Some(process) = self.collector.sys.process(Pid::from_u32(pid)) {
                if process.kill() {
                    killed += 1;
                } else {
                    failed += 1;
                }
            }
        }

        if killed == 0 && failed == 0 {
            self.set_status(
                format!("no matching processes left for {}", pending.name),
                StatusKind::Info,
            );
        } else {
            let mut msg = format!("killed {killed} pid(s) of {}", pending.name);
            if failed > 0 {
                msg.push_str(&format!(" ({failed} failed)"));
            }
            let kind = if failed > 0 {
                StatusKind::Error
            } else {
                StatusKind::Success
            };
            self.set_status(msg, kind);
        }

        self.refresh();
    }

    pub fn handle_key(&mut self, key: KeyEvent) -> Outcome {
        if key.modifiers.contains(KeyModifiers::CONTROL)
            && matches!(key.code, KeyCode::Char('c') | KeyCode::Char('C'))
        {
            return Outcome::Quit;
        }

        if self.confirm.is_some() {
            match key.code {
                KeyCode::Char('y') | KeyCode::Char('Y') => self.confirm_kill(),
                KeyCode::Char('n') | KeyCode::Char('N') | KeyCode::Esc | KeyCode::Char('q') => {
                    self.confirm = None;
                }
                _ => {}
            }
            return Outcome::Continue;
        }

        match key.code {
            KeyCode::Char('q') | KeyCode::Esc => return Outcome::Quit,
            KeyCode::Down | KeyCode::Char('j') => self.move_selection(1),
            KeyCode::Up | KeyCode::Char('k') => self.move_selection(-1),
            KeyCode::PageDown => self.move_selection(10),
            KeyCode::PageUp => self.move_selection(-10),
            KeyCode::Home | KeyCode::Char('g') => self.move_selection(-(i64::MAX / 2)),
            KeyCode::End | KeyCode::Char('G') => self.move_selection(i64::MAX / 2),
            KeyCode::Char('s') => self.cycle_sort(),
            KeyCode::Char('r') => {
                self.refresh();
                self.set_status("refreshed", StatusKind::Info);
            }
            KeyCode::Char(' ') => self.toggle_pause(),
            KeyCode::Char('x') | KeyCode::Delete => self.request_kill(),
            _ => {}
        }

        Outcome::Continue
    }
}
