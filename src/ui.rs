use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Cell, Clear, HighlightSpacing, Paragraph, Row, Table};

use crate::app::{App, PendingKill, StatusKind};
use crate::data::{BatteryState, DiskInfo, Snapshot, fit, format_uptime, human, short_bytes};

const BG: Color = Color::Rgb(15, 18, 26);
const PANEL_BG: Color = Color::Rgb(20, 24, 34);
const HEADER_BG: Color = Color::Rgb(28, 36, 54);
const SELECT_BG: Color = Color::Rgb(38, 48, 68);
const TRACK: Color = Color::Rgb(42, 50, 66);
const BORDER: Color = Color::Rgb(58, 68, 90);
const TEXT: Color = Color::Rgb(216, 222, 233);
const DIM: Color = Color::Rgb(108, 120, 142);
const CYAN: Color = Color::Rgb(94, 200, 229);
const BLUE: Color = Color::Rgb(97, 175, 239);
const GREEN: Color = Color::Rgb(126, 201, 107);
const YELLOW: Color = Color::Rgb(230, 194, 92);
const ORANGE: Color = Color::Rgb(232, 140, 70);
const RED: Color = Color::Rgb(224, 86, 98);

const HEAT_STOPS: [(u8, u8, u8); 4] = [
    (126, 201, 107),
    (230, 194, 92),
    (232, 140, 70),
    (224, 86, 98),
];

fn bold() -> Modifier {
    Modifier::BOLD
}

fn heat(t: f32) -> Color {
    let t = if t.is_finite() {
        t.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let scaled = t * (HEAT_STOPS.len() - 1) as f32;
    let idx = (scaled.floor() as usize).min(HEAT_STOPS.len() - 2);
    let frac = scaled - idx as f32;
    let (r1, g1, b1) = HEAT_STOPS[idx];
    let (r2, g2, b2) = HEAT_STOPS[idx + 1];
    let mix = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * frac).round() as u8;
    Color::Rgb(mix(r1, r2), mix(g1, g2), mix(b1, b2))
}

fn usage_heat(pct: f32) -> Color {
    heat((pct / 50.0).clamp(0.0, 1.0))
}

fn meter(ratio: f32, width: usize) -> Vec<Span<'static>> {
    if width == 0 {
        return Vec::new();
    }
    let ratio = if ratio.is_finite() {
        ratio.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let filled = ((ratio * width as f32).round() as usize).min(width);
    let mut spans = Vec::with_capacity(width);
    for i in 0..width {
        if i < filled {
            let t = (i as f32 + 0.5) / width as f32;
            spans.push(Span::styled("█", Style::new().fg(heat(t))));
        } else {
            spans.push(Span::styled("░", Style::new().fg(TRACK)));
        }
    }
    spans
}

fn graph_lines(history: &[f32], width: usize, height: usize) -> Vec<Line<'static>> {
    const GLYPHS: [&str; 9] = [" ", "▁", "▂", "▃", "▄", "▅", "▆", "▇", "█"];
    let width = width.max(1);
    let height = height.max(1);
    let start = history.len().saturating_sub(width);
    let samples = &history[start..];
    let pad = width - samples.len();
    let total_units = height * 8;

    let mut rows: Vec<Vec<Span<'static>>> =
        (0..height).map(|_| Vec::with_capacity(width)).collect();

    for col in 0..width {
        let sample = if col < pad { 0.0 } else { samples[col - pad] };
        let ratio = if sample.is_finite() {
            (sample / 100.0).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let units = (ratio * total_units as f32).round() as usize;

        for (row, spans) in rows.iter_mut().enumerate() {
            let from_bottom = height - 1 - row;
            let cell_units = units.saturating_sub(from_bottom * 8).min(8);
            if cell_units == 0 {
                spans.push(Span::raw(" "));
            } else {
                let t = (from_bottom as f32 + 1.0) / height as f32;
                spans.push(Span::styled(GLYPHS[cell_units], Style::new().fg(heat(t))));
            }
        }
    }

    rows.into_iter().map(Line::from).collect()
}

fn panel(title: &str, color: Color) -> Block<'static> {
    Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(BORDER))
        .style(Style::new().bg(PANEL_BG).fg(TEXT))
        .title(Line::from(Span::styled(
            format!(" {title} "),
            Style::new().fg(color).add_modifier(bold()),
        )))
}

pub fn render(frame: &mut Frame, app: &mut App) {
    let area = frame.area();
    frame.render_widget(Block::new().style(Style::new().bg(BG)), area);

    if area.width < 60 || area.height < 16 {
        let lines = vec![
            Line::from(Span::styled(
                "resource-hogs",
                Style::new().fg(CYAN).add_modifier(bold()),
            ))
            .centered(),
            Line::from(""),
            Line::from(Span::styled(
                format!(
                    "terminal too small: {}x{} (need at least 60x16)",
                    area.width, area.height
                ),
                Style::new().fg(DIM),
            ))
            .centered(),
        ];
        frame.render_widget(Paragraph::new(lines).style(Style::new().bg(BG)), area);
        return;
    }

    let [header_area, body_area, footer_area] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(0),
        Constraint::Length(1),
    ])
    .areas(area);

    render_header(frame, header_area, app);
    render_footer(frame, footer_area, app);

    let desired_top = (body_area.height as u32 * 45 / 100) as u16;
    let top_h = desired_top
        .clamp(10, 15)
        .min(body_area.height.saturating_sub(5));
    let [top_area, procs_area] =
        Layout::vertical([Constraint::Length(top_h), Constraint::Min(4)]).areas(body_area);

    if top_area.width >= 70 {
        let [cpu_area, right_area] =
            Layout::horizontal([Constraint::Percentage(57), Constraint::Percentage(43)])
                .areas(top_area);
        render_cpu(frame, cpu_area, app);
        render_right(frame, right_area, &app.snapshot);
    } else {
        render_cpu(frame, top_area, app);
    }

    render_processes(frame, procs_area, app);

    if let Some(pending) = &app.confirm {
        render_confirm(frame, area, pending);
    }
}

fn render_header(frame: &mut Frame, area: Rect, app: &App) {
    let width = area.width as usize;
    let clock = chrono::Local::now().format("%H:%M:%S").to_string();
    let uptime = format_uptime(app.snapshot.uptime);

    let clock_str = format!(" {clock} ");
    let up_str = format!(" up {uptime} ");
    let battery = app.snapshot.battery.as_ref().map(|bat| {
        let percent = if bat.percent.is_finite() {
            bat.percent.clamp(0.0, 100.0)
        } else {
            0.0
        };
        let pct = percent.round() as i32;
        let charging = bat.state == BatteryState::Charging;
        let text = if charging {
            format!(" bat +{pct}% ")
        } else {
            format!(" bat {pct}% ")
        };
        let color = if charging {
            GREEN
        } else {
            heat(1.0 - percent / 100.0)
        };
        (text, color)
    });
    let battery_w = battery
        .as_ref()
        .map(|(text, _)| text.chars().count())
        .unwrap_or(0);
    let right_w = battery_w + clock_str.chars().count() + 1 + up_str.chars().count();

    let mut spans: Vec<Span<'static>> = Vec::new();
    let mut used = 0;

    spans.push(Span::styled(
        " resource-hogs ",
        Style::new().fg(BG).bg(CYAN).add_modifier(bold()),
    ));
    used += " resource-hogs ".chars().count();

    let host = fit(&app.host, 20);
    let host_w = host.chars().count();
    let candidate_w = 1 + host_w + 1;
    if used + candidate_w + right_w <= width {
        spans.push(Span::styled(
            format!(" {host} "),
            Style::new().fg(TEXT).bg(HEADER_BG).add_modifier(bold()),
        ));
        used += candidate_w;
    }

    let pad = width.saturating_sub(used + right_w);
    if pad > 0 {
        spans.push(Span::raw(" ".repeat(pad)));
    }

    if let Some((text, color)) = battery {
        spans.push(Span::styled(
            text,
            Style::new().fg(color).bg(HEADER_BG).add_modifier(bold()),
        ));
    }

    spans.push(Span::styled(
        clock_str,
        Style::new().fg(CYAN).bg(HEADER_BG).add_modifier(bold()),
    ));
    spans.push(Span::styled("│", Style::new().fg(DIM).bg(HEADER_BG)));
    spans.push(Span::styled(up_str, Style::new().fg(TEXT).bg(HEADER_BG)));

    let line = Line::from(spans).style(Style::new().bg(HEADER_BG).fg(TEXT));
    frame.render_widget(Paragraph::new(line), area);
}

fn render_footer(frame: &mut Frame, area: Rect, app: &App) {
    let width = area.width as usize;
    let hints: [(&str, &str); 6] = [
        ("q", "quit"),
        ("↑↓", "select"),
        ("s", "sort"),
        ("space", "pause"),
        ("x", "kill"),
        ("r", "refresh"),
    ];

    let (status_text, status_color) = if let Some((text, kind, _)) = &app.status {
        let color = match kind {
            StatusKind::Success => GREEN,
            StatusKind::Error => RED,
            StatusKind::Info => YELLOW,
        };
        (Some(text.clone()), color)
    } else if app.paused {
        (Some("PAUSED".to_string()), YELLOW)
    } else {
        (None, YELLOW)
    };

    let right_text = status_text.map(|text| {
        let max_w = width.saturating_sub(2);
        format!(" {} ", fit(&text, max_w))
    });
    let right_w = right_text.as_ref().map(|t| t.chars().count()).unwrap_or(0);

    let mut spans: Vec<Span<'static>> = Vec::new();
    let mut used = 0usize;

    for (key, label) in hints {
        let piece_w = key.chars().count() + 1 + label.chars().count();
        let sep_w = if spans.is_empty() { 0 } else { 2 };
        let reserve = if right_w > 0 { right_w + 2 } else { 0 };
        if used + sep_w + piece_w + reserve > width {
            break;
        }
        if !spans.is_empty() {
            spans.push(Span::styled("  ", Style::new().fg(DIM).bg(HEADER_BG)));
            used += 2;
        }
        spans.push(Span::styled(
            key,
            Style::new().fg(CYAN).bg(HEADER_BG).add_modifier(bold()),
        ));
        spans.push(Span::raw(" "));
        spans.push(Span::styled(label, Style::new().fg(DIM).bg(HEADER_BG)));
        used += piece_w;
    }

    if let Some(right) = right_text {
        let pad = width.saturating_sub(used + right_w).max(1);
        spans.push(Span::raw(" ".repeat(pad)));
        spans.push(Span::styled(
            right,
            Style::new()
                .fg(status_color)
                .bg(HEADER_BG)
                .add_modifier(bold()),
        ));
    }

    let line = Line::from(spans).style(Style::new().bg(HEADER_BG).fg(TEXT));
    frame.render_widget(Paragraph::new(line), area);
}

fn render_cpu(frame: &mut Frame, area: Rect, app: &App) {
    let block = panel("cpu", CYAN);
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let w = inner.width as usize;
    let h = inner.height as usize;
    if w == 0 || h == 0 {
        return;
    }

    let snap = &app.snapshot;
    let inner_h = h.saturating_sub(1);

    let two_cols = w >= 34;
    let cols = if two_cols { 2 } else { 1 };
    let label_w = 4usize;
    let pct_w = 6usize;
    let col_w = if two_cols { w.saturating_sub(2) / 2 } else { w };
    let bar_w = col_w.saturating_sub(label_w + 2 + pct_w);

    let mut graph_min = 3usize.min(inner_h);
    let full_capacity = inner_h.saturating_sub(graph_min) * cols;
    if snap.cores.len() > full_capacity && inner_h >= 2 {
        graph_min = inner_h.min(2);
    }
    let max_core_lines = inner_h.saturating_sub(graph_min);
    let max_cores = max_core_lines * cols;
    let shown_cores = snap.cores.len().min(max_cores);
    let core_lines = shown_cores.div_ceil(cols);
    let graph_h = inner_h.saturating_sub(core_lines);
    let truncated = shown_cores < snap.cores.len();

    let mut lines: Vec<Line<'static>> = Vec::with_capacity(h);

    let mut overview: Vec<Span<'static>> = vec![
        Span::styled("overall ", Style::new().fg(DIM)),
        Span::styled(
            format!("{:>5.1}%", snap.global_cpu),
            Style::new()
                .fg(heat((snap.global_cpu / 100.0).clamp(0.0, 1.0)))
                .add_modifier(bold()),
        ),
    ];
    let mut used = "overall ".chars().count() + 6;
    let total_cores = if snap.cores.is_empty() {
        snap.cpu_count
    } else {
        snap.cores.len()
    };
    let cores_text = if truncated {
        format!("  {shown_cores}/{total_cores} cores")
    } else {
        format!("  {total_cores} cores")
    };
    let load_text = format!(
        "  load {:.2} {:.2} {:.2}",
        snap.load.0, snap.load.1, snap.load.2
    );

    let push_load = |overview: &mut Vec<Span<'static>>, used: &mut usize| {
        if w >= 44 && *used + load_text.chars().count() <= w {
            overview.push(Span::styled("  load ", Style::new().fg(DIM)));
            overview.push(Span::styled(
                format!("{:.2} {:.2} {:.2}", snap.load.0, snap.load.1, snap.load.2),
                Style::new().fg(BLUE),
            ));
            *used += load_text.chars().count();
        }
    };
    let push_cores = |overview: &mut Vec<Span<'static>>, used: &mut usize| {
        if *used + cores_text.chars().count() <= w {
            overview.push(Span::styled(cores_text.clone(), Style::new().fg(DIM)));
            *used += cores_text.chars().count();
        }
    };

    if truncated {
        push_cores(&mut overview, &mut used);
        push_load(&mut overview, &mut used);
    } else {
        push_load(&mut overview, &mut used);
        push_cores(&mut overview, &mut used);
    }
    lines.push(Line::from(overview));

    if graph_h > 0 {
        lines.extend(graph_lines(&app.cpu_history, w, graph_h));
    }

    let mut rendered = 0usize;
    while rendered < shown_cores {
        let mut spans = core_spans(rendered, snap.cores[rendered], label_w, bar_w);
        if two_cols && rendered + 1 < shown_cores {
            spans.push(Span::raw("  "));
            spans.extend(core_spans(
                rendered + 1,
                snap.cores[rendered + 1],
                label_w,
                bar_w,
            ));
        }
        lines.push(Line::from(spans));
        rendered += cols;
    }

    lines.truncate(h);
    frame.render_widget(Paragraph::new(lines), inner);
}

fn core_spans(index: usize, pct: f32, label_w: usize, bar_w: usize) -> Vec<Span<'static>> {
    let pct = if pct.is_finite() {
        pct.clamp(0.0, 100.0)
    } else {
        0.0
    };
    let label = format!("c{index:02}");
    let mut spans = vec![Span::styled(
        format!("{label:<label_w$} "),
        Style::new().fg(DIM),
    )];
    spans.extend(meter(pct / 100.0, bar_w));
    spans.push(Span::styled(
        format!(" {:>5.1}%", pct),
        Style::new().fg(heat(pct / 100.0)),
    ));
    spans
}

fn render_right(frame: &mut Frame, area: Rect, snap: &Snapshot) {
    let h = area.height;
    let mem_h = if h >= 9 { 6 } else { h };
    let [mem_area, disk_area] =
        Layout::vertical([Constraint::Length(mem_h), Constraint::Min(0)]).areas(area);

    render_memory(frame, mem_area, snap);
    if disk_area.height >= 3 {
        render_disks(frame, disk_area, snap);
    }
}

fn render_memory(frame: &mut Frame, area: Rect, snap: &Snapshot) {
    let block = panel("memory", YELLOW);
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let w = inner.width as usize;
    let h = inner.height as usize;
    if w == 0 || h == 0 {
        return;
    }

    let long = w >= 36;
    let size = |bytes: u64| {
        if long {
            human(bytes as f64)
        } else {
            short_bytes(bytes)
        }
    };

    let ram_ratio = if snap.ram_total > 0 {
        snap.ram_used as f32 / snap.ram_total as f32
    } else {
        0.0
    };
    let swap_ratio = if snap.swap_total > 0 {
        snap.swap_used as f32 / snap.swap_total as f32
    } else {
        0.0
    };

    let mut lines: Vec<Line<'static>> = Vec::with_capacity(4);

    let mut ram_line = vec![Span::styled("ram  ", Style::new().fg(YELLOW))];
    ram_line.push(Span::styled(
        format!("{} / {}", size(snap.ram_used), size(snap.ram_total)),
        Style::new().fg(TEXT),
    ));
    ram_line.push(Span::styled(
        format!("  {:>5.1}%", ram_ratio * 100.0),
        Style::new().fg(heat(ram_ratio)).add_modifier(bold()),
    ));
    lines.push(Line::from(ram_line));
    lines.push(Line::from(meter(ram_ratio, w)));

    let mut swap_line = vec![Span::styled("swap ", Style::new().fg(YELLOW))];
    if snap.swap_total > 0 {
        swap_line.push(Span::styled(
            format!("{} / {}", size(snap.swap_used), size(snap.swap_total)),
            Style::new().fg(TEXT),
        ));
        swap_line.push(Span::styled(
            format!("  {:>5.1}%", swap_ratio * 100.0),
            Style::new().fg(heat(swap_ratio)).add_modifier(bold()),
        ));
    } else {
        swap_line.push(Span::styled("not configured", Style::new().fg(DIM)));
    }
    lines.push(Line::from(swap_line));
    lines.push(Line::from(meter(swap_ratio, w)));

    lines.truncate(h);
    frame.render_widget(Paragraph::new(lines), inner);
}

fn disk_line(disk: &DiskInfo, mount_w: usize, meter_w: usize, show_sizes: bool) -> Line<'static> {
    let used = disk.total.saturating_sub(disk.avail);
    let ratio = if disk.total > 0 {
        used as f32 / disk.total as f32
    } else {
        0.0
    };
    let mount = fit(&disk.mount, 12);

    let mut spans = vec![Span::styled(
        format!("{mount:<mount_w$}"),
        Style::new().fg(TEXT),
    )];
    spans.push(Span::raw(" "));
    spans.extend(meter(ratio, meter_w));
    spans.push(Span::raw(" "));
    spans.push(Span::styled(
        format!("{:>5.1}%", ratio * 100.0),
        Style::new().fg(heat(ratio)).add_modifier(bold()),
    ));
    if show_sizes {
        spans.push(Span::raw(" "));
        spans.push(Span::styled(
            format!("{}/{}", short_bytes(used), short_bytes(disk.total)),
            Style::new().fg(DIM),
        ));
    }
    Line::from(spans)
}

fn render_disks(frame: &mut Frame, area: Rect, snap: &Snapshot) {
    let block = panel("disks", ORANGE);
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let w = inner.width as usize;
    let h = inner.height as usize;
    if w == 0 || h == 0 {
        return;
    }
    if snap.disks.is_empty() {
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                "no disks reported",
                Style::new().fg(DIM),
            ))),
            inner,
        );
        return;
    }

    let shown = &snap.disks[..snap.disks.len().min(h)];
    let mount_w = shown
        .iter()
        .map(|disk| fit(&disk.mount, 12).chars().count())
        .max()
        .unwrap_or(1)
        .max(1);
    let pct_w = 6usize;

    let size_strings: Vec<String> = shown
        .iter()
        .map(|disk| {
            let used = disk.total.saturating_sub(disk.avail);
            format!("{}/{}", short_bytes(used), short_bytes(disk.total))
        })
        .collect();
    let size_w = size_strings
        .iter()
        .map(|s| s.chars().count())
        .max()
        .unwrap_or(0);

    let with_sizes_meter = w.saturating_sub(mount_w + 3 + pct_w + size_w);
    let show_sizes = with_sizes_meter >= 4;
    let meter_w = if show_sizes {
        with_sizes_meter
    } else {
        w.saturating_sub(mount_w + 2 + pct_w)
    };

    let lines: Vec<Line<'static>> = shown
        .iter()
        .map(|disk| disk_line(disk, mount_w, meter_w, show_sizes))
        .collect();
    frame.render_widget(Paragraph::new(lines), inner);
}

fn render_processes(frame: &mut Frame, area: Rect, app: &mut App) {
    let inner_w = area.width.saturating_sub(2) as usize;

    let show_pids = inner_w >= 74;
    let show_mem_mb = inner_w >= 54;
    let show_score_bar = inner_w >= 72;

    let mut widths: Vec<Constraint> = Vec::new();
    let mut headers: Vec<(&str, bool)> = Vec::new(); // (label, right_align)

    widths.push(Constraint::Length(3));
    headers.push(("#", true));
    widths.push(Constraint::Min(12));
    headers.push(("APP", false));
    if show_pids {
        widths.push(Constraint::Length(5));
        headers.push(("PIDS", true));
    }
    widths.push(Constraint::Length(6));
    headers.push(("CPU%", true));
    widths.push(Constraint::Length(6));
    headers.push(("MEM%", true));
    if show_mem_mb {
        widths.push(Constraint::Length(9));
        headers.push(("MEM", true));
    }
    widths.push(Constraint::Length(if show_score_bar { 14 } else { 7 }));
    headers.push(("SCORE", true));

    let fixed: usize = widths
        .iter()
        .map(|constraint| match constraint {
            Constraint::Length(n) => *n as usize,
            _ => 0,
        })
        .sum();
    let gaps = widths.len().saturating_sub(1);
    let app_w = inner_w.saturating_sub(fixed + gaps).max(1);

    let header_cells: Vec<Cell> = headers
        .iter()
        .map(|(label, right)| {
            let span = Span::styled(*label, Style::new().fg(DIM).add_modifier(bold()));
            let line = if *right {
                Line::from(span).right_aligned()
            } else {
                Line::from(span)
            };
            Cell::from(line)
        })
        .collect();
    let header = Row::new(header_cells);

    let max_score = app
        .snapshot
        .hogs
        .iter()
        .map(|hog| hog.score)
        .fold(0.0f32, f32::max);

    let mut rows: Vec<Row<'static>> = Vec::with_capacity(app.snapshot.hogs.len());
    for (i, hog) in app.snapshot.hogs.iter().enumerate() {
        let mut cells: Vec<Cell> = Vec::with_capacity(headers.len());

        cells.push(Cell::from(
            Line::from(Span::styled((i + 1).to_string(), Style::new().fg(DIM))).right_aligned(),
        ));
        cells.push(Cell::from(Line::from(Span::styled(
            fit(&hog.name, app_w),
            Style::new().fg(TEXT),
        ))));

        if show_pids {
            cells.push(Cell::from(
                Line::from(Span::styled(
                    hog.pids.len().to_string(),
                    Style::new().fg(DIM),
                ))
                .right_aligned(),
            ));
        }
        cells.push(Cell::from(
            Line::from(Span::styled(
                format!("{:.1}", hog.cpu_pct),
                Style::new().fg(usage_heat(hog.cpu_pct)),
            ))
            .right_aligned(),
        ));
        cells.push(Cell::from(
            Line::from(Span::styled(
                format!("{:.1}", hog.mem_pct),
                Style::new().fg(usage_heat(hog.mem_pct as f32)),
            ))
            .right_aligned(),
        ));
        if show_mem_mb {
            cells.push(Cell::from(
                Line::from(Span::styled(
                    human(hog.mem_mb * 1024.0 * 1024.0),
                    Style::new().fg(TEXT),
                ))
                .right_aligned(),
            ));
        }

        let mut score_spans = vec![Span::styled(
            format!("{:>5.1}", hog.score),
            Style::new().fg(usage_heat(hog.score)).add_modifier(bold()),
        )];
        if show_score_bar {
            let ratio = if max_score > 0.0 {
                hog.score / max_score
            } else {
                0.0
            };
            score_spans.push(Span::raw(" "));
            score_spans.extend(meter(ratio, 8));
        }
        cells.push(Cell::from(Line::from(score_spans).right_aligned()));

        rows.push(Row::new(cells));
    }

    let groups_label = if app.total_groups > app.snapshot.hogs.len() {
        format!(
            "showing {} of {} groups",
            app.snapshot.hogs.len(),
            app.total_groups
        )
    } else {
        format!("{} groups", app.snapshot.hogs.len())
    };
    let title = Line::from(vec![
        Span::styled(" hogs ", Style::new().fg(CYAN).add_modifier(bold())),
        Span::styled(
            format!(
                "· {} procs · {groups_label} · sorted by {} ",
                app.snapshot.proc_count,
                app.sort.label()
            ),
            Style::new().fg(DIM),
        ),
    ]);

    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(BORDER))
        .style(Style::new().bg(PANEL_BG).fg(TEXT))
        .title(title);

    let table = Table::new(rows, widths)
        .header(header)
        .block(block)
        .column_spacing(1)
        .row_highlight_style(Style::new().bg(SELECT_BG).add_modifier(bold()))
        .highlight_spacing(HighlightSpacing::Never);

    let table_state = &mut app.table_state;
    if !app.snapshot.hogs.is_empty() {
        table_state.select(Some(app.selected));
    }
    frame.render_stateful_widget(table, area, table_state);
}

fn render_confirm(frame: &mut Frame, area: Rect, pending: &PendingKill) {
    let max_name = area.width.saturating_sub(12).min(52) as usize;
    let name = fit(&pending.name, max_name.max(8));
    let width = (name.chars().count() as u16 + 8)
        .clamp(34, 58)
        .min(area.width);
    let height = 8u16.min(area.height);

    let x = area.x + area.width.saturating_sub(width) / 2;
    let y = area.y + area.height.saturating_sub(height) / 2;
    let popup = Rect::new(x, y, width, height);

    frame.render_widget(Clear, popup);

    let count = pending.pids.len();
    let noun = if count == 1 { "process" } else { "processes" };

    let lines = vec![
        Line::from(""),
        Line::from(Span::styled(
            format!("Kill {name}?"),
            Style::new().fg(TEXT).add_modifier(bold()),
        ))
        .centered(),
        Line::from(""),
        Line::from(Span::styled(
            format!("This terminates {count} {noun}."),
            Style::new().fg(DIM),
        ))
        .centered(),
        Line::from(""),
        Line::from(vec![
            Span::styled("y", Style::new().fg(RED).add_modifier(bold())),
            Span::styled(" confirm    ", Style::new().fg(TEXT)),
            Span::styled("n", Style::new().fg(CYAN).add_modifier(bold())),
            Span::styled(" cancel", Style::new().fg(DIM)),
        ])
        .centered(),
    ];

    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(RED))
        .style(Style::new().bg(PANEL_BG).fg(TEXT))
        .title(Line::from(Span::styled(
            " kill app ",
            Style::new().fg(RED).add_modifier(bold()),
        )));

    frame.render_widget(Paragraph::new(lines).block(block), popup);
}

#[cfg(test)]
mod tests {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

    use super::*;
    use crate::app::{App, Outcome};
    use crate::data::{Collector, Hog};

    fn buffer_text(backend: &TestBackend) -> String {
        let buf = backend.buffer();
        let area = buf.area;
        let mut out = String::new();
        for y in 0..area.height {
            for x in 0..area.width {
                out.push_str(buf[(x, y)].symbol());
            }
            out.push('\n');
        }
        out
    }

    fn row_bg(backend: &TestBackend, needle: &str) -> Option<Color> {
        let buf = backend.buffer();
        let area = buf.area;
        for y in 0..area.height {
            let mut line = String::new();
            for x in 0..area.width {
                line.push_str(buf[(x, y)].symbol());
            }
            if line.contains(needle) {
                return (0..area.width)
                    .map(|x| buf[(x, y)].bg)
                    .find(|bg| *bg != PANEL_BG);
            }
        }
        None
    }

    fn test_hog(name: &str, pid: u32, cpu_pct: f32, mem_pct: f64, score: f32) -> Hog {
        Hog {
            key: name.to_lowercase(),
            name: name.to_string(),
            pids: vec![pid],
            cpu_pct,
            mem_pct,
            mem_mb: mem_pct * 16.0,
            score,
        }
    }

    #[test]
    fn render_smoke_and_screens() {
        let collector = Collector::new().expect("collector");
        let mut app = App::new(collector, None);
        app.snapshot.hogs = vec![
            test_hog("Alpha App", 1001, 50.0, 10.0, 90.0),
            test_hog("Beta App", 1002, 20.0, 5.0, 50.0),
            test_hog("Gamma App", 1003, 5.0, 1.0, 20.0),
        ];
        app.total_groups = app.snapshot.hogs.len();
        app.selected = 0;
        app.table_state.select(Some(0));

        let mut terminal = Terminal::new(TestBackend::new(100, 30)).unwrap();
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        assert_eq!(row_bg(terminal.backend(), "Alpha App"), Some(SELECT_BG));

        for (w, h) in [(120, 36), (80, 24), (60, 16)] {
            let mut terminal = Terminal::new(TestBackend::new(w, h)).unwrap();
            terminal.draw(|frame| render(frame, &mut app)).unwrap();
            let text = buffer_text(terminal.backend());
            assert!(text.contains("hogs"));
            assert!(text.contains("cpu"));
        }

        let mut terminal = Terminal::new(TestBackend::new(100, 30)).unwrap();
        app.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        app.handle_key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::NONE));
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        let sorted = buffer_text(terminal.backend());
        assert!(sorted.contains("sorted by cpu"));
        let selected_name = app.selected_hog().unwrap().name.clone();
        assert_eq!(row_bg(terminal.backend(), &selected_name), Some(SELECT_BG));

        app.handle_key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE));
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        let confirm = buffer_text(terminal.backend());
        assert!(confirm.contains("Kill "));
        assert!(confirm.contains("confirm"));

        app.handle_key(KeyEvent::new(KeyCode::Char('n'), KeyModifiers::NONE));
        let mut terminal = Terminal::new(TestBackend::new(40, 10)).unwrap();
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        let tiny = buffer_text(terminal.backend());
        assert!(tiny.contains("terminal too small"));

        assert!(matches!(
            app.handle_key(KeyEvent::new(KeyCode::Char('q'), KeyModifiers::NONE)),
            Outcome::Quit
        ));
    }
}
