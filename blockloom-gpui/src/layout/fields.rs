use super::{Intent, Panel, Spec};
use blockstitch_gpui::controls::{ControlEvent, Kit, StitchControl};
use blockstitch_view::controls::{Control, Field};
use gpui::{prelude::*, *};
use std::rc::Rc;

#[derive(Clone, Copy)]
pub(super) enum Key {
    Name,
    Required,
    Seed,
    Budget,
    Actors,
    Steps,
    StyleWeight,
    RouteWeight,
    Scale,
    Minimum,
}
use Key::*;

impl Key {
    pub fn label(self) -> &'static str {
        match self {
            Name => "Project name",
            Required => "Flowers needed",
            Seed => "Seed",
            Budget => "Search limit",
            Actors => "Actor limit",
            Steps => "Crossing limit",
            StyleWeight => "Style weight",
            RouteWeight => "Short route weight",
            Scale => "Terrain scale",
            Minimum => "Minimum level",
        }
    }
}

pub(super) struct Fields([Entity<StitchControl>; 10]);

impl Fields {
    pub fn new(kit: &Rc<Kit>, window: &mut Window, cx: &mut Context<Panel>) -> Self {
        Self(
            [
                Name,
                Required,
                Seed,
                Budget,
                Actors,
                Steps,
                StyleWeight,
                RouteWeight,
                Scale,
                Minimum,
            ]
            .map(|key| {
                let input = cx.new(|cx| {
                    let mut control = StitchControl::new(
                        Control::Field(Field {
                            enabled: true,
                            placeholder_text: key.label().into(),
                            ..Default::default()
                        }),
                        kit.clone(),
                        window,
                        cx,
                    );
                    control.size = Some((if matches!(key, Name) { 200. } else { 96. }, 32.));
                    control.set_accessible_name(Some(key.label().into()), cx);
                    control
                });
                cx.subscribe(&input, |panel, _, event: &ControlEvent, cx| {
                    if matches!(event, ControlEvent::Edited(_)) {
                        panel.invalidate(cx);
                    }
                })
                .detach();
                input
            }),
        )
    }

    pub fn at(&self, key: Key) -> Entity<StitchControl> {
        self.0[key as usize].clone()
    }

    pub fn show(&self, key: Key) -> Div {
        div()
            .flex()
            .flex_col()
            .gap_1()
            .flex_none()
            .child(key.label())
            .child(self.at(key))
    }

    pub fn set(&self, key: Key, value: impl ToString, cx: &mut App) {
        self.at(key)
            .update(cx, |field, cx| field.set_text(&value.to_string(), cx));
    }

    pub fn load(&self, name: String, spec: &Spec, cx: &mut App) {
        self.set(Name, name, cx);
        self.set(Required, spec.required, cx);
        self.set(Seed, spec.seed, cx);
        self.set(Budget, spec.budget, cx);
        let intent = spec.intent.clone().unwrap_or_default();
        self.set(Actors, intent.max_actors, cx);
        self.set(Steps, intent.max_steps, cx);
        self.set(StyleWeight, intent.weight, cx);
        self.set(RouteWeight, intent.prefer_short, cx);
        let site = intent.site.unwrap_or_default();
        self.set(Scale, site.scale, cx);
        self.set(Minimum, site.minimum, cx);
    }

    fn text(&self, key: Key, cx: &App) -> String {
        self.at(key)
            .read(cx)
            .text()
            .unwrap_or_default()
            .trim()
            .to_owned()
    }

    pub fn read(&self, spec: &Spec, cx: &App) -> Result<(Spec, String), String> {
        let mut spec = spec.clone();
        let name = self.text(Name, cx);
        if name.is_empty() {
            return Err("Missing name: give the project a name under Rules.".into());
        }
        let number = |key: Key, min: u32, max: u32| {
            self.text(key, cx)
                .parse::<u32>()
                .ok()
                .filter(|n| (min..=max).contains(n))
                .ok_or_else(|| {
                    format!(
                        "{} is invalid: enter a whole number from {min} to {max} under Rules.",
                        key.label()
                    )
                })
        };
        spec.required = number(Required, 0, 8)? as u8;
        spec.seed = number(Seed, 0, u32::MAX)?;
        spec.budget = number(Budget, 0, 100_000)?;
        if let Some(Intent {
            max_actors,
            max_steps,
            weight,
            prefer_short,
            site,
            ..
        }) = spec.intent.as_mut()
        {
            *max_actors = number(Actors, 1, 1024)?;
            *max_steps = number(Steps, 0, 1024)?;
            *weight = number(StyleWeight, 0, 65535)? as u16;
            *prefer_short = number(RouteWeight, 0, 65535)? as u16;
            if let Some(site) = site {
                site.scale = number(Scale, 1, 32)? as u8;
                site.minimum = number(Minimum, 0, 100)? as u8;
            }
        }
        Ok((spec, name))
    }
}
