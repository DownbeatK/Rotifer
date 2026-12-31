// SPDX-License-Identifier: GPL-3.0-or-later
//! The main window.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use adw::prelude::*;
use gtk::glib::clone;
use gtk::{gdk, gio, glib};

use rotifer::camera::{self, Camera, Control, ControlKind, Controls, Source};
use rotifer::measure::{self, Kind, Measurement, Point, Setup, Shape};
use rotifer::overlay::{self, View};
use rotifer::photo::{self, Notes};
use rotifer::settings::{self, Settings};
use rotifer::video::{Frame, Live, Recording};

const TOOLS: [(&str, &str, Option<Kind>); 6] = [
    ("Off", "Stop measuring", None),
    ("Line", "Click both ends", Some(Kind::Line)),
    (
        "Angle",
        "Click one arm, the corner, then the other arm",
        Some(Kind::Angle),
    ),
    ("Box", "Click two opposite corners", Some(Kind::Rectangle)),
    (
        "Circle",
        "Click the centre, then the edge",
        Some(Kind::Circle),
    ),
    (
        "Area",
        "Click each corner, then double-click or press Enter",
        Some(Kind::Polygon),
    ),
];

/// Zoom choices. `None` fits the window.
const ZOOMS: [(&str, Option<f64>); 5] = [
    ("Fit", None),
    ("50%", Some(0.5)),
    ("100%", Some(1.0)),
    ("200%", Some(2.0)),
    ("400%", Some(4.0)),
];

struct Ui {
    window: adw::ApplicationWindow,
    toasts: adw::ToastOverlay,
    title: adw::WindowTitle,
    pages: gtk::Stack,
    status: adw::StatusPage,
    picture: gtk::Picture,
    canvas: gtk::DrawingArea,
    stage: gtk::Overlay,
    cameras: gtk::DropDown,
    modes: gtk::DropDown,
    zoom: gtk::DropDown,
    objectives: gtk::DropDown,
    photo: gtk::Button,
    record: gtk::ToggleButton,
    freeze: gtk::ToggleButton,
    tools: Vec<gtk::ToggleButton>,
    hint: gtk::Label,
    scale_text: gtk::Label,
    annotate: gtk::Switch,
    scale_bar: gtk::Switch,
    list: gtk::ListBox,
    controls_box: gtk::Box,
}

struct State {
    test_camera: bool,
    cameras: Vec<Camera>,
    live: Option<Live>,
    recording: Option<(Recording, Instant)>,
    controls: Option<Rc<Controls>>,
    settings: Settings,
    frame: Option<Frame>,
    seen_frames: u64,
    measurements: Vec<Measurement>,
    next_id: u32,
    /// The shape being drawn, without the point under the mouse.
    draft: Option<Shape>,
    pointer: Option<Point>,
    calibrating: bool,
}

struct App {
    ui: Ui,
    state: RefCell<State>,
    /// Set while code, not the user, changes a widget.
    updating: Cell<bool>,
}

pub fn open(app: &adw::Application, test_camera: bool) {
    let path = settings::default_path();
    let (settings, problem) = match Settings::load(&path) {
        Ok(settings) => (settings, None),
        Err(error) => {
            // Keep the damaged file for the user instead of overwriting it.
            let kept = path.with_extension("json.damaged");
            let _ = std::fs::rename(&path, &kept);
            let text = format!(
                "{error:#}. Started with new settings; the old file is {}",
                kept.display()
            );
            (Settings::default(), Some(text))
        }
    };
    let this = Rc::new(App {
        ui: build(app),
        state: RefCell::new(State {
            test_camera,
            cameras: Vec::new(),
            live: None,
            recording: None,
            controls: None,
            settings,
            frame: None,
            seen_frames: 0,
            measurements: Vec::new(),
            next_id: 1,
            draft: None,
            pointer: None,
            calibrating: false,
        }),
        updating: Cell::new(false),
    });
    this.connect();
    this.fill_objectives(0);
    this.fill_list();
    this.find_cameras();
    this.ui.window.present();
    if let Some(text) = problem {
        this.toast(&text);
    }
}

fn row(title: &str, widget: &impl IsA<gtk::Widget>) -> gtk::Box {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    let label = gtk::Label::builder()
        .label(title)
        .xalign(0.0)
        .hexpand(true)
        .wrap(true)
        .build();
    label.set_mnemonic_widget(Some(widget));
    widget.set_valign(gtk::Align::Center);
    row.append(&label);
    row.append(widget);
    row
}

fn heading(text: &str) -> gtk::Label {
    gtk::Label::builder()
        .label(text)
        .xalign(0.0)
        .css_classes(["heading"])
        .margin_top(12)
        .build()
}

fn build(app: &adw::Application) -> Ui {
    let dropdown = |tip: &str| gtk::DropDown::builder().tooltip_text(tip).build();
    let (cameras, modes) = (dropdown("Camera"), dropdown("Resolution"));
    let zoom = gtk::DropDown::from_strings(&ZOOMS.map(|z| z.0));
    zoom.set_tooltip_text(Some("Zoom"));
    let refresh = gtk::Button::builder()
        .icon_name("view-refresh-symbolic")
        .tooltip_text("Look for cameras again (F5)")
        .action_name("win.refresh")
        .build();
    let photo = gtk::Button::builder()
        .label("Photo")
        .tooltip_text("Save a photo (Ctrl+S)")
        .action_name("win.photo")
        .build();
    photo.add_css_class("suggested-action");
    let record = gtk::ToggleButton::builder()
        .label("Record")
        .tooltip_text("Record video (Ctrl+R)")
        .build();
    let freeze = gtk::ToggleButton::builder()
        .label("Freeze")
        .tooltip_text("Hold the picture still (Ctrl+F)")
        .build();

    let title = adw::WindowTitle::new("Rotifer", "");
    let header = adw::HeaderBar::builder().title_widget(&title).build();
    header.pack_start(&photo);
    header.pack_start(&record);
    header.pack_start(&freeze);
    header.pack_end(&zoom);

    let picture = gtk::Picture::builder()
        .content_fit(gtk::ContentFit::Contain)
        .can_shrink(true)
        .build();
    let canvas = gtk::DrawingArea::builder().focusable(true).build();
    let stage = gtk::Overlay::builder().child(&picture).build();
    stage.add_overlay(&canvas);
    let scroller = gtk::ScrolledWindow::builder()
        .child(&stage)
        .hexpand(true)
        .vexpand(true)
        .build();
    let status = adw::StatusPage::builder()
        .icon_name("camera-web-symbolic")
        .build();
    let again = gtk::Button::builder()
        .label("Look for Cameras")
        .halign(gtk::Align::Center)
        .css_classes(["pill", "suggested-action"])
        .action_name("win.refresh")
        .build();
    status.set_child(Some(&again));
    let pages = gtk::Stack::new();
    pages.add_named(&status, Some("status"));
    pages.add_named(&scroller, Some("live"));

    let side = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(8)
        .margin_top(12)
        .margin_bottom(12)
        .margin_start(12)
        .margin_end(12)
        .build();
    let camera_row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    cameras.set_hexpand(true);
    camera_row.append(&cameras);
    camera_row.append(&refresh);
    side.append(
        &gtk::Label::builder()
            .label("Camera")
            .xalign(0.0)
            .css_classes(["heading"])
            .build(),
    );
    side.append(&camera_row);
    side.append(&modes);

    side.append(&heading("Measure"));
    let objectives = dropdown("The objective lens in use");
    objectives.set_hexpand(true);
    let add = gtk::Button::builder()
        .icon_name("list-add-symbolic")
        .tooltip_text("Add an objective")
        .action_name("win.add-objective")
        .build();
    let calibrate = gtk::Button::builder()
        .label("Calibrate")
        .tooltip_text("Set the scale using a ruler slide")
        .action_name("win.calibrate")
        .build();
    let objective_row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    objective_row.append(&objectives);
    objective_row.append(&add);
    objective_row.append(&calibrate);
    side.append(&objective_row);
    let dim = |label: gtk::Label| {
        label.add_css_class("dim-label");
        label
    };
    let scale_text = dim(gtk::Label::builder().xalign(0.0).wrap(true).build());
    side.append(&scale_text);

    let tool_grid = gtk::Grid::builder()
        .column_homogeneous(true)
        .row_spacing(4)
        .column_spacing(4)
        .build();
    let mut tools: Vec<gtk::ToggleButton> = Vec::new();
    for (i, (name, tip, _)) in TOOLS.iter().enumerate() {
        let button = gtk::ToggleButton::builder()
            .label(*name)
            .tooltip_text(*tip)
            .build();
        button.set_group(tools.first());
        tool_grid.attach(&button, i as i32 % 3, i as i32 / 3, 1, 1);
        tools.push(button);
    }
    tools[0].set_active(true);
    side.append(&tool_grid);
    let hint = dim(gtk::Label::builder().xalign(0.0).wrap(true).build());
    side.append(&hint);
    let scale_bar = gtk::Switch::builder().active(true).build();
    side.append(&row("Show scale bar", &scale_bar));
    let annotate = gtk::Switch::new();
    annotate.set_tooltip_text(Some(
        "Also save a second copy of each photo with measurements drawn on it",
    ));
    side.append(&row("Save annotated copy of photos", &annotate));
    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .css_classes(["boxed-list"])
        .build();
    side.append(&list);
    let list_buttons = gtk::Box::builder().spacing(6).homogeneous(true).build();
    list_buttons.append(
        &gtk::Button::builder()
            .label("Export CSV")
            .action_name("win.export")
            .build(),
    );
    list_buttons.append(
        &gtk::Button::builder()
            .label("Clear")
            .action_name("win.clear")
            .build(),
    );
    side.append(&list_buttons);

    side.append(&heading("Picture"));
    let controls_box = gtk::Box::new(gtk::Orientation::Vertical, 6);
    side.append(&controls_box);

    pages.set_hexpand(true);
    let side_scroll = gtk::ScrolledWindow::builder()
        .child(&side)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .width_request(330)
        .hexpand(false)
        .build();
    let body = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    body.append(&pages);
    body.append(&gtk::Separator::new(gtk::Orientation::Vertical));
    body.append(&side_scroll);
    let toasts = adw::ToastOverlay::new();
    toasts.set_child(Some(&body));
    let layout = adw::ToolbarView::new();
    layout.add_top_bar(&header);
    layout.set_content(Some(&toasts));
    let window = adw::ApplicationWindow::builder()
        .application(app)
        .title("Rotifer")
        .default_width(1200)
        .default_height(800)
        .content(&layout)
        .build();

    Ui {
        window,
        toasts,
        title,
        pages,
        status,
        picture,
        canvas,
        stage,
        cameras,
        modes,
        zoom,
        objectives,
        photo,
        record,
        freeze,
        tools,
        hint,
        scale_text,
        annotate,
        scale_bar,
        list,
        controls_box,
    }
}

impl App {
    fn connect(self: &Rc<Self>) {
        let ui = &self.ui;
        let action = |name: &str, keys: &[&str], run: fn(&Rc<App>)| {
            let action = gio::SimpleAction::new(name, None);
            action.connect_activate(clone!(
                #[weak(rename_to = this)]
                self,
                move |_, _| run(&this)
            ));
            ui.window.add_action(&action);
            if let Some(app) = ui.window.application() {
                app.set_accels_for_action(&format!("win.{name}"), keys);
            }
        };
        action("refresh", &["F5"], |a| a.find_cameras());
        action("photo", &["<Ctrl>s"], |a| a.take_photo());
        action("record", &["<Ctrl>r"], |a| {
            a.ui.record.set_active(!a.ui.record.is_active())
        });
        action("freeze", &["<Ctrl>f"], |a| {
            a.ui.freeze.set_active(!a.ui.freeze.is_active())
        });
        action("calibrate", &[], |a| a.start_calibration());
        action("add-objective", &[], |a| a.add_objective());
        action("export", &["<Ctrl>e"], |a| a.export());
        action("clear", &[], |a| a.clear());

        ui.cameras.connect_selected_notify(clone!(
            #[weak(rename_to = this)]
            self,
            move |_| {
                if !this.updating.get() {
                    this.fill_modes();
                }
            }
        ));
        ui.modes.connect_selected_notify(clone!(
            #[weak(rename_to = this)]
            self,
            move |_| {
                if !this.updating.get() {
                    this.start_live();
                }
            }
        ));
        ui.objectives.connect_selected_notify(clone!(
            #[weak(rename_to = this)]
            self,
            move |_| {
                if !this.updating.get() {
                    this.cancel_draft();
                    this.show_scale();
                }
            }
        ));
        ui.zoom.connect_selected_notify(clone!(
            #[weak(rename_to = this)]
            self,
            move |_| this.apply_zoom()
        ));
        ui.record.connect_toggled(clone!(
            #[weak(rename_to = this)]
            self,
            move |button| {
                if this.updating.get() {
                    return;
                }
                if button.is_active() {
                    this.start_recording();
                } else {
                    this.stop_recording();
                }
            }
        ));
        ui.scale_bar.connect_active_notify(clone!(
            #[weak(rename_to = this)]
            self,
            move |_| this.ui.canvas.queue_draw()
        ));
        for button in &ui.tools {
            button.connect_toggled(clone!(
                #[weak(rename_to = this)]
                self,
                move |button| {
                    if button.is_active() {
                        this.cancel_draft();
                    }
                }
            ));
        }

        ui.canvas.set_draw_func(clone!(
            #[weak(rename_to = this)]
            self,
            move |_, cr, w, h| {
                // Drawing errors only affect this one repaint.
                let _ = this.draw(cr, f64::from(w), f64::from(h));
            }
        ));
        let click = gtk::GestureClick::new();
        click.connect_pressed(clone!(
            #[weak(rename_to = this)]
            self,
            move |_, presses, x, y| {
                this.ui.canvas.grab_focus();
                this.click(Point::new(x, y), presses);
            }
        ));
        ui.canvas.add_controller(click);
        let motion = gtk::EventControllerMotion::new();
        motion.connect_motion(clone!(
            #[weak(rename_to = this)]
            self,
            move |_, x, y| {
                let point = this.view().map(|v| v.to_image(Point::new(x, y)));
                let mut state = this.state.borrow_mut();
                state.pointer = point;
                if state.draft.is_some() {
                    this.ui.canvas.queue_draw();
                }
            }
        ));
        ui.canvas.add_controller(motion);
        let keys = gtk::EventControllerKey::new();
        keys.connect_key_pressed(clone!(
            #[weak(rename_to = this)]
            self,
            #[upgrade_or]
            glib::Propagation::Proceed,
            move |_, key, _, _| {
                match key {
                    gdk::Key::Escape => this.cancel_draft(),
                    gdk::Key::Return | gdk::Key::KP_Enter => this.finish_polygon(),
                    _ => return glib::Propagation::Proceed,
                }
                glib::Propagation::Stop
            }
        ));
        ui.canvas.add_controller(keys);

        ui.stage.add_tick_callback(clone!(
            #[weak(rename_to = this)]
            self,
            #[upgrade_or]
            glib::ControlFlow::Break,
            move |_, _| {
                this.show_frame();
                glib::ControlFlow::Continue
            }
        ));
        glib::timeout_add_local(
            Duration::from_secs(1),
            clone!(
                #[weak(rename_to = this)]
                self,
                #[upgrade_or]
                glib::ControlFlow::Break,
                move || {
                    this.every_second();
                    glib::ControlFlow::Continue
                }
            ),
        );

        // The window keeps the app alive; closing it finishes any recording.
        ui.window.connect_close_request(clone!(
            #[strong(rename_to = this)]
            self,
            move |_| {
                this.close();
                glib::Propagation::Proceed
            }
        ));
    }

    fn toast(&self, text: &str) {
        let toast = adw::Toast::new(&glib::markup_escape_text(text));
        toast.set_timeout(6);
        self.ui.toasts.add_toast(toast);
    }

    fn quietly(&self, change: impl FnOnce()) {
        let before = self.updating.replace(true);
        change();
        self.updating.set(before);
    }

    // Cameras

    fn find_cameras(self: &Rc<Self>) {
        self.stop_live();
        let mut cameras = camera::list();
        if self.state.borrow().test_camera {
            cameras.insert(0, Camera::test());
        }
        let names: Vec<&str> = cameras.iter().map(|c| c.name.as_str()).collect();
        self.quietly(|| {
            self.ui
                .cameras
                .set_model(Some(&gtk::StringList::new(&names)))
        });
        self.state.borrow_mut().cameras = cameras;
        self.fill_modes();
    }

    fn camera(&self) -> Option<Camera> {
        self.state
            .borrow()
            .cameras
            .get(self.ui.cameras.selected() as usize)
            .cloned()
    }

    fn fill_modes(self: &Rc<Self>) {
        let labels: Vec<String> = self
            .camera()
            .map(|c| c.modes.iter().map(|m| m.label()).collect())
            .unwrap_or_default();
        let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
        self.quietly(|| {
            self.ui
                .modes
                .set_model(Some(&gtk::StringList::new(&labels)))
        });
        self.start_live();
    }

    fn start_live(self: &Rc<Self>) {
        self.stop_live();
        let Some(camera) = self.camera() else {
            self.show_problem(
                "No Camera Found",
                "Plug in the microscope camera, then look again.",
            );
            return;
        };
        let Some(mode) = camera.modes.get(self.ui.modes.selected() as usize) else {
            return;
        };
        match Live::start(&camera.source, *mode) {
            Ok(live) => {
                self.state.borrow_mut().live = Some(live);
                self.ui.pages.set_visible_child_name("live");
                self.ui.photo.grab_focus();
            }
            Err(error) => {
                self.show_problem(
                    "Camera Did Not Start",
                    &format!("{error:#}. Is another app using it?"),
                );
                return;
            }
        }
        if let Source::Device(path) = &camera.source {
            match Controls::open(path) {
                Ok(controls) => self.state.borrow_mut().controls = Some(Rc::new(controls)),
                Err(error) => self.toast(&format!("{error:#}")),
            }
        }
        self.fill_controls();
        self.apply_zoom();
        self.show_scale();
    }

    fn stop_live(self: &Rc<Self>) {
        self.stop_recording();
        self.cancel_draft();
        self.ui.freeze.set_active(false);
        let live = {
            let mut state = self.state.borrow_mut();
            state.frame = None;
            state.seen_frames = 0;
            state.controls = None;
            state.live.take()
        };
        drop(live);
        self.ui.picture.set_paintable(gdk::Paintable::NONE);
        self.fill_controls();
    }

    fn show_problem(&self, title: &str, text: &str) {
        self.ui.status.set_title(title);
        self.ui
            .status
            .set_description(Some(&glib::markup_escape_text(text)));
        self.ui.pages.set_visible_child_name("status");
        self.ui.title.set_subtitle("");
    }

    fn show_frame(&self) {
        if self.ui.freeze.is_active() && self.state.borrow().frame.is_some() {
            return;
        }
        let frame = {
            let mut state = self.state.borrow_mut();
            let Some(live) = &state.live else { return };
            let count = live.frame_count();
            if count == state.seen_frames {
                return;
            }
            let Some(frame) = live.latest() else { return };
            state.seen_frames = count;
            state.frame = Some(frame.clone());
            frame
        };
        let texture = gdk::MemoryTexture::new(
            frame.width as i32,
            frame.height as i32,
            gdk::MemoryFormat::R8g8b8a8,
            &frame.data,
            frame.stride,
        );
        self.ui.picture.set_paintable(Some(&texture));
    }

    fn every_second(self: &Rc<Self>) {
        thread_local!(static LAST: Cell<(u64, Option<Instant>)> = const { Cell::new((0, None)) });
        let (live_error, recording_error, count, elapsed) = {
            let state = self.state.borrow();
            (
                state.live.as_ref().and_then(Live::poll_error),
                state.recording.as_ref().and_then(|r| r.0.poll_error()),
                state.live.as_ref().map(Live::frame_count),
                state.recording.as_ref().map(|r| r.1.elapsed().as_secs()),
            )
        };
        if let Some(error) = recording_error {
            self.toast(&format!("Recording stopped: {error}"));
            self.stop_recording();
        }
        if let Some(error) = live_error {
            self.stop_live();
            self.show_problem(
                "Camera Stopped",
                &format!("{error}. Check the cable, then look again."),
            );
            return;
        }
        let Some(count) = count else { return };
        let now = Instant::now();
        let (before, then) = LAST.replace((count, Some(now)));
        let fps = then.map_or(0.0, |t| {
            count.saturating_sub(before) as f64 / (now - t).as_secs_f64()
        });
        let mut text = if self.ui.freeze.is_active() {
            "Frozen".to_owned()
        } else {
            format!("{fps:.0} fps")
        };
        if let Some(s) = elapsed {
            text = format!("Recording {}:{:02}, {text}", s / 60, s % 60);
        }
        self.ui.title.set_subtitle(&text);
    }

    fn close(self: &Rc<Self>) {
        self.stop_live();
    }

    // Picture controls

    fn fill_controls(self: &Rc<Self>) {
        let holder = &self.ui.controls_box;
        while let Some(child) = holder.first_child() {
            holder.remove(&child);
        }
        let Some(device) = self.state.borrow().controls.clone() else {
            holder.append(
                &gtk::Label::builder()
                    .label("This camera has no picture controls")
                    .xalign(0.0)
                    .css_classes(["dim-label"])
                    .build(),
            );
            return;
        };
        let controls = match device.list() {
            Ok(controls) => controls,
            Err(error) => {
                return self.toast(&format!("Could not read picture controls: {error:#}"));
            }
        };
        for control in controls {
            holder.append(&self.control_widget(&device, control));
        }
        let reset = gtk::Button::with_label("Reset to Defaults");
        reset.connect_clicked(clone!(
            #[weak(rename_to = this)]
            self,
            #[strong]
            device,
            move |_| {
                if let Err(error) = device.reset() {
                    this.toast(&format!("{error:#}"));
                }
                this.refill_controls_later();
            }
        ));
        holder.append(&reset);
    }

    /// Rebuild after the current signal, which comes from one of these widgets.
    fn refill_controls_later(self: &Rc<Self>) {
        glib::idle_add_local_once(clone!(
            #[weak(rename_to = this)]
            self,
            move || this.fill_controls()
        ));
    }

    fn control_widget(self: &Rc<Self>, device: &Rc<Controls>, control: Control) -> gtk::Widget {
        let set = clone!(
            #[weak(rename_to = this)]
            self,
            #[strong]
            device,
            #[strong]
            control,
            move |value: i64, refill: bool| {
                if let Err(error) = device.set(&control, value) {
                    this.toast(&format!("{error:#}"));
                }
                // Automatic modes switch other controls on or off.
                if refill {
                    this.refill_controls_later();
                }
            }
        );
        let widget: gtk::Widget = match &control.kind {
            ControlKind::Range { min, max, step } => {
                let scale = gtk::Scale::with_range(
                    gtk::Orientation::Horizontal,
                    *min as f64,
                    *max as f64,
                    *step as f64,
                );
                scale.set_draw_value(true);
                scale.set_value_pos(gtk::PositionType::Right);
                scale.set_digits(0);
                scale.set_value(control.value as f64);
                scale.add_mark(control.default as f64, gtk::PositionType::Bottom, None);
                scale.connect_value_changed(move |s| set(s.value().round() as i64, false));
                let column = gtk::Box::new(gtk::Orientation::Vertical, 0);
                let label = gtk::Label::builder()
                    .label(&control.name)
                    .xalign(0.0)
                    .build();
                label.set_mnemonic_widget(Some(&scale));
                column.append(&label);
                column.append(&scale);
                column.upcast()
            }
            ControlKind::Switch => {
                let switch = gtk::Switch::builder().active(control.value != 0).build();
                switch.connect_active_notify(move |s| set(i64::from(s.is_active()), true));
                row(&control.name, &switch).upcast()
            }
            ControlKind::Menu(items) => {
                let names: Vec<&str> = items.iter().map(|i| i.1.as_str()).collect();
                let menu = gtk::DropDown::from_strings(&names);
                let selected = items.iter().position(|i| i.0 == control.value);
                menu.set_selected(selected.map_or(gtk::INVALID_LIST_POSITION, |i| i as u32));
                let values: Vec<i64> = items.iter().map(|i| i.0).collect();
                menu.connect_selected_notify(move |m| {
                    if let Some(value) = values.get(m.selected() as usize) {
                        set(*value, true);
                    }
                });
                row(&control.name, &menu).upcast()
            }
        };
        widget.set_sensitive(control.active);
        widget
    }

    // Photos and video

    fn folder(kind: glib::UserDirectory) -> PathBuf {
        glib::user_special_dir(kind)
            .unwrap_or_else(glib::home_dir)
            .join("Rotifer")
    }

    fn take_photo(self: &Rc<Self>) {
        let Some(frame) = self.state.borrow().frame.clone() else {
            return self.toast("There is no picture to save yet");
        };
        let scale = self.scale();
        let notes = self.ui.annotate.is_active().then(|| Notes {
            measurements: self.visible_measurements(),
            scale_bar: self.ui.scale_bar.is_active(),
        });
        glib::spawn_future_local(clone!(
            #[weak(rename_to = this)]
            self,
            async move {
                let work = gio::spawn_blocking(move || -> anyhow::Result<PathBuf> {
                    let folder = Self::folder(glib::UserDirectory::Pictures);
                    let path = photo::new_path(&folder, ".png")?;
                    photo::save(&frame, None, scale, &path)?;
                    if let Some(notes) = notes {
                        let marked = photo::new_path(&folder, "_annotated.png")?;
                        photo::save(&frame, Some(&notes), scale, &marked)?;
                    }
                    Ok(path)
                });
                match work.await {
                    Ok(Ok(path)) => this.toast(&format!("Saved {}", path.display())),
                    Ok(Err(error)) => this.toast(&format!("Photo not saved: {error:#}")),
                    Err(_) => this.toast("Photo not saved: unexpected error"),
                }
            }
        ));
    }

    fn start_recording(self: &Rc<Self>) {
        let result =
            photo::new_path(&Self::folder(glib::UserDirectory::Videos), ".mkv").and_then(|path| {
                let state = self.state.borrow();
                let live = state
                    .live
                    .as_ref()
                    .ok_or_else(|| anyhow::anyhow!("The camera is not running"))?;
                live.record(&path)
            });
        match result {
            Ok(recording) => {
                self.state.borrow_mut().recording = Some((recording, Instant::now()));
                self.ui.record.set_label("Stop");
                self.ui.record.add_css_class("destructive-action");
            }
            Err(error) => {
                self.quietly(|| self.ui.record.set_active(false));
                self.toast(&format!("Could not record: {error:#}"));
            }
        }
    }

    fn stop_recording(self: &Rc<Self>) {
        let Some((recording, _)) = self.state.borrow_mut().recording.take() else {
            return;
        };
        self.quietly(|| self.ui.record.set_active(false));
        self.ui.record.set_label("Record");
        self.ui.record.remove_css_class("destructive-action");
        match recording.stop() {
            Ok(path) => self.toast(&format!("Saved {}", path.display())),
            Err(error) => self.toast(&format!("{error:#}")),
        }
    }

    // View

    fn image_size(&self) -> Option<(u32, u32)> {
        let camera = self.camera()?;
        self.state.borrow().live.as_ref()?;
        let mode = camera.modes.get(self.ui.modes.selected() as usize)?;
        Some((mode.width, mode.height))
    }

    fn view(&self) -> Option<View> {
        let canvas = &self.ui.canvas;
        View::fit(
            self.image_size()?,
            (f64::from(canvas.width()), f64::from(canvas.height())),
        )
    }

    fn apply_zoom(&self) {
        let zoom = ZOOMS
            .get(self.ui.zoom.selected() as usize)
            .and_then(|z| z.1);
        let (w, h) = match (zoom, self.image_size()) {
            (Some(zoom), Some((w, h))) => {
                ((f64::from(w) * zoom) as i32, (f64::from(h) * zoom) as i32)
            }
            _ => (-1, -1),
        };
        self.ui.stage.set_size_request(w, h);
    }

    fn draw(&self, cr: &gtk::cairo::Context, w: f64, h: f64) -> Result<(), gtk::cairo::Error> {
        let Some(size) = self.image_size() else {
            return Ok(());
        };
        let Some(view) = View::fit(size, (w, h)) else {
            return Ok(());
        };
        for m in self.visible_measurements() {
            overlay::draw_measurement(cr, &m, view, 1.0)?;
        }
        if let (true, Some(scale)) = (self.ui.scale_bar.is_active(), self.scale()) {
            overlay::draw_scale_bar(cr, size, scale, view, 1.0)?;
        }
        let state = self.state.borrow();
        if let Some(draft) = &state.draft {
            let mut shape = draft.clone();
            shape.points.extend(state.pointer);
            overlay::draw_shape(cr, &shape, view, 1.0)?;
        }
        Ok(())
    }

    // Measuring

    fn objective(&self) -> Option<String> {
        self.state
            .borrow()
            .settings
            .objectives
            .get(self.ui.objectives.selected() as usize)
            .cloned()
    }

    fn setup(&self) -> Option<Setup> {
        let (width, height) = self.image_size()?;
        Some(Setup {
            camera: self.camera()?.key(),
            objective: self.objective()?,
            width,
            height,
        })
    }

    fn scale(&self) -> Option<f64> {
        self.state.borrow().settings.scale_for(&self.setup()?)
    }

    /// Only measurements made with the current camera, lens and resolution
    /// line up with the picture.
    fn visible_measurements(&self) -> Vec<Measurement> {
        let Some(setup) = self.setup() else {
            return Vec::new();
        };
        self.state
            .borrow()
            .measurements
            .iter()
            .filter(|m| m.setup == setup)
            .cloned()
            .collect()
    }

    fn show_scale(self: &Rc<Self>) {
        let text = match (self.setup(), self.scale()) {
            (None, _) => String::new(),
            (_, Some(scale)) => format!("Calibrated: 1 pixel is {:.4} µm", scale),
            (Some(s), None) => format!(
                "{} is not calibrated at {}×{}, so sizes are in pixels",
                s.objective, s.width, s.height
            ),
        };
        self.ui.scale_text.set_label(&text);
        self.ui.canvas.queue_draw();
    }

    fn tool(&self) -> usize {
        self.ui
            .tools
            .iter()
            .position(|b| b.is_active())
            .unwrap_or(0)
    }

    fn cancel_draft(&self) {
        {
            let mut state = self.state.borrow_mut();
            state.draft = None;
            state.calibrating = false;
        }
        let tool = self.tool();
        self.ui
            .hint
            .set_label(if tool == 0 { "" } else { TOOLS[tool].1 });
        self.ui
            .canvas
            .set_cursor_from_name((tool != 0).then_some("crosshair"));
        self.ui.canvas.queue_draw();
    }

    fn click(self: &Rc<Self>, at: Point, presses: i32) {
        let Some((view, size)) = self.view().zip(self.image_size()) else {
            return;
        };
        let kind = if self.state.borrow().calibrating {
            Some(Kind::Line)
        } else {
            TOOLS[self.tool()].2
        };
        let Some(kind) = kind else { return };
        if kind == Kind::Polygon && presses >= 2 {
            return self.finish_polygon();
        }
        let p = view.to_image(at);
        let point = Point::new(
            p.x.clamp(0.0, f64::from(size.0)),
            p.y.clamp(0.0, f64::from(size.1)),
        );
        let done = {
            let mut state = self.state.borrow_mut();
            let draft = state.draft.get_or_insert_with(|| Shape {
                kind,
                points: Vec::new(),
            });
            // Ignore a second click on the same spot, which would have no size.
            if draft
                .points
                .last()
                .is_some_and(|last| last.distance(point) * view.scale < 2.0)
            {
                return;
            }
            draft.points.push(point);
            kind.points_needed() == Some(draft.points.len())
        };
        if done {
            self.finish_shape();
        }
        self.ui.canvas.queue_draw();
    }

    fn finish_polygon(self: &Rc<Self>) {
        let ready = self
            .state
            .borrow()
            .draft
            .as_ref()
            .is_some_and(|d| d.kind == Kind::Polygon && d.points.len() >= 3);
        if ready {
            self.finish_shape();
        }
    }

    fn finish_shape(self: &Rc<Self>) {
        let (shape, calibrating) = {
            let mut state = self.state.borrow_mut();
            (state.draft.take(), std::mem::take(&mut state.calibrating))
        };
        let (Some(shape), Some(setup)) = (shape, self.setup()) else {
            return;
        };
        if calibrating {
            self.cancel_draft();
            if let Some(px) = shape.sizes().and_then(|s| s.length) {
                self.ask_length(setup, px);
            }
            return;
        }
        let um_per_px = self.scale();
        {
            let mut state = self.state.borrow_mut();
            let id = state.next_id;
            state.next_id += 1;
            state.measurements.push(Measurement {
                id,
                note: String::new(),
                shape,
                setup,
                um_per_px,
            });
        }
        self.fill_list();
    }

    fn fill_list(self: &Rc<Self>) {
        self.ui.list.remove_all();
        self.ui.list.set_placeholder(Some(
            &gtk::Label::builder()
                .label("No measurements yet")
                .margin_top(12)
                .margin_bottom(12)
                .css_classes(["dim-label"])
                .build(),
        ));
        for m in &self.state.borrow().measurements {
            let id = m.id;
            let item = gtk::Box::builder()
                .orientation(gtk::Orientation::Vertical)
                .spacing(4)
                .margin_top(6)
                .margin_bottom(6)
                .margin_start(10)
                .margin_end(6)
                .build();
            let top = gtk::Box::new(gtk::Orientation::Horizontal, 6);
            let text = format!(
                "{id}. {} at {}: {}",
                m.shape.kind.name(),
                m.setup.objective,
                m.summary()
            );
            top.append(
                &gtk::Label::builder()
                    .label(text)
                    .xalign(0.0)
                    .hexpand(true)
                    .wrap(true)
                    .selectable(true)
                    .build(),
            );
            let delete = gtk::Button::builder()
                .icon_name("user-trash-symbolic")
                .tooltip_text("Delete this measurement")
                .valign(gtk::Align::Center)
                .css_classes(["flat"])
                .build();
            delete.connect_clicked(clone!(
                #[weak(rename_to = this)]
                self,
                move |_| {
                    this.state.borrow_mut().measurements.retain(|m| m.id != id);
                    glib::idle_add_local_once(move || this.fill_list());
                }
            ));
            top.append(&delete);
            item.append(&top);
            let note = gtk::Entry::builder()
                .placeholder_text("Note")
                .text(&m.note)
                .build();
            note.connect_changed(clone!(
                #[weak(rename_to = this)]
                self,
                move |entry| {
                    if let Some(m) = this
                        .state
                        .borrow_mut()
                        .measurements
                        .iter_mut()
                        .find(|m| m.id == id)
                    {
                        m.note = entry.text().into();
                    }
                    this.ui.canvas.queue_draw();
                }
            ));
            item.append(&note);
            self.ui.list.append(&item);
        }
        self.ui.canvas.queue_draw();
    }

    fn clear(self: &Rc<Self>) {
        let old = std::mem::take(&mut self.state.borrow_mut().measurements);
        self.fill_list();
        if old.is_empty() {
            return;
        }
        let toast = adw::Toast::builder()
            .title("Measurements cleared")
            .button_label("Undo")
            .build();
        toast.connect_button_clicked(clone!(
            #[weak(rename_to = this)]
            self,
            move |_| {
                this.state
                    .borrow_mut()
                    .measurements
                    .splice(0..0, old.iter().cloned());
                this.fill_list();
            }
        ));
        self.ui.toasts.add_toast(toast);
    }

    fn export(self: &Rc<Self>) {
        let items = self.state.borrow().measurements.clone();
        if items.is_empty() {
            return self.toast("There are no measurements to export");
        }
        let dialog = gtk::FileDialog::builder()
            .title("Export Measurements")
            .initial_name("measurements.csv")
            .build();
        dialog.save(
            Some(&self.ui.window),
            gio::Cancellable::NONE,
            clone!(
                #[weak(rename_to = this)]
                self,
                move |choice| {
                    let Some(path) = choice.ok().and_then(|f| f.path()) else {
                        return;
                    };
                    let mut data = Vec::new();
                    let result = measure::write_csv(&mut data, &items)
                        .and_then(|()| std::fs::write(&path, data));
                    match result {
                        Ok(()) => this.toast(&format!("Saved {}", path.display())),
                        Err(error) => this.toast(&format!("Could not save: {error}")),
                    }
                }
            ),
        );
    }

    // Calibration

    fn fill_objectives(self: &Rc<Self>, selected: u32) {
        let names = self.state.borrow().settings.objectives.clone();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        self.quietly(|| {
            self.ui
                .objectives
                .set_model(Some(&gtk::StringList::new(&names)));
            self.ui.objectives.set_selected(selected);
        });
        self.show_scale();
    }

    fn save_settings(&self) {
        if let Err(error) = self.state.borrow().settings.save(&settings::default_path()) {
            self.toast(&format!("Settings not saved: {error:#}"));
        }
    }

    fn add_objective(self: &Rc<Self>) {
        let entry = gtk::Entry::builder()
            .placeholder_text("20×")
            .activates_default(true)
            .build();
        self.ask(
            "Add Objective",
            "Name the lens, for example by its magnification.",
            &entry,
            &entry,
            "Add",
            clone!(
                #[weak(rename_to = this)]
                self,
                #[strong]
                entry,
                move || {
                    let name = entry.text().trim().to_owned();
                    if name.is_empty() {
                        return;
                    }
                    let index = {
                        let objectives = &mut this.state.borrow_mut().settings.objectives;
                        objectives
                            .iter()
                            .position(|o| *o == name)
                            .unwrap_or_else(|| {
                                objectives.push(name);
                                objectives.len() - 1
                            })
                    };
                    this.cancel_draft();
                    this.fill_objectives(index as u32);
                    this.save_settings();
                }
            ),
        );
    }

    fn start_calibration(self: &Rc<Self>) {
        if self.setup().is_none() {
            return self.toast("Start a camera first");
        }
        self.ui.tools[0].set_active(true);
        self.cancel_draft();
        self.state.borrow_mut().calibrating = true;
        self.ui.canvas.set_cursor_from_name(Some("crosshair"));
        self.ui.hint.set_label("Put a ruler slide under the lens. Click two marks as far apart as you can. Esc cancels.");
    }

    fn ask_length(self: &Rc<Self>, setup: Setup, px: f64) {
        let length = gtk::Entry::builder()
            .placeholder_text("Length")
            .activates_default(true)
            .hexpand(true)
            .build();
        let unit = gtk::DropDown::from_strings(&["µm", "mm"]);
        let fields = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        fields.append(&length);
        fields.append(&unit);
        let text =
            format!("How long is the line you drew, in real life? It covers {px:.0} pixels.");
        self.ask(
            "Set the Scale",
            &text,
            &fields,
            &length,
            "Calibrate",
            clone!(
                #[weak(rename_to = this)]
                self,
                #[strong]
                length,
                move || {
                    let um = length
                        .text()
                        .trim()
                        .replace(',', ".")
                        .parse::<f64>()
                        .ok()
                        .map(|v| if unit.selected() == 1 { v * 1000.0 } else { v })
                        .filter(|v| v.is_finite() && *v > 0.0);
                    let Some(um) = um else {
                        return this.toast("Not calibrated: enter a length greater than zero");
                    };
                    let scale = um / px;
                    {
                        let mut state = this.state.borrow_mut();
                        for m in state.measurements.iter_mut().filter(|m| m.setup == setup) {
                            m.um_per_px = Some(scale);
                        }
                        state.settings.calibrate(setup.clone(), scale);
                    }
                    this.save_settings();
                    this.fill_list();
                    this.show_scale();
                    this.toast(&format!("{} calibrated", setup.objective));
                }
            ),
        );
    }

    fn ask(
        &self,
        title: &str,
        text: &str,
        extra: &impl IsA<gtk::Widget>,
        focus: &gtk::Entry,
        yes: &str,
        then: impl Fn() + 'static,
    ) {
        let dialog = adw::AlertDialog::new(Some(title), Some(text));
        dialog.set_extra_child(Some(extra));
        dialog.add_responses(&[("cancel", "Cancel"), ("ok", yes)]);
        dialog.set_response_appearance("ok", adw::ResponseAppearance::Suggested);
        dialog.set_default_response(Some("ok"));
        dialog.set_close_response("cancel");
        dialog.connect_response(Some("ok"), move |_, _| then());
        dialog.set_focus(Some(focus));
        dialog.present(Some(&self.ui.window));
    }
}
