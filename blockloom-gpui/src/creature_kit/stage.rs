//! Scrub a presentation cycle of the same socket frames used by the block compiler.
use super::{Page, Panel};
use blockloom_core::creature_kit::{
    Function,
    family::{Action, FLOOR, HOLD, RADIUS, STROKE},
};
use glam::Vec2;
use gpui::{prelude::*, *};

fn motion(time: f32, action: Action, target: f32) -> (f32, f32, f32) {
    let beat = (1. - time.rem_euclid(2.)).abs();
    let t = time.rem_euclid(6.);
    let end = if action == Action::Store { 0. } else { STROKE };
    let extension = if t < 2. {
        HOLD * (t - 0.5).max(0.) / 1.5
    } else if t < 3. {
        HOLD
    } else if t < 4.5 {
        HOLD + (end - HOLD) * (t - 3.) / 1.5
    } else {
        end * (6. - t) / 1.5
    };
    let cargo = if t < 2. {
        extension.max(target)
    } else if t < 4.5 {
        extension
    } else {
        end
    };
    (beat, extension, cargo)
}

impl Panel {
    pub(super) fn stage(
        &self,
        width: f32,
        height: f32,
        window: &mut Window,
        cx: &Context<Self>,
    ) -> Div {
        let family = self.draft.shown();
        let stage = div()
            .w(px(width))
            .h(px(height))
            .flex_none()
            .relative()
            .rounded(px(7.))
            .overflow_hidden()
            .bg(rgb(0x10253a));
        let mut partial = family.clone();
        partial.action = Action::Display;
        let Ok(layout) = family.layout().or_else(|_| partial.layout()) else {
            return stage
                .flex()
                .items_center()
                .justify_center()
                .px_4()
                .text_color(rgb(0xd1eeef))
                .child(if family.parts.is_empty() {
                    "Start by adding an anchor."
                } else {
                    "Fix the joint or part below to preview."
                });
        };
        let time = self
            .stopped
            .unwrap_or_else(|| self.started.elapsed().as_secs_f32());
        if self.stopped.is_none() {
            window.request_animation_frame();
        }
        let (beat, extension, cargo) = motion(time, family.action, family.habitat.target as f32);
        let active = !layout.walls.is_empty();
        let span = layout
            .pieces
            .iter()
            .map(|p| p.motion.centre.x.abs() + p.motion.pulse.x.abs() + p.size.x / 2.)
            .fold(145., f32::max);
        let scale =
            (width / (2. * span + 32.)).min(height / 404.) * if self.far { 0.5 } else { 1. };
        let origin = Vec2::new(width / 2., height / 2. + 12. * scale);
        let face = |at: Vec2, size: Vec2, color: u32| {
            let start = origin + (at * Vec2::new(1., -1.) - size * 0.5) * scale;
            div()
                .absolute()
                .left(px(start.x))
                .top(px(start.y))
                .w(px(size.x * scale))
                .h(px(size.y * scale))
                .bg(rgb(color))
        };
        let mut view = stage
            .child(face(
                Vec2::Y * (FLOOR - 110.),
                Vec2::new(2400., 204.),
                0x174256,
            ))
            .child(face(
                Vec2::Y * (FLOOR - 11.),
                Vec2::new(232., 24.),
                0x367f94,
            ));
        for wall in &layout.walls {
            view = view.child(face(wall.centre, wall.size, 0x43768b));
        }
        if active {
            let end = if family.action == Action::Lift {
                STROKE
            } else {
                0.
            };
            view = view.child(face(
                layout.origin + Vec2::Y * end,
                Vec2::new(52., 18.),
                0x41bcbb,
            ));
        }
        for piece in &layout.pieces {
            let id = piece.part;
            let selected = if self.page == Page::Variation {
                self.draft.reroll.contains(&id)
            } else {
                self.page == Page::Parts && self.draft.selected == Some(id)
            };
            let ink = u32::from_str_radix(&piece.color[1..], 16).unwrap();
            let rect = face(piece.motion.at(beat, extension), piece.size, ink)
                .when(selected && piece.function != Function::Mark, |d| {
                    d.border_2().border_color(rgb(0xffffff))
                });
            view = view.child(
                rect.when(self.page == Page::Parts && self.pending.is_none(), |d| {
                    d.cursor_pointer().on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |panel, _, _, cx| {
                            panel.edit(cx, |draft| {
                                draft.selected = Some(id);
                                Ok(())
                            });
                        }),
                    )
                }),
            );
        }
        if active {
            view = view.child(face(
                layout.origin + Vec2::Y * cargo,
                Vec2::splat(RADIUS * 2.),
                0xffe674,
            ));
        }
        view
    }
}

#[cfg(test)]
mod tests {
    use super::{Action, HOLD, STROKE, motion};
    #[test]
    fn both_previews_reach_the_authored_receiver_and_begin_on_target() {
        for action in [Action::Lift, Action::Store] {
            assert_eq!(motion(0., action, 24.), (1., 0., 24.));
            assert_eq!(motion(2., action, 24.), (1., HOLD, HOLD));
            assert_eq!(
                motion(4.5, action, 24.).2,
                if action == Action::Lift { STROKE } else { 0. }
            );
        }
    }
}
