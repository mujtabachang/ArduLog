<div align="center">

<img src="docs/banner.jpg" width="100%" alt="ArduLog. Your flight, replayed. A quadcopter trailing a glowing flight path.">

**Pull logs off your ArduPilot flight controller, fly them again in 3D, and find out what went wrong.**

Rust · Copter and Plane · Works offline

</div>

Something twitched at 3:39 and the quad came home on its own. Was it the radio, the GPS or the battery?
ArduLog reads the `.bin` log and tells you in plain English, then shows you the moment on a chart and in the air.

<img src="docs/track-3d.jpg" width="100%" alt="A flight replayed in 3D, coloured by flight mode, with errors marked along the track">

## What it does

- **Downloads over USB.** Finds the flight controller, lists its logs, and re-requests any missing pieces.
- **Explains the flight.** Duration, battery, height, distance, link quality, and every failsafe and mode change.
- **Plots anything.** Ready-made charts for battery, vibration, GPS, motors and more, or overlay any field in the log.
- **Replays in 2D and 3D.** Play back at up to 30×, over streets, satellite, hybrid, topographic, or no map at all.
- **Searches parameters.** See the values recorded in the log, and which ones differ from the defaults.

| What happened | Why it happened |
| --- | --- |
| ![Overview with flight summary, mode timeline and list of errors](docs/overview.jpg) | ![Roll, pitch and yaw charts with flight modes shaded](docs/plots.jpg) |

## Get started

Get the file for your system from the [latest release](https://github.com/mujtabachang/ArduLog/releases/latest).

| System | File | First start |
| --- | --- | --- |
| Windows 10 or 11 | `windows-x86_64.zip` | Unzip and open *ArduLog.exe*. If SmartScreen appears, click *More info*, then *Run anyway*. |
| Linux (64-bit Intel or AMD) | `linux-x86_64.tar.gz` | Unpack and run `./ardulog`. Needs Ubuntu 22.04, Debian 12 or something as recent. |
| Mac with Apple silicon | `macos-arm64.zip` | Unzip and drag *ArduLog* into Applications. Open it once, then click *Open Anyway* in *System Settings → Privacy & Security*. |

The warnings appear because the app is not signed with a paid Microsoft or Apple certificate.

On Linux, opening a USB port usually needs membership of the `dialout` group (`uucp` on Arch). Run this once, then sign
out and in again:

```sh
sudo usermod -aG dialout $USER
```

### Build it yourself

You need [Rust](https://rustup.rs) 1.92 or newer. On a Mac this makes `dist/ArduLog.app`:

```sh
scripts/make_app.sh
```

On Windows and Linux, run it directly. Ubuntu and Debian first need `sudo apt install libudev-dev pkg-config`.

```sh
cargo run --release
```

### Open a log

Use *Open a log file…*, press Ctrl+O (⌘O on a Mac), or drop a `.bin` file on the window.

### Download from a flight controller

Plug it in, open *Flight controller*, press *Connect*, tick the logs and press *Download*. They are saved in
`~/ArduPilot Logs`, which you can change from the "…" menu next to *Library*.

Only one program can use the flight controller at a time. Press *Disconnect* to free it for QGroundControl or
Mission Planner.

### Move around

| Where | How |
| --- | --- |
| Plots | Scroll to zoom, drag to move, Shift-drag to zoom to a selection, double-click to reset |
| 2D track | Drag to move, scroll to zoom |
| 3D track | Drag to turn, Shift-drag to move, scroll to zoom |

## Safe and private

**It only reads your flight controller.** ArduLog can send heartbeats, a version request, and log list and download
requests. There is no code to write parameters, arm, or erase logs; `Request` in
[`src/mavlink.rs`](src/mavlink.rs) is the whole list. It refuses to download while the vehicle is armed.

**Your logs stay on your computer.** Nothing goes online unless you choose a map. Map pictures then come from
OpenStreetMap (streets) or Esri (the others), which shows them the area you are viewing, but never the log. Your
choice is remembered; pick *No map* to stop. Pictures are kept in the system cache folder under `ArduLog/tiles`.

The map services have their own usage terms. Check them before you distribute a build of this app.

## Good to know

- *Unknown date* means there was no GPS time.
- If a log has no arming records and `LOG_DISARMED` is 0, the whole log counts as armed time, marked *inferred*.
- Downloading from a flight controller has been tested on a Mac only. On Windows and Linux the app is built, tested and
  started automatically, but not yet with a real flight controller.
- In 3D the ground is flat at home height, so hills are not drawn.

## Development

```sh
cargo test
python3 scripts/crosscheck.py flight.bin    # compares every field with pymavlink
```

The banner and icon art were generated with ChatGPT.

ArduLog is an independent project and is not affiliated with ArduPilot.

## License

[MIT](LICENSE)
