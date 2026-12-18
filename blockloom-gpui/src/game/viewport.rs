//! The GPU target uses device pixels, while GPUI places the frame in logical pixels.
use blockloom_protocol::GAME_SIZE;
use gpui::{Bounds, Pixels, px};
use std::time::{Duration, Instant};

pub type Viewport = (u32, u32, f32);
pub const DEFAULT_VIEWPORT: Viewport = (GAME_SIZE.0, GAME_SIZE.1, 1.);
pub type Size = (u32, u32);
pub const ASPECTS: &[(&str, Option<Size>)] = &[
    ("Free", None),
    ("16:9", Some((16, 9))),
    ("16:10", Some((16, 10))),
    ("4:3", Some((4, 3))),
    ("21:9", Some((21, 9))),
    ("1:1", Some((1, 1))),
];
pub const RESOLUTIONS: &[Size] = &[
    (1280, 720),
    (1600, 900),
    (1920, 1080),
    (2560, 1440),
    (3840, 2160),
    (1280, 800),
    (1440, 900),
    (1920, 1200),
    (2560, 1600),
    (800, 600),
    (960, 720),
    (1024, 768),
    (1600, 1200),
    (2560, 1080),
    (3440, 1440),
    (720, 720),
    (1080, 1080),
];

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Sizing {
    pub aspect: Option<Size>,
    pub fixed: Option<Size>,
}

impl Sizing {
    pub fn resolutions(self) -> impl Iterator<Item = Option<Size>> {
        std::iter::once(None).chain(
            RESOLUTIONS
                .iter()
                .copied()
                .filter(move |&s| self.matches(s))
                .map(Some),
        )
    }

    fn matches(self, (w, h): Size) -> bool {
        match self.aspect {
            None => true,
            // Both marketed ultrawide resolutions deviate slightly from 21:9.
            Some((21, 9)) => matches!((w, h), (2560, 1080) | (3440, 1440)),
            Some((x, y)) => w * y == h * x,
        }
    }

    pub fn with_aspect(mut self, aspect: Option<Size>) -> Self {
        self.aspect = aspect;
        self.fixed = self.fixed.filter(|&size| self.matches(size));
        self
    }

    fn target(self, area: Bounds<Pixels>, scale: f32) -> Option<Viewport> {
        if area.size.width <= px(0.) || area.size.height <= px(0.) {
            return None;
        }
        if let Some((width, height)) = self.fixed {
            return Some((width, height, 1.));
        }
        let rect = self
            .aspect
            .map_or(area, |(w, h)| super::fit(area, w as f32 / h as f32));
        let width = f32::from(rect.size.width) * scale;
        let height = f32::from(rect.size.height) * scale;
        let limit = (8192. / width.max(height)).min(1.);
        let dims = (
            (width * limit).round() as u32,
            (height * limit).round() as u32,
        );
        (dims.0 >= 16 && dims.1 >= 16).then_some((dims.0, dims.1, scale))
    }

    pub fn bounds(self, area: Bounds<Pixels>, scale: f32, (w, h): Size) -> Bounds<Pixels> {
        let fitted = super::fit(area, w as f32 / h as f32);
        if self.fixed.is_some() && f32::from(fitted.size.width) * scale > w as f32 {
            Bounds::centered_at(
                area.center(),
                gpui::size(px(w as f32 / scale), px(h as f32 / scale)),
            )
        } else {
            fitted
        }
    }
}

pub struct Request {
    pub sizing: Sizing,
    pub sent: Viewport,
    pending: Option<(Viewport, Instant)>,
}

impl Default for Request {
    fn default() -> Self {
        Self {
            sizing: Sizing::default(),
            sent: DEFAULT_VIEWPORT,
            pending: None,
        }
    }
}

impl Request {
    pub fn pending(&self) -> bool {
        self.pending.is_some()
    }

    // Keep scaling the last frame during divider drags. Reallocate once the pane settles.
    pub fn update(&mut self, area: Bounds<Pixels>, scale: f32, now: Instant) {
        let Some(target) = self.sizing.target(area, scale).filter(|v| *v != self.sent) else {
            self.pending = None;
            return;
        };
        if self.sizing.fixed.is_none() {
            match self.pending {
                Some((v, since)) if v == target => {
                    if now.duration_since(since) < Duration::from_millis(120) {
                        return;
                    }
                }
                _ => {
                    self.pending = Some((target, now));
                    return;
                }
            }
        }
        self.sent = target;
        self.pending = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{point, size};
    fn area(w: f32, h: f32) -> Bounds<Pixels> {
        Bounds::new(point(px(32.), px(40.)), size(px(w), px(h)))
    }

    #[test]
    fn free_by_default_follows_the_whole_pane_at_device_scale() {
        let sizing = Sizing::default();
        assert_eq!(sizing.aspect, None);
        assert_eq!(sizing.fixed, None);
        assert_eq!(sizing.target(area(399., 884.), 2.), Some((798, 1768, 2.)));
        assert_eq!(sizing.target(area(912., 884.), 2.), Some((1824, 1768, 2.)));
        assert_eq!(sizing.resolutions().count(), RESOLUTIONS.len() + 1);
    }

    #[test]
    fn every_filter_has_presets_and_changing_ratio_clears_conflicting_sizes() {
        for &(_, ratio) in ASPECTS {
            let selection = Sizing {
                fixed: Some((960, 720)),
                ..Default::default()
            }
            .with_aspect(ratio);
            assert_eq!(selection.resolutions().next(), Some(None));
            assert!(selection.resolutions().skip(1).all(|v| v.is_some()));
            assert!(RESOLUTIONS.iter().any(|&size| selection.matches(size)));
            assert_eq!(
                selection.fixed.is_some(),
                matches!(ratio, None | Some((4, 3)))
            );
        }
        assert_eq!(
            Sizing::default()
                .with_aspect(Some((21, 9)))
                .target(area(700., 400.), 1.),
            Some((700, 300, 1.))
        );
    }

    #[test]
    fn fixed_frames_map_one_device_pixel_and_scale_down_to_fit() {
        let sizing = Sizing {
            fixed: Some((960, 720)),
            ..Default::default()
        };
        let pane = area(1200., 700.);
        assert_eq!(sizing.target(pane, 2.), Some((960, 720, 1.)));
        let b = sizing.bounds(pane, 2., (960, 720));
        assert_eq!(b.size, size(px(480.), px(360.)));
        assert_eq!(b.center(), pane.center());
        let small = sizing.bounds(area(200., 120.), 2., (960, 720));
        assert_eq!(small.size, size(px(160.), px(120.)));
        assert_eq!(small.origin, point(px(52.), px(40.)));
    }

    #[test]
    fn resize_coalesces_and_does_not_allocate_for_a_parked_or_tiny_view() {
        let mut request = Request {
            sizing: Sizing::default().with_aspect(Some((16, 9))),
            ..Default::default()
        };
        let now = Instant::now();
        let step = Duration::from_millis(100);
        for i in 0..5 {
            request.update(area(400. + 20. * i as f32, 500.), 1.5, now + step * i);
            assert_eq!(request.sent, DEFAULT_VIEWPORT);
        }
        request.update(area(480., 500.), 1.5, now + step * 6);
        assert_eq!(request.sent, (720, 405, 1.5));
        for i in 7..12 {
            request.update(area(4., 60.), 2., now + step * i);
        }
        assert_eq!(request.sent, (720, 405, 1.5));
    }
}
