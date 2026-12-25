// No console window for the desktop app in release builds.
#![cfg_attr(all(not(debug_assertions), feature = "desktop"), windows_subsystem = "windows")]
// whatsapp-rust's instrumented async fns need a deeper recursion limit.
#![recursion_limit = "512"]
// The server has no use for what only the window shows.
#![cfg_attr(not(feature = "desktop"), allow(dead_code))]

#[cfg(all(feature = "desktop", not(windows)))]
compile_error!("The Kestrel window needs Windows. On other systems build the server: cargo build --release --no-default-features --features server");
#[cfg(all(feature = "desktop", feature = "server"))]
compile_error!("choose one: the window (default), or the server with --no-default-features --features server");
#[cfg(not(any(feature = "desktop", feature = "server")))]
compile_error!("add --features server");

mod admin;
mod ai;
mod api;
mod automation;
mod av;
mod away;
mod boxes;
#[cfg_attr(not(feature = "desktop"), path = "nocalls.rs")]
mod calls;
mod chan;
mod clock;
mod core;
mod desk;
mod features;
mod flowrun;
mod flows;
mod mcp;
mod more;
mod net;
mod notice;
mod store;
mod sync;
mod tools;
mod wa;
mod web;
mod webmore;

#[cfg(feature = "desktop")]
mod emoji;
#[cfg(feature = "desktop")]
mod fly;
#[cfg(feature = "desktop")]
mod link;
#[cfg(feature = "desktop")]
mod pdf;
#[cfg(feature = "desktop")]
mod ringtone;
#[cfg(feature = "desktop")]
mod shell;
#[cfg(feature = "desktop")]
mod spell;
#[cfg(feature = "desktop")]
mod ui;
#[cfg(feature = "desktop")]
mod update;
#[cfg(feature = "desktop")]
mod video;
#[cfg(feature = "desktop")]
mod wake;

use std::path::PathBuf;

#[cfg(feature = "desktop")]
const HELP: &str = "Kestrel — fast WhatsApp desktop client with a built-in AI agent API

USAGE:
    kestrel [--headless] [--data-dir <DIR>]

OPTIONS:
    --headless         Run without a window (agent API + sync only). Shows the QR in the terminal if unpaired.
    --data-dir <DIR>   Where the session, messages and config live (default: %APPDATA%\\Kestrel)
    -h, --help         Show this help
    -V, --version      Show the version
";

#[cfg(not(feature = "desktop"))]
const HELP: &str = "Kestrel server — WhatsApp flows, the agent API and a web page, for a computer that's always on

USAGE:
    kestrel [--data-dir <DIR>]

OPTIONS:
    --data-dir <DIR>        Where the session, messages and settings live (default: ~/.local/share/Kestrel)
    -h, --help              Show this help
    -V, --version           Show the version

SETTINGS (environment):
    KESTREL_DATA            The same as --data-dir
    KESTREL_LISTEN          Address to listen on (default: 0.0.0.0:7777)
    PORT                    Only the port of that address
    KESTREL_PASSWORD        Password for the web page (at least 10 characters). Without one, a setup
                            code is shown here and the first visitor who has it chooses the password.
    TZ                      Your time zone, like Asia/Jerusalem
";

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "-h" || a == "--help") {
        print!("{HELP}");
        return Ok(());
    }
    if args.iter().any(|a| a == "-V" || a == "--version") {
        println!("Kestrel {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    let headless = cfg!(not(feature = "desktop")) || args.iter().any(|a| a == "--headless");
    let data_dir = args
        .iter()
        .position(|a| a == "--data-dir")
        .and_then(|i| args.get(i + 1))
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("KESTREL_DATA").filter(|v| !v.is_empty()).map(PathBuf::from))
        .unwrap_or_else(default_data_dir);
    std::fs::create_dir_all(&data_dir)?;
    // before the log is opened: that one belongs to the Kestrel that's running
    #[cfg(not(feature = "desktop"))]
    let _only_one = only_one(&data_dir)?;
    #[cfg(feature = "desktop")]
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
    sync::keep_files_in(data_dir.join("files"));
    let zone = std::env::var("TZ").ok().filter(|z| clock::set_zone(z)).unwrap_or_else(|| core.cfg().time_zone);
    clock::set_zone(&zone);
    web::prepare(&core);

    // KESTREL_OFFLINE=1: UI/API development against the local store only.
    if std::env::var_os("KESTREL_OFFLINE").is_none() {
        rt.spawn(wa::run(core.clone()));
    }
    rt.spawn(api::serve(core.clone()));
    rt.spawn(automation::run(core.clone()));

    if headless {
        println!("Kestrel {} is running without a window.", env!("CARGO_PKG_VERSION"));
        println!("  Listening on http://{}", api::address(&core));
        // the token opens your chats: a server's log is often kept and shown elsewhere
        if web::is_server() {
            println!("  Agents (MCP) connect to /mcp. Their token is on the web page, under Agents.");
        } else {
            println!("  Agent token: {}", core.cfg().api_token);
        }
        let mut rx = core.events.subscribe();
        rt.block_on(async move {
            loop {
                tokio::select! {
                    _ = asked_to_stop() => break,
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
                            Ok(core::AppEvent::Connection(core::ConnState::Connected { me })) => if web::is_server() { println!("Connected to WhatsApp") } else { println!("Connected as {me}") },
                            Ok(core::AppEvent::Connection(core::ConnState::LoggedOut)) => println!("Logged out (device unlinked)"),
                            _ => {}
                        }
                    }
                }
            }
        });
        return Ok(());
    }
    #[cfg(feature = "desktop")]
    window(&core)?;
    // Window closed: drop the runtime (closes the WhatsApp socket and API).
    rt.shutdown_timeout(std::time::Duration::from_secs(2));
    Ok(())
}

#[cfg(feature = "desktop")]
fn window(core: &std::sync::Arc<core::Core>) -> anyhow::Result<()> {
    core.rt.spawn(update::run(core.clone()));
    core.rt.spawn(link::run(core.clone()));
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
    Ok(())
}

/// One Kestrel per data folder: two would fight over the same WhatsApp session. The lock goes
/// away with the program, however it ends.
#[cfg(not(feature = "desktop"))]
fn only_one(data_dir: &std::path::Path) -> anyhow::Result<std::fs::File> {
    let f = std::fs::File::create(data_dir.join("running.lock"))?;
    match f.try_lock() {
        Ok(()) => Ok(f),
        Err(std::fs::TryLockError::WouldBlock) => anyhow::bail!("Kestrel is already running on this data folder"),
        // some network disks can't lock: better to run than not to
        Err(std::fs::TryLockError::Error(_)) => Ok(f),
    }
}

/// Ctrl+C, or the host saying it's time to go.
async fn asked_to_stop() {
    #[cfg(unix)]
    if let Ok(mut term) = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = term.recv() => {}
        }
        return;
    }
    let _ = tokio::signal::ctrl_c().await;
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
