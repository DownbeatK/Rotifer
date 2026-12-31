// SPDX-License-Identifier: GPL-3.0-or-later
//! Saving photos as PNG.

use std::fs::{self, File};
use std::io::BufWriter;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow};
use gtk::cairo;

use crate::measure::Measurement;
use crate::overlay::{self, View};
use crate::video::Frame;

/// Extras drawn into an annotated photo.
#[derive(Debug, Clone, Default)]
pub struct Notes {
    pub measurements: Vec<Measurement>,
    pub scale_bar: bool,
}

/// Save to a new file. With a calibration, the real pixel size is stored in the
/// PNG so tools such as ImageJ can read it.
pub fn save(
    frame: &Frame,
    notes: Option<&Notes>,
    um_per_px: Option<f64>,
    path: &Path,
) -> Result<()> {
    let mut rgb = to_rgb(frame);
    if let Some(notes) = notes {
        rgb = annotate(frame, notes, um_per_px)?;
    }
    let file =
        File::create_new(path).with_context(|| format!("Could not create {}", path.display()))?;
    let mut encoder = png::Encoder::new(BufWriter::new(file), frame.width, frame.height);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::Fast);
    if let Some(scale) = um_per_px {
        let per_metre = (1e6 / scale).round();
        if (1.0..f64::from(i32::MAX)).contains(&per_metre) {
            encoder.set_pixel_dims(Some(png::PixelDimensions {
                xppu: per_metre as u32,
                yppu: per_metre as u32,
                unit: png::Unit::Meter,
            }));
        }
    }
    let mut writer = encoder.write_header()?;
    writer.write_image_data(&rgb)?;
    writer.finish()?;
    Ok(())
}

fn to_rgb(frame: &Frame) -> Vec<u8> {
    frame
        .data
        .chunks(frame.stride)
        .take(frame.height as usize)
        .flat_map(|row| row[..frame.width as usize * 4].as_chunks::<4>().0)
        .flat_map(|px| [px[0], px[1], px[2]])
        .collect()
}

fn annotate(frame: &Frame, notes: &Notes, um_per_px: Option<f64>) -> Result<Vec<u8>> {
    let (width, height) = (frame.width as usize, frame.height as usize);
    let mut surface = cairo::ImageSurface::create(
        cairo::Format::Rgb24,
        frame.width as i32,
        frame.height as i32,
    )?;
    let stride = surface.stride() as usize;
    {
        let mut data = surface.data()?;
        for (to, from) in data.chunks_mut(stride).zip(frame.data.chunks(frame.stride)) {
            for (to, from) in to
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(from.as_chunks::<4>().0)
                .take(width)
            {
                let pixel = u32::from_be_bytes([0, from[0], from[1], from[2]]);
                to.copy_from_slice(&pixel.to_ne_bytes());
            }
        }
    }
    {
        let cr = cairo::Context::new(&surface)?;
        let view = View {
            scale: 1.0,
            left: 0.0,
            top: 0.0,
        };
        let size = (f64::from(frame.width) / 1000.0).max(1.0);
        for m in &notes.measurements {
            overlay::draw_measurement(&cr, m, view, size)?;
        }
        if let (true, Some(scale)) = (notes.scale_bar, um_per_px) {
            overlay::draw_scale_bar(&cr, (frame.width, frame.height), scale, view, size)?;
        }
    }
    surface.flush();
    let data = surface.data()?;
    let mut rgb = Vec::with_capacity(width * height * 3);
    for row in data.chunks(stride).take(height) {
        for px in row.as_chunks::<4>().0.iter().take(width) {
            let [_, r, g, b] = u32::from_ne_bytes([px[0], px[1], px[2], px[3]]).to_be_bytes();
            rgb.extend([r, g, b]);
        }
    }
    Ok(rgb)
}

/// A free, dated file name in `folder`, which is created if needed.
pub fn new_path(folder: &Path, ending: &str) -> Result<PathBuf> {
    fs::create_dir_all(folder).with_context(|| format!("Could not create {}", folder.display()))?;
    let stamp = gtk::glib::DateTime::now_local()?.format("%Y-%m-%d_%H-%M-%S")?;
    (1..1000)
        .map(|n| match n {
            1 => folder.join(format!("{stamp}{ending}")),
            n => folder.join(format!("{stamp}_{n}{ending}")),
        })
        .find(|path| !path.exists())
        .ok_or_else(|| anyhow!("Too many files named {stamp}"))
}
