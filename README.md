<!-- LOGO: save the chosen logo as docs/images/logo.svg, then add this line here:
<img src="docs/images/logo.svg" alt="" width="96"> -->

# Rotifer

**See, record and measure what's under your microscope, on Linux.**

Rotifer is a free, open-source app for USB microscope cameras. It began as a way
to keep the Celestron 5MP Digital Microscope Imager useful on Linux, because its
own software only runs on Windows.

[What it does](#what-it-does) · [How it works](#how-it-works) ·
[Install](#install) · [Use](#use) · [Which cameras work](#which-cameras-work)

![The Rotifer window. A specimen fills the left side with two lengths, a circle and an angle marked on it. The panel on the right lists each measurement.](docs/images/measure.png)

<!-- SIMULATED: delete this note once all three pictures come from a real microscope. -->
> [!NOTE]
> The screenshots show the real app with a simulated camera. The specimen and
> ruler are drawings, and the frame rates are not from a real microscope.

## What it does

- **Live view:** zoom in, freeze the picture, and adjust the exposure, gain,
  white balance and other controls your camera offers.
- **Photos:** save PNG files at the resolution you choose, with an optional
  second copy that has your measurements drawn on it.
- **Video:** record to MKV. Compressed video is stored exactly as the camera
  sent it, so recording doesn't reduce its quality.
- **Measurements:** measure lines, angles, boxes, circles and areas. Add notes,
  show a scale bar, and export everything to a CSV file.

## How it works

### Plug in the camera

Rotifer uses the standard USB camera support built into Linux, so there is no
driver to install. It recognizes the Celestron imager by its USB ID
(`0ac8:e503`) and picks it ahead of a laptop's webcam.

The picture goes to the window and, while you record, to a video file.

![Rotifer while recording. The Record button has turned into a red Stop button, and the recording time is shown under the window title.](docs/images/record.png)

### Set the scale once

Put a ruler slide, also called a stage micrometer, under the lens. Click two
marks and type the distance between them. Rotifer then knows how much real
distance each pixel covers.

Do this once for each objective and resolution, and Rotifer remembers it. Until
you do, sizes are shown in pixels.

![Calibrating in Rotifer. A yellow line joins two marks on a ruler slide.](docs/images/calibrate.png)

### Private by design

Rotifer has no network code and needs no special permissions beyond access to
the camera. Its own code is written in Rust with `unsafe` code turned off, which
prevents most memory bugs. It relies on GTK 4 for the window and GStreamer for
video, which are written mostly in C.

## Install

For now you build Rotifer yourself. You need Ubuntu 24.04, Debian 13 or
something newer. On another distribution, you need GTK 4.14 and libadwaita 1.5
or later.

On Debian, Ubuntu or Mint, install the build tools:

```sh
sudo apt install build-essential git curl libclang-dev libgtk-4-dev \
  libadwaita-1-dev libgstreamer1.0-dev libgstreamer-plugins-base1.0-dev \
  gstreamer1.0-plugins-base gstreamer1.0-plugins-good
```

If `cargo --version` shows nothing, or a version before 1.92, install Rust from
[rustup.rs](https://rustup.rs). Then build and open Rotifer:

```sh
git clone -b first-app https://github.com/DownbeatK/Rotifer
cd Rotifer
cargo build --release
./target/release/rotifer
```

Two options help with testing:

- `./target/release/rotifer --check` tries every video mode of a known
  microscope camera and prints the frame rate that really arrives.
- `./target/release/rotifer --test-camera` lets you try the app without a camera.

## Use

- **Photo** (Ctrl+S) saves a PNG in `Pictures/Rotifer`. Turn on *Save annotated
  copy of photos* to also get one with measurements drawn on it.
- **Record** (Ctrl+R) saves an MKV video in `Videos/Rotifer`.
- **Freeze** (Ctrl+F) holds the picture still for measuring.
- **Calibrate** sets the scale, as described above.
- **Line, Angle, Box, Circle, Area** measure. Clicking adds points, Escape
  cancels, and Enter or a double-click finishes an area.
- **Export CSV** (Ctrl+E) saves all measurements, with their notes.

Measurements are not kept after you close the app, so export them first.
Calibrations are kept in `~/.config/rotifer/settings.json`.

## Which cameras work

Rotifer has been run with a real Celestron 5MP Digital Microscope Imager (model
44422), and all five of its video modes work. In that first test, the compressed
modes ran at 7 to 9 frames per second. Other standard USB (UVC) cameras should
work but have not been tested.

This is an early version. If something goes wrong,
[report it on GitHub](https://github.com/DownbeatK/Rotifer/issues).

## License

Rotifer is free software under the GPL-3.0 or any later version. See
[LICENSE](LICENSE). It is not affiliated with Celestron.
