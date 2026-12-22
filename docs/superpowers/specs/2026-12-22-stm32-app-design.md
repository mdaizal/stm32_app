# STM32 desktop app: design

**Intent.** A desktop window for working with a Nucleo-H753ZI over its ST-Link USB serial port:
see each press of the board's USER button, and do everything the
[stm32_console](https://github.com/mdaizal/stm32_console) terminal app does.

## What the board does today

The firmware (`main.c`, STM32CubeIDE project, not in this repo) prints `BUTTON_PRESSED\r\n` once per
press at 115200 8N1. It sends nothing on release, does not filter contact bounce, and **never reads
incoming data**. Whatever the app sends is transmitted, and this firmware ignores it.

## Goals

- **Connection bar**, always visible: port (ST-Link marked and listed first), speed (listed or typed),
  format (such as 8N1), Find speed, connection state. Connects by itself when there is exactly one
  ST-Link, or exactly one port. Reconnects after an unplug, also if the port name changed.
- **Board tab:** a light that flashes on each press, a press count, the time of the last press, a
  history of presses, and Reset.
- **Console tab:** Auto/Text/Hex views that re-render what was already received; send text with
  CR LF, LF, CR or no ending; send hex; pause and scroll while capture continues; clear; log to a
  `.bin` with the exact bytes plus a timestamped `.log`.
- **Demo mode:** a pretend board, chosen from the port list, with a button to click. No hardware needed.
- The console's keys keep working: F2 port, F3 speed, F4 view, F5 pause, F6 log, F7 line ending, Ctrl+L clear.

## Non-goals

Xorshift or any other command and reply (dropped for now by the user). Firmware changes. Graphs,
flashing, SWO, RTT. Command-line options: the window's controls replace them. Installers for macOS.

## Anti-goals

- Board output must never be interpreted as HTML or control codes.
- A flood of data must not freeze the window or lose logged bytes.
- Pulling the cable must not crash the app.

## Approaches

1. **Rust backend (picked by the user).** Rust owns the port, line splitting, logging and press
   counting; the screen only draws. One small app. Cost: the C# logic is rewritten in Rust.
2. *C# helper program.* Reuses tested code, but two programs must be packaged and kept in sync.
3. *Serial plugin with logic in TypeScript.* Little Rust, but capture depends on the window staying responsive.

## Shape

```
 [COM5 ST-Link ▾] [115200 ▾] [8N1 ▾] [Find speed]        ● connected
 [ Board ]  [ Console ]
 ───────────────────────────────────────────────────────────────────
      ● USER button        Presses: 3        [Reset]
                           Last: 12:04:31.102
  12:04:31.102  BUTTON_PRESSED
  12:04:28.417  BUTTON_PRESSED
```

- `core/`: a plain Rust library with no Tauri in it, so it is tested without a window.
- `src-tauri/`: the window, and thin commands that call `core`.
- `src/`: the screen, in TypeScript without a framework.

The backend keeps all received lines. It tells the screen "lines A to B exist" at most 20 times a
second, and the screen asks only for the rows it is showing. That is what keeps a flood harmless.

## Rules for counting presses

- A press is a complete line that equals `BUTTON_PRESSED` once its line ending is removed. Unprintable
  bytes before it are ignored, because a board that resets can emit a stray byte.
- Counting works on the received bytes, so the chosen view and Clear do not affect it.
- An unfinished line is discarded when the connection is lost.
- Every line counts. Bounce is not hidden, because the app cannot tell bounce from a real second press.
- Presses during Find speed are not counted, since the port is briefly at other speeds.

## The builder's calls

- Tauri 2, not the version 3 alpha. Plain TypeScript, because there are only two screens.
- Presses kept in the history: the latest 1,000. The count itself has no limit.
- The log folder defaults to `Documents/stm32_app`, and can be changed in a folder dialog.
- Limits copied from the console app: 4 MB or 50,000 lines on screen. The log has no limit.
- The interface sits in a tab list, so a later tab for commands does not change the rest.

## Limits

Built and tested on Linux with the pretend board and a virtual serial port. Windows and the real
Nucleo have to be checked by the user.
