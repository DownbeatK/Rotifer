# Rotifer

Live view, photos, video and measurements for USB microscope cameras on Linux.

Rotifer is written in Rust with GTK 4 and GStreamer. It was started for the
Celestron 5MP Digital Microscope Imager (model 44422, USB ID `0ac8:e503`), and
should work with any standard USB (UVC) camera. It is not affiliated with
Celestron.

**Status:** early. It has been tested with a simulated camera that uses the
imager's video modes, but not yet with a real imager.

## Install the build tools

You need Rust 1.92 or later, GTK 4.14 or later and libadwaita 1.5 or later.
Ubuntu 24.04, Debian 13 and later versions are new enough.

On Debian, Ubuntu or Mint:

```sh
sudo apt install build-essential git curl libclang-dev libgtk-4-dev \
  libadwaita-1-dev libgstreamer1.0-dev libgstreamer-plugins-base1.0-dev \
  gstreamer1.0-plugins-base gstreamer1.0-plugins-good
```

If `cargo --version` shows nothing, or a version before 1.92, install Rust from
[rustup.rs](https://rustup.rs).

## Build and run

```sh
cargo build --release
./target/release/rotifer --check   # test the microscope camera, no window
./target/release/rotifer           # open the app
```

`--check` tries every video mode of a known microscope camera and prints the
frame rate that really arrives. `--test-camera` lets you try the app without a
camera.

## Use

- **Photo** (Ctrl+S) saves a PNG in `Pictures/Rotifer` at the chosen resolution.
  Turn on *Save annotated copy* to also get one with measurements drawn on it.
- **Record** (Ctrl+R) saves a Matroska (`.mkv`) video in `Videos/Rotifer`.
  Compressed video is stored exactly as the camera sent it.
- **Freeze** (Ctrl+F) holds the picture still for measuring.
- **Calibrate** sets the scale. Put a ruler slide (stage micrometer) under the
  lens, click two marks, and enter the distance between them. Do this once for
  each objective and resolution. Until then, sizes are shown in pixels.
- **Line, Angle, Box, Circle, Area** measure. Clicking adds points, Escape
  cancels, and Enter or a double-click finishes an area.
- **Export CSV** (Ctrl+E) saves all measurements, with their notes.

Calibrations are kept in `~/.config/rotifer/settings.json`. Measurements are not
kept after you close the app, so export them first.

## Security

Rotifer has no network code and needs no special permissions beyond access to
the camera. Its own code contains no `unsafe` Rust, which the compiler enforces.
GTK, GStreamer and the camera bindings it relies on do contain C or unsafe code.

## Licence

GPL-3.0-or-later. See [LICENSE](LICENSE).
