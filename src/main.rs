// SPDX-License-Identifier: GPL-3.0-or-later

mod window;

use std::process::ExitCode;
use std::time::Duration;

use adw::prelude::*;
use gtk::glib;
use rotifer::{camera, video};

const APP_ID: &str = "io.github.DownbeatK.Rotifer";

const HELP: &str = "Rotifer: live view, photos, video and measurements

Usage: rotifer [OPTION]

  --test-camera   Add a moving test picture to the camera list and select it
  --check         List cameras and test every video mode, without a window
  --version       Show the version
  --help          Show this help";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let test_camera = match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        [] => false,
        ["--test-camera"] => true,
        ["--check"] => return check(),
        ["--version"] => {
            println!("rotifer {}", env!("CARGO_PKG_VERSION"));
            return ExitCode::SUCCESS;
        }
        ["--help"] => {
            println!("{HELP}");
            return ExitCode::SUCCESS;
        }
        _ => {
            eprintln!("{HELP}");
            return ExitCode::FAILURE;
        }
    };

    glib::set_application_name("Rotifer");
    if let Err(error) = gst::init() {
        eprintln!("Could not start GStreamer: {error}");
        return ExitCode::FAILURE;
    }
    let app = adw::Application::builder().application_id(APP_ID).build();
    app.connect_activate(move |app| match app.active_window() {
        Some(window) => window.present(),
        None => window::open(app, test_camera),
    });
    // We have read the arguments already.
    let code = app.run_with_args::<&str>(&[]);
    ExitCode::from(code.get())
}

/// Try every mode for real and report the frame rate that arrives.
fn check() -> ExitCode {
    let cameras = camera::list();
    if cameras.is_empty() {
        println!("No cameras found.");
        return ExitCode::FAILURE;
    }
    let mut failed = false;
    for camera in cameras {
        let mark = if camera.is_microscope() {
            ", microscope"
        } else {
            ""
        };
        println!(
            "{} ({}{mark}) {:?}",
            camera.name, camera.usb_id, camera.source
        );
        // Leave webcams off: only list them.
        if !camera.is_microscope() {
            println!("  not tested, because it is not a known microscope");
            continue;
        }
        for mode in &camera.modes {
            let result = video::Live::start(&camera.source, *mode).and_then(|live| {
                video::wait_for_frame(&live, Duration::from_secs(8))?;
                let before = live.frame_count();
                std::thread::sleep(Duration::from_secs(3));
                Ok((live.frame_count() - before) as f64 / 3.0)
            });
            match result {
                Ok(fps) => println!("  {}: works, {fps:.1} fps measured", mode.label()),
                Err(error) => {
                    failed = true;
                    println!("  {}: FAILED, {error:#}", mode.label());
                }
            }
        }
        if let camera::Source::Device(path) = &camera.source {
            match camera::Controls::open(path).and_then(|c| c.list()) {
                Ok(controls) => {
                    for c in controls {
                        println!(
                            "  {} = {} (default {}) {:?}",
                            c.name, c.value, c.default, c.kind
                        );
                    }
                }
                Err(error) => {
                    failed = true;
                    println!("  controls: FAILED, {error:#}");
                }
            }
        }
    }
    if failed {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}
