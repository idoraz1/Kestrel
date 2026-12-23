// No console window for the desktop app in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
// whatsapp-rust's instrumented async fns need a deeper recursion limit.
#![recursion_limit = "512"]

mod admin;
mod ai;
mod api;
mod automation;
mod av;
mod boxes;
mod pdf;
mod core;
mod desk;
mod emoji;
mod features;
mod flowrun;
mod flows;
mod chan;
mod mcp;
mod tools;
mod more;
mod notice;
mod calls;
mod ringtone;
mod shell;
mod spell;
mod store;
mod ui;
mod update;
mod video;
mod wake;
mod wa;

use std::path::PathBuf;

const HELP: &str = "Kestrel — fast WhatsApp desktop client with a built-in AI agent API

USAGE:
    kestrel [--headless] [--data-dir <DIR>]

OPTIONS:
    --headless         Run without a window (agent API + sync only). Shows the QR in the terminal if unpaired.
    --data-dir <DIR>   Where the session, messages and config live (default: %APPDATA%\\Kestrel)
    -h, --help         Show this help
    -V, --version      Show the version
";

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "-h" || a == "--help") {
        print!("{HELP}");
        return Ok(());
    }
    if args.iter().any(|a| a == "-V" || a == "--version") {
        println!("Kestrel {}", update::VERSION);
        return Ok(());
    }
    let headless = args.iter().any(|a| a == "--headless");
    let data_dir = args
        .iter()
        .position(|a| a == "--data-dir")
        .and_then(|i| args.get(i + 1))
        .map(PathBuf::from)
        .unwrap_or_else(default_data_dir);
    std::fs::create_dir_all(&data_dir)?;
    // before the log is opened: that one belongs to the Kestrel that's running
    match shell::only_one(&data_dir, !headless) {
        shell::Start::First => {}
        shell::Start::Open => return Ok(()),
        shell::Start::Silent if headless || cfg!(debug_assertions) => anyhow::bail!("Kestrel is already running on this data folder"),
        shell::Start::Silent => {
            shell::say("Kestrel is already running, but its window doesn't answer.\n\nIf it was started with --headless, stop that one first. Otherwise end Kestrel in Task Manager and open it again.");
            return Ok(());
        }
    }
    init_logging(&data_dir, headless);

    let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(4).enable_all().build()?;
    let core = core::Core::new(data_dir.clone(), rt.handle().clone())?;
    log::info!("data dir: {}", data_dir.display());

    // KESTREL_OFFLINE=1: UI/API development against the local store only.
    if std::env::var_os("KESTREL_OFFLINE").is_none() {
        rt.spawn(wa::run(core.clone()));
    }
    rt.spawn(api::serve(core.clone()));
    rt.spawn(automation::run(core.clone()));

    if headless {
        let cfg = core.cfg();
        println!("Kestrel running headless.");
        println!("  MCP:   http://127.0.0.1:{}/mcp", cfg.api_port);
        println!("  REST:  http://127.0.0.1:{}/api", cfg.api_port);
        println!("  Token: {}", cfg.api_token);
        let mut rx = core.events.subscribe();
        rt.block_on(async move {
            loop {
                tokio::select! {
                    _ = tokio::signal::ctrl_c() => break,
                    ev = rx.recv() => {
                        match ev {
                            Ok(core::AppEvent::Connection(core::ConnState::Qr { code })) => {
                                if let Ok(qr) = qrcode::QrCode::new(code.as_bytes()) {
                                    let art = qr
                                        .render::<qrcode::render::unicode::Dense1x2>()
                                        .dark_color(qrcode::render::unicode::Dense1x2::Light)
                                        .light_color(qrcode::render::unicode::Dense1x2::Dark)
                                        .build();
                                    println!("\nScan with WhatsApp → Settings → Linked devices → Link a device:\n{art}");
                                }
                            }
                            Ok(core::AppEvent::Connection(core::ConnState::Connected { me })) => println!("Connected as {me}"),
                            Ok(core::AppEvent::Connection(core::ConnState::LoggedOut)) => println!("Logged out (device unlinked)"),
                            _ => {}
                        }
                    }
                }
            }
        });
        return Ok(());
    }

    rt.spawn(update::run(core.clone()));
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("Kestrel")
        .with_icon(shell::window_icon())
        .with_inner_size([1240.0, 800.0])
        .with_min_inner_size([760.0, 480.0]);
    // Dev-only screenshot mode: render off to the side without taking focus.
    if cfg!(debug_assertions) && std::env::var_os("KESTREL_SHOT").is_some() {
        viewport = viewport.with_active(false).with_position([-3000.0, 40.0]).with_taskbar(false);
    }
    let options = eframe::NativeOptions { viewport, ..Default::default() };
    let ui_core = core.clone();
    eframe::run_native("Kestrel", options, Box::new(move |cc| Ok(Box::new(ui::KestrelApp::new(cc, ui_core)))))
        .map_err(|e| anyhow::anyhow!("UI error: {e}"))?;
    shell::leave();
    // Window closed: drop the runtime (closes the WhatsApp socket and API).
    rt.shutdown_timeout(std::time::Duration::from_secs(2));
    Ok(())
}

fn default_data_dir() -> PathBuf {
    std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
        .unwrap_or_else(|| PathBuf::from("."))
        .join("Kestrel")
}

fn init_logging(data_dir: &std::path::Path, headless: bool) {
    let mut b = env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info,whatsapp_rust=warn,wacore=warn"));
    if !headless && !cfg!(debug_assertions) {
        if let Ok(f) = std::fs::File::create(data_dir.join("kestrel.log")) {
            b.target(env_logger::Target::Pipe(Box::new(f)));
        }
    }
    b.init();
}
