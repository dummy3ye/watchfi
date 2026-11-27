//! watchfi: a tiny terminal dashboard that watches your Wi-Fi.

mod config;
mod sample;
mod speedtest;
mod state;
mod ui;

use std::{
    io,
    process::exit,
    sync::mpsc::{self, Receiver},
    thread,
    time::Duration,
};

use ratatui::{
    crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers},
    DefaultTerminal,
};

use crate::{
    config::Config,
    sample::Msg,
    state::{SpeedtestStatus, State},
};

const HELP: &str = "\
watchfi - watch your network connection

Usage:
    watchfi [interface]

If interface is omitted, the first wireless or wired interface is used.
Press q to quit, t to run a speed test, space to pause, r to reset stats.";

fn main() {
    let arg = std::env::args().nth(1);
    match arg.as_deref() {
        Some("-h" | "--help") => return println!("{HELP}"),
        Some("-V" | "--version") => return println!("watchfi {}", env!("CARGO_PKG_VERSION")),
        Some(flag) if flag.starts_with('-') => {
            eprintln!("watchfi: unknown option '{flag}'\n\n{HELP}");
            exit(2);
        }
        _ => {}
    }

    let Some(iface) = arg.or_else(sample::find_interface) else {
        eprintln!("watchfi: no network interface found (try: watchfi wlan0)");
        exit(1);
    };

    let config = Config::load();
    let (tx, rx) = mpsc::channel();
    sample::spawn(
        iface.clone(),
        tx.clone(),
        config.probe_targets.clone(),
        Duration::from_secs(config.probe_interval_secs.max(1)),
    );

    let mut terminal = ratatui::init();
    let result = run(&mut terminal, State::new(iface, &config), rx, tx, config);
    ratatui::restore();
    if let Err(err) = result {
        eprintln!("watchfi: {err}");
        exit(1);
    }
}

fn run(
    terminal: &mut DefaultTerminal,
    mut state: State,
    rx: Receiver<Msg>,
    tx: mpsc::Sender<Msg>,
    config: Config,
) -> io::Result<()> {
    let theme = ui::Theme::new(config.transparent_background);
    loop {
        while let Ok(msg) = rx.try_recv() {
            match msg {
                Msg::Speedtest(result) => state.finish_speedtest(result),
                other if !state.paused => state.apply(other),
                _ => {}
            }
        }
        terminal.draw(|frame| ui::draw(frame, &state, &theme))?;

        if event::poll(Duration::from_millis(200))? {
            if let Event::Key(key) = event::read()? {
                if key.kind != KeyEventKind::Press {
                    continue;
                }
                let quit = match key.code {
                    KeyCode::Char('q') | KeyCode::Esc => true,
                    KeyCode::Char('c') => key.modifiers.contains(KeyModifiers::CONTROL),
                    _ => false,
                };
                if quit {
                    return Ok(());
                }
                match key.code {
                    KeyCode::Char('t') if state.speedtest != SpeedtestStatus::Running => {
                        state.start_speedtest();
                        let cfg = config.clone();
                        let tx = tx.clone();
                        thread::spawn(move || {
                            let result = speedtest::run(&cfg);
                            let _ = tx.send(Msg::Speedtest(result));
                        });
                    }
                    KeyCode::Char(' ') => state.toggle_pause(),
                    KeyCode::Char('r') => state.reset_stats(),
                    _ => {}
                }
            }
        }
    }
}
