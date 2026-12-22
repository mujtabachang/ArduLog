<div align="center">

<img src="docs/banner.jpg" width="100%" alt="ArduLog. Your flight, replayed. A quadcopter trailing a glowing flight path.">

**Pull logs off your ArduPilot flight controller, fly them again in 3D, and find out what went wrong.**

Rust · Copter and Plane · Works offline

</div>

At 0:38 in the sample flight below, the quad switched to Return to Launch. The controller recorded a radio
failsafe. You can see the link quality drop to 12% on the chart beside the flight path.

<img src="docs/track-3d.jpg" width="100%" alt="A sample flight replayed in 3D beside radio link quality and signal strength charts">

## What it does

- Open a local `.bin` file or download logs over USB. ArduLog lists the logs on the controller and requests any missing pieces again.
- Find flights by name, tag or date. Star favorites or filter the library to show only flights with incidents.
- Investigate related warnings together, with the original controller records and sensor readings from the time of the incident.
- Plot battery voltage, vibration, GPS quality or motor output, or combine numeric fields on a custom chart.
- Replay the flight in 2D or 3D at 0.1× to 30× speed. The charts follow the replay, with or without a map.
- Search parameters, check which values differ from their defaults and compare two flights for changes in settings, battery use and peak vibration.
- Save a printable HTML report or export telemetry to CSV. Both omit GPS coordinates by default.
- Clear out old logs from the library or the flight controller. ArduLog warns you about any that you have not saved.

| Flight overview | Radio link at 0:38 |
| --- | --- |
| ![Sample flight summary with altitude, modes and incident cards](docs/overview.jpg) | ![RC signal charts focused on a radio failsafe](docs/plots.jpg) |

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

Run `open dist/ArduLog.app` from the project folder to launch the Mac build.

On Windows and Linux, run it directly. Ubuntu and Debian first need `sudo apt install libudev-dev pkg-config`.

```sh
cargo run --release
```

### Open a log

Use *Open a log file…*, press Ctrl+O (⌘O on a Mac), or drop a `.bin` file on the window. If you switch to
*Flight controller*, choose *Back to flight* to pick up where you left off. *File → Close flight* closes the log
without deleting it.

Choose *Show library* to bring back the sidebar. Its *Theme* menu lets you choose *Light*, *Dark* or *Follow system*.

### Investigate an incident

On *Overview*, expand *Raw events* to check the controller records behind an incident. ArduLog groups reports about
the same issue within one second of the first report. It shows the last available reading for each suggested field
if it was recorded within the preceding second. Possible explanations are suggestions, not confirmed causes.

Choose the suggested chart, such as *View RC signal*, to zoom in on the event. *Replay incident* starts five seconds
before the event and pauses five seconds after it. Click a chart during replay to pause at that point. Click the
event timestamp above the charts to jump back to the incident.

### Hide and restore charts

| What you want to hide | How to hide it | How to bring it back |
| --- | --- | --- |
| All charts in *Replay* | *Hide charts* or *× Close charts* | *Show charts* in the replay toolbar |
| One chart in *Replay* | *×* beside its title | *Show all charts*, or *Show charts* if you hid the last one |
| One chart in *Plots* | *Close* beside the chart | *Reopen chart*. Repeat to restore charts in reverse order, with their fields and positions intact. |
| The field list in *Plots* | *Hide fields* | *Show fields* |

ArduLog remembers whether the replay panel is open across flights and restarts. Hiding charts in *Replay* leaves
your *Plots* layout alone. If you switch from a custom layout to a preset, *Restore my charts* brings that layout
back for the open flight.

### Organize and compare flights

Use *File → Add to library* to copy an external log into the library. Star a favorite or use the row's *… → Rename
& tag…* menu. Names and comma-separated tags are saved locally, without changing the original filename. Search by
name, tag, date, vehicle or firmware, or filter for flights with incidents.

Open the flight you want to investigate, then use *Compare → Choose reference…* or select *Compare with open
flight* in another library row's menu. *Clear reference* removes the comparison without closing the current log.
Changes are the current value minus the reference. Parameters use the last value recorded in each log; missing
values are marked separately.

### Share a report

Choose *Export → Flight report (.html)* and open the saved file in a browser. Use the browser's print dialog to
save a PDF. *Telemetry (.csv)* writes one row per numeric reading from the ready-made charts plus GPS speed, grouped
by message type, with timestamps in seconds from the start of the log. Exports need a new filename.

*Include GPS coordinates* adds the route and first fix to the report, or GPS latitude, longitude and altitude to the
CSV. This option resets after each export. Review the report before sharing: flight time and relative measurements
are still included when coordinates are off.

### Download from a flight controller

Plug it in, open *Flight controller*, press *Connect*, tick the logs and press *Download*. They are saved in
`~/ArduPilot Logs`, which you can change from the "…" menu next to *Library*.

Only one program can use the flight controller at a time. Press *Disconnect* to free it for QGroundControl or
Mission Planner.

### Delete logs

**From the library:** choose *Move to Trash…* in the log's *…* menu or the *File* menu. You can get the file back from
the Trash (the Recycle Bin on Windows). The copy on the flight controller stays.

**From the flight controller:** connect and choose *Erase all…*. This is permanent. ArduPilot can only erase all its logs
together, not single ones. ArduLog first tells you which logs are not in your library and offers to download them. If
the logs on the card have changed since you looked, it erases nothing.

### Move around

| Where | How |
| --- | --- |
| Events and Parameters | *Clear filters* resets the search and checkboxes. |
| Plots | Scroll to zoom, drag to move, Shift-drag to zoom to a selection, double-click to reset. With *Pin time* on, click to move the cursor. |
| Replay | *Prev* and *Next* step through recorded GPS fixes. Without GPS they step by 1/30 second. *Fit track* brings the whole flight back into view. |
| 2D track | Drag to move, scroll to zoom |
| 3D track | Drag to turn, Shift-drag to move and scroll to zoom. You can move the camera up to 2,000 km from the flight. |

## Safe and private

**It never changes how your aircraft flies.** ArduLog can send heartbeats, a version request, and requests to list,
download or erase logs. There is no code to write parameters or arm; `Request` in
[`src/mavlink.rs`](src/mavlink.rs) is the whole list. Logs are erased only when you confirm it, and never while the
vehicle is armed.

**Your logs stay on your computer.** Nothing goes online unless you choose a map. Map pictures then come from
OpenStreetMap (streets) or Esri (the others), which shows them the area you are viewing, but never the log. Your
choice is remembered; pick *No map* to stop. Pictures are kept in the system cache folder under `ArduLog/tiles`.

The map services have their own usage terms. Check them before you distribute a build of this app.

## Good to know

- *Unknown date* means there was no GPS time.
- A lost GPS fix or more than two seconds between fixes breaks the track. ArduLog does not draw a position or place errors inside a gap.
- If a log has no arming records and `LOG_DISARMED` is 0, the whole log counts as armed time, marked *inferred*.
- Downloading from a flight controller has been tested on a Mac only. On Windows and Linux the app is built, tested and
  started automatically, but not yet with a real flight controller.
- *Erase all…* has been tested with a simulated flight controller only. Download the logs you want to keep before you use it.
- In 3D the ground is flat at home height, so hills are not drawn.

## Development

```sh
cargo test
python3 scripts/crosscheck.py flight.bin    # compares every field with pymavlink
```

The app icon is drawn by [`scripts/make_icon.py`](scripts/make_icon.py). Change it there, then run
`uv run --with pillow python scripts/make_icon.py`.

The banner art was generated with ChatGPT.

ArduLog is an independent project and is not affiliated with ArduPilot.

## License

[MIT](LICENSE)
