//! What the screen can call. Each command only locks the state and calls [`AppState`].
//!
//! Argument names are as below in JavaScript. A command that returns `Result` rejects with a
//! string to show. All of them run off the main thread, so await one before sending the next
//! if their order matters.
//!
//! | command | arguments | returns |
//! |---|---|---|
//! | `list_ports` | | `{ name, description, id: string \| null, isStLink }[]`, `DEMO` last |
//! | `connect` | `port` | connects, or moves the connection to this port; drops `probeOutcome` |
//! | `set_baud` | `baud` (number) | error if 0 |
//! | `set_format` | `format`, like `"8N1"` | error if not a format |
//! | `start_probe` | | Find speed; error without a port, or while not connected |
//! | `clear_probe_outcome` | | drops `probeOutcome` once the screen has taken it |
//! | `send_text` | `text`, `ending`: `"crlf"`, `"lf"`, `"cr"` or `"none"` | error without a port, or while not connected |
//! | `send_hex` | `text`, like `"AA 55 0D"` | error if not hex, without a port, or while not connected |
//! | `set_view` | `mode`: `"auto"`, `"text"` or `"hex"` | |
//! | `clear` | | |
//! | `start_log` | `folder` | error with the reason if no log is running afterwards |
//! | `stop_log` | | |
//! | `default_log_folder` | | string |
//! | `get_lines` | `first`, `count` | `{ generation, first, lines: Line[] }` |
//! | `get_snapshot` | | a full `Snapshot` |
//! | `reset_presses` | | |
//! | `demo_press` | | presses the pretend board's button |
//!
//! `connect`, `set_baud`, `set_format` and `start_probe` cancel a running speed check, unless
//! they return an error. A cancelled check gives no `probeOutcome`.
//!
//! What goes wrong later, in the connection or the log, appears as an `info` line and in the
//! snapshot's `notice`: a port that does not open, a lost connection, a speed the port refuses, or
//! something not sent because the connection was lost at that moment.
//!
//! The folder dialog is the dialog plugin's `open`, not a command of this app.
//!
//! `Line` is `{ time: "HH:MM:SS.mmm", kind: "text" | "hex" | "sent" | "info", content }`.
//! Lines are numbered from 0; `get_lines` returns those of the asked range that exist, and
//! `first` is the number of the first one returned.
//!
//! # The `snapshot` event and `Snapshot`
//!
//! Emitted when something changed, at most every 50 ms.
//!
//! To start: listen first, then call `get_snapshot`, and merge like this. If no event arrived
//! before the reply, take the reply. Otherwise keep the state of the events, and take only
//! `pressTimes` from the reply, and only if no event has carried them yet. A reply can be older
//! than an event that overtook it, so it must not replace one. Discarding it loses nothing:
//! `get_snapshot` makes the app forget what it last emitted, so a full snapshot, with
//! `pressTimes`, is emitted after the reply was made, within 50 ms, even if nothing changes.
//!
//! ```text
//! {
//!   port: string | null,          // null until a port is chosen
//!   baud: number,
//!   format: string,               // "8N1"
//!   connected: boolean,
//!   received: number,             // bytes
//!   view: "auto" | "text" | "hex",
//!   logPath: string | null,       // without ".bin" / ".log"; null when not logging
//!   generation: number,           // changes when line numbers start over
//!   firstLine: number,            // oldest line kept
//!   endLine: number,              // one past the newest
//!   preview: Line[],              // received but not yet a finished line
//!   presses: number,
//!   pressTimes: string[] | null,  // newest first, at most 1000; null = unchanged
//!   probeStatus: string | null,   // set while Find speed runs
//!   probeOutcome: {
//!     best: { baud: number, percent: number } | null,  // null: no speed was convincing
//!     bytesSeen: number,
//!     current: number,            // the speed in use
//!   } | null,                     // stays until clear_probe_outcome, start_probe or connect
//!   notice: string | null         // the text of the latest info line; Clear does not remove it
//! }
//! ```

use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use stm32_core::port_finder::PortInfo;
use tauri::{AppHandle, Manager, State};

use crate::app_state::{self, AppState, LinesReply, Snapshot};

pub type Shared = Mutex<AppState>;

/// A holder that panicked may have left the state half updated. It is still used, so that the
/// log can be completed.
pub fn lock(state: &Shared) -> MutexGuard<'_, AppState> {
    state.lock().unwrap_or_else(PoisonError::into_inner)
}

#[tauri::command(async)]
pub fn list_ports() -> Vec<PortInfo> {
    app_state::list_ports()
}

#[tauri::command(async)]
pub fn connect(state: State<'_, Shared>, port: String) {
    lock(&state).connect(&port);
}

#[tauri::command(async)]
pub fn set_baud(state: State<'_, Shared>, baud: u32) -> Result<(), String> {
    lock(&state).set_baud(baud)
}

#[tauri::command(async)]
pub fn set_format(state: State<'_, Shared>, format: String) -> Result<(), String> {
    lock(&state).set_format(&format)
}

#[tauri::command(async)]
pub fn start_probe(state: State<'_, Shared>) -> Result<(), String> {
    lock(&state).start_probe()
}

#[tauri::command(async)]
pub fn clear_probe_outcome(state: State<'_, Shared>) {
    lock(&state).clear_probe_outcome();
}

#[tauri::command(async)]
pub fn send_text(state: State<'_, Shared>, text: String, ending: String) -> Result<(), String> {
    lock(&state).send_text(&text, &ending)
}

#[tauri::command(async)]
pub fn send_hex(state: State<'_, Shared>, text: String) -> Result<(), String> {
    lock(&state).send_hex(&text)
}

#[tauri::command(async)]
pub fn set_view(state: State<'_, Shared>, mode: String) -> Result<(), String> {
    lock(&state).set_view(&mode)
}

#[tauri::command(async)]
pub fn clear(state: State<'_, Shared>) {
    lock(&state).clear();
}

#[tauri::command(async)]
pub fn start_log(state: State<'_, Shared>, folder: String) -> Result<(), String> {
    lock(&state).start_log(Path::new(&folder))
}

#[tauri::command(async)]
pub fn stop_log(state: State<'_, Shared>) {
    lock(&state).stop_log();
}

/// `Documents/stm32_app`.
#[tauri::command(async)]
pub fn default_log_folder(app: AppHandle) -> Result<String, String> {
    let paths = app.path();
    // A Linux system without XDG user folders has no known Documents folder.
    let documents: PathBuf = paths
        .document_dir()
        .or_else(|_| paths.home_dir().map(|home| home.join("Documents")))
        .map_err(|e| format!("Cannot find the Documents folder: {e}"))?;
    Ok(documents.join("stm32_app").display().to_string())
}

#[tauri::command(async)]
pub fn get_lines(state: State<'_, Shared>, first: u64, count: usize) -> LinesReply {
    lock(&state).get_lines(first, count)
}

#[tauri::command(async)]
pub fn get_snapshot(state: State<'_, Shared>) -> Snapshot {
    lock(&state).get_snapshot()
}

#[tauri::command(async)]
pub fn reset_presses(state: State<'_, Shared>) {
    lock(&state).reset_presses();
}

#[tauri::command(async)]
pub fn demo_press(state: State<'_, Shared>) {
    lock(&state).demo_press();
}
