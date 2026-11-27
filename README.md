# watchfi

A tiny terminal dashboard that watches your Wi-Fi or wired connection. Run it and leave it open.

```
watchfi  wlan0                                       drops 1   online
╭ Link ───────────────────────────╮╭ Network ─────────────────────────────╮
│ SSID     Home-5G  5180 MHz      ││ Speed    ↓ 1.2 MB/s   ↑ 120.0 KB/s   │
│ Signal   ▂▄▆█  -48 dBm  excellent││ Packets  rx 812/s  tx 340/s          │
│ Rate     rx 866 · tx 780 Mbit/s ││ Errors   0 rx · 0 tx   dropped 0 · 0 │
│ State    online 12m 03s · 99.8% ││ Latency  14 ms   loss 0%             │
╰─────────────────────────────────╯╰──────────────────────────────────────╯
 (download / upload / latency / signal graphs, then an event log)
```

## What it watches

- **Signal** in dBm with bars and a history graph (Wi-Fi), or wired link status for ethernet
- **Speed**: live download and upload, plus link bit rate
- **Packets**: rx/tx per second, errors and drops since start
- **Connectivity**: TCP latency probe once a second, rolling packet loss, and latency min/avg/max stats
- **Drops/alerts**: link down, internet-unreachable events, and signal/latency threshold warnings
- **Speed test**: on-demand test (`t`) using configured command, known speedtest tools, or curl download fallback

## Install

```sh
cargo install --path .
watchfi            # first wireless interface
watchfi wlp3s0     # or pick one
```

Linux only. Signal, SSID and bit rate come from `iw` when installed
(`sudo apt install iw`); everything else works without it. No root needed.
Press `q` to quit, `t` to run an on-demand speed test, `space` to pause, `r` to reset stats.

## Configuration

watchfi reads an optional config file from `$XDG_CONFIG_HOME/watchfi/config.toml`
(or `~/.config/watchfi/config.toml`).

```toml
# Use the terminal's default background. Set to false for a solid background.
transparent_background = true

# Probe/monitoring
probe_targets = ["1.1.1.1:443", "8.8.8.8:53"]
probe_interval_secs = 1
fails_for_offline = 2
loss_window = 60
signal_warn_dbm = -70
latency_warn_ms = 150

# Speed test
# speedtest_command = "speedtest --format=json"
speedtest_download_url = "https://speed.cloudflare.com/__down?bytes=25000000"
speedtest_download_bytes = 25000000
```

## How it works

| File            | Job                                                         |
| --------------- | ----------------------------------------------------------- |
| `src/sample.rs` | Reads `/proc/net/dev`, `/sys/class/net`, `iw`; probes TCP   |
| `src/state.rs`  | Rates, histories, status machine, event log (unit tested)   |
| `src/ui.rs`     | Rendering                                                   |

Internet is declared unreachable after two failed probes in a row.

MIT licensed.
