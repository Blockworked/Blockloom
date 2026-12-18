//! Animated and region tiles share a sheet, but a tile can have both roles.
mod preview;

use super::super::{Control, ControlEvent, Field, StitchControl};
use super::{Inspector, Panel, Tilemap, command};
use crate::{frame::button, workspace::tool};
use blockloom_core::{
    material::TileAnimation,
    tilemap::{RegionKind, TileRegion},
};
use blockstitch_view::controls::Combo;
use gpui::{prelude::*, *};
use preview::Player;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
enum Entry {
    Animation(TileAnimation),
    Region(TileRegion),
}

impl Entry {
    fn tile(&self) -> i32 {
        match self {
            Self::Animation(a) => a.tile,
            Self::Region(r) => r.tile,
        }
    }

    fn validate(&self, cells: u64) -> Result<(), String> {
        let valid = |n: i32| n >= 0 && (n as u64) < cells;
        if !valid(self.tile()) {
            return Err(format!(
                "Choose a tile from 0 to {}.",
                cells.saturating_sub(1)
            ));
        }
        if let Self::Animation(a) = self {
            if a.frames.is_empty() || !a.frames.iter().copied().all(valid) {
                return Err(format!(
                    "Enter frame numbers from 0 to {}.",
                    cells.saturating_sub(1)
                ));
            }
            if !(0.1..=60.).contains(&a.fps) {
                return Err("Enter a rate from 0.1 to 60 fps.".into());
            }
        }
        Ok(())
    }
}

fn duplicate(tile: i32) -> String {
    format!("Tile {tile} is already in use. Edit its entry or choose another tile.")
}

// Locate the original by value. Import or Undo can reorder the list while a click is queued.
fn replace<T: PartialEq>(
    list: &mut Vec<T>,
    before: Option<T>,
    after: Option<T>,
    tile: impl Fn(&T) -> i32,
) -> Result<(), String> {
    let index = before
        .as_ref()
        .map(|old| {
            list.iter()
                .position(|e| e == old)
                .ok_or("The tile changed. Reopen its entry.")
        })
        .transpose()?;
    if let Some(new) = after {
        if list
            .iter()
            .enumerate()
            .any(|(i, e)| Some(i) != index && tile(e) == tile(&new))
        {
            return Err(duplicate(tile(&new)));
        }
        match index {
            Some(i) => list[i] = new,
            None => list.push(new),
        }
    } else if let Some(i) = index {
        list.remove(i);
    }
    Ok(())
}

pub(super) fn patch(map: &mut Tilemap, value: &Value) -> Result<(), String> {
    let decode = |key: &str| Option::<Entry>::deserialize(&value[key]).map_err(|e| e.to_string());
    let (before, after) = (decode("before")?, decode("after")?);
    if let Some(next) = &after {
        next.validate(u64::from(map.sheet_columns) * u64::from(map.sheet_rows))?;
    }
    use Entry::{Animation, Region};
    match (before, after) {
        (Some(Animation(old)), Some(Animation(new))) => {
            replace(&mut map.animations, Some(old), Some(new), |a| a.tile)
        }
        (None, Some(Animation(new))) => replace(&mut map.animations, None, Some(new), |a| a.tile),
        (Some(Animation(old)), None) => replace(&mut map.animations, Some(old), None, |a| a.tile),
        (Some(Region(old)), Some(Region(new))) => {
            replace(&mut map.regions, Some(old), Some(new), |r| r.tile)
        }
        (None, Some(Region(new))) => replace(&mut map.regions, None, Some(new), |r| r.tile),
        (Some(Region(old)), None) => replace(&mut map.regions, Some(old), None, |r| r.tile),
        _ => Err("Choose a tile animation or region to change.".into()),
    }
}

pub(super) struct Catalog {
    scroll: UniformListScrollHandle,
    animations: Value,
    regions: Value,
    picked: Option<i32>,
    draft: Option<Draft>,
}

fn count(map: &Value) -> u64 {
    map["sheet_columns"].as_u64().unwrap_or(0) * map["sheet_rows"].as_u64().unwrap_or(0)
}

impl Catalog {
    pub(super) fn new(map: &Value) -> Self {
        Self {
            scroll: Default::default(),
            animations: map["animations"].clone(),
            regions: map["regions"].clone(),
            picked: None,
            draft: None,
        }
    }

    pub(super) fn sync(&mut self, map: &Value, previous: &Value) -> bool {
        let same_sheet = ["tileset", "sheet_columns", "sheet_rows"]
            .iter()
            .all(|&key| previous[key] == map[key]);
        if same_sheet && self.animations == map["animations"] && self.regions == map["regions"] {
            return false;
        }
        let picked = self.picked.filter(|_| same_sheet);
        *self = Self::new(map);
        self.picked = picked;
        true
    }

    fn entries(&self, region: bool) -> &[Value] {
        let data = if region {
            &self.regions
        } else {
            &self.animations
        };
        data.as_array().map_or(&[], Vec::as_slice)
    }

    fn new_entry(&self, region: bool, cells: u64) -> Entry {
        let used: std::collections::HashSet<_> = self
            .entries(region)
            .iter()
            .filter_map(|e| e["tile"].as_i64())
            .collect();
        let free = |n: &i32| (0..cells).contains(&(*n as u64)) && !used.contains(&i64::from(*n));
        let tile = self
            .picked
            .filter(free)
            .or_else(|| (0..cells.min(i32::MAX as u64) as i32).find(free))
            .unwrap_or(0);
        if region {
            Entry::Region(TileRegion {
                tile,
                kind: RegionKind::Kill,
            })
        } else {
            Entry::Animation(TileAnimation {
                tile,
                frames: vec![tile],
                fps: 8.,
            })
        }
    }
}

struct Draft {
    before: Option<Entry>,
    tile: Entity<StitchControl>,
    inputs: Inputs,
    next: Result<Entry, String>,
}

enum Inputs {
    Animation {
        frames: Entity<StitchControl>,
        fps: Entity<StitchControl>,
        player: Entity<Player>,
    },
    Region(Entity<StitchControl>),
}

fn frames(text: &str) -> Result<Vec<i32>, String> {
    text.split(|c: char| c == ',' || c.is_whitespace())
        .filter(|s| !s.is_empty())
        .map(|s| {
            s.parse::<i32>()
                .map_err(|_| "Separate frame numbers with commas or spaces.".to_string())
        })
        .collect()
}

impl Draft {
    fn read(&self, panel: &Panel, cx: &App) -> Result<Entry, String> {
        let text = |input: &Entity<StitchControl>| input.read(cx).text().unwrap_or_default();
        let tile = text(&self.tile)
            .trim()
            .parse()
            .map_err(|_| "Enter a whole tile number.")?;
        let next = match &self.inputs {
            Inputs::Animation {
                frames: input, fps, ..
            } => Entry::Animation(TileAnimation {
                tile,
                frames: frames(&text(input))?,
                fps: text(fps)
                    .trim()
                    .parse()
                    .map_err(|_| "Enter a rate from 0.1 to 60 fps.")?,
            }),
            Inputs::Region(field) => {
                let Control::Combo(c) = &field.read(cx).control else {
                    unreachable!()
                };
                Entry::Region(TileRegion {
                    tile,
                    kind: RegionKind::ALL[c.current_index],
                })
            }
        };
        next.validate(count(&panel.values))?;
        if self.before.as_ref().is_none_or(|old| old.tile() != tile)
            && panel
                .entries
                .entries(matches!(next, Entry::Region(_)))
                .iter()
                .any(|e| e["tile"] == tile)
        {
            return Err(duplicate(tile));
        }
        Ok(next)
    }
}

impl Inspector {
    // Only suggest the brush for new entries on this actor and sheet.
    pub(crate) fn suggest_tile(&mut self, tile: i32) {
        if let Some(panel) = &mut self.tiles {
            panel.entries.picked = Some(tile);
        }
    }

    fn open_entry(
        &mut self,
        before: Option<Entry>,
        region: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(panel) = &mut self.tiles else { return };
        let entry = before
            .clone()
            .unwrap_or_else(|| panel.entries.new_entry(region, count(&panel.values)));
        let mut field = |name: &str, spec: Control, width| {
            let control = cx.new(|cx| {
                let mut input = StitchControl::new(spec, self.kit.clone(), window, cx);
                input.set_accessible_name(Some(name.into()), cx);
                input.size = Some((width, 28.));
                input
            });
            cx.subscribe(&control, |this, _, event: &ControlEvent, cx| {
                if matches!(event, ControlEvent::Edited(_) | ControlEvent::Selected(_)) {
                    this.refresh_entry(cx);
                }
            })
            .detach();
            control
        };
        let text = |text| {
            Control::Field(Field {
                text,
                enabled: true,
                font_size: Some(12.),
                ..Default::default()
            })
        };
        let tile = field("Base tile", text(entry.tile().to_string()), 138.);
        let inputs = match &entry {
            Entry::Animation(a) => {
                let frames = field(
                    "Frames",
                    text(
                        a.frames
                            .iter()
                            .map(i32::to_string)
                            .collect::<Vec<_>>()
                            .join(", "),
                    ),
                    Self::WIDTH - 24.,
                );
                let fps = field("Frames per second", text(a.fps.to_string()), 138.);
                let player = cx.new(|cx| Player::new(self.kit.clone(), panel, a.clone(), cx));
                Inputs::Animation {
                    frames,
                    fps,
                    player,
                }
            }
            Entry::Region(r) => Inputs::Region(field(
                "Region",
                Control::Combo(Combo {
                    enabled: true,
                    current_index: RegionKind::ALL
                        .iter()
                        .position(|kind| *kind == r.kind)
                        .unwrap_or(0),
                    model: RegionKind::ALL
                        .into_iter()
                        .map(|kind| kind.name().into())
                        .collect(),
                    font_size: Some(12.),
                    ..Default::default()
                }),
                138.,
            )),
        };
        panel.entries.draft = Some(Draft {
            before,
            tile,
            inputs,
            next: Ok(entry),
        });
        self.refresh_entry(cx);
    }

    fn refresh_entry(&mut self, cx: &mut Context<Self>) {
        let Some(panel) = &mut self.tiles else { return };
        let Some(draft) = &panel.entries.draft else {
            return;
        };
        let next = draft.read(panel, cx);
        if let Inputs::Animation { player, .. } = &draft.inputs
            && let Ok(Entry::Animation(a)) = &next
        {
            player.update(cx, |p, cx| p.set(a, cx));
        }
        panel.entries.draft.as_mut().unwrap().next = next;
        cx.notify();
    }

    fn save_entry(&mut self, cx: &mut Context<Self>) {
        self.refresh_entry(cx);
        let Some(panel) = &mut self.tiles else { return };
        let Some(draft) = &panel.entries.draft else {
            return;
        };
        if let Ok(next) = &draft.next {
            if draft.before.as_ref() != Some(next) {
                cx.emit(command(
                    &panel.scope,
                    "tile_entry",
                    &json!({"before":draft.before,"after":next}),
                ));
            }
            panel.entries.draft = None;
            cx.notify();
        }
    }
}

impl Inspector {
    fn tile_row(&self, idx: usize, cx: &Context<Self>) -> Stateful<Div> {
        let row = div()
            .id(("sheet-entry", idx))
            .flex()
            .items_center()
            .h(px(30.));
        let Some(panel) = &self.tiles else { return row };
        let clips = panel.entries.entries(false);
        let region = idx >= clips.len();
        let entry = if region {
            panel
                .entries
                .entries(true)
                .get(idx - clips.len())
                .and_then(|value| TileRegion::deserialize(value).ok())
                .map(Entry::Region)
        } else {
            TileAnimation::deserialize(&clips[idx])
                .ok()
                .map(Entry::Animation)
        };
        let Some(entry) = entry else { return row };
        let label = match &entry {
            Entry::Animation(a) => format!("Tile {} · {} fps", a.tile, a.fps),
            Entry::Region(r) => format!("Tile {} · {}", r.tile, r.kind.name()),
        };
        let remove = command(
            &panel.scope,
            "tile_entry",
            &json!({"before":entry,"after":null}),
        );
        let (edit_label, remove_label) = if region {
            ("Edit tile region", "Remove tile region")
        } else {
            ("Edit animation", "Remove animation")
        };
        row.child(div().flex_1().min_w_0().truncate().child(label))
            .child(
                tool(&self.kit, edit_label, "pencil", false, false).on_click(cx.listener(
                    move |this, _, window, cx| {
                        this.open_entry(Some(entry.clone()), region, window, cx)
                    },
                )),
            )
            .child(
                tool(&self.kit, remove_label, "trash-2", false, false)
                    .on_click(cx.listener(move |_, _, _, cx| cx.emit(remove.clone()))),
            )
    }

    pub(super) fn tile_entries(
        &self,
        mut body: Stateful<Div>,
        panel: &Panel,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let kit = &self.kit;
        let dim = kit.c("textDim");
        let action = |label, primary| {
            button(kit, label, primary)
                .h(px(28.))
                .px_2()
                .text_size(px(12.))
        };
        body = body.child(
            div()
                .flex_none()
                .font_weight(FontWeight::SEMIBOLD)
                .child("Animations and regions"),
        );
        let Some(draft) = &panel.entries.draft else {
            let len = panel.entries.entries(false).len() + panel.entries.entries(true).len();
            if len != 0 {
                body = body.child(
                    blockstitch_gpui::list_scroll::vertical_list(
                        uniform_list(
                            "tile-entries",
                            len,
                            cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                                range.map(|idx| this.tile_row(idx, cx)).collect()
                            }),
                        ),
                        &panel.entries.scroll,
                        window,
                        cx,
                    )
                    .flex_none()
                    .w_full()
                    .h(px(30. * len.min(5) as f32)),
                );
            }
            for (label, region) in [("Animate a tile", false), ("Mark a region tile", true)] {
                if panel.entries.entries(region).len() as u64 >= count(&panel.values) {
                    continue;
                }
                body = body.child(action(label, false).on_click(cx.listener(
                    move |this, _, window, cx| this.open_entry(None, region, window, cx),
                )));
            }
            return body;
        };
        let row = |label: &'static str, input: &Entity<StitchControl>| {
            div()
                .flex()
                .flex_none()
                .items_center()
                .child(div().w(px(78.)).text_color(dim).child(label))
                .child(input.clone())
        };
        body = body.child(row("Base tile", &draft.tile));
        let hint = |s: &'static str| div().flex_none().text_color(dim).child(s);
        match &draft.inputs {
            Inputs::Animation {
                frames,
                fps,
                player,
            } => {
                body = body
                    .child(row("FPS", fps))
                    .child(hint("Frames in order, e.g. 4, 5, 6, 5"))
                    .child(div().flex_none().child(frames.clone()));
                if draft.next.is_ok() {
                    body = body.child(player.clone());
                }
            }
            Inputs::Region(input) => {
                body = body.child(row("Region", input));
                if let Ok(Entry::Region(r)) = &draft.next {
                    body = body.child(hint(match r.kind {
                        RegionKind::Spawn => "The first respawn point.",
                        RegionKind::Checkpoint => "Touch this tile to set a new respawn point.",
                        RegionKind::Kill => "Send bodies back to their checkpoint or spawn.",
                        RegionKind::Ladder => "Disable gravity while climbing.",
                        RegionKind::Water => "Reduce gravity and slow movement.",
                    }));
                }
            }
        }
        if let Err(message) = &draft.next {
            body = body.child(
                div()
                    .flex_none()
                    .text_color(kit.c("danger"))
                    .child(message.clone()),
            );
        }
        body.child(
            div()
                .flex()
                .gap_1()
                .flex_none()
                .child(
                    action("Cancel", false)
                        .flex_1()
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(panel) = &mut this.tiles {
                                panel.entries.draft = None;
                                cx.notify();
                            }
                        })),
                )
                .when(draft.next.is_ok(), |row| {
                    row.child(
                        action("Apply", true)
                            .flex_1()
                            .on_click(cx.listener(|this, _, _, cx| this.save_entry(cx))),
                    )
                }),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{Catalog, Entry, RegionKind, TileAnimation, TileRegion, Tilemap, frames, patch};
    use serde_json::json;

    fn clip(tile: i32, frames: &[i32], fps: f32) -> Entry {
        Entry::Animation(TileAnimation {
            tile,
            frames: frames.to_vec(),
            fps,
        })
    }

    #[test]
    fn preserve_order_and_holds_while_rejecting_bad_frames_and_rates() {
        let sequence = frames(" 4, 15,15  4\t0").unwrap();
        assert_eq!(sequence, [4, 15, 15, 4, 0]);
        assert!(frames("4, cow, 7").is_err());
        assert!(frames("1.5").is_err());
        assert!(clip(0, &sequence, 0.1).validate(16).is_ok());
        assert!(clip(15, &sequence, 60.).validate(16).is_ok());
        for entry in [
            clip(-1, &[0], 1.),
            clip(16, &[0], 1.),
            clip(0, &[], 1.),
            clip(0, &[0, -1], 1.),
            clip(0, &[4, 16], 1.),
            clip(0, &[0], 0.),
            clip(0, &[0], 60.1),
            clip(0, &[0], f32::NAN),
            Entry::Region(TileRegion {
                tile: 16,
                kind: RegionKind::Spawn,
            }),
        ] {
            assert!(entry.validate(16).is_err());
        }
    }

    #[test]
    fn edits_reject_conflicts_without_changing_the_map() {
        let mut map = Tilemap::default();
        let old = clip(4, &[9, 0], 4.);
        let updated = clip(7, &[9, 2], 6.);
        let other = clip(2, &[8], 1.);
        let add = |after: &Entry| json!({"before":null,"after":after});
        patch(&mut map, &add(&old)).unwrap();
        patch(&mut map, &add(&other)).unwrap();
        map.animations.reverse();
        patch(&mut map, &json!({"before":old,"after":updated})).unwrap();
        assert_eq!(map.animations[0].tile, 2);
        assert_eq!(map.animations[1].tile, 7);
        let expected = map.clone();
        for edit in [
            add(&updated),
            add(&clip(4, &[0, 16], 1.)),
            json!({"before":updated,"after":other}),
            json!({"before":old,"after":null}),
            json!({"before":updated,"after":{"Region":{"tile":4,"kind":"Water"}}}),
            json!({"before":null,"after":{"Region":{"tile":0,"kind":"Unknown"}}}),
        ] {
            assert!(patch(&mut map, &edit).is_err());
            assert_eq!(map, expected);
        }
    }

    #[test]
    fn picked_tile_defaults_to_an_unused_sheet_cell_and_paint_does_not_reset_a_draft() {
        let mut map = json!(Tilemap::default());
        let mut catalog = Catalog::new(&map);
        catalog.picked = Some(6);
        assert_eq!(catalog.new_entry(false, 16), clip(6, &[6], 8.));
        let previous = super::super::properties(&map);
        map["tiles"][0] = json!(5);
        assert!(!catalog.sync(&map, &previous));
        map["animations"] = json!([{"tile":6,"frames":[0],"fps":2}]);
        assert!(catalog.sync(&map, &previous));
        assert_eq!(catalog.new_entry(false, 16).tile(), 0);
        assert_eq!(catalog.new_entry(true, 16).tile(), 6);
        assert_eq!(Catalog::new(&map).new_entry(true, 16).tile(), 0);
        map["sheet_columns"] = json!(8);
        assert!(catalog.sync(&map, &previous));
        assert_eq!(catalog.new_entry(true, 32).tile(), 0);
    }
}
