//! User configuration loaded from `$XDG_CONFIG_HOME/watchfi/config.toml`.

use std::{fs, path::PathBuf};

use anyhow::Result;
use serde::Deserialize;

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Use the terminal's default background instead of a solid color.
    pub transparent_background: bool,
    /// TCP endpoints used for reachability probing, as `host:port`.
    pub probe_targets: Vec<String>,
    /// Probe interval in seconds.
    pub probe_interval_secs: u64,
    /// Consecutive failed probes before internet is considered unreachable.
    pub fails_for_offline: u32,
    /// Rolling probe window used for packet-loss percentage.
    pub loss_window: usize,
    /// Optional command to run for speed tests. If unset, watchfi tries known tools, then curl.
    pub speedtest_command: Option<String>,
    /// URL used by the built-in/curl download speed test.
    pub speedtest_download_url: String,
    /// Bytes to download during the built-in/curl speed test.
    pub speedtest_download_bytes: u64,
    /// Signal threshold in dBm below which the UI marks signal as weak/warn.
    pub signal_warn_dbm: i32,
    /// Latency threshold in milliseconds above which latency is marked warn.
    pub latency_warn_ms: u64,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            transparent_background: true,
            probe_targets: vec!["1.1.1.1:443".to_owned(), "8.8.8.8:53".to_owned()],
            probe_interval_secs: 1,
            fails_for_offline: 2,
            loss_window: 60,
            speedtest_command: None,
            speedtest_download_url: "https://speed.cloudflare.com/__down?bytes=25000000".to_owned(),
            speedtest_download_bytes: 25_000_000,
            signal_warn_dbm: -70,
            latency_warn_ms: 150,
        }
    }
}

impl Config {
    pub fn load() -> Self {
        Self::path().and_then(|path| Self::from_path(&path).ok()).unwrap_or_default()
    }

    pub fn path() -> Option<PathBuf> {
        let base = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")));
        base.map(|base| base.join("watchfi").join("config.toml"))
    }

    fn from_path(path: &PathBuf) -> Result<Self> {
        let text = fs::read_to_string(path)?;
        Ok(toml::from_str(&text)?)
    }
}
