//! Preview in memory, then bake the four matching WAVs on the project worker.
use super::{Assets, Command, ControlEvent, Kit, Op, StitchControl, field, frame, tool};
use blockloom_app::sfx::{Preset, Recipe, VARIANTS};
use blockstitch_gpui::list_scroll::ListScroll;
use gpui::{prelude::*, *};
use serde_json::{Value, json};
use std::rc::Rc;

const LABELS: [&str; 4] = ["Name", "Seed", "Duration (ms)", "Pitch (%)"];

pub(super) struct Baker {
    fields: [Entity<StitchControl>; 4],
    preset: Preset,
    playing: u8,
}

fn preset_name(preset: Preset) -> &'static str {
    match preset {
        Preset::Pickup => "Pickup",
        Preset::Landing => "Landing",
    }
}

fn values(name: String, recipe: Recipe) -> [String; 4] {
    [
        name,
        recipe.seed.to_string(),
        recipe.duration_ms.to_string(),
        recipe.pitch.to_string(),
    ]
}

fn parse(preset: Preset, [_, seed, duration, pitch]: &[String; 4]) -> Result<Recipe, &'static str> {
    let recipe = Recipe {
        preset,
        seed: seed
            .trim()
            .parse()
            .map_err(|_| "Invalid seed: enter a whole number from 0 to 4294967295")?,
        duration_ms: duration
            .trim()
            .parse()
            .map_err(|_| "Invalid duration: enter 80 to 1000 ms")?,
        pitch: pitch
            .trim()
            .parse()
            .map_err(|_| "Invalid pitch: enter 50 to 200 percent")?,
    };
    recipe.validate()?;
    Ok(recipe)
}

fn command(preset: Preset, values: &[String; 4]) -> Result<Command, &'static str> {
    let recipe = parse(preset, values)?;
    let name = values[0].trim();
    if name.is_empty() {
        return Err("Missing name: enter a name for this sound family");
    }
    Ok((
        "bake_sound_effects",
        json!({
            "name": name, "preset": preset, "seed": recipe.seed,
            "pitch": recipe.pitch, "durationMs": recipe.duration_ms
        }),
    ))
}

impl Baker {
    fn new(kit: Rc<Kit>, window: &mut Window, cx: &mut Context<Assets>) -> Self {
        let fields = std::array::from_fn(|i| {
            let input = cx.new(|cx| {
                field(
                    kit.clone(),
                    LABELS[i],
                    [170., 100., 65., 60.][i],
                    window,
                    cx,
                )
            });
            cx.subscribe(&input, |this, _, event: &ControlEvent, cx| {
                if matches!(event, ControlEvent::Edited(_)) {
                    this.playback = None;
                    this.error = None;
                    cx.notify();
                }
            })
            .detach();
            input
        });
        let result = Self {
            fields,
            preset: Preset::Pickup,
            playing: 0,
        };
        result.set(values("Pickup".into(), Recipe::new(Preset::Pickup)), cx);
        result
    }

    fn values(&self, cx: &App) -> [String; 4] {
        self.fields
            .each_ref()
            .map(|v| v.read(cx).text().unwrap_or_default())
    }

    fn set(&self, values: [String; 4], cx: &mut App) {
        for (field, text) in self.fields.iter().zip(values) {
            field.update(cx, |field, cx| field.set_text(&text, cx));
        }
    }

    pub(super) fn editing(&self, window: &Window, cx: &App) -> bool {
        self.fields
            .iter()
            .any(|v| v.focus_handle(cx).is_focused(window))
    }

    pub(super) fn set_kit(&mut self, kit: Rc<Kit>, window: &mut Window, cx: &mut Context<Assets>) {
        let values = self.values(cx);
        self.fields = Self::new(kit, window, cx).fields;
        self.set(values, cx);
    }
}

impl Assets {
    pub(super) fn open_baker(&mut self, copy: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.playback = None;
        self.error = None;
        self.notice = None;
        self.baker = Some(Baker::new(self.kit.clone(), window, cx));
        if copy {
            self.send(
                Op::ReadRecipe,
                ("check_sound_effects", json!({"path":self.selected})),
                cx,
            );
        }
        cx.notify();
    }

    pub(super) fn sound_reply(&mut self, op: Op, mut value: Value, cx: &mut Context<Self>) {
        match op {
            Op::ReadRecipe => {
                if let Some(baker) = &mut self.baker
                    && let Ok(recipe) = serde_json::from_value::<Recipe>(value["recipe"].take())
                    && let Some(name) = value["name"].as_str()
                {
                    baker.preset = recipe.preset;
                    baker.set(values(format!("{name} 2"), recipe), cx);
                } else {
                    self.baker = None;
                    self.error = Some("Missing recipe: check the original .sfx.json file".into());
                }
            }
            Op::Bake => {
                self.baker = None;
                if let Some(path) = value["path"].as_str() {
                    self.go(blockloom_core::assets::parent_of(path), cx);
                    self.selected = path.into();
                } else {
                    self.error =
                        Some("Missing sound path: refresh Assets to check the new folder".into());
                }
            }
            _ => unreachable!(),
        }
    }

    fn choose(&mut self, preset: Preset, cx: &mut Context<Self>) {
        let Some(baker) = &mut self.baker else { return };
        if baker.preset == preset {
            return;
        }
        let [mut name, seed, _, pitch] = baker.values(cx);
        if name == preset_name(baker.preset) {
            name = preset_name(preset).into();
        }
        baker.preset = preset;
        baker.set(
            [
                name,
                seed,
                Recipe::new(preset).duration_ms.to_string(),
                pitch,
            ],
            cx,
        );
        self.playback = None;
        self.error = None;
        cx.notify();
    }

    fn listen(&mut self, id: u8, cx: &mut Context<Self>) {
        let Some(baker) = &mut self.baker else { return };
        if self.playback.take().is_some() && baker.playing == id {
            cx.notify();
            return;
        }
        baker.playing = id;
        match parse(baker.preset, &baker.values(cx)) {
            Ok(recipe) => self.preview(Some((recipe, id)), cx),
            Err(e) => {
                self.error = Some(e.into());
                cx.notify();
            }
        }
    }

    fn bake(&mut self, cx: &mut Context<Self>) {
        let Some(baker) = &self.baker else { return };
        self.playback = None;
        match command(baker.preset, &baker.values(cx)) {
            Ok((name, mut args)) => {
                args["project"] = json!(self.thumbnails.root());
                self.send(Op::Bake, (name, args), cx);
            }
            Err(e) => {
                self.error = Some(e.into());
                cx.notify();
            }
        }
    }

    pub(super) fn baker_view(
        &self,
        baker: &Baker,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let kit = &self.kit;
        if self.busy() {
            return div().p_2().child("Preparing sound effects…");
        }
        let row = || div().flex().items_center().flex_wrap().flex_none().gap_2();
        let heading = row()
            .child(
                tool(kit, "Assets", "chevron-left", false, true).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.baker = None;
                        this.playback = None;
                        this.error = None;
                        cx.notify();
                    },
                )),
            )
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Sound effects"),
            )
            .child(div().flex_1())
            .child(
                frame::button(kit, "Bake four sounds", true)
                    .h(px(28.))
                    .on_click(cx.listener(|this, _, _, cx| this.bake(cx))),
            );
        let mut controls = row();
        for (input, title) in baker.fields.iter().zip(LABELS) {
            controls = controls.child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(title)
                    .child(input.clone()),
            );
        }
        let mut choices = row().child("Preset");
        for preset in [Preset::Pickup, Preset::Landing] {
            choices = choices.child(
                frame::button(kit, preset_name(preset), false)
                    .h(px(27.))
                    .when(baker.preset == preset, |s| {
                        s.border_color(kit.c("accent")).bg(kit.c("selection"))
                    })
                    .on_click(cx.listener(move |this, _, _, cx| this.choose(preset, cx))),
            );
        }
        let mut listen = row().child("Preview");
        for (id, label) in (1..=VARIANTS).zip(["1", "2", "3", "4"]) {
            let playing = baker.playing == id && self.playback.is_some();
            let verb = if playing { "Stop" } else { "Play" };
            listen = listen.child(
                tool(
                    kit,
                    label,
                    if playing { "square" } else { "play" },
                    playing,
                    true,
                )
                .aria_label(format!("{verb} sound {id}"))
                .tab_index(0)
                .on_click(cx.listener(move |this, _, _, cx| this.listen(id, cx))),
            );
        }
        let hint = div().text_color(kit.c("textDim")).child(
            "Saves four WAVs and a recipe in assets/sounds. Choose Add sound block on the recipe to play variations by event number.",
        );
        let form = div()
            .id("sound-baker")
            .list_scroll_y(window, cx)
            .flex_1()
            .min_w_0()
            .p_2()
            .flex()
            .flex_col()
            .gap_2()
            .child(heading)
            .child(row().gap_3().child(choices).child(listen))
            .child(controls)
            .child(hint);
        div().flex().flex_1().min_h_0().child(form)
    }
}

#[cfg(test)]
mod tests {
    use super::{Preset, command, json, parse};

    #[test]
    fn preview_and_bake_use_the_same_settings() {
        let values = [" Jump ", "12", "275", "90"].map(String::from);
        let recipe = parse(Preset::Landing, &values).unwrap();
        assert_eq!(recipe.duration_ms, 275);
        let (cmd, args) = command(Preset::Landing, &values).unwrap();
        assert_eq!(cmd, "bake_sound_effects");
        assert_eq!(
            args,
            json!({"name":"Jump", "seed":12, "preset":"landing", "durationMs":275, "pitch":90})
        );
        for (i, bad) in [(0, ""), (1, "-2"), (2, "1001"), (3, "NaN")] {
            let mut invalid = values.clone();
            invalid[i] = bad.into();
            assert!(command(Preset::Landing, &invalid).is_err());
        }
    }
}
