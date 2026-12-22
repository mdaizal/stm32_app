//! The window around `stm32-core`.

mod app_state;
mod commands;

use std::any::Any;
use std::io::{self, Write};
use std::panic::{self, AssertUnwindSafe};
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
            thread::Builder::new().name("pump".into()).spawn(move || {
                if let Err(reason) = run_guarded(&app.state::<Shared>(), || pump(&app)) {
                    // Not `eprintln!`, which panics where there is no stderr.
                    let _ = writeln!(io::stderr(), "The app has to close: {reason}");
                    app.exit(1);
                }
            })?;
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("cannot start the app");
    app.run(|app, event| {
        // No test covers this wiring, which needs a real window. To check it by hand: connect to
        // DEMO, start a log, close the window, and see that the `.log` file holds its last lines.
        if let RunEvent::Exit = event {
            lock(&app.state::<Shared>()).shutdown();
        }
    });
}

/// Runs `work`. If it panics, completes the log as far as possible and gives the reason, because
/// a window that no longer updates would look like a silent board.
fn run_guarded(state: &Shared, work: impl FnOnce()) -> Result<(), String> {
    panic::catch_unwind(AssertUnwindSafe(work)).map_err(|cause| {
        let reason = reason(cause.as_ref());
        // The fault may be in what shutting down uses.
        let _ = panic::catch_unwind(AssertUnwindSafe(|| lock(state).shutdown()));
        reason
    })
}

fn reason(cause: &(dyn Any + Send)) -> String {
    cause
        .downcast_ref::<&str>()
        .map(|s| s.to_string())
        .or_else(|| cause.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "unknown fault".into())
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_panic_completes_the_log_and_gives_the_reason() {
        let dir = std::env::temp_dir().join(format!("stm32-app-panic-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let state = Shared::default();
        lock(&state).start_log(&dir).unwrap();
        // Panics while holding the lock, as a fault in the pump would.
        let result = run_guarded(&state, || {
            let _app = lock(&state);
            panic!("broken at {}", 7);
        });
        assert_eq!(result, Err("broken at 7".into()));
        assert_eq!(lock(&state).snapshot().log_path, None);
        let log = std::fs::read_dir(&dir)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .find(|path| path.extension().is_some_and(|e| e == "log"))
            .unwrap();
        // Still in the write buffer unless the log was completed.
        let log = std::fs::read_to_string(log).unwrap();
        assert!(log.contains("Logging to "), "{log}");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
