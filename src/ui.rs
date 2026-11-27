//! Rendering. Minimal on purpose: one header, four stat panels, four graphs,
//! an event log.

use std::collections::VecDeque;

use ratatui::{
    layout::{Alignment, Constraint, Layout, Rect},
    style::{Color, Style, Stylize},
    text::{Line, Span},
    widgets::{Block, BorderType, Paragraph, RenderDirection, Sparkline},
    Frame,
};

use crate::state::{human_duration, Kind, SpeedtestStatus, State, Status};

#[derive(Debug, Clone, Copy)]
pub struct Theme {
    pub bg: Color,
    pub on_accent: Color,
    pub fg: Color,
    pub dim: Color,
    pub border: Color,
    pub accent: Color,
    pub violet: Color,
    pub good: Color,
    pub warn: Color,
    pub bad: Color,
}

impl Theme {
    pub fn new(transparent_background: bool) -> Self {
        let bg = if transparent_background { Color::Reset } else { Color::Rgb(14, 16, 24) };
        let on_accent = if transparent_background { Color::Reset } else { Color::Rgb(14, 16, 24) };
        Self {
            bg,
            on_accent,
            fg: Color::Rgb(200, 208, 232),
            dim: Color::Rgb(97, 106, 140),
            border: Color::Rgb(59, 66, 97),
            accent: Color::Rgb(122, 162, 247),
            violet: Color::Rgb(187, 154, 247),
            good: Color::Rgb(115, 218, 160),
            warn: Color::Rgb(224, 175, 104),
            bad: Color::Rgb(247, 118, 142),
        }
    }
}

const MIN_WIDTH: u16 = 60;
const MIN_HEIGHT: u16 = 22;
const LABEL: usize = 9;

pub fn draw(frame: &mut Frame, s: &State, t: &Theme) {
    let area = frame.area();
    if t.bg != Color::Reset {
        frame.render_widget(Block::new().style(Style::new().bg(t.bg).fg(t.fg)), area);
    }

    if area.width < MIN_WIDTH || area.height < MIN_HEIGHT {
        let text =
            format!("watchfi needs {MIN_WIDTH}x{MIN_HEIGHT} (now {}x{})", area.width, area.height);
        frame.render_widget(
            Paragraph::new(text).alignment(Alignment::Center).style(Style::new().fg(t.dim)),
            area,
        );
        return;
    }

    let [header, stats, graphs_top, graphs_bottom, events, footer] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(7),
        Constraint::Fill(1),
        Constraint::Fill(1),
        Constraint::Length(6),
        Constraint::Length(1),
    ])
    .areas(area);

    draw_header(frame, header, s, t);

    let [link, network] = halves(stats);
    draw_link(frame, link, s, t);
    draw_network(frame, network, s, t);

    let [down, up] = halves(graphs_top);
    graph(
        frame,
        down,
        &format!("Download  {}", rate_bps(s.rx_bps)),
        &s.down_hist,
        t.accent,
        None,
        t,
    );
    graph(frame, up, &format!("Upload  {}", rate_bps(s.tx_bps)), &s.up_hist, t.violet, None, t);

    let [latency, signal] = halves(graphs_bottom);
    let lat_title = match s.latency {
        Some(d) => format!("Latency  {} ms", d.as_millis()),
        None => "Latency  timeout".to_owned(),
    };
    let lat_color = if s.latency.is_some() { t.good } else { t.bad };
    let lat_max = s.latency_hist.iter().copied().max().unwrap_or(0).max(50);
    graph(frame, latency, &lat_title, &s.latency_hist, lat_color, Some(lat_max), t);
    let sig_title = match s.signal_dbm {
        Some(dbm) => format!("Signal  {dbm} dBm"),
        None if s.is_wireless => "Signal  n/a".to_owned(),
        None => "Signal  n/a (wired)".to_owned(),
    };
    let sig_color = if s.is_wireless { t.good } else { t.dim };
    graph(frame, signal, &sig_title, &s.signal_hist, sig_color, Some(60), t);

    draw_events(frame, events, s, t);
    draw_footer(frame, footer, s, t);
}

fn halves(area: Rect) -> [Rect; 2] {
    Layout::horizontal([Constraint::Percentage(50), Constraint::Percentage(50)]).areas(area)
}

fn panel<'a>(title: &'a str, t: &Theme) -> Block<'a> {
    Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(t.border))
        .style(Style::new().bg(t.bg).fg(t.fg))
        .title(Line::from(vec![
            Span::raw(" "),
            Span::styled(title, Style::new().fg(t.accent).bold()),
            Span::raw(" "),
        ]))
}

fn pill(text: &str, fg: Color, bg: Color) -> Span<'static> {
    Span::styled(format!(" {text} "), Style::new().fg(fg).bg(bg).bold())
}

fn label(text: &str, t: &Theme) -> Span<'static> {
    Span::styled(format!("{text:<LABEL$}"), Style::new().fg(t.dim))
}

fn val(text: impl Into<String>, color: Color) -> Span<'static> {
    Span::styled(text.into(), Style::new().fg(color))
}

fn status_color(status: Status, t: &Theme) -> Color {
    match status {
        Status::Online => t.good,
        Status::Connecting => t.warn,
        Status::Offline | Status::LinkDown => t.bad,
    }
}

fn draw_header(frame: &mut Frame, area: Rect, s: &State, t: &Theme) {
    let speed = match &s.speedtest {
        SpeedtestStatus::Idle => ("speedtest idle", t.dim),
        SpeedtestStatus::Running => ("speedtest running", t.warn),
        SpeedtestStatus::Done => ("speedtest done", t.good),
        SpeedtestStatus::Failed(_) => ("speedtest failed", t.bad),
    };
    let mut left_spans = vec![
        Span::styled("watchfi", Style::new().fg(t.accent).bold()),
        Span::styled(format!("  {}", s.iface), Style::new().fg(t.dim)),
        Span::styled(format!("  \u{b7}  {}", speed.0), Style::new().fg(speed.1)),
    ];
    if s.paused {
        left_spans.push(Span::styled("  \u{b7}  paused", Style::new().fg(t.warn).bold()));
    }
    let left = Line::from(left_spans);
    let drops_color = if s.drops == 0 { t.dim } else { t.warn };
    let status = s.status.label();
    let right = Line::from(vec![
        val(format!("drops {}  ", s.drops), drops_color),
        pill(status, t.on_accent, status_color(s.status, t)),
        Span::raw(" "),
    ]);
    let width = right.width() as u16;
    let [l, r] = Layout::horizontal([Constraint::Min(10), Constraint::Length(width)]).areas(area);
    frame.render_widget(Paragraph::new(left), l);
    frame.render_widget(Paragraph::new(right), r);
}

fn signal_level(dbm: i32, t: &Theme) -> (usize, &'static str, Color) {
    match dbm {
        d if d >= -50 => (4, "excellent", t.good),
        d if d >= -60 => (3, "good", t.good),
        d if d >= -70 => (2, "fair", t.warn),
        _ => (1, "weak", t.bad),
    }
}

fn draw_link(frame: &mut Frame, area: Rect, s: &State, t: &Theme) {
    let block = panel("Link", t);
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let state = format!(
        "{} {}  \u{b7}  {:.1}% avail",
        s.status.label(),
        human_duration(s.status_since.elapsed()),
        s.availability_pct()
    );

    if !s.is_wireless {
        let kind = if s.is_link_up() { "wired / ethernet" } else { "wired / link down" };
        let lines = vec![
            Line::from(vec![label("Type", t), val(kind, t.fg)]),
            Line::from(vec![label("Iface", t), val(s.iface.clone(), t.fg)]),
            Line::from(vec![label("Signal", t), val("n/a for wired", t.dim)]),
            Line::from(vec![label("Rate", t), val("see kernel counters below", t.dim)]),
            Line::from(vec![label("State", t), val(state, status_color(s.status, t))]),
        ];
        frame.render_widget(Paragraph::new(lines), pad(inner));
        return;
    }

    let ssid = match (&s.ssid, s.freq_mhz) {
        (Some(name), Some(mhz)) => format!("{name}  {mhz} MHz"),
        (Some(name), None) => name.clone(),
        _ => "n/a".to_owned(),
    };

    let mut signal = vec![label("Signal", t)];
    match s.signal_dbm {
        Some(dbm) => {
            let (level, text, color) = signal_level(dbm, t);
            let color = if dbm < s.signal_warn_dbm { t.warn } else { color };
            for (i, glyph) in ["\u{2582}", "\u{2584}", "\u{2586}", "\u{2588}"].iter().enumerate() {
                signal.push(Span::styled(
                    *glyph,
                    Style::new().fg(if i < level { color } else { t.border }),
                ));
            }
            signal.push(val(format!("  {dbm} dBm  {text}"), t.fg));
        }
        None => signal.push(val("n/a", t.dim)),
    }

    let mbit = |v: Option<f32>| v.map_or("-".to_owned(), |m| format!("{m:.0}"));
    let ap = match (&s.bssid, s.channel_width_mhz) {
        (Some(bssid), Some(width)) => format!("{bssid}  {width} MHz"),
        (Some(bssid), None) => bssid.clone(),
        (None, Some(width)) => format!("{width} MHz"),
        _ => "n/a".to_owned(),
    };

    let lines = vec![
        Line::from(vec![label("SSID", t), val(ssid, t.fg)]),
        Line::from(vec![label("AP", t), val(ap, t.fg)]),
        Line::from(signal),
        Line::from(vec![
            label("Rate", t),
            val(format!("rx {} \u{b7} tx {} Mbit/s", mbit(s.rx_mbit), mbit(s.tx_mbit)), t.fg),
        ]),
        Line::from(vec![label("State", t), val(state, status_color(s.status, t))]),
    ];
    frame.render_widget(Paragraph::new(lines), pad(inner));
}

fn draw_network(frame: &mut Frame, area: Rect, s: &State, t: &Theme) {
    let block = panel("Network", t);
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let latency = match s.latency {
        Some(d) => {
            let ms = d.as_millis() as u64;
            let color = if ms < 50 {
                t.good
            } else if ms < s.latency_warn_ms {
                t.warn
            } else {
                t.bad
            };
            val(format!("{ms} ms"), color)
        }
        None => val("timeout", t.bad),
    };
    let loss = s.loss_pct();
    let loss_color = if loss == 0.0 {
        t.good
    } else if loss < 5.0 {
        t.warn
    } else {
        t.bad
    };
    let bad = |n: u64| if n == 0 { t.dim } else { t.warn };
    let (test_line, test_color) = match &s.speedtest {
        SpeedtestStatus::Idle => ("press t to run".to_owned(), t.dim),
        SpeedtestStatus::Running => ("running...".to_owned(), t.warn),
        SpeedtestStatus::Done => {
            let r = s.speedtest_last.as_ref();
            let down = r.and_then(|r| r.down_bps).map(rate_bps).unwrap_or_else(|| "-".to_owned());
            let up = r.and_then(|r| r.up_bps).map(rate_bps).unwrap_or_else(|| "-".to_owned());
            let ping = r
                .and_then(|r| r.ping_ms)
                .map(|ms| format!("{ms:.0} ms"))
                .unwrap_or_else(|| "-".to_owned());
            let tool = r.map(|r| r.tool.as_str()).unwrap_or("");
            (format!("↓ {down}  ↑ {up}  ping {ping}  {tool}"), t.good)
        }
        SpeedtestStatus::Failed(err) => (format!("failed: {err}"), t.bad),
    };

    let latency_stats = match (s.latency_min_ms, s.latency_avg_ms, s.latency_max_ms) {
        (Some(min), Some(avg), Some(max)) => format!("min {min}  avg {avg:.0}  max {max} ms"),
        _ => "n/a".to_owned(),
    };

    let lines = vec![
        Line::from(vec![
            label("Speed", t),
            val(format!("\u{2193} {}", rate_bps(s.rx_bps)), t.accent),
            val("   ", t.fg),
            val(format!("\u{2191} {}", rate_bps(s.tx_bps)), t.violet),
        ]),
        Line::from(vec![
            label("Packets", t),
            val(format!("rx {:.0}/s  tx {:.0}/s", s.rx_pps, s.tx_pps), t.fg),
        ]),
        Line::from(vec![
            label("Errors", t),
            val(
                format!("{} rx \u{b7} {} tx", s.errors.0, s.errors.1),
                bad(s.errors.0 + s.errors.1),
            ),
            val("   dropped ", t.dim),
            val(format!("{} \u{b7} {}", s.dropped.0, s.dropped.1), bad(s.dropped.0 + s.dropped.1)),
        ]),
        Line::from(vec![
            label("Latency", t),
            latency,
            val("   loss ", t.dim),
            val(format!("{loss:.0}%"), loss_color),
        ]),
        Line::from(vec![label("Lat stat", t), val(latency_stats, t.dim)]),
        Line::from(vec![label("Test", t), val(test_line, test_color)]),
    ];
    frame.render_widget(Paragraph::new(lines), pad(inner));
}

fn graph(
    frame: &mut Frame,
    area: Rect,
    title: &str,
    history: &VecDeque<u64>,
    color: Color,
    max: Option<u64>,
    t: &Theme,
) {
    let block = panel(title, t);
    let inner = block.inner(area);
    frame.render_widget(block, area);

    // Newest sample on the right edge, scrolling left.
    let data: Vec<u64> = history.iter().rev().take(inner.width as usize).copied().collect();
    let mut spark = Sparkline::default()
        .data(&data)
        .direction(RenderDirection::RightToLeft)
        .style(Style::new().fg(color).bg(t.bg));
    if let Some(max) = max {
        spark = spark.max(max);
    }
    frame.render_widget(spark, inner);
}

fn draw_events(frame: &mut Frame, area: Rect, s: &State, t: &Theme) {
    let block = panel("Events", t);
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let lines: Vec<Line> = if s.events.is_empty() {
        vec![Line::from(val(" all quiet", t.dim))]
    } else {
        let skip = s.events.len().saturating_sub(inner.height as usize);
        s.events
            .iter()
            .skip(skip)
            .map(|e| {
                let color = match e.kind {
                    Kind::Good => t.good,
                    Kind::Info => t.accent,
                    Kind::Warn => t.warn,
                    Kind::Bad => t.bad,
                };
                let secs = e.at.as_secs();
                Line::from(vec![
                    val(format!(" +{:02}:{:02}  ", secs / 60 % 100, secs % 60), t.dim),
                    val("\u{25cf} ", color),
                    val(e.text.clone(), t.fg),
                ])
            })
            .collect()
    };
    frame.render_widget(Paragraph::new(lines), inner);
}

fn draw_footer(frame: &mut Frame, area: Rect, s: &State, t: &Theme) {
    let left = Line::from(vec![
        Span::styled(" t ", Style::new().fg(t.accent).bold()),
        val(" speedtest ", t.dim),
        Span::styled(" space ", Style::new().fg(t.accent).bold()),
        val(" pause ", t.dim),
        Span::styled(" r ", Style::new().fg(t.accent).bold()),
        val(" reset ", t.dim),
        Span::styled(" q ", Style::new().fg(t.accent).bold()),
        val(" quit ", t.dim),
    ]);
    let right_text = if s.paused { "paused" } else { "on-demand test" };
    let right = Line::from(val(right_text.to_owned(), t.dim));
    let width = right.width().min(area.width.saturating_sub(10) as usize) as u16;
    let [l, r] = Layout::horizontal([Constraint::Min(10), Constraint::Length(width)]).areas(area);
    frame.render_widget(Paragraph::new(left), l);
    frame.render_widget(Paragraph::new(right), r);
}

fn pad(area: Rect) -> Rect {
    Rect { x: area.x + 1, width: area.width.saturating_sub(2), ..area }
}

/// Bytes per second, human readable.
pub fn rate_bps(bps: f64) -> String {
    const UNITS: [&str; 4] = ["B/s", "KB/s", "MB/s", "GB/s"];
    let mut value = bps.max(0.0);
    let mut unit = 0;
    while value >= 1000.0 && unit < UNITS.len() - 1 {
        value /= 1000.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{value:.0} {}", UNITS[unit])
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rates_are_humanised() {
        assert_eq!(rate_bps(512.0), "512 B/s");
        assert_eq!(rate_bps(1_500.0), "1.5 KB/s");
        assert_eq!(rate_bps(2_400_000.0), "2.4 MB/s");
    }
}
