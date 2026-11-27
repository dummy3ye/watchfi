//! Data collection. Two threads feed the UI: one reads kernel counters and
//! link info every second, the other probes internet reachability.

use std::{
    fs,
    io::ErrorKind,
    net::{SocketAddr, TcpStream},
    process::Command,
    sync::mpsc::Sender,
    thread,
    time::{Duration, Instant},
};

const INTERVAL: Duration = Duration::from_secs(1);
const PROBE_TIMEOUT: Duration = Duration::from_millis(1000);

pub enum Msg {
    Sample(Sample),
    Probe(Probe),
    Speedtest(Result<crate::speedtest::SpeedtestResult, String>),
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Counters {
    pub rx_bytes: u64,
    pub rx_packets: u64,
    pub rx_errors: u64,
    pub rx_dropped: u64,
    pub tx_bytes: u64,
    pub tx_packets: u64,
    pub tx_errors: u64,
    pub tx_dropped: u64,
}

#[derive(Debug, Clone)]
pub struct Sample {
    pub at: Instant,
    pub link_up: bool,
    pub counters: Option<Counters>,
    pub signal_dbm: Option<i32>,
    pub ssid: Option<String>,
    pub bssid: Option<String>,
    pub freq_mhz: Option<u32>,
    pub channel_width_mhz: Option<u32>,
    pub rx_mbit: Option<f32>,
    pub tx_mbit: Option<f32>,
}

#[derive(Debug, Clone, Copy)]
pub struct Probe {
    pub ok: bool,
    pub latency: Duration,
}

pub fn find_wifi_interface() -> Option<String> {
    let mut names: Vec<String> = fs::read_dir("/sys/class/net")
        .ok()?
        .filter_map(Result::ok)
        .filter(|entry| entry.path().join("wireless").exists())
        .filter_map(|entry| entry.file_name().into_string().ok())
        .collect();
    names.sort();
    names.into_iter().next()
}

pub fn spawn(iface: String, tx: Sender<Msg>, probe_targets: Vec<String>, probe_interval: Duration) {
    let sample_tx = tx.clone();
    thread::spawn(move || loop {
        if sample_tx.send(Msg::Sample(sample(&iface))).is_err() {
            break;
        }
        thread::sleep(INTERVAL);
    });
    thread::spawn(move || loop {
        if tx.send(Msg::Probe(probe(&probe_targets))).is_err() {
            break;
        }
        thread::sleep(probe_interval);
    });
}

fn sample(iface: &str) -> Sample {
    let link = read_link(iface);
    Sample {
        at: Instant::now(),
        link_up: matches!(
            fs::read_to_string(format!("/sys/class/net/{iface}/operstate"))
                .as_deref()
                .map(str::trim),
            Ok("up" | "unknown")
        ),
        counters: read_counters(iface),
        signal_dbm: link.signal_dbm.or_else(|| proc_signal(iface)),
        ssid: link.ssid,
        bssid: link.bssid,
        freq_mhz: link.freq_mhz,
        channel_width_mhz: link.channel_width_mhz,
        rx_mbit: link.rx_mbit,
        tx_mbit: link.tx_mbit,
    }
}

fn read_counters(iface: &str) -> Option<Counters> {
    let text = fs::read_to_string("/proc/net/dev").ok()?;
    for line in text.lines().skip(2) {
        let Some((name, rest)) = line.split_once(':') else { continue };
        if name.trim() != iface {
            continue;
        }
        let v: Vec<u64> = rest.split_whitespace().filter_map(|x| x.parse().ok()).collect();
        if v.len() < 12 {
            return None;
        }
        return Some(Counters {
            rx_bytes: v[0],
            rx_packets: v[1],
            rx_errors: v[2],
            rx_dropped: v[3],
            tx_bytes: v[8],
            tx_packets: v[9],
            tx_errors: v[10],
            tx_dropped: v[11],
        });
    }
    None
}

/// Signal level from /proc/net/wireless (fallback when `iw` is unavailable).
fn proc_signal(iface: &str) -> Option<i32> {
    let text = fs::read_to_string("/proc/net/wireless").ok()?;
    for line in text.lines().skip(2) {
        let Some((name, rest)) = line.split_once(':') else { continue };
        if name.trim() != iface {
            continue;
        }
        let level = rest.split_whitespace().nth(2)?.trim_end_matches('.').parse::<i32>().ok()?;
        return Some(if level > 0 { level - 256 } else { level });
    }
    None
}

#[derive(Default)]
struct Link {
    ssid: Option<String>,
    bssid: Option<String>,
    freq_mhz: Option<u32>,
    channel_width_mhz: Option<u32>,
    signal_dbm: Option<i32>,
    rx_mbit: Option<f32>,
    tx_mbit: Option<f32>,
}

pub fn is_wireless(iface: &str) -> bool {
    std::path::Path::new(&format!("/sys/class/net/{iface}/wireless")).exists()
}

pub fn find_interface() -> Option<String> {
    find_wifi_interface().or_else(find_wired_interface)
}

fn find_wired_interface() -> Option<String> {
    let mut names: Vec<String> = fs::read_dir("/sys/class/net")
        .ok()?
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            if name == "lo" || is_wireless(&name) {
                return None;
            }
            let path = entry.path();
            let iface_type = fs::read_to_string(path.join("type")).ok()?;
            if iface_type.trim() != "1" {
                return None;
            }
            let operstate = fs::read_to_string(path.join("operstate")).ok()?;
            matches!(operstate.trim(), "up" | "unknown").then_some(name)
        })
        .collect();
    names.sort();
    names.into_iter().next()
}

/// Parse `iw dev <iface> link`. Missing `iw` simply yields an empty result.
fn read_link(iface: &str) -> Link {
    let Ok(out) = Command::new("iw").args(["dev", iface, "link"]).output() else {
        return Link::default();
    };
    parse_iw(&String::from_utf8_lossy(&out.stdout))
}

fn parse_iw(text: &str) -> Link {
    let first = |v: &str| v.split_whitespace().next().map(str::to_owned);
    let mut link = Link::default();
    for line in text.lines().map(str::trim) {
        if let Some(v) = line.strip_prefix("Connected to ") {
            link.bssid = first(v.trim()).map(|s| s.to_owned());
        } else if let Some(v) = line.strip_prefix("SSID:") {
            link.ssid = Some(v.trim().to_owned());
        } else if let Some(v) = line.strip_prefix("freq:") {
            link.freq_mhz = first(v).and_then(|f| f.split('.').next().and_then(|n| n.parse().ok()));
            if let Some(width) = v.split_whitespace().find_map(|p| p.strip_suffix("MHz")) {
                link.channel_width_mhz = width.parse().ok();
            }
        } else if let Some(v) = line.strip_prefix("signal:") {
            link.signal_dbm = first(v).and_then(|s| s.parse().ok());
        } else if let Some(v) = line.strip_prefix("rx bitrate:") {
            link.rx_mbit = first(v).and_then(|s| s.parse().ok());
        } else if let Some(v) = line.strip_prefix("tx bitrate:") {
            link.tx_mbit = first(v).and_then(|s| s.parse().ok());
        }
    }
    link
}

pub fn probe(targets: &[String]) -> Probe {
    for target in targets {
        let Ok(addr) = target.parse::<SocketAddr>() else { continue };
        let start = Instant::now();
        match TcpStream::connect_timeout(&addr, PROBE_TIMEOUT) {
            Ok(_) => return Probe { ok: true, latency: start.elapsed() },
            // A refusal still proves the network path works.
            Err(err) if err.kind() == ErrorKind::ConnectionRefused => {
                return Probe { ok: true, latency: start.elapsed() }
            }
            Err(_) => {}
        }
    }
    Probe { ok: false, latency: PROBE_TIMEOUT }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_iw_link_output() {
        let text = "Connected to aa:bb:cc:dd:ee:ff (on wlan0)\n\tSSID: Home 5G\n\tfreq: 5180.0 80MHz\n\tsignal: -48 dBm\n\trx bitrate: 866.7 MBit/s VHT-MCS 9\n\ttx bitrate: 780.0 MBit/s VHT-MCS 8\n";
        let link = parse_iw(text);
        assert_eq!(link.ssid.as_deref(), Some("Home 5G"));
        assert_eq!(link.bssid.as_deref(), Some("aa:bb:cc:dd:ee:ff"));
        assert_eq!(link.freq_mhz, Some(5180));
        assert_eq!(link.channel_width_mhz, Some(80));
        assert_eq!(link.signal_dbm, Some(-48));
        assert_eq!(link.rx_mbit, Some(866.7));
        assert_eq!(link.tx_mbit, Some(780.0));
    }

    #[test]
    fn not_connected_is_empty() {
        let link = parse_iw("Not connected.\n");
        assert!(link.ssid.is_none() && link.signal_dbm.is_none());
    }
}
