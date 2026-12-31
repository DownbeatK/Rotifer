// SPDX-License-Identifier: GPL-3.0-or-later
//! Measurement geometry. Points are in image pixels; a scale in micrometres
//! per pixel turns them into real sizes.

use std::f64::consts::PI;
use std::io::{self, Write};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

impl Point {
    pub fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }

    pub fn distance(self, other: Point) -> f64 {
        (self.x - other.x).hypot(self.y - other.y)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Line,
    Angle,
    Rectangle,
    Circle,
    Polygon,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::Line => "Line",
            Kind::Angle => "Angle",
            Kind::Rectangle => "Rectangle",
            Kind::Circle => "Circle",
            Kind::Polygon => "Polygon",
        }
    }

    /// How many clicks finish the shape. A polygon is finished by the user.
    pub fn points_needed(self) -> Option<usize> {
        match self {
            Kind::Line | Kind::Rectangle | Kind::Circle => Some(2),
            Kind::Angle => Some(3),
            Kind::Polygon => None,
        }
    }
}

/// A calibration only holds for one camera, objective and resolution, because
/// cameras may crop rather than scale when the resolution changes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Setup {
    pub camera: String,
    pub objective: String,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Shape {
    pub kind: Kind,
    /// Line: ends. Angle: arm, corner, arm. Rectangle: opposite corners.
    /// Circle: centre, edge. Polygon: corners in order.
    pub points: Vec<Point>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Sizes {
    /// Line length, circle diameter.
    pub length: Option<f64>,
    pub perimeter: Option<f64>,
    pub area: Option<f64>,
    pub degrees: Option<f64>,
}

impl Shape {
    /// Sizes in pixels, or `None` for an unfinished shape.
    pub fn sizes(&self) -> Option<Sizes> {
        let p = &self.points;
        let done = match self.kind.points_needed() {
            Some(n) => p.len() == n,
            None => p.len() >= 3,
        };
        if !done {
            return None;
        }
        Some(match self.kind {
            Kind::Line => Sizes {
                length: Some(p[0].distance(p[1])),
                ..Sizes::default()
            },
            Kind::Angle => Sizes {
                degrees: Some(angle(p[0], p[1], p[2])),
                ..Sizes::default()
            },
            Kind::Rectangle => {
                let (w, h) = ((p[0].x - p[1].x).abs(), (p[0].y - p[1].y).abs());
                Sizes {
                    perimeter: Some(2.0 * (w + h)),
                    area: Some(w * h),
                    ..Sizes::default()
                }
            }
            Kind::Circle => {
                let r = p[0].distance(p[1]);
                Sizes {
                    length: Some(2.0 * r),
                    perimeter: Some(2.0 * PI * r),
                    area: Some(PI * r * r),
                    ..Sizes::default()
                }
            }
            Kind::Polygon => {
                let pairs = || p.iter().zip(p.iter().cycle().skip(1));
                Sizes {
                    perimeter: Some(pairs().map(|(a, b)| a.distance(*b)).sum()),
                    area: Some(
                        (pairs().map(|(a, b)| a.x * b.y - b.x * a.y).sum::<f64>() / 2.0).abs(),
                    ),
                    ..Sizes::default()
                }
            }
        })
    }

    /// True if two sides of a polygon cross, which makes its area meaningless.
    pub fn crosses_itself(&self) -> bool {
        let p = &self.points;
        let n = p.len();
        if self.kind != Kind::Polygon || n < 4 {
            return false;
        }
        (0..n).any(|i| {
            (i + 2..n)
                .filter(|j| (j + 1) % n != i)
                .any(|j| segments_cross(p[i], p[(i + 1) % n], p[j], p[(j + 1) % n]))
        })
    }
}

fn angle(a: Point, corner: Point, b: Point) -> f64 {
    let (ax, ay) = (a.x - corner.x, a.y - corner.y);
    let (bx, by) = (b.x - corner.x, b.y - corner.y);
    (ax * by - ay * bx)
        .atan2(ax * bx + ay * by)
        .abs()
        .to_degrees()
}

fn segments_cross(a: Point, b: Point, c: Point, d: Point) -> bool {
    let side = |p: Point, q: Point, r: Point| (q.x - p.x) * (r.y - p.y) - (q.y - p.y) * (r.x - p.x);
    side(a, b, c) * side(a, b, d) < 0.0 && side(c, d, a) * side(c, d, b) < 0.0
}

#[derive(Debug, Clone, PartialEq)]
pub struct Measurement {
    pub id: u32,
    pub note: String,
    pub shape: Shape,
    pub setup: Setup,
    /// `None` until this setup has been calibrated.
    pub um_per_px: Option<f64>,
}

impl Measurement {
    pub fn summary(&self) -> String {
        let Some(s) = self.shape.sizes() else {
            return String::new();
        };
        let mut parts = Vec::new();
        if let Some(v) = s.length {
            let prefix = if self.shape.kind == Kind::Circle {
                "⌀ "
            } else {
                ""
            };
            parts.push(format!("{prefix}{}", format_length(v, self.um_per_px)));
        }
        if let Some(v) = s.degrees {
            parts.push(format!("{v:.1}°"));
        }
        if self.shape.crosses_itself() {
            parts.push("sides cross, no area".into());
        } else if let Some(v) = s.area {
            parts.push(format!("area {}", format_area(v, self.um_per_px)));
        }
        if let (Some(v), None) = (s.perimeter, s.length) {
            parts.push(format!("perimeter {}", format_length(v, self.um_per_px)));
        }
        parts.join(", ")
    }

    /// Short text drawn beside the shape.
    pub fn label(&self) -> String {
        let value = match self.shape.sizes() {
            Some(Sizes {
                length: Some(v), ..
            }) => format_length(v, self.um_per_px),
            Some(Sizes {
                degrees: Some(v), ..
            }) => format!("{v:.1}°"),
            Some(Sizes { area: Some(v), .. }) if !self.shape.crosses_itself() => {
                format_area(v, self.um_per_px)
            }
            _ => String::new(),
        };
        match self.note.trim() {
            "" => format!("{}: {value}", self.id),
            note => format!("{}: {note} {value}", self.id),
        }
    }
}

pub fn format_length(px: f64, um_per_px: Option<f64>) -> String {
    let Some(scale) = um_per_px else {
        return format!("{px:.1} px");
    };
    match px * scale {
        um if um >= 1000.0 => format!("{:.3} mm", um / 1000.0),
        um if um >= 1.0 => format!("{um:.2} µm"),
        um => format!("{:.0} nm", um * 1000.0),
    }
}

pub fn format_area(px: f64, um_per_px: Option<f64>) -> String {
    let Some(scale) = um_per_px else {
        return format!("{px:.0} px²");
    };
    match px * scale * scale {
        um2 if um2 >= 1e5 => format!("{:.4} mm²", um2 / 1e6),
        um2 => format!("{um2:.2} µm²"),
    }
}

/// The largest 1, 2 or 5 step that fits in `max_px`, as (micrometres, pixels).
pub fn scale_bar(max_px: f64, um_per_px: f64) -> Option<(f64, f64)> {
    let max_um = max_px * um_per_px;
    if !(max_um.is_finite() && max_um > 0.0 && um_per_px > 0.0) {
        return None;
    }
    let decade = 10f64.powf(max_um.log10().floor());
    let um = [5.0, 2.0, 1.0]
        .iter()
        .map(|m| m * decade)
        .find(|um| *um <= max_um * (1.0 + 1e-9))?;
    Some((um, um / um_per_px))
}

pub fn format_bar(um: f64) -> String {
    if um >= 1000.0 {
        format!("{} mm", um / 1000.0)
    } else if um >= 1.0 {
        format!("{um} µm")
    } else {
        format!("{:.0} nm", um * 1000.0)
    }
}

pub fn write_csv(mut out: impl Write, items: &[Measurement]) -> io::Result<()> {
    writeln!(
        out,
        "id,type,note,length_um,perimeter_um,area_um2,angle_deg,length_px,perimeter_px,area_px2,\
         um_per_px,objective,camera,width_px,height_px"
    )?;
    for m in items {
        let mut s = m.shape.sizes().unwrap_or_default();
        if m.shape.crosses_itself() {
            s.area = None;
        }
        let num = |v: Option<f64>| v.map(|v| format!("{v:.4}")).unwrap_or_default();
        let scaled = |v: Option<f64>, power: i32| {
            num(v.zip(m.um_per_px).map(|(v, scale)| v * scale.powi(power)))
        };
        writeln!(
            out,
            "{},{},{},{},{},{},{},{},{},{},{},{},{},{},{}",
            m.id,
            m.shape.kind.name(),
            csv_text(&m.note),
            scaled(s.length, 1),
            scaled(s.perimeter, 1),
            scaled(s.area, 2),
            num(s.degrees),
            num(s.length),
            num(s.perimeter),
            num(s.area),
            m.um_per_px.map(|v| format!("{v:.8}")).unwrap_or_default(),
            csv_text(&m.setup.objective),
            csv_text(&m.setup.camera),
            m.setup.width,
            m.setup.height,
        )?;
    }
    Ok(())
}

/// Quote text, and stop spreadsheets from running it as a formula.
fn csv_text(text: &str) -> String {
    let guard = if text.starts_with(['=', '+', '-', '@', '\t', '\r']) {
        "'"
    } else {
        ""
    };
    format!("\"{guard}{}\"", text.replace('"', "\"\""))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shape(kind: Kind, points: &[(f64, f64)]) -> Shape {
        Shape {
            kind,
            points: points.iter().map(|&(x, y)| Point::new(x, y)).collect(),
        }
    }

    fn measurement(shape: Shape, um_per_px: Option<f64>) -> Measurement {
        Measurement {
            id: 1,
            note: String::new(),
            shape,
            setup: Setup {
                camera: "Cam".into(),
                objective: "10×".into(),
                width: 2592,
                height: 1944,
            },
            um_per_px,
        }
    }

    fn near(a: Option<f64>, b: f64) -> bool {
        a.is_some_and(|a| (a - b).abs() < 1e-9)
    }

    #[test]
    fn measures_each_shape() {
        let s = shape(Kind::Line, &[(0., 0.), (3., 4.)]).sizes().unwrap();
        assert!(near(s.length, 5.0));
        let s = shape(Kind::Rectangle, &[(10., 10.), (4., 2.)])
            .sizes()
            .unwrap();
        assert!(near(s.area, 48.0) && near(s.perimeter, 28.0));
        let s = shape(Kind::Circle, &[(0., 0.), (0., 2.)]).sizes().unwrap();
        assert!(near(s.length, 4.0) && near(s.area, 4.0 * PI));
        for (end, degrees) in [((0., 5.), 90.), ((-5., 0.), 180.), ((5., -5.), 45.)] {
            let s = shape(Kind::Angle, &[(5., 0.), (0., 0.), end])
                .sizes()
                .unwrap();
            assert!(near(s.degrees, degrees));
        }
        // An L shape: concave, so a bounding box or hull would get it wrong.
        let l = [(0., 0.), (4., 0.), (4., 1.), (1., 1.), (1., 3.), (0., 3.)];
        let s = shape(Kind::Polygon, &l).sizes().unwrap();
        assert!(near(s.area, 6.0) && near(s.perimeter, 14.0));
        assert!(!shape(Kind::Polygon, &l).crosses_itself());
    }

    #[test]
    fn unfinished_and_crossed_shapes_have_no_size() {
        assert!(shape(Kind::Line, &[(0., 0.)]).sizes().is_none());
        assert!(
            shape(Kind::Polygon, &[(0., 0.), (1., 1.)])
                .sizes()
                .is_none()
        );
        let bow_tie = shape(Kind::Polygon, &[(0., 0.), (2., 2.), (2., 0.), (0., 2.)]);
        assert!(bow_tie.crosses_itself());
        assert!(measurement(bow_tie, None).summary().contains("no area"));
    }

    #[test]
    fn formats_units() {
        assert_eq!(format_length(100.0, None), "100.0 px");
        assert_eq!(format_length(100.0, Some(0.5)), "50.00 µm");
        assert_eq!(format_length(100.0, Some(0.005)), "500 nm");
        assert_eq!(format_length(3000.0, Some(0.5)), "1.500 mm");
        assert_eq!(format_area(100.0, Some(0.5)), "25.00 µm²");
        assert_eq!(format_area(1e6, Some(1.0)), "1.0000 mm²");
    }

    #[test]
    fn scale_bar_uses_round_numbers() {
        assert_eq!(scale_bar(500.0, 0.5), Some((200.0, 400.0)));
        assert_eq!(scale_bar(100.0, 1.0), Some((100.0, 100.0)));
        assert_eq!(scale_bar(100.0, 0.0), None);
        assert_eq!(scale_bar(100.0, f64::NAN), None);
    }

    #[test]
    fn csv_has_real_sizes_and_safe_text() {
        let mut m = measurement(shape(Kind::Rectangle, &[(0., 0.), (10., 20.)]), Some(0.5));
        m.note = "=HYPERLINK(\"x\")".into();
        let mut out = Vec::new();
        write_csv(&mut out, &[m]).unwrap();
        let text = String::from_utf8(out).unwrap();
        let row = text.lines().nth(1).unwrap();
        assert!(
            row.starts_with("1,Rectangle,\"'=HYPERLINK(\"\"x\"\")\",,30.0000,50.0000,,"),
            "{row}"
        );
        assert!(row.contains(",60.0000,200.0000,0.50000000,"), "{row}");
    }
}
