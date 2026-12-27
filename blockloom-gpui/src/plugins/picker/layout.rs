//! Keep the menu next to the edited field and inside the host pane, even
//! when that pane is beside a native game surface.
use blockstitch_gpui::dropdown::{FRAME, ROW};
use blockstitch_view::definition::COLOR_PRESETS;
use gpui::{Bounds, Pixels};

pub(super) struct Layout {
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub height: f32,
    pub list: f32,
}

pub(super) fn place(
    pane: Bounds<Pixels>,
    field: Bounds<Pixels>,
    rows: usize,
    header: bool,
    color: bool,
    label_width: f32,
) -> Layout {
    let pane_width = (f32::from(pane.size.width) - 8.).max(1.);
    let pane_height = (f32::from(pane.size.height) - 8.).max(1.);
    let min = if header { 264. } else { 136. };
    let width = (label_width + 58.)
        .clamp(min, 420.)
        .max(f32::from(field.size.width))
        .min(pane_width);
    let head = if header { 39. } else { 0. };
    let preferred = if color {
        // Swatches are 20px, with 4px gaps including the one before the sliders.
        let columns = (((width - FRAME + 4.) / 24.) as usize).max(1);
        let swatches = (COLOR_PRESETS.len() + 2).div_ceil(columns);
        FRAME + head + swatches as f32 * 24. + 4. * 26. + 3. * 8.
    } else {
        rows.clamp(1, 9) as f32 * ROW + FRAME + head
    };
    let x = f32::from(field.left() - pane.left()) - 4.;
    let y = f32::from(field.top() - pane.top()) - 4.;
    let below = y + f32::from(field.size.height) + 4.;
    let down = pane_height - below;
    let up = y - 4.;
    let above = down < preferred && up > down;
    // If neither side fits, let a long list scroll. Keep a header and
    // at least one result visible in a very short split pane.
    let space = if above { up } else { down };
    let height = preferred
        .min(space.max(head + FRAME + ROW))
        .min(pane_height);
    let top = if above { up - height } else { below };
    Layout {
        left: 4. + x.clamp(0., pane_width - width),
        top: 4. + top.clamp(0., pane_height - height),
        width,
        height,
        list: (height - head - FRAME).max(1.),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{point, px, size};

    fn rect(x: f32, y: f32, w: f32, h: f32) -> Bounds<Pixels> {
        Bounds::new(point(px(x), px(y)), size(px(w), px(h)))
    }

    #[test]
    fn choices_stay_with_the_field_inside_the_inspector() {
        let pane = rect(800., 100., 300., 600.);
        let field = rect(902., 400., 186., 30.);
        let short = place(pane, field, 3, false, false, 70.);
        assert_eq!((short.left, short.top, short.width), (102., 334., 186.));
        assert_eq!(short.list, 3. * ROW);
        let bottom = rect(902., 630., 186., 30.);
        let long = place(pane, bottom, 50, true, false, 560.);
        assert_eq!(long.top + long.height, 526.);
        assert_eq!(long.left + long.width, 296.);
        assert_eq!(long.list, 9. * ROW);
        let color = place(pane, field, 0, true, true, 0.);
        assert_eq!(color.height, 251.);
        let narrow = place(rect(800., 100., 220., 240.), field, 1, true, true, 0.);
        assert!(narrow.top >= 4. && narrow.top + narrow.height <= 236.);
        assert!(narrow.left >= 4. && narrow.left + narrow.width <= 216.);
    }
}
