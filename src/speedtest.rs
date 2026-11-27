//! On-demand speed test. Tries configured/known external tools, then curl.

use std::{
    io::Read,
    process::Command,
    time::{Duration, Instant},
};

use crate::config::Config;

#[derive(Debug, Clone)]
pub struct SpeedtestResult {
    pub down_bps: Option<f64>,
    pub up_bps: Option<f64>,
    pub ping_ms: Option<f64>,
    pub tool: String,
    pub _detail: String,
}

pub fn run(config: &Config) -> Result<SpeedtestResult, String> {
    if let Some(cmd) = config.speedtest_command.as_deref().filter(|s| !s.trim().is_empty()) {
        return run_shell_command(cmd).map(|mut r| {
            r.tool = "custom".to_owned();
            r
        });
    }

    let mut errors = Vec::new();
    for (tool, args) in [
        ("speedtest", vec!["--format=json"]),
        ("speedtest", vec!["--json"]),
        ("speedtest-cli", vec!["--json"]),
        ("librespeed-cli", vec!["--json"]),
    ] {
        if !command_exists(tool) {
            continue;
        }
        match run_external(tool, &args) {
            Ok(result) => return Ok(result),
            Err(err) => errors.push(err),
        }
    }

    match run_curl_download(config) {
        Ok(result) => Ok(result),
        Err(err) => {
            if errors.is_empty() {
                Err(err)
            } else {
                errors.push(err);
                Err(errors.join("; "))
            }
        }
    }
}

fn command_exists(tool: &str) -> bool {
    Command::new("sh")
        .arg("-c")
        .arg(format!("command -v {tool} >/dev/null 2>&1"))
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

fn run_shell_command(cmd: &str) -> Result<SpeedtestResult, String> {
    let out = Command::new("sh").arg("-c").arg(cmd).output().map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(format!("command failed: {}", String::from_utf8_lossy(&out.stderr).trim()));
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    parse_json_like(&stdout).ok_or_else(|| "could not parse speedtest command output".to_owned())
}

fn run_external(tool: &str, args: &[&str]) -> Result<SpeedtestResult, String> {
    let out = Command::new(tool).args(args).output().map_err(|e| format!("{tool}: {e}"))?;
    if !out.status.success() {
        return Err(format!("{tool} failed: {}", String::from_utf8_lossy(&out.stderr).trim()));
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    parse_json_like(&stdout)
        .map(|mut r| {
            r.tool = tool.to_owned();
            r
        })
        .ok_or_else(|| format!("{tool} output was not recognized"))
}

fn run_curl_download(config: &Config) -> Result<SpeedtestResult, String> {
    if command_exists("curl") {
        let bytes = config.speedtest_download_bytes.max(1_000_000);
        let url = if config.speedtest_download_url.contains("bytes=") {
            config.speedtest_download_url.clone()
        } else {
            format!("{}?bytes={bytes}", config.speedtest_download_url.trim_end_matches('?'))
        };
        let start = Instant::now();
        let out = Command::new("curl")
            .args(["-L", "-sS", "-o", "/dev/null", "-w", "%{size_download}", &url])
            .output()
            .map_err(|e| format!("curl: {e}"))?;
        if !out.status.success() {
            return Err(format!("curl failed: {}", String::from_utf8_lossy(&out.stderr).trim()));
        }
        let downloaded: f64 = String::from_utf8_lossy(&out.stdout).trim().parse().unwrap_or(0.0);
        let secs = start.elapsed().as_secs_f64().max(0.001);
        let down_bps = Some(downloaded / secs);
        return Ok(SpeedtestResult {
            down_bps,
            up_bps: None,
            ping_ms: None,
            tool: "curl".to_owned(),
            _detail: format!("downloaded {:.1} MB", downloaded / 1_000_000.0),
        });
    }

    // Fallback: plain HTTP GET with std; less precise but dependency-free.
    let url = config.speedtest_download_url.clone();
    let start = Instant::now();
    let body = http_get_bytes(&url, config.speedtest_download_bytes)?;
    let secs = start.elapsed().as_secs_f64().max(0.001);
    Ok(SpeedtestResult {
        down_bps: Some(body as f64 / secs),
        up_bps: None,
        ping_ms: None,
        tool: "http".to_owned(),
        _detail: format!("downloaded {:.1} MB", body as f64 / 1_000_000.0),
    })
}

fn http_get_bytes(url: &str, max_bytes: u64) -> Result<u64, String> {
    // Very small HTTP/HTTPS fallback: only supports https via curl above; for plain http try std.
    let (scheme, rest) = url.split_once("://").ok_or("invalid speedtest url")?;
    if scheme != "http" {
        return Err("no speedtest tool found; install speedtest-cli/librespeed-cli/curl or set speedtest_command".to_owned());
    }
    let (host_port, path) = rest.split_once('/').unwrap_or((rest, ""));
    let (host, port) = host_port
        .split_once(':')
        .map(|(h, p)| (h.to_owned(), p.parse::<u16>().unwrap_or(80)))
        .unwrap_or((host_port.to_owned(), 80));
    let path = format!("/{}", path);
    let mut stream =
        std::net::TcpStream::connect((host.as_str(), port)).map_err(|e| e.to_string())?;
    stream.set_read_timeout(Some(Duration::from_secs(30))).ok();
    let req = format!("GET {path} HTTP/1.0\r\nHost: {host}\r\n\r\n");
    std::io::Write::write_all(&mut stream, req.as_bytes()).map_err(|e| e.to_string())?;
    let mut buf = [0u8; 8192];
    let mut total = 0u64;
    let mut header_done = false;
    let mut pending = Vec::new();
    loop {
        let n = stream.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        pending.extend_from_slice(&buf[..n]);
        if !header_done {
            if let Some(pos) = pending.windows(4).position(|w| w == b"\r\n\r\n") {
                pending.drain(..pos + 4);
                header_done = true;
            } else {
                continue;
            }
        }
        total += pending.len() as u64;
        pending.clear();
        if total >= max_bytes {
            break;
        }
    }
    Ok(total)
}

fn parse_json_like(text: &str) -> Option<SpeedtestResult> {
    // Ookla speedtest --format=json: download/upload.bandwidth in bytes/s, ping.latency in ms.
    let ookla_down = find_nested_number(text, "download", "bandwidth");
    let ookla_up = find_nested_number(text, "upload", "bandwidth");
    let ookla_ping = find_nested_number(text, "ping", "latency");

    if ookla_down.is_some() || ookla_up.is_some() {
        return Some(SpeedtestResult {
            down_bps: ookla_down,
            up_bps: ookla_up,
            ping_ms: ookla_ping.or_else(|| find_json_number(text, &["\"ping\":"])),
            tool: "external".to_owned(),
            _detail: "parsed from tool output".to_owned(),
        });
    }

    // speedtest-cli --json: download/upload in bits/s, ping in ms.
    // librespeed-cli --json: download/upload in Mbps.
    let cli_down = find_json_number(text, &["\"download\":"]);
    let cli_up = find_json_number(text, &["\"upload\":"]);
    let cli_ping = find_json_number(text, &["\"ping\":"]);
    if cli_down.is_some() || cli_up.is_some() {
        let to_bytes_per_sec = |v: f64| if v < 100_000.0 { v * 125_000.0 } else { v / 8.0 };
        return Some(SpeedtestResult {
            down_bps: cli_down.map(to_bytes_per_sec),
            up_bps: cli_up.map(to_bytes_per_sec),
            ping_ms: cli_ping,
            tool: "external".to_owned(),
            _detail: "parsed from tool output".to_owned(),
        });
    }

    find_json_number(text, &["\"latency\":", "\"ping\":"]).map(|ping_ms| SpeedtestResult {
        down_bps: None,
        up_bps: None,
        ping_ms: Some(ping_ms),
        tool: "external".to_owned(),
        _detail: "parsed from tool output".to_owned(),
    })
}

fn find_nested_number(text: &str, object_key: &str, field_key: &str) -> Option<f64> {
    let needle = format!("\"{object_key}\"");
    let mut start = 0;
    while let Some(idx) = text[start..].find(&needle) {
        let idx = start + idx + needle.len();
        start = idx;
        let tail = text[idx..].trim_start();
        let Some(tail) = tail.strip_prefix(':') else { continue };
        let tail = tail.trim_start();
        if !tail.starts_with('{') {
            continue;
        }
        let obj = extract_json_object(tail)?;
        if let Some(v) = find_json_number(obj, &[&format!("\"{field_key}\"")]) {
            return Some(v);
        }
    }
    None
}

fn extract_json_object(text: &str) -> Option<&str> {
    let mut depth = 0usize;
    let mut in_str = false;
    let mut escape = false;
    for (i, ch) in text.char_indices() {
        if in_str {
            if escape {
                escape = false;
            } else if ch == '\\' {
                escape = true;
            } else if ch == '"' {
                in_str = false;
            }
            continue;
        }
        match ch {
            '"' => in_str = true,
            '{' => depth += 1,
            '}' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(&text[..=i]);
                }
            }
            _ => {}
        }
    }
    None
}

fn find_json_number(text: &str, keys: &[&str]) -> Option<f64> {
    for key in keys {
        let mut start = 0;
        while let Some(idx) = text[start..].find(key) {
            let idx = start + idx + key.len();
            start = idx;
            let tail = text[idx..].trim_start();
            let tail = tail.strip_prefix(':').unwrap_or(tail).trim_start();
            let num: String = tail
                .chars()
                .take_while(|c| c.is_ascii_digit() || matches!(c, '.' | '-' | 'e' | 'E' | '+'))
                .collect();
            if let Ok(v) = num.parse::<f64>() {
                return Some(v);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_speedtest_cli_bits_per_sec() {
        let json = r#"{"download": 94500000.0, "upload": 12000000.0, "ping": 14.2}"#;
        let r = parse_json_like(json).unwrap();
        assert!((r.down_bps.unwrap() - 11_812_500.0).abs() < 1.0);
        assert!((r.up_bps.unwrap() - 1_500_000.0).abs() < 1.0);
        assert_eq!(r.ping_ms, Some(14.2));
    }

    #[test]
    fn parses_ookla_bytes_per_sec() {
        let json = r#"{"ping":{"latency":9.1},"download":{"bandwidth":11812500},"upload":{"bandwidth":1500000}}"#;
        let r = parse_json_like(json).unwrap();
        assert_eq!(r.down_bps, Some(11_812_500.0));
        assert_eq!(r.up_bps, Some(1_500_000.0));
        assert_eq!(r.ping_ms, Some(9.1));
    }

    #[test]
    fn parses_librespeed_mbps() {
        let json = r#"{"ping":12.3,"jitter":1.2,"download":94.5,"upload":20.1}"#;
        let r = parse_json_like(json).unwrap();
        assert!((r.down_bps.unwrap() - 11_812_500.0).abs() < 1.0);
        assert!((r.up_bps.unwrap() - 2_512_500.0).abs() < 1.0);
    }
}
