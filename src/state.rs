//! Derived monitoring state: rates, histories, connectivity status and events.

use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

use crate::{
    config::Config,
    sample::{Counters, Msg, Probe, Sample},
    speedtest::SpeedtestResult,
};

const HISTORY: usize = 300;
const EVENT_CAPACITY: usize = 100;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Connecting,
    Online,
    Offline,
    LinkDown,
}

impl Status {
    pub fn label(self) -> &'static str {
        match self {
            Status::Connecting => "connecting",
            Status::Online => "online",
            Status::Offline => "no internet",
            Status::LinkDown => "link down",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Good,
    Info,
    Warn,
    Bad,
}

#[derive(Debug, Clone)]
pub struct Event {
    pub at: Duration,
    pub kind: Kind,
    pub text: String,
}

pub struct State {
    pub iface: String,
    pub is_wireless: bool,
    pub paused: bool,
    pub status: Status,
    pub status_since: Instant,
    pub drops: u32,
    pub events: VecDeque<Event>,

    pub ssid: Option<String>,
    pub bssid: Option<String>,
    pub freq_mhz: Option<u32>,
    pub channel_width_mhz: Option<u32>,
    pub signal_dbm: Option<i32>,
    pub rx_mbit: Option<f32>,
    pub tx_mbit: Option<f32>,

    pub rx_bps: f64,
    pub tx_bps: f64,
    pub rx_pps: f64,
    pub tx_pps: f64,
    /// Error / drop totals since watchfi started: (rx, tx).
    pub errors: (u64, u64),
    pub dropped: (u64, u64),

    pub latency: Option<Duration>,
    pub latency_min_ms: Option<u64>,
    pub latency_avg_ms: Option<f64>,
    pub latency_max_ms: Option<u64>,
    pub down_hist: VecDeque<u64>,
    pub up_hist: VecDeque<u64>,
    pub latency_hist: VecDeque<u64>,
    pub signal_hist: VecDeque<u64>,

    pub speedtest: SpeedtestStatus,
    pub speedtest_last: Option<SpeedtestResult>,
    pub signal_warn_dbm: i32,
    pub latency_warn_ms: u64,

    started: Instant,
    link_up: bool,
    fails: u32,
    fails_for_offline: u32,
    probes: u64,
    probes_ok: u64,
    latency_sum_ms: u64,
    latency_count: u64,
    window: VecDeque<bool>,
    loss_window: usize,
    outage_start: Option<Instant>,
    prev: Option<Sample>,
    base: Option<Counters>,
    signal_warned: bool,
    latency_warned: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SpeedtestStatus {
    Idle,
    Running,
    Done,
    Failed(String),
}

impl State {
    pub fn new(iface: String, config: &Config) -> Self {
        let now = Instant::now();
        let is_wireless = crate::sample::is_wireless(&iface);
        Self {
            iface,
            is_wireless,
            paused: false,
            status: Status::Connecting,
            status_since: now,
            drops: 0,
            events: VecDeque::new(),
            ssid: None,
            bssid: None,
            freq_mhz: None,
            channel_width_mhz: None,
            signal_dbm: None,
            rx_mbit: None,
            tx_mbit: None,
            rx_bps: 0.0,
            tx_bps: 0.0,
            rx_pps: 0.0,
            tx_pps: 0.0,
            errors: (0, 0),
            dropped: (0, 0),
            latency: None,
            latency_min_ms: None,
            latency_avg_ms: None,
            latency_max_ms: None,
            down_hist: VecDeque::new(),
            up_hist: VecDeque::new(),
            latency_hist: VecDeque::new(),
            signal_hist: VecDeque::new(),
            speedtest: SpeedtestStatus::Idle,
            speedtest_last: None,
            signal_warn_dbm: config.signal_warn_dbm,
            latency_warn_ms: config.latency_warn_ms,
            started: now,
            link_up: true,
            fails: 0,
            fails_for_offline: config.fails_for_offline.max(1),
            probes: 0,
            probes_ok: 0,
            latency_sum_ms: 0,
            latency_count: 0,
            window: VecDeque::new(),
            loss_window: config.loss_window.max(1),
            outage_start: None,
            prev: None,
            base: None,
            signal_warned: false,
            latency_warned: false,
        }
    }

    /// Packet loss over the last minute of probes, in percent.
    pub fn loss_pct(&self) -> f64 {
        if self.window.is_empty() {
            return 0.0;
        }
        let lost = self.window.iter().filter(|ok| !**ok).count();
        lost as f64 * 100.0 / self.window.len() as f64
    }

    /// Share of probes that succeeded since start, in percent.
    pub fn availability_pct(&self) -> f64 {
        if self.probes == 0 {
            return 100.0;
        }
        self.probes_ok as f64 * 100.0 / self.probes as f64
    }

    pub fn apply(&mut self, msg: Msg) {
        match msg {
            Msg::Sample(sample) => self.on_sample(sample),
            Msg::Probe(probe) => self.on_probe(probe),
            Msg::Speedtest(result) => self.finish_speedtest(result),
        }
        self.update_status();
    }

    pub fn toggle_pause(&mut self) {
        self.paused = !self.paused;
        let text = if self.paused { "paused" } else { "resumed" };
        self.log(Kind::Info, text.into());
    }

    pub fn reset_stats(&mut self) {
        self.drops = 0;
        self.probes = 0;
        self.probes_ok = 0;
        self.fails = 0;
        self.window.clear();
        self.errors = (0, 0);
        self.dropped = (0, 0);
        self.rx_bps = 0.0;
        self.tx_bps = 0.0;
        self.rx_pps = 0.0;
        self.tx_pps = 0.0;
        self.latency = None;
        self.latency_min_ms = None;
        self.latency_avg_ms = None;
        self.latency_max_ms = None;
        self.latency_sum_ms = 0;
        self.latency_count = 0;
        self.down_hist.clear();
        self.up_hist.clear();
        self.latency_hist.clear();
        self.signal_hist.clear();
        self.events.clear();
        self.outage_start = None;
        self.prev = None;
        self.base = None;
        self.signal_warned = false;
        self.latency_warned = false;
        self.started = Instant::now();
        self.status_since = Instant::now();
        self.log(Kind::Info, "stats reset".into());
    }

    pub fn is_link_up(&self) -> bool {
        self.link_up
    }

    pub fn start_speedtest(&mut self) {
        self.speedtest = SpeedtestStatus::Running;
        self.log(Kind::Info, "speed test started".into());
    }

    pub fn finish_speedtest(&mut self, result: Result<SpeedtestResult, String>) {
        match result {
            Ok(r) => {
                let down = r.down_bps.map(crate::ui::rate_bps).unwrap_or_else(|| "-".to_owned());
                let up = r.up_bps.map(crate::ui::rate_bps).unwrap_or_else(|| "-".to_owned());
                let ping =
                    r.ping_ms.map(|ms| format!("{ms:.0} ms")).unwrap_or_else(|| "-".to_owned());
                self.log(
                    Kind::Good,
                    format!("speed test ({}) down {down} up {up} ping {ping}", r.tool),
                );
                self.speedtest_last = Some(r);
                self.speedtest = SpeedtestStatus::Done;
            }
            Err(err) => {
                self.log(Kind::Warn, format!("speed test failed: {err}"));
                self.speedtest = SpeedtestStatus::Failed(err);
            }
        }
    }

    fn on_sample(&mut self, s: Sample) {
        self.link_up = s.link_up;
        if s.ssid != self.ssid {
            if let Some(ssid) = &s.ssid {
                self.log(Kind::Info, format!("associated with {ssid}"));
            }
            self.ssid = s.ssid.clone();
        }
        self.bssid = s.bssid.clone();
        self.freq_mhz = s.freq_mhz;
        self.channel_width_mhz = s.channel_width_mhz;
        self.signal_dbm = s.signal_dbm;
        self.rx_mbit = s.rx_mbit;
        self.tx_mbit = s.tx_mbit;
        if let Some(dbm) = s.signal_dbm {
            push(&mut self.signal_hist, (dbm + 100).clamp(0, 60) as u64);
            if dbm < self.signal_warn_dbm {
                if !self.signal_warned {
                    self.log(Kind::Warn, format!("signal weak: {dbm} dBm"));
                    self.signal_warned = true;
                }
            } else if self.signal_warned {
                self.log(Kind::Good, format!("signal recovered: {dbm} dBm"));
                self.signal_warned = false;
            }
        }

        if let Some(cur) = s.counters {
            let base = *self.base.get_or_insert(cur);
            self.errors = (
                cur.rx_errors.saturating_sub(base.rx_errors),
                cur.tx_errors.saturating_sub(base.tx_errors),
            );
            self.dropped = (
                cur.rx_dropped.saturating_sub(base.rx_dropped),
                cur.tx_dropped.saturating_sub(base.tx_dropped),
            );

            if let Some((prev_at, prev)) =
                self.prev.as_ref().and_then(|p| Some((p.at, p.counters?)))
            {
                let dt = s.at.duration_since(prev_at).as_secs_f64().max(0.001);
                let rate = |now: u64, before: u64| now.saturating_sub(before) as f64 / dt;
                self.rx_bps = rate(cur.rx_bytes, prev.rx_bytes);
                self.tx_bps = rate(cur.tx_bytes, prev.tx_bytes);
                self.rx_pps = rate(cur.rx_packets, prev.rx_packets);
                self.tx_pps = rate(cur.tx_packets, prev.tx_packets);
                push(&mut self.down_hist, self.rx_bps as u64);
                push(&mut self.up_hist, self.tx_bps as u64);
            }
        }
        self.prev = Some(s);
    }

    fn on_probe(&mut self, p: Probe) {
        self.probes += 1;
        if self.window.len() == self.loss_window {
            self.window.pop_front();
        }
        self.window.push_back(p.ok);
        if p.ok {
            self.probes_ok += 1;
            self.fails = 0;
            self.latency = Some(p.latency);
            let ms = p.latency.as_millis() as u64;
            push(&mut self.latency_hist, ms);
            self.latency_min_ms = Some(self.latency_min_ms.map_or(ms, |m| m.min(ms)));
            self.latency_max_ms = Some(self.latency_max_ms.map_or(ms, |m| m.max(ms)));
            self.latency_sum_ms = self.latency_sum_ms.saturating_add(ms);
            self.latency_count = self.latency_count.saturating_add(1);
            self.latency_avg_ms =
                Some(self.latency_sum_ms as f64 / self.latency_count.max(1) as f64);
            if ms >= self.latency_warn_ms {
                if !self.latency_warned {
                    self.log(Kind::Warn, format!("latency high: {ms} ms"));
                    self.latency_warned = true;
                }
            } else if self.latency_warned {
                self.log(Kind::Good, format!("latency recovered: {ms} ms"));
                self.latency_warned = false;
            }
        } else {
            self.fails += 1;
            self.latency = None;
            push(&mut self.latency_hist, 0);
        }
    }

    fn update_status(&mut self) {
        let new = if !self.link_up {
            Status::LinkDown
        } else if self.fails >= self.fails_for_offline {
            Status::Offline
        } else if self.probes == 0 {
            Status::Connecting
        } else {
            Status::Online
        };
        let old = self.status;
        if new == old {
            return;
        }
        self.status = new;
        self.status_since = Instant::now();

        let outage = self.outage_start.map(|t| t.elapsed());
        match (old, new) {
            (Status::Connecting, Status::Online) => self.log(Kind::Good, "online".into()),
            (_, Status::Online) => {
                let took = outage.map(human_duration).unwrap_or_default();
                self.outage_start = None;
                self.log(Kind::Good, format!("back online after {took}"));
            }
            (Status::Online | Status::Connecting, Status::Offline) => {
                self.begin_outage();
                self.log(Kind::Bad, "internet unreachable".into());
            }
            (Status::Online | Status::Connecting, Status::LinkDown) => {
                self.begin_outage();
                self.log(Kind::Bad, "wifi link down".into());
            }
            (Status::LinkDown, Status::Offline) => {
                self.log(Kind::Warn, "wifi link up, still no internet".into());
            }
            (Status::Offline, Status::LinkDown) => self.log(Kind::Bad, "wifi link down".into()),
            _ => {}
        }
    }

    fn begin_outage(&mut self) {
        self.drops += 1;
        self.outage_start = Some(Instant::now());
    }

    fn log(&mut self, kind: Kind, text: String) {
        if self.events.len() == EVENT_CAPACITY {
            self.events.pop_front();
        }
        self.events.push_back(Event { at: self.started.elapsed(), kind, text });
    }
}

fn push(history: &mut VecDeque<u64>, value: u64) {
    if history.len() == HISTORY {
        history.pop_front();
    }
    history.push_back(value);
}

pub fn human_duration(d: Duration) -> String {
    let s = d.as_secs();
    match s {
        0..=59 => format!("{s}s"),
        60..=3599 => format!("{}m {:02}s", s / 60, s % 60),
        _ => format!("{}h {:02}m", s / 3600, s / 60 % 60),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn probe(ok: bool) -> Msg {
        Msg::Probe(Probe { ok, latency: Duration::from_millis(20) })
    }

    #[test]
    fn goes_online_after_first_good_probe() {
        let mut s = State::new("wlan0".into(), &Config::default());
        s.apply(probe(true));
        assert_eq!(s.status, Status::Online);
    }

    #[test]
    fn two_failures_mark_offline_and_count_a_drop() {
        let mut s = State::new("wlan0".into(), &Config::default());
        s.apply(probe(true));
        s.apply(probe(false));
        assert_eq!(s.status, Status::Online, "a single miss is tolerated");
        s.apply(probe(false));
        assert_eq!(s.status, Status::Offline);
        assert_eq!(s.drops, 1);
        s.apply(probe(true));
        assert_eq!(s.status, Status::Online);
        assert!(s.events.back().unwrap().text.starts_with("back online"));
    }

    #[test]
    fn loss_is_computed_over_the_window() {
        let mut s = State::new("wlan0".into(), &Config::default());
        for ok in [true, true, true, false] {
            s.apply(probe(ok));
        }
        assert!((s.loss_pct() - 25.0).abs() < f64::EPSILON);
    }

    #[test]
    fn durations_are_human() {
        assert_eq!(human_duration(Duration::from_secs(9)), "9s");
        assert_eq!(human_duration(Duration::from_secs(125)), "2m 05s");
        assert_eq!(human_duration(Duration::from_secs(7500)), "2h 05m");
    }
}
