//! The window around `stm32-core`.

mod app_state;
mod commands;

use std::thread;
use std::time::{Duration, Instant};

use stm32_core::port_finder;
use tauri::{AppHandle, Emitter, Manager, RunEvent};

use crate::commands::{Shared, lock};

const PUMP_EVERY: Duration = Duration::from_millis(25);

pub fn run() {
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(Shared::default())
        .invoke_handler(tauri::generate_handler![
            commands::list_ports,
            commands::connect,
            commands::set_baud,
            commands::set_format,
            commands::start_probe,
            commands::clear_probe_outcome,
            commands::send_text,
            commands::send_hex,
            commands::set_view,
            commands::clear,
            commands::start_log,
            commands::stop_log,
            commands::default_log_folder,
            commands::get_lines,
            commands::get_snapshot,
            commands::reset_presses,
            commands::demo_press,
        ])
        .setup(|app| {
            let app = app.handle().clone();
            thread::Builder::new()
                .name("pump".into())
                .spawn(move || pump(&app))?;
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("cannot start the app");
    app.run(|app, event| {
        if let RunEvent::Exit = event {
            lock(&app.state::<Shared>()).shutdown();
        }
    });
}

/// Connects to the obvious port, then keeps the session and the screen up to date.
fn pump(app: &AppHandle) {
    let state = app.state::<Shared>();
    // Listed before locking, because it can be slow.
    let ports = port_finder::find();
    lock(&state).auto_connect(&ports);
    loop {
        thread::sleep(PUMP_EVERY);
        let snapshot = lock(&state).pump(Instant::now());
        if let Some(snapshot) = snapshot {
            // Fails only if there is no window left to tell.
            let _ = app.emit("snapshot", snapshot);
        }
    }
}
