//! One scene edit, including list rows still being filled in.
use super::super::model::{Kind, Setting, shown};
use super::{ScoreCheck, Submission};
use crate::assets::references;
use blockloom_core::{
    assets,
    hearing::HearingCue,
    score::Score as ScoreData,
    soundscape::{REVERB_PRESETS, ReverbSpec, Soundscape},
};
use serde_json::{Value, json};
use std::{path::Path, sync::LazyLock};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::project_settings) enum Section {
    Playback,
    Room,
    Score,
    Weather,
    Ducking,
    Underwater,
    Hearing,
}
use Section::*;

pub(in crate::project_settings) const SECTIONS: [Section; 7] =
    [Playback, Room, Score, Weather, Ducking, Underwater, Hearing];

impl Section {
    pub fn label(self) -> &'static str {
        match self {
            Playback => "Playback and occlusion",
            Room => "Room reverb",
            Score => "Adaptive score",
            Weather => "Weather loops",
            Ducking => "Ducking",
            Underwater => "Underwater",
            Hearing => "Hearing cues",
        }
    }

    pub fn note(self) -> &'static str {
        match self {
            Playback => {
                "Strict emitters skip sounds if their actor disappears before playback. Occlusion lets static walls block positional sounds."
            }
            Room => {
                "Choose the buses that hear the room. Adjust a preset or choose a WAV impulse to replace the simulated room."
            }
            Score => {
                "Use two matching WAV files for desktop play. Set the loop to whole bars. An end frame of zero uses the rest of the file."
            }
            Weather => {
                "Start at silence and reach peak volume at the second reading. Use 0 to 1 for precipitation and storm, or world units per second for wind."
            }
            Ducking => {
                "Lower a bus while paused or while a particular sound plays. Attack and release set how long the volume takes to change."
            }
            Underwater => "Reduce volume and muffle these buses while the camera is submerged.",
            Hearing => {
                "Play this sound at an actor once, without looping. Set radius in 2D pixels or 3D metres. Choose a player to limit playback and show captions."
            }
        }
    }

    pub fn search(self) -> &'static str {
        static WORDS: LazyLock<Vec<(Section, String)>> = LazyLock::new(|| {
            SECTIONS
                .into_iter()
                .map(|section| {
                    let aliases = match section {
                        Playback => "obstruction",
                        Room => "recording",
                        Score => "music stems",
                        Weather => "rain snow wind storm",
                        Ducking => "pause dialogue",
                        Underwater => "muffle",
                        Hearing => "guard subtitle opening",
                    };
                    let mut words = format!("{} {} {aliases}", section.label(), section.note());
                    if section == Room {
                        words.push(' ');
                        words.push_str(&REVERB_PRESETS.join(" "));
                    }
                    for field in Form::new(section, Value::Null, false).fields {
                        words.push(' ');
                        words.push_str(&field.label);
                    }
                    (section, words.to_lowercase())
                })
                .collect()
        });
        &WORDS
            .iter()
            .find(|(section, _)| *section == self)
            .unwrap()
            .1
    }

    pub fn add_label(self) -> Option<&'static str> {
        match self {
            Score => Some("Add score"),
            Weather => Some("Add loop"),
            Ducking => Some("Add rule"),
            Hearing => Some("Add cue"),
            _ => None,
        }
    }

    fn blank(self) -> Value {
        match self {
            Score => json!(ScoreData::default()),
            Weather => {
                json!({"sound":"","source":"Rain","bus":"Sfx","from":0.,"to":1.,"max_gain":1.})
            }
            Ducking => {
                json!({"trigger":"Paused","target":"Music","amount":0.5,"attack":0.1,"release":0.5})
            }
            Hearing => json!(HearingCue::default()),
            _ => unreachable!(),
        }
    }
}

pub(super) struct Form {
    source: Value,
    pub fields: Vec<Setting>,
    added: bool,
}

fn choice(options: &[(&str, &str)]) -> Kind {
    Kind::Choice(
        options
            .iter()
            .map(|&(v, label)| (v.into(), label.into()))
            .collect(),
    )
}

fn bus() -> Kind {
    choice(&[("Master", "Master"), ("Sfx", "Effects"), ("Music", "Music")])
}

fn preset_name(value: &Value) -> &'static str {
    let Ok(room) = serde_json::from_value::<ReverbSpec>(value.clone()) else {
        return "";
    };
    REVERB_PRESETS
        .iter()
        .copied()
        .find(|name| ReverbSpec::preset(name) == Some(room))
        .unwrap_or("")
}

// The preset is a view of the five editable dials. Keep focus on the edited control.
pub(super) fn sync_room(
    fields: &mut [Setting],
    edited: usize,
    mut update: impl FnMut(usize, &Setting),
) {
    if fields[edited].key == "room_preset" {
        let Some(preset) = ReverbSpec::preset(&fields[edited].draft) else {
            return;
        };
        let values = json!(preset);
        for (i, field) in fields.iter_mut().enumerate() {
            if let Some(key) = field.key.strip_prefix("reverb.") {
                field.draft = shown(&field.kind, &values[key]);
                update(i, field);
            }
        }
    } else if fields[edited].key.starts_with("reverb.") {
        let mut values = json!({});
        for field in fields.iter() {
            if let Some(key) = field.key.strip_prefix("reverb.") {
                values[key] = field.value().unwrap_or(Value::Null);
            }
        }
        if let Some((i, field)) = fields
            .iter_mut()
            .enumerate()
            .find(|(_, f)| f.key == "room_preset")
        {
            field.draft = preset_name(&values).into();
            update(i, field);
        }
    }
}

fn routing(key: &str, buses: &Value) -> Setting {
    let has = |name: &str| {
        buses
            .as_array()
            .is_some_and(|a| a.iter().any(|v| v == name))
    };
    let id = if has("Master") {
        "Master"
    } else if has("Sfx") && has("Music") {
        "Both"
    } else if has("Music") {
        "Music"
    } else if has("Sfx") {
        "Sfx"
    } else {
        "Off"
    };
    Setting::new(
        key,
        "Apply to",
        choice(&[
            ("Off", "Off"),
            ("Master", "All buses"),
            ("Sfx", "Effects"),
            ("Music", "Music"),
            ("Both", "Effects and music"),
        ]),
        &json!(id),
    )
}

impl Form {
    fn new(section: Section, source: Value, added: bool) -> Self {
        use Kind::*;
        let f = |key: &str, label, kind| {
            let value = match key.split_once('.') {
                Some((parent, child)) => &source[parent][child],
                None => &source[key],
            };
            Setting::new(key, label, kind, value)
        };
        let positive = || Number(0., f64::from(f32::MAX));
        let finite = || Number(-f64::from(f32::MAX), f64::from(f32::MAX));
        let fields = match section {
            Playback => vec![
                f("strict_emitters", "Strict emitters", Toggle),
                f(
                    "prioritize_audible_weather",
                    "Prefer audible weather",
                    Toggle,
                ),
                f("occlusion.enabled", "Wall occlusion", Toggle),
                f("occlusion.wall_gain", "Gain per wall (%)", Percent),
                f("occlusion.wall_muffle", "Muffle per wall (%)", Percent),
                f("occlusion.max_walls", "Wall limit", Integer(1, 16)),
                f("occlusion.obstruction", "Corner muffle (%)", Percent),
            ],
            Room => vec![
                routing("reverb_buses", &source["reverb_buses"]),
                Setting::new(
                    "room_preset",
                    "Room preset",
                    Choice(
                        REVERB_PRESETS
                            .iter()
                            .map(|&v| (v.into(), v.into()))
                            .collect(),
                    ),
                    &json!(preset_name(&source["reverb"])),
                ),
                f("reverb.mix", "Wet mix (%)", Percent),
                f("reverb_impulse", "Room impulse (WAV)", Audio("wav")),
                f("finish_room_echo", "Finish room echo", Toggle),
                f("reverb.size", "Room size (%)", Percent),
                f("reverb.decay", "Decay (s)", Number(0.1, 20.)),
                f("reverb.damping", "Damping (%)", Percent),
                f("reverb.excursion", "Excursion (%)", Percent),
            ],
            Score => vec![
                f("base", "Base stem (WAV)", Audio("wav")),
                f("layer", "Layer stem (WAV)", Audio("wav")),
                f("bpm", "Tempo (BPM)", Integer(20, 400)),
                f("beats_per_bar", "Beats per bar", Integer(1, 32)),
                f("loop_start", "First frame", Integer(0, u32::MAX as i64)),
                f(
                    "loop_end",
                    "End frame (exclusive)",
                    Integer(0, u32::MAX as i64),
                ),
                f("fade_ms", "Layer fade (ms)", Integer(0, 10000)),
                f("intensity", "Initial intensity (%)", Percent),
            ],
            Weather => vec![
                f("sound", "Loop sound", Audio("sound")),
                f(
                    "source",
                    "Reading",
                    choice(&[
                        ("Rain", "Rain"),
                        ("Snow", "Snow"),
                        ("Storm", "Storm"),
                        ("Wind", "Wind speed"),
                    ]),
                ),
                f("from", "Silent at", finite()),
                f("to", "Peak at", finite()),
                f("max_gain", "Peak volume (%)", Volume),
                f("bus", "Bus", bus()),
            ],
            Ducking => vec![
                Setting::new(
                    "trigger",
                    "Trigger",
                    choice(&[("Paused", "Game paused"), ("Sound", "Sound playing")]),
                    &json!(if source["trigger"] == "Paused" {
                        "Paused"
                    } else {
                        "Sound"
                    }),
                ),
                Setting::new(
                    "sound",
                    "Trigger sound",
                    Audio("sound"),
                    &source["trigger"]["Sound"],
                ),
                f("target", "Lower bus", bus()),
                f("amount", "Reduction (%)", Percent),
                f("attack", "Attack (s)", positive()),
                f("release", "Release (s)", positive()),
            ],
            Underwater => vec![
                routing("buses", &source["buses"]),
                f("amount", "Reduction (%)", Percent),
                f("fade", "Fade (s)", positive()),
            ],
            Hearing => vec![
                f("sound", "Positional sound", Audio("sound")),
                f("player", "Player actor", Text),
                Setting::new(
                    "listeners",
                    "Listeners",
                    Text,
                    &json!(
                        source["listeners"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(Value::as_str)
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                ),
                f("message", "Listener message", Text),
                f("radius", "Radius (0 uses default)", positive()),
                f(
                    "path",
                    "Sound path",
                    choice(&[("Direct", "Direct only"), ("Opening", "Through openings")]),
                ),
                f("caption", "Caption or text key", Text),
                f("directional", "Show direction", Toggle),
                f("priority", "Priority", Integer(0, 255)),
                f("coalesce", "Group repeated cues", Toggle),
            ],
        };
        Self {
            source,
            fields,
            added,
        }
    }

    pub fn get(&self, key: &str) -> &str {
        self.fields
            .iter()
            .find(|f| f.key == key)
            .map_or("", |f| f.draft.trim())
    }

    pub fn summary(&self, section: Section, index: usize) -> String {
        let sound = self.get("sound");
        let name = if section == Ducking && self.get("trigger") == "Paused" {
            "Game paused"
        } else if sound.is_empty() {
            "Choose a sound"
        } else {
            sound.rsplit('/').next().unwrap_or(sound)
        };
        let detail = match section {
            Weather => self.get("source"),
            Ducking => self.get("target"),
            _ => "",
        };
        if detail.is_empty() {
            format!("{}   {name}", index + 1)
        } else {
            format!("{}   {detail}   {name}", index + 1)
        }
    }

    pub fn visible(&self, section: Section, key: &str) -> bool {
        match section {
            Ducking if key == "sound" => self.get("trigger") == "Sound",
            Room if matches!(
                key,
                "room_preset"
                    | "reverb.size"
                    | "reverb.decay"
                    | "reverb.damping"
                    | "reverb.excursion"
            ) =>
            {
                self.get("reverb_impulse").is_empty()
            }
            _ => true,
        }
    }

    pub fn value(&self, section: Section, folder: &Path) -> Result<Value, String> {
        if !self.added && self.fields.iter().all(|f| f.draft == f.initial) {
            return Ok(self.source.clone());
        }
        let mut row = self.source.clone();
        for field in &self.fields {
            if field.key == "room_preset" || !self.visible(section, &field.key) {
                continue;
            }
            if let Kind::Audio(kind) = &field.kind {
                let new_trigger = section == Ducking && self.source["trigger"] == "Paused";
                if !self.added && !new_trigger && field.draft == field.initial {
                    continue;
                }
                let file = field.draft.trim();
                if file.is_empty() && field.key != "reverb_impulse" {
                    return Err(format!("{}: choose a project sound.", field.label));
                }
                if !file.is_empty()
                    && (!references::accepts(kind, file)
                        || assets::audio_file(folder, file)?.is_none())
                {
                    return Err(format!(
                        "{}: choose a matching sound file under assets/.",
                        field.label
                    ));
                }
            }
            if field.draft == field.initial {
                continue;
            }
            let value = field.value()?;
            match field.key.as_str() {
                "trigger" | "sound" if section == Ducking => (),
                "listeners" => {
                    row["listeners"] = json!(
                        field
                            .draft
                            .split(',')
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .collect::<Vec<_>>()
                    );
                }
                "reverb_buses" | "buses" => {
                    row[&field.key] = match value.as_str() {
                        Some("Off") => json!([]),
                        Some("Both") => json!(["Sfx", "Music"]),
                        _ => json!([value]),
                    };
                }
                key => match key.split_once('.') {
                    Some((parent, child)) => row[parent][child] = value,
                    None => row[key] = value,
                },
            }
        }
        if section == Ducking {
            row["trigger"] = if self.get("trigger") == "Sound" {
                json!({"Sound": self.get("sound")})
            } else {
                json!("Paused")
            };
        }
        if section == Score {
            parse::<ScoreData>(row.clone())?.validate()?;
        }
        Ok(row)
    }
}

fn parse<T: serde::de::DeserializeOwned>(raw: Value) -> Result<T, String> {
    serde_json::from_value(raw)
        .map_err(|e| format!("Invalid soundscape: check the scene data ({e})."))
}

pub(super) struct Group {
    pub section: Section,
    pub rows: Vec<Form>,
    pub selected: usize,
}

impl Group {
    pub fn add(&mut self) {
        if self.section.add_label().is_some() && (self.section != Score || self.rows.is_empty()) {
            self.selected = self.rows.len();
            self.rows
                .push(Form::new(self.section, self.section.blank(), true));
        }
    }

    pub fn remove(&mut self) {
        if self.section.add_label().is_some() && self.selected < self.rows.len() {
            self.rows.remove(self.selected);
            self.selected = self.selected.min(self.rows.len().saturating_sub(1));
        }
    }

    pub fn current(&self) -> Option<&Form> {
        self.rows.get(self.selected)
    }
}

pub(super) struct Draft {
    initial: Soundscape,
    pub groups: Vec<Group>,
    pub active: usize,
}

fn read(project: &Value) -> Result<Soundscape, String> {
    let raw = &project["world"]["soundscape"];
    if raw.is_null() {
        Ok(Soundscape::default())
    } else {
        parse(raw.clone())
    }
}

impl Draft {
    pub fn new(project: &Value) -> Result<Self, String> {
        let s = read(project)?;
        let groups = SECTIONS
            .into_iter()
            .map(|section| {
                let rows = match section {
                    Playback => vec![json!({
                        "strict_emitters": s.strict_emitters,
                        "prioritize_audible_weather": s.prioritize_audible_weather,
                        "occlusion": s.occlusion
                    })],
                    Room => vec![json!({
                        "reverb": s.reverb,
                        "reverb_buses": s.reverb_buses,
                        "reverb_impulse": s.reverb_impulse,
                        "finish_room_echo": s.finish_room_echo
                    })],
                    Underwater => vec![json!(s.underwater)],
                    Score => s.score.iter().map(|v| json!(v)).collect(),
                    Weather => s.weather.iter().map(|v| json!(v)).collect(),
                    Ducking => s.ducking.iter().map(|v| json!(v)).collect(),
                    Hearing => s.hearing.iter().map(|v| json!(v)).collect(),
                }
                .into_iter()
                .map(|v| Form::new(section, v, false))
                .collect();
                Group {
                    section,
                    rows,
                    selected: 0,
                }
            })
            .collect();
        Ok(Self {
            initial: s,
            groups,
            active: 0,
        })
    }

    pub fn find(&mut self, query: &str) -> bool {
        let matches = |words: &str| {
            query
                .split_whitespace()
                .all(|word| "soundscape".contains(word) || words.contains(word))
        };
        let index = self
            .groups
            .iter()
            .position(|group| matches(&group.section.label().to_lowercase()))
            .or_else(|| {
                self.groups
                    .iter()
                    .position(|group| matches(group.section.search()))
            });
        if let Some(i) = index
            && self.active != i
        {
            self.active = i;
            return true;
        }
        false
    }

    pub fn group(&self) -> &Group {
        &self.groups[self.active]
    }

    pub fn group_mut(&mut self) -> &mut Group {
        &mut self.groups[self.active]
    }

    pub fn prepare(
        &mut self,
        project: &Value,
        folder: &Path,
        checked: Option<&ScoreCheck>,
    ) -> Result<Submission, String> {
        let mut next = json!(&self.initial);
        for (i, group) in self.groups.iter_mut().enumerate() {
            let mut rows = Vec::new();
            for (j, form) in group.rows.iter().enumerate() {
                let value = form.value(group.section, folder).inspect_err(|_| {
                    self.active = i;
                    group.selected = j;
                })?;
                rows.push(value);
            }
            match group.section {
                Playback | Room => {
                    for (key, value) in rows[0].as_object().unwrap() {
                        next[key] = value.clone();
                    }
                }
                Score => next["score"] = rows.pop().unwrap_or(Value::Null),
                Underwater => next["underwater"] = rows.pop().unwrap(),
                Weather => next["weather"] = Value::Array(rows),
                Ducking => next["ducking"] = Value::Array(rows),
                Hearing => next["hearing"] = Value::Array(rows),
            }
        }
        let next: Soundscape = parse(next)?;
        if self.initial == next {
            return Ok(Submission::Ready(vec![]));
        }
        if next.hearing != self.initial.hearing {
            blockloom_core::hearing::validate(&next.hearing, project["world"]["mode"] == "ThreeD")
                .inspect_err(|_| {
                    self.active = self
                        .groups
                        .iter()
                        .position(|group| group.section == Hearing)
                        .unwrap();
                })?;
        }
        if self.initial != read(project)? {
            return Err(
                "The soundscape changed: reopen project settings before editing it.".into(),
            );
        }
        // Only a fresh check for this exact score can finish Apply.
        if next.score != self.initial.score
            && let Some(score) = &next.score
        {
            let Some(checked) = checked.filter(|check| check.score == *score) else {
                return Ok(Submission::Check(score.clone()));
            };
            if let Err(error) = &checked.result {
                self.active = self
                    .groups
                    .iter()
                    .position(|group| group.section == Score)
                    .unwrap();
                return Err(error.clone());
            }
        }
        Ok(Submission::Ready(vec![(
            "set_soundscape",
            json!({"soundscape":next}),
        )]))
    }
}
