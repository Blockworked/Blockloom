use super::{Background, Board, Kind};
use std::fmt::Write;

impl Board {
    pub(in crate::assets::drawing) fn svg(
        &self,
        background: Option<&Background>,
    ) -> Result<String, &'static str> {
        self.validate()?;
        let (w, h) = (self.width, self.height);
        let mut svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 {w} {h}" stroke-linecap="round" stroke-linejoin="round">"#
        );
        if let Some(image) = background {
            let url = image.encode()?;
            write!(svg, r#"<image width="{w}" height="{h}" href="{url}"/>"#).unwrap();
        }
        // Only validated points, hex colors and a base64 PNG enter the document.
        for shape in &self.shapes {
            let [[x, y], [x2, y2]] = shape.bounds();
            let (w, h) = (x2 - x, y2 - y);
            let fill = shape.style.fill.as_deref().unwrap_or("none");
            let stroke = shape.style.stroke.as_deref().unwrap_or("none");
            let width = shape.style.width;
            let alpha = shape.style.opacity;
            match shape.kind {
                Kind::Rect => {
                    write!(svg, r#"<rect x="{x}" y="{y}" width="{w}" height="{h}""#).unwrap()
                }
                Kind::Ellipse => {
                    let (cx, cy, rx, ry) = ((x + x2) / 2., (y + y2) / 2., w / 2., h / 2.);
                    write!(svg, r#"<ellipse cx="{cx}" cy="{cy}" rx="{rx}" ry="{ry}""#).unwrap();
                }
                Kind::Brush if shape.points.len() == 1 => {
                    let r = width / 2.;
                    write!(svg, r#"<circle cx="{x}" cy="{y}" r="{r}" fill="{stroke}" fill-opacity="{alpha}"/>"#).unwrap();
                    continue;
                }
                Kind::Line | Kind::Brush | Kind::Polygon => {
                    svg.push_str(if shape.kind == Kind::Polygon {
                        "<polygon points=\""
                    } else {
                        "<polyline points=\""
                    });
                    for [x, y] in &shape.points {
                        write!(svg, "{x},{y} ").unwrap();
                    }
                    svg.push('"');
                }
            }
            write!(svg, r#" fill="{fill}" stroke="{stroke}" stroke-width="{width}" fill-opacity="{alpha}" stroke-opacity="{alpha}"/>"#).unwrap();
        }
        svg.push_str("</svg>");
        Ok(svg)
    }
}
