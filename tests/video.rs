// SPDX-License-Identifier: GPL-3.0-or-later
//! End-to-end checks with the test picture, in the Celestron imager's modes.

use std::fs::{self, File};
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::time::Duration;

use gst::prelude::*;
use rotifer::camera::{Camera, Format, Source};
use rotifer::measure::{Kind, Measurement, Point, Setup, Shape};
use rotifer::photo::{self, Notes};
use rotifer::video::{Live, wait_for_frame};

fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("rotifer-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// Decode a whole recording: (frames, width, height, first and last time in ms).
fn decode(path: &Path) -> (usize, i32, i32, u64, u64) {
    let pipeline = gst::parse::launch(&format!(
        "filesrc location={} ! matroskademux ! jpegdec ! appsink name=out sync=false",
        path.display()
    ))
    .unwrap()
    .downcast::<gst::Pipeline>()
    .unwrap();
    let sink = pipeline
        .by_name("out")
        .unwrap()
        .downcast::<gst_app::AppSink>()
        .unwrap();
    pipeline.set_state(gst::State::Playing).unwrap();
    let (mut frames, mut w, mut h, mut times) = (0, 0, 0, Vec::new());
    while let Ok(sample) = sink.pull_sample() {
        let caps = sample.caps().unwrap().structure(0).unwrap();
        (w, h) = (caps.get("width").unwrap(), caps.get("height").unwrap());
        times.push(sample.buffer().unwrap().pts().unwrap().mseconds());
        frames += 1;
    }
    pipeline.set_state(gst::State::Null).unwrap();
    (frames, w, h, times[0], *times.last().unwrap())
}

#[test]
fn every_mode_shows_and_records() {
    let dir = folder("record");
    for (i, mode) in Camera::test().modes.into_iter().enumerate() {
        let live = Live::start(&Source::Test, mode).unwrap();
        let frame = wait_for_frame(&live, Duration::from_secs(20)).unwrap();
        assert_eq!((frame.width, frame.height), (mode.width, mode.height));

        let path = dir.join(format!("{i}.mkv"));
        let recording = live.record(&path).unwrap();
        assert!(
            live.record(&dir.join("second.mkv")).is_err(),
            "one recording at a time"
        );
        std::thread::sleep(Duration::from_secs(2));
        recording.stop().unwrap();

        let (frames, w, h, first, last) = decode(&path);
        assert_eq!((w, h), (mode.width as i32, mode.height as i32));
        assert_eq!(first, 0);
        let least = if mode.format == Format::Mjpeg { 5 } else { 6 };
        assert!(frames >= least, "{mode:?} only recorded {frames} frames");
        assert!((1000..3500).contains(&last), "{mode:?} lasted {last} ms");

        // The live view carries on, and a second recording works.
        let before = live.frame_count();
        live.record(&dir.join(format!("{i}-again.mkv")))
            .map(|r| {
                std::thread::sleep(Duration::from_millis(900));
                r.stop().unwrap()
            })
            .unwrap();
        assert!(live.frame_count() > before);
    }
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn never_overwrites() {
    let dir = folder("keep");
    let mode = Camera::test().modes[3];
    let live = Live::start(&Source::Test, mode).unwrap();
    let frame = wait_for_frame(&live, Duration::from_secs(20)).unwrap();
    let path = dir.join("mine");
    fs::write(&path, "precious").unwrap();
    assert!(live.record(&path).is_err());
    assert!(photo::save(&frame, None, None, &path).is_err());
    assert_eq!(fs::read_to_string(&path).unwrap(), "precious");
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn photos_keep_pixels_and_scale() {
    let dir = folder("photo");
    let mode = Camera::test().modes[0];
    let live = Live::start(&Source::Test, mode).unwrap();
    let frame = wait_for_frame(&live, Duration::from_secs(20)).unwrap();
    let setup = Setup {
        camera: "c".into(),
        objective: "10×".into(),
        width: 2592,
        height: 1944,
    };
    let line = Measurement {
        id: 1,
        note: "cell".into(),
        shape: Shape {
            kind: Kind::Line,
            points: vec![Point::new(200., 200.), Point::new(900., 200.)],
        },
        setup,
        um_per_px: Some(0.5),
    };
    let notes = Notes {
        measurements: vec![line],
        scale_bar: true,
    };
    let read = |path: &Path| {
        let mut reader = png::Decoder::new(BufReader::new(File::open(path).unwrap()))
            .read_info()
            .unwrap();
        let mut data = vec![0; reader.output_buffer_size().unwrap()];
        reader.next_frame(&mut data).unwrap();
        (data, reader.info().pixel_dims.unwrap().xppu)
    };
    photo::save(&frame, None, Some(0.5), &dir.join("plain.png")).unwrap();
    photo::save(&frame, Some(&notes), Some(0.5), &dir.join("notes.png")).unwrap();
    let (plain, per_metre) = read(&dir.join("plain.png"));
    let (marked, _) = read(&dir.join("notes.png"));
    assert_eq!(per_metre, 2_000_000);
    assert_eq!(plain.len(), 2592 * 1944 * 3);
    let at = |x: usize, y: usize| (y * 2592 + x) * 3;
    for (x, y) in [(0, 0), (1296, 972), (2591, 1000)] {
        assert_eq!(
            plain[at(x, y)..at(x, y) + 3],
            frame.data[y * frame.stride + x * 4..][..3]
        );
        assert_eq!(
            plain[at(x, y)],
            marked[at(x, y)],
            "unmarked pixels stay the same"
        );
    }
    let yellow = &marked[at(500, 200)..at(500, 200) + 3];
    assert!(
        yellow[0] > 200 && yellow[2] < 100,
        "line drawn in yellow, got {yellow:?}"
    );
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_missing_camera_is_an_error() {
    let source = Source::Device("/dev/video-none".into());
    let result = Live::start(&source, Camera::test().modes[0])
        .and_then(|live| wait_for_frame(&live, Duration::from_secs(5)).map(|_| ()));
    assert!(result.is_err());
}
