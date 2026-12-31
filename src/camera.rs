// SPDX-License-Identifier: GPL-3.0-or-later
//! Finding cameras, their video modes and their picture controls (V4L2).

use std::fs;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow};
use v4l::control::{Control as V4lControl, Flags, MenuItem, Type, Value};
use v4l::frameinterval::FrameIntervalEnum;
use v4l::framesize::FrameSizeEnum;
use v4l::video::Capture;

/// USB IDs of microscope cameras we prefer over, say, a laptop webcam.
const MICROSCOPES: &[&str] = &["0ac8:e503"]; // Celestron 5MP imager 44422

const ZOOM_ABSOLUTE: u32 = 0x009a_090d;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Mjpeg,
    Yuyv,
    Grey,
}

impl Format {
    fn from_fourcc(code: &[u8; 4]) -> Option<Self> {
        match code {
            b"MJPG" | b"JPEG" => Some(Self::Mjpeg),
            b"YUYV" => Some(Self::Yuyv),
            b"GREY" => Some(Self::Grey),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Mode {
    pub format: Format,
    pub width: u32,
    pub height: u32,
    /// Frames per second as a fraction.
    pub fps: (u32, u32),
}

impl Mode {
    pub fn label(&self) -> String {
        let format = match self.format {
            Format::Mjpeg => "compressed",
            Format::Yuyv => "uncompressed",
            Format::Grey => "greyscale",
        };
        let fps = f64::from(self.fps.0) / f64::from(self.fps.1.max(1));
        format!(
            "{}×{}, {format}, up to {fps:.0} fps",
            self.width, self.height
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    Device(PathBuf),
    /// A moving test picture, for trying the app without a camera.
    Test,
}

#[derive(Debug, Clone)]
pub struct Camera {
    pub name: String,
    /// "vendor:product", empty when the camera is not on USB.
    pub usb_id: String,
    pub source: Source,
    /// Best first: large before small, fast before slow.
    pub modes: Vec<Mode>,
}

impl Camera {
    pub fn is_microscope(&self) -> bool {
        MICROSCOPES.contains(&self.usb_id.as_str())
    }

    /// Identifies the camera model in saved calibrations.
    pub fn key(&self) -> String {
        if self.usb_id.is_empty() {
            self.name.clone()
        } else {
            format!("{} ({})", self.name, self.usb_id)
        }
    }

    /// Same modes as the Celestron 5MP imager.
    pub fn test() -> Self {
        let mode = |format, width, height, fps| Mode {
            format,
            width,
            height,
            fps: (fps, 1),
        };
        Self {
            name: "Test picture".into(),
            usb_id: String::new(),
            source: Source::Test,
            modes: vec![
                mode(Format::Mjpeg, 2592, 1944, 30),
                mode(Format::Mjpeg, 1600, 1200, 30),
                mode(Format::Yuyv, 1600, 1200, 5),
                mode(Format::Mjpeg, 1280, 960, 30),
                mode(Format::Yuyv, 1280, 960, 5),
            ],
        }
    }
}

/// All usable cameras, microscopes first.
pub fn list() -> Vec<Camera> {
    let mut nodes: Vec<(u32, PathBuf)> = fs::read_dir("/dev")
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let number = entry
                .file_name()
                .to_str()?
                .strip_prefix("video")?
                .parse()
                .ok()?;
            Some((number, entry.path()))
        })
        .collect();
    nodes.sort();
    // Nodes that only carry metadata have no modes and are dropped here.
    let mut cameras: Vec<Camera> = nodes
        .iter()
        .filter_map(|(number, path)| probe(*number, path).ok())
        .filter(|camera| !camera.modes.is_empty())
        .collect();
    cameras.sort_by_key(|camera| !camera.is_microscope());
    cameras
}

fn probe(number: u32, path: &Path) -> Result<Camera> {
    guard(|| {
        let device = v4l::Device::with_path(path)?;
        let caps = device.query_caps()?;
        let mut modes = Vec::new();
        for description in device.enum_formats()? {
            let Some(format) = Format::from_fourcc(&description.fourcc.repr) else {
                continue;
            };
            for size in device.enum_framesizes(description.fourcc)? {
                let (width, height) = match size.size {
                    FrameSizeEnum::Discrete(d) => (d.width, d.height),
                    FrameSizeEnum::Stepwise(s) => (s.max_width, s.max_height),
                };
                let fps = device
                    .enum_frameintervals(description.fourcc, width, height)
                    .unwrap_or_default()
                    .into_iter()
                    .map(|i| match i.interval {
                        FrameIntervalEnum::Discrete(f) => (f.denominator, f.numerator),
                        FrameIntervalEnum::Stepwise(s) => (s.min.denominator, s.min.numerator),
                    })
                    .filter(|f| f.0 > 0 && f.1 > 0)
                    .max_by(|a, b| rate(*a).total_cmp(&rate(*b)));
                if let Some(fps) = fps {
                    modes.push(Mode {
                        format,
                        width,
                        height,
                        fps,
                    });
                }
            }
        }
        sort_modes(&mut modes);
        Ok(Camera {
            name: tidy_name(&caps.card),
            usb_id: usb_id(number).unwrap_or_default(),
            source: Source::Device(path.to_owned()),
            modes,
        })
    })
}

fn rate(fps: (u32, u32)) -> f64 {
    f64::from(fps.0) / f64::from(fps.1)
}

fn sort_modes(modes: &mut Vec<Mode>) {
    modes.sort_by(|a, b| {
        let size = |m: &Mode| u64::from(m.width) * u64::from(m.height);
        size(b)
            .cmp(&size(a))
            .then(rate(b.fps).total_cmp(&rate(a.fps)))
    });
    modes.dedup();
}

/// Drivers often report "Name: Na", repeating the start of the name.
fn tidy_name(card: &str) -> String {
    match card.split_once(": ") {
        Some((name, rest)) if name.starts_with(rest.trim()) => name.to_owned(),
        _ => card.trim().to_owned(),
    }
}

fn usb_id(number: u32) -> Option<String> {
    // "device" is the USB interface; its parent is the USB device.
    let interface =
        fs::canonicalize(format!("/sys/class/video4linux/video{number}/device")).ok()?;
    let read = |name| fs::read_to_string(interface.parent()?.join(name)).ok();
    Some(format!(
        "{}:{}",
        read("idVendor")?.trim(),
        read("idProduct")?.trim()
    ))
}

/// The V4L2 crate panics on control types newer than itself. Turn that into an
/// error so an unusual camera cannot take the app down.
fn guard<T>(work: impl FnOnce() -> Result<T>) -> Result<T> {
    catch_unwind(AssertUnwindSafe(work)).unwrap_or_else(|_| {
        Err(anyhow!(
            "The camera reported something this app does not understand"
        ))
    })
}

#[derive(Debug, Clone, PartialEq)]
pub enum ControlKind {
    Range { min: i64, max: i64, step: i64 },
    Switch,
    Menu(Vec<(i64, String)>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Control {
    pub id: u32,
    pub name: String,
    pub kind: ControlKind,
    pub default: i64,
    pub value: i64,
    /// False while an automatic setting has taken over.
    pub active: bool,
}

/// Brightness, exposure, white balance and so on, for an open camera.
pub struct Controls {
    device: v4l::Device,
}

impl Controls {
    pub fn open(path: &Path) -> Result<Self> {
        let device = v4l::Device::with_path(path)
            .with_context(|| format!("Could not open {}", path.display()))?;
        let controls = Self { device };
        // Digital zoom would silently make every calibration wrong.
        if let Ok(all) = controls.query()
            && let Some(zoom) = all.iter().find(|c| c.id == ZOOM_ABSOLUTE)
            && zoom.value != zoom.default
        {
            controls.set(zoom, zoom.default)?;
        }
        Ok(controls)
    }

    pub fn list(&self) -> Result<Vec<Control>> {
        let mut all = self.query()?;
        all.retain(|c| c.id != ZOOM_ABSOLUTE);
        Ok(all)
    }

    fn query(&self) -> Result<Vec<Control>> {
        guard(|| {
            let mut found = Vec::new();
            for d in self.device.query_controls()? {
                if d.flags
                    .intersects(Flags::DISABLED | Flags::READ_ONLY | Flags::WRITE_ONLY)
                {
                    continue;
                }
                let kind = match d.typ {
                    Type::Integer if d.maximum > d.minimum => ControlKind::Range {
                        min: d.minimum,
                        max: d.maximum,
                        step: i64::try_from(d.step).unwrap_or(1).max(1),
                    },
                    Type::Boolean => ControlKind::Switch,
                    Type::Menu => ControlKind::Menu(
                        d.items
                            .unwrap_or_default()
                            .into_iter()
                            .map(|(index, item)| match item {
                                MenuItem::Name(name) => (i64::from(index), name),
                                MenuItem::Value(value) => (i64::from(index), value.to_string()),
                            })
                            .collect(),
                    ),
                    _ => continue,
                };
                let value = match self.device.control(d.id).map(|c| c.value) {
                    Ok(Value::Integer(v)) => v,
                    Ok(Value::Boolean(v)) => i64::from(v),
                    _ => continue,
                };
                found.push(Control {
                    id: d.id,
                    name: d.name,
                    kind,
                    default: d.default,
                    value,
                    active: !d.flags.intersects(Flags::INACTIVE | Flags::GRABBED),
                });
            }
            Ok(found)
        })
    }

    pub fn set(&self, control: &Control, value: i64) -> Result<()> {
        let value = match control.kind {
            ControlKind::Switch => Value::Boolean(value != 0),
            _ => Value::Integer(value),
        };
        self.device
            .set_control(V4lControl {
                id: control.id,
                value,
            })
            .with_context(|| format!("The camera refused to change {}", control.name))
    }

    /// Put everything back to the camera's defaults, automatic modes last so
    /// that manual values are still accepted.
    pub fn reset(&self) -> Result<()> {
        let mut controls = self.list()?;
        controls.sort_by_key(|c| !matches!(c.kind, ControlKind::Range { .. }));
        for control in controls.iter().filter(|c| c.active) {
            self.set(control, control.default)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn largest_fastest_mode_comes_first() {
        let mut modes = Camera::test().modes;
        modes.reverse();
        sort_modes(&mut modes);
        assert_eq!(modes, Camera::test().modes);
    }

    #[test]
    fn tidies_driver_names() {
        assert_eq!(
            tidy_name("Celestron 5MP Imager: Celestron"),
            "Celestron 5MP Imager"
        );
        assert_eq!(tidy_name("Cam: Other"), "Cam: Other");
    }

    #[test]
    fn a_panic_in_the_driver_layer_is_an_error() {
        assert!(guard::<()>(|| panic!("unknown control type")).is_err());
    }
}
