# STM32 App

A desktop window for a Nucleo-H753ZI on its ST-Link USB serial port. It shows each press of the
board's USER button, and does what the [stm32_console](https://github.com/mdaizal/stm32_console)
terminal app does: show text and binary data, send, pause, log.

![The Board tab after three presses](docs/images/board.png)

![The Console tab, with the pretend board](docs/images/console.png)

It is built with [Tauri 2](https://tauri.app): the serial port, press counting and logging are in
Rust, and the window is a web page written in TypeScript.

**Tested so far:** on Linux only, with the pretend board and a virtual serial port. It has not yet
been run on Windows, or with the real board.

## Try it without a board

Do [Set up on Windows](#set-up-on-windows) once, start the app as under [Run](#run), choose
**DEMO** in the Port list, and click **Press the button** on the Board tab.

## Set up on Windows

First get the code. With [Git](https://git-scm.com) installed:

```powershell
git clone https://github.com/mdaizal/stm32_app.git
```

```powershell
cd stm32_app
```

Then install these four:

1. **Rust** 1.94 or newer, with [rustup](https://rustup.rs). Keep the default `msvc` toolchain. If
   you already have Rust, run `rustup update`.
2. **Node.js**, from [nodejs.org](https://nodejs.org): 22.22.2 or newer 22, 24.15 or newer 24, or
   26 and later.
3. **Visual Studio Build Tools**, from
   [Microsoft C++ Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/).
   Tick **Desktop development with C++**.
4. **WebView2**. Windows 11 and up-to-date Windows 10 already have it.

Open a new terminal in this folder and fetch the JavaScript packages:

```powershell
npm install
```

If PowerShell refuses with "running scripts is disabled on this system", use Command Prompt
instead, or type `npm.cmd` wherever this page says `npm`.

For a .NET developer: `cargo` (installed with Rust) is what `dotnet` is to you, `Cargo.toml` is the
project file, and `npm` is only needed for the window's page.

## Run

```powershell
npm run tauri dev
```

The first start compiles everything and takes a few minutes. Later starts are much quicker.
Changes to the page show at once; changes to Rust code restart the app.

## Build

```powershell
npm run tauri build
```

The results are in `target\release`, at the top of the project:

| File | What it is |
|---|---|
| `target\release\stm32-app.exe` | The app itself. It runs without installing |
| `target\release\bundle\nsis\STM32 App_0.1.0_x64-setup.exe` | Installer |
| `target\release\bundle\msi\STM32 App_0.1.0_x64_en-US.msi` | MSI installer |

The first build downloads the installer tools. The installers are not signed, so Windows may warn
before running one. If the MSI step fails with `failed to run light.exe`, turn on **VBSCRIPT** in
Windows' optional features.

## Linux

Instead of the Windows tools, install Rust and Node.js, and these packages (Debian and Ubuntu):

```bash
sudo apt update
```

```bash
sudo apt install libwebkit2gtk-4.1-dev build-essential curl wget file libxdo-dev libssl-dev libayatana-appindicator3-dev librsvg2-dev libudev-dev pkg-config
```

To be allowed to open serial ports, join the `dialout` group, then sign out and in again:

```bash
sudo usermod -a -G dialout $USER
```

`npm install`, `npm run tauri dev` and `npm run tauri build` are the same as on Windows.

## Connect the Nucleo-H753ZI

1. Plug a USB cable into **CN1**, the ST-Link's connector. The board's other USB connector, next to
   the Ethernet socket, is not the one.
2. Start the app. If at start there is one ST-Link, or only one port, it connects by itself.
   Otherwise, or if you plug the board in later, choose the port marked **ST-Link**. After an unplug
   it reconnects by itself.
3. Keep **115200** and **8N1**, which is what the firmware uses (USART3, the ST-Link's virtual COM
   port).
4. Press the blue **USER** button.

If Windows shows no COM port for the board, install ST's ST-Link driver (STSW-LINK009, also
installed with STM32CubeIDE). Only one program can hold the port, so close any serial terminal.

## Keys

| Key | Does |
|---|---|
| F2 | Choose a port |
| F3 | Choose or type a speed |
| F4 | View: Auto, Text, Hex. Data already received is shown again in the new view |
| F5 | Pause or continue. Capture continues while paused |
| PgUp, PgDn, Home, End | Pause and scroll. End returns to the newest line |
| F6 | Start or stop logging |
| F7 | Line ending added to sent text: CR LF, LF, CR, none |
| Ctrl+L | Clear |
| Enter | Send what is typed |

F4, F5, F7, Ctrl+L and the scroll keys work on the Console tab. In the send box, Home and End move
the cursor.

## Logs

**Start log** writes two files to `Documents\stm32_app`:

- `capture-YYYYMMDD-HHMMSS.bin`: the received bytes, exactly.
- `capture-YYYYMMDD-HHMMSS.log`: the same as readable lines with timestamps, plus what you sent and
  notes such as a disconnect.

**Log folder** picks another place. The app does not remember it after it is closed. A log has no
size limit. The screen keeps 50,000 lines; after you change the view, it redraws the most recent
4 MB of what was received.

## Nothing on screen?

- **Garbage:** the speed is wrong. With this firmware, choose 115200. With firmware that prints all
  the time, click **Find speed** (it has too little to go on when the board sends only on a press).
  Choosing a port, a speed or a format cancels it.
- **Slightly wrong characters:** check the format. In STM32CubeMX, "8 bits (including parity)" with
  even parity is **7E1**, and "9 bits (including parity)" is **8E1**.
- **Silence:** this firmware only sends when the button is pressed. Check that the port is the
  ST-Link's. With other firmware, check that it prints to USART3.
- **Access denied:** close other serial programs, such as the one in STM32CubeIDE. On Linux, check
  the `dialout` group above.

Output through SWO or RTT does not use a serial port, so this app cannot show it.

## What the firmware does

- It sends `BUTTON_PRESSED` once for each press of the USER button, and lights the three LEDs while
  the button is held.
- It **never reads** what the app sends. Sending works on the app's side, and this firmware ignores it.
- It does not filter contact bounce, so one press can sometimes count twice. The app counts every
  line, because it cannot tell bounce from a quick second press.

## Project layout

| Folder | Contents |
|---|---|
| `core/` | Rust library with the serial port, lines, press counting and logs. No Tauri in it |
| `src-tauri/` | The window, and the commands the page calls (`src/commands.rs` describes them) |
| `src/` | The page, in TypeScript without a framework |

## Tests

The Rust tests:

```powershell
cargo test --workspace
```

The page's tests:

```powershell
npm test
```
