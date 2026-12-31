// SPDX-License-Identifier: GPL-3.0-or-later
//! Live video and recording, built on GStreamer.
//!
//! The live pipeline has two outputs: decoded RGBA pictures for the screen,
//! and the camera's own frames for recording. A recording is a separate
//! pipeline, so starting or stopping one never disturbs the live view.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use gst::prelude::*;
use gtk::glib;

use crate::camera::{Format, Mode, Source};

/// One decoded RGBA picture.
#[derive(Debug, Clone)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub stride: usize,
    pub data: glib::Bytes,
}

#[derive(Default)]
struct Shared {
    latest: Mutex<Option<Frame>>,
    frames: AtomicU64,
    recorder: Mutex<Option<Feed>>,
}

struct Feed {
    input: gst_app::AppSrc,
    first: Option<gst::ClockTime>,
    frames: u64,
}

/// A panic elsewhere must not stop the video, so ignore poisoning.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

pub struct Live {
    pipeline: gst::Pipeline,
    shared: Arc<Shared>,
    mode: Mode,
}

impl Live {
    pub fn start(source: &Source, mode: Mode) -> Result<Self> {
        gst::init()?;
        let pipeline = gst::Pipeline::new();
        let shared = Arc::new(Shared::default());
        let tee = gst::ElementFactory::make("tee").build()?;
        let caps = gst::ElementFactory::make("capsfilter")
            .property("caps", mode_caps(&mode))
            .build()?;

        match source {
            Source::Device(path) => {
                let path = path.to_str().context("Unusual camera path")?;
                let src = gst::ElementFactory::make("v4l2src")
                    .property("device", path)
                    .build()?;
                pipeline.add_many([&src, &caps, &tee])?;
                gst::Element::link_many([&src, &caps, &tee])?;
            }
            Source::Test => {
                let src = gst::ElementFactory::make("videotestsrc")
                    .property("is-live", true)
                    .property_from_str("pattern", "ball")
                    .build()?;
                let raw = gst::ElementFactory::make("capsfilter")
                    .property("caps", raw_caps(&mode))
                    .build()?;
                pipeline.add_many([&src, &raw, &caps, &tee])?;
                src.link(&raw)?;
                if mode.format == Format::Mjpeg {
                    let encoder = gst::ElementFactory::make("jpegenc").build()?;
                    pipeline.add(&encoder)?;
                    gst::Element::link_many([&raw, &encoder, &caps, &tee])?;
                } else {
                    gst::Element::link_many([&raw, &caps, &tee])?;
                }
            }
        }

        add_view(&pipeline, &tee, &mode, &shared)?;
        add_feed(&pipeline, &tee, &shared)?;

        let live = Self {
            pipeline,
            shared,
            mode,
        };
        if live.pipeline.set_state(gst::State::Playing).is_err() {
            let reason = live.poll_error().unwrap_or_else(|| "unknown reason".into());
            bail!("Could not start the camera: {reason}");
        }
        Ok(live)
    }

    pub fn latest(&self) -> Option<Frame> {
        lock(&self.shared.latest).clone()
    }

    /// Total pictures decoded so far.
    pub fn frame_count(&self) -> u64 {
        self.shared.frames.load(Ordering::Relaxed)
    }

    /// The reason the video stopped, if it did.
    pub fn poll_error(&self) -> Option<String> {
        let message = self
            .pipeline
            .bus()?
            .pop_filtered(&[gst::MessageType::Error, gst::MessageType::Eos])?;
        Some(match message.view() {
            gst::MessageView::Error(e) => e.error().message().to_owned(),
            _ => "The camera stopped sending video".into(),
        })
    }

    /// Record to a new Matroska file. Compressed video is stored exactly as the
    /// camera sent it; uncompressed video is saved as high quality JPEG frames.
    pub fn record(&self, path: &Path) -> Result<Recording> {
        let mut feed = lock(&self.shared.recorder);
        if feed.is_some() {
            bail!("Already recording");
        }
        // Reserve the name, so an existing file is never replaced.
        std::fs::File::create_new(path)
            .with_context(|| format!("Could not create {}", path.display()))?;

        let input = gst_app::AppSrc::builder()
            .caps(&mode_caps(&self.mode))
            .format(gst::Format::Time)
            .is_live(true)
            // If the disk cannot keep up, drop frames rather than fill memory.
            .max_bytes(256 * 1024 * 1024)
            .leaky_type(gst_app::AppLeakyType::Downstream)
            .build();
        let muxer = gst::ElementFactory::make("matroskamux").build()?;
        let output = gst::ElementFactory::make("filesink")
            .property("location", path.to_str().context("Unusual file name")?)
            .build()?;
        let pipeline = gst::Pipeline::new();
        pipeline.add_many([input.upcast_ref(), &muxer, &output])?;
        if self.mode.format == Format::Mjpeg {
            input.link(&muxer)?;
        } else {
            let convert = gst::ElementFactory::make("videoconvert").build()?;
            let encoder = gst::ElementFactory::make("jpegenc")
                .property("quality", 95i32)
                .build()?;
            pipeline.add_many([&convert, &encoder])?;
            gst::Element::link_many([input.upcast_ref(), &convert, &encoder, &muxer])?;
        }
        muxer.link(&output)?;
        pipeline
            .set_state(gst::State::Playing)
            .context("Could not start recording")?;
        *feed = Some(Feed {
            input,
            first: None,
            frames: 0,
        });
        Ok(Recording {
            pipeline,
            shared: self.shared.clone(),
            path: path.to_owned(),
            finished: false,
        })
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        let _ = self.pipeline.set_state(gst::State::Null);
    }
}

#[must_use]
pub struct Recording {
    pipeline: gst::Pipeline,
    shared: Arc<Shared>,
    path: PathBuf,
    finished: bool,
}

impl Recording {
    pub fn poll_error(&self) -> Option<String> {
        match self
            .pipeline
            .bus()?
            .pop_filtered(&[gst::MessageType::Error])?
            .view()
        {
            gst::MessageView::Error(e) => Some(e.error().message().to_owned()),
            _ => None,
        }
    }

    /// Finish the file. Blocks until everything is written.
    pub fn stop(mut self) -> Result<PathBuf> {
        self.finish()?;
        Ok(self.path.clone())
    }

    fn finish(&mut self) -> Result<()> {
        if self.finished {
            return Ok(());
        }
        self.finished = true;
        let feed = lock(&self.shared.recorder).take();
        let frames = feed.as_ref().map_or(0, |f| f.frames);
        if let Some(feed) = feed {
            let _ = feed.input.end_of_stream();
        }
        let done = self.pipeline.bus().and_then(|bus| {
            bus.timed_pop_filtered(
                gst::ClockTime::from_seconds(30),
                &[gst::MessageType::Eos, gst::MessageType::Error],
            )
        });
        let result = match done.as_ref().map(|m| m.view()) {
            Some(gst::MessageView::Eos(_)) if frames > 0 => Ok(()),
            Some(gst::MessageView::Eos(_)) => Err(anyhow!("The camera sent no video to record")),
            Some(gst::MessageView::Error(e)) => {
                Err(anyhow!("Recording failed: {}", e.error().message()))
            }
            _ => Err(anyhow!("Timed out while finishing the recording")),
        };
        let _ = self.pipeline.set_state(gst::State::Null);
        if frames == 0 {
            // Only the empty file we created ourselves.
            let _ = std::fs::remove_file(&self.path);
        }
        result
    }
}

impl Drop for Recording {
    fn drop(&mut self) {
        let _ = self.finish();
    }
}

fn mode_caps(mode: &Mode) -> gst::Caps {
    match mode.format {
        Format::Mjpeg => gst::Caps::builder("image/jpeg")
            .field("width", mode.width as i32)
            .field("height", mode.height as i32)
            .field("framerate", fraction(mode))
            .build(),
        _ => raw_caps(mode),
    }
}

fn raw_caps(mode: &Mode) -> gst::Caps {
    let format = match mode.format {
        Format::Mjpeg => "I420",
        Format::Yuyv => "YUY2",
        Format::Grey => "GRAY8",
    };
    gst::Caps::builder("video/x-raw")
        .field("format", format)
        .field("width", mode.width as i32)
        .field("height", mode.height as i32)
        .field("framerate", fraction(mode))
        .build()
}

fn fraction(mode: &Mode) -> gst::Fraction {
    gst::Fraction::new(mode.fps.0 as i32, mode.fps.1.max(1) as i32)
}

fn add_view(
    pipeline: &gst::Pipeline,
    tee: &gst::Element,
    mode: &Mode,
    shared: &Arc<Shared>,
) -> Result<()> {
    // Show the newest picture; skip frames if decoding falls behind.
    let queue = gst::ElementFactory::make("queue")
        .property("max-size-buffers", 2u32)
        .property("max-size-bytes", 0u32)
        .property("max-size-time", 0u64)
        .property_from_str("leaky", "downstream")
        .build()?;
    let convert = gst::ElementFactory::make("videoconvert")
        .property("n-threads", 0u32)
        .build()?;
    let shared = shared.clone();
    let sink = gst_app::AppSink::builder()
        .caps(
            &gst::Caps::builder("video/x-raw")
                .field("format", "RGBA")
                .build(),
        )
        .sync(false)
        .max_buffers(1)
        .drop(true)
        .callbacks(
            gst_app::AppSinkCallbacks::builder()
                .new_sample(move |sink| {
                    let sample = sink.pull_sample().map_err(|_| gst::FlowError::Eos)?;
                    let frame = to_frame(&sample).ok_or(gst::FlowError::Error)?;
                    *lock(&shared.latest) = Some(frame);
                    shared.frames.fetch_add(1, Ordering::Relaxed);
                    Ok(gst::FlowSuccess::Ok)
                })
                .build(),
        )
        .build();
    pipeline.add_many([&queue, &convert, sink.upcast_ref()])?;
    tee.link(&queue)?;
    if mode.format == Format::Mjpeg {
        let decoder = gst::ElementFactory::make("jpegdec").build()?;
        // USB cameras send the odd damaged frame. Skip those.
        if decoder.has_property("max-errors") {
            decoder.set_property("max-errors", -1i32);
        }
        pipeline.add(&decoder)?;
        gst::Element::link_many([&queue, &decoder, &convert, sink.upcast_ref()])?;
    } else {
        gst::Element::link_many([&queue, &convert, sink.upcast_ref()])?;
    }
    Ok(())
}

fn to_frame(sample: &gst::Sample) -> Option<Frame> {
    let info = gst_video::VideoInfo::from_caps(sample.caps()?).ok()?;
    let buffer = sample.buffer_owned()?;
    let map = buffer.into_mapped_buffer_readable().ok()?;
    let stride = usize::try_from(*info.stride().first()?).ok()?;
    let needed = stride.checked_mul(info.height() as usize)?;
    (stride >= info.width() as usize * 4 && map.len() >= needed).then(|| Frame {
        width: info.width(),
        height: info.height(),
        stride,
        data: glib::Bytes::from_owned(map),
    })
}

fn add_feed(pipeline: &gst::Pipeline, tee: &gst::Element, shared: &Arc<Shared>) -> Result<()> {
    let queue = gst::ElementFactory::make("queue").build()?;
    let shared = shared.clone();
    let sink = gst_app::AppSink::builder()
        .sync(false)
        .callbacks(
            gst_app::AppSinkCallbacks::builder()
                .new_sample(move |sink| {
                    let sample = sink.pull_sample().map_err(|_| gst::FlowError::Eos)?;
                    if let Some(feed) = lock(&shared.recorder).as_mut() {
                        feed.push(&sample);
                    }
                    Ok(gst::FlowSuccess::Ok)
                })
                .build(),
        )
        .build();
    pipeline.add_many([&queue, sink.upcast_ref()])?;
    gst::Element::link_many([tee, &queue, sink.upcast_ref()])?;
    Ok(())
}

impl Feed {
    fn push(&mut self, sample: &gst::Sample) {
        let Some(buffer) = sample.buffer() else {
            return;
        };
        let Some(time) = buffer.pts() else { return };
        let first = *self.first.get_or_insert(time);
        // A deep copy: camera drivers own only a few buffers and need them back.
        let Ok(mut copy) = buffer.copy_deep() else {
            return;
        };
        let writable = copy.make_mut();
        writable.set_pts(time.saturating_sub(first));
        writable.set_dts(gst::ClockTime::NONE);
        if self.input.push_buffer(copy).is_ok() {
            self.frames += 1;
        }
    }
}

/// Wait for the first picture. For tests and command line checks.
pub fn wait_for_frame(live: &Live, limit: Duration) -> Result<Frame> {
    let start = std::time::Instant::now();
    while start.elapsed() < limit {
        if let Some(frame) = live.latest() {
            return Ok(frame);
        }
        if let Some(error) = live.poll_error() {
            bail!(error);
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    bail!(
        "The camera sent no picture within {} seconds",
        limit.as_secs()
    )
}
