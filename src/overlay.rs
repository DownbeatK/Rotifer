// SPDX-License-Identifier: GPL-3.0-or-later
//! Draws measurements, on screen and into annotated photos.

use std::f64::consts::PI;

use gtk::cairo::{Context, Error, FontSlant, FontWeight};

use crate::measure::{Kind, Measurement, Point, Shape, format_bar, scale_bar};

/// Maps image pixels to drawing units.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct View {
    pub scale: f64,
    pub left: f64,
    pub top: f64,
}

impl View {
    /// Fit an image in an area, centred, keeping its proportions.
    pub fn fit(image: (u32, u32), area: (f64, f64)) -> Option<Self> {
        let (w, h) = (f64::from(image.0), f64::from(image.1));
        let scale = (area.0 / w).min(area.1 / h);
        (scale.is_finite() && scale > 0.0).then_some(Self {
            scale,
            left: (area.0 - w * scale) / 2.0,
            top: (area.1 - h * scale) / 2.0,
        })
    }

    pub fn to_screen(self, p: Point) -> Point {
        Point::new(p.x * self.scale + self.left, p.y * self.scale + self.top)
    }

    pub fn to_image(self, p: Point) -> Point {
        Point::new(
            (p.x - self.left) / self.scale,
            (p.y - self.top) / self.scale,
        )
    }
}

/// `size` is the thickness of the drawing: 1 on screen, more in large photos.
pub fn draw_measurement(cr: &Context, m: &Measurement, view: View, size: f64) -> Result<(), Error> {
    draw_shape(cr, &m.shape, view, size)?;
    let points: Vec<Point> = m.shape.points.iter().map(|p| view.to_screen(*p)).collect();
    let anchor = match m.shape.kind {
        Kind::Angle => points[1],
        _ => {
            let n = points.len() as f64;
            let sum = points
                .iter()
                .fold((0.0, 0.0), |s, p| (s.0 + p.x, s.1 + p.y));
            Point::new(sum.0 / n, sum.1 / n)
        }
    };
    draw_text(
        cr,
        &m.label(),
        anchor.x + 8.0 * size,
        anchor.y - 8.0 * size,
        size,
    )
}

pub fn draw_shape(cr: &Context, shape: &Shape, view: View, size: f64) -> Result<(), Error> {
    let p: Vec<Point> = shape.points.iter().map(|p| view.to_screen(*p)).collect();
    if p.is_empty() {
        return Ok(());
    }
    cr.new_path();
    match (shape.kind, p.as_slice()) {
        (Kind::Rectangle, [a, b]) => cr.rectangle(a.x, a.y, b.x - a.x, b.y - a.y),
        (Kind::Circle, [centre, edge]) => {
            cr.arc(centre.x, centre.y, centre.distance(*edge), 0.0, 2.0 * PI);
        }
        (kind, points) => {
            for point in points {
                cr.line_to(point.x, point.y);
            }
            if kind == Kind::Polygon && points.len() > 2 {
                cr.close_path();
            }
        }
    }
    // Dark under bright, so lines show on any specimen.
    cr.set_source_rgba(0.0, 0.0, 0.0, 0.7);
    cr.set_line_width(4.0 * size);
    cr.stroke_preserve()?;
    cr.set_source_rgb(1.0, 0.85, 0.1);
    cr.set_line_width(1.6 * size);
    cr.stroke()?;
    for point in &p {
        cr.arc(point.x, point.y, 3.0 * size, 0.0, 2.0 * PI);
        cr.fill()?;
    }
    Ok(())
}

/// A scale bar in the lower right corner of the picture.
pub fn draw_scale_bar(
    cr: &Context,
    image: (u32, u32),
    um_per_px: f64,
    view: View,
    size: f64,
) -> Result<(), Error> {
    let Some((um, px)) = scale_bar(f64::from(image.0) / 4.0, um_per_px) else {
        return Ok(());
    };
    let corner = view.to_screen(Point::new(f64::from(image.0), f64::from(image.1)));
    let (right, y) = (corner.x - 20.0 * size, corner.y - 20.0 * size);
    let left = right - px * view.scale;
    for (width, shade) in [(7.0, 0.0), (4.0, 1.0)] {
        cr.set_source_rgb(shade, shade, shade);
        cr.set_line_width(width * size);
        cr.move_to(left, y);
        cr.line_to(right, y);
        cr.stroke()?;
    }
    draw_text(cr, &format_bar(um), left, y - 10.0 * size, size)
}

fn draw_text(cr: &Context, text: &str, x: f64, y: f64, size: f64) -> Result<(), Error> {
    cr.select_font_face("Sans", FontSlant::Normal, FontWeight::Bold);
    cr.set_font_size(14.0 * size);
    cr.move_to(x, y);
    cr.text_path(text);
    cr.set_source_rgba(0.0, 0.0, 0.0, 0.8);
    cr.set_line_width(4.0 * size);
    cr.stroke_preserve()?;
    cr.set_source_rgb(1.0, 1.0, 1.0);
    cr.fill()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn view_is_centred_and_reversible() {
        let view = View::fit((2592, 1944), (1000.0, 500.0)).unwrap();
        assert!((view.top).abs() < 1e-9 && view.left > 0.0);
        let p = Point::new(123.0, 456.0);
        assert!(view.to_image(view.to_screen(p)).distance(p) < 1e-9);
        assert!(View::fit((0, 0), (10.0, 10.0)).is_none());
        assert!(View::fit((10, 10), (0.0, 0.0)).is_none());
    }
}
