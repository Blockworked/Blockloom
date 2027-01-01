//! What stands in the way of a set, what has to be asked, and what will and
//! won't be seen of it.

use super::look::{Facts, TELLING};
use super::names::{self, Sure};
use super::{Channel, Green, Mapping, Pick, Role, Set, Slot, file_name, make, stem};
use serde::Serialize;
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    /// Nothing can be made before this is put right.
    Stop,
    /// It can be made once its author said yes to this.
    Ask,
    /// Worth knowing.
    Note,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Issue {
    pub level: Level,
    /// What to answer an `Ask` by, in `confirmed`.
    pub id: String,
    /// The map it is about, if it is about one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub role: Option<Role>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    pub text: String,
}

/// What is known of each source: its facts, or why it can't be read.
pub type Known = BTreeMap<String, Result<Facts, String>>;

struct Report<'a> {
    set: &'a Set,
    out: Vec<Issue>,
}

impl Report<'_> {
    fn say(
        &mut self,
        level: Level,
        id: String,
        role: Option<Role>,
        source: Option<&str>,
        text: String,
    ) {
        if level == Level::Ask && self.set.confirmed.contains(&id) {
            return;
        }
        self.out.push(Issue {
            level,
            id,
            role,
            source: source.map(String::from),
            text,
        });
    }
}

/// The picks that end up as one channel, and what they are of.
fn scalars(set: &Set) -> Vec<(Role, &Pick)> {
    [
        (Role::Roughness, &set.roughness),
        (Role::Metallic, &set.metallic),
        (Role::AmbientOcclusion, &set.occlusion),
    ]
    .into_iter()
    .filter_map(|(role, pick)| Some((role, pick.as_ref()?)))
    .collect()
}

/// The role one channel of a file has by its name.
fn named(source: &str, channel: Channel) -> (Role, Sure) {
    let said = names::read(stem(source));
    match names::packing(stem(source)).filter(|_| said.role == Role::Packed) {
        Some(order) => (order[channel.index()], said.sure),
        None => (said.role, said.sure),
    }
}

fn same(a: Role, b: Role) -> bool {
    a == b || (a == Role::Gloss && b == Role::Roughness)
}

/// Goes over a set. The answer starts with what matters most.
pub fn check(set: &Set, known: &Known) -> Vec<Issue> {
    let mut r = Report { set, out: vec![] };
    if set.name.trim().is_empty() {
        r.say(
            Level::Stop,
            "name".into(),
            None,
            None,
            "Give the material a name".into(),
        );
    }
    if set.slots().is_empty() {
        let text =
            "Say what at least one map is: a color, normal, roughness, metal or occlusion map";
        r.say(Level::Stop, "empty".into(), None, None, text.into());
    }
    if set
        .coverage
        .iter()
        .any(|m| !m.is_finite() || !(0.001..=1000.0).contains(m))
    {
        let text = "The picture's size in the world has to be between 0.001 and 1000 metres";
        r.say(Level::Stop, "coverage".into(), None, None, text.into());
    }
    if !(16..=16384).contains(&set.max_size) {
        let text = "The biggest size has to be between 16 and 16384 pixels";
        r.say(Level::Stop, "max_size".into(), None, None, text.into());
    }
    let drawn: Vec<(Role, &str, Channel)> = set
        .base_color
        .iter()
        .map(|p| (Role::BaseColor, p.source.as_str(), Channel::R))
        .chain(
            set.normal
                .iter()
                .map(|p| (Role::Normal, p.source.as_str(), Channel::R)),
        )
        .chain(
            scalars(set)
                .into_iter()
                .map(|(role, p)| (role, p.source.as_str(), p.channel)),
        )
        .collect();
    for (role, source, channel) in &drawn {
        read(&mut r, *role, source, *channel, known);
    }
    twice(&mut r, &drawn);
    normal(&mut r, known);
    shapes(&mut r, known);
    for kept in &set.kept {
        if let Some(Err(why)) = known.get(&kept.source) {
            let text = format!("{why}. It is kept beside the project and not drawn");
            r.say(
                Level::Note,
                format!("unread:{}", file_name(&kept.source)),
                Some(kept.role),
                Some(&kept.source),
                text,
            );
            continue;
        }
        let file = file_name(&kept.source);
        let said = names::read(stem(&kept.source));
        let guess = match (kept.role, said.sure) {
            (Role::Unknown, _) => format!("Nothing in the name {file} says what it holds."),
            (role, Sure::Maybe) if role == said.role => format!(
                "{file} may hold {}, or something else that can be drawn.",
                role.label().to_lowercase()
            ),
            _ => continue,
        };
        r.say(
            Level::Ask,
            format!("kept:{file}"),
            Some(kept.role),
            Some(&kept.source),
            format!("{guess} Leave it out?"),
        );
    }
    r.out.sort_by_key(|i| i.level);
    r.out
}

/// One map against its name and its pixels.
fn read(r: &mut Report, role: Role, source: &str, channel: Channel, known: &Known) {
    let (file, label) = (file_name(source), role.label().to_lowercase());
    let id = |what: &str| format!("{what}:{label}:{file}");
    let mut say = |level, what: &str, text: String| {
        r.say(level, id(what), Some(role), Some(source), text);
    };
    let facts = match known.get(source) {
        Some(Ok(facts)) => facts,
        Some(Err(why)) => return say(Level::Stop, "unread", why.clone()),
        None => {
            return say(
                Level::Stop,
                "missing",
                format!("{file} isn't there any more"),
            );
        }
    };
    let (said, sure) = named(source, channel);
    match sure {
        Sure::Maybe if same(said, role) => {
            say(
                Level::Ask,
                "name",
                format!("{file} is only taken as {label} from a short word in its name. Is it?"),
            );
        }
        Sure::Yes if !same(said, role) && said != Role::Unused => {
            let text = format!(
                "{file} is called {} and used as {label}. Is that right?",
                said.label().to_lowercase()
            );
            say(Level::Ask, "name", text);
        }
        Sure::No => say(
            Level::Ask,
            "name",
            format!("Nothing in the name {file} says it is {label}. Is it?"),
        ),
        _ => {}
    }
    match role {
        Role::BaseColor => {
            if facts.normals > 0.9 {
                say(
                    Level::Ask,
                    "pixels",
                    format!("{file} looks like a normal map, not a color. Use it as the color?"),
                );
            }
            if facts.alpha {
                say(
                    Level::Note,
                    "alpha",
                    format!(
                        "{file} has see-through parts. They are drawn solid, and the file is kept"
                    ),
                );
            }
            if facts.profile {
                say(
                    Level::Note,
                    "profile",
                    format!(
                        "{file} carries a color profile that isn't applied. Save it as sRGB if its colors look off"
                    ),
                );
            }
        }
        Role::Normal => {
            if facts.normals < 0.6 {
                let share = (facts.normals * 100.0).round();
                say(
                    Level::Ask,
                    "pixels",
                    format!(
                        "Only {share} percent of {file} could be normals. Use it as the normal map?"
                    ),
                );
            }
            if facts.flat_blue {
                say(
                    Level::Note,
                    "blue",
                    format!("{file} has only red and green. Blue is worked out from them"),
                );
            }
        }
        _ => {
            if !facts.gray && facts.channels >= 3 && names::packing(stem(source)).is_none() {
                let text = format!(
                    "{file} isn't gray, so it may hold several maps. Use its {} as {label}?",
                    channel.label()
                );
                say(Level::Ask, "channel", text);
            }
            if channel == Channel::A && !matches!(facts.channels, 2 | 4) {
                say(
                    Level::Stop,
                    "alpha",
                    format!("{file} has no alpha channel: pick another for {label}"),
                );
            }
            if let Some(level) = facts.constant(channel) {
                let text = format!(
                    "The {} of {file} is the same everywhere ({:.0} percent)",
                    channel.label(),
                    level * 100.0
                );
                say(Level::Note, "constant", text);
            }
        }
    }
    if facts.bits > 8 {
        say(
            Level::Note,
            "bits",
            format!(
                "{file} has {} bits a channel. 8 are drawn, and the file is kept",
                facts.bits
            ),
        );
    }
    let side = facts.size[0].max(facts.size[1]);
    if side > r.set.max_size {
        let to = make::fitted(facts.size, r.set.max_size);
        let text = format!(
            "{file} is {} by {} and is made {} by {}",
            facts.size[0], facts.size[1], to[0], to[1]
        );
        r.say(
            Level::Note,
            format!("smaller:{label}:{file}"),
            Some(role),
            Some(source),
            text,
        );
    }
}

/// One channel that is asked to be two things.
fn twice(r: &mut Report, drawn: &[(Role, &str, Channel)]) {
    for (n, (role, source, channel)) in drawn.iter().enumerate() {
        for (other, there, same) in &drawn[..n] {
            let whole = [role, other]
                .iter()
                .any(|r| matches!(r, Role::BaseColor | Role::Normal));
            if source == there && (channel == same || whole) {
                let (a, b) = (other.label().to_lowercase(), role.label().to_lowercase());
                let text = format!(
                    "{} is both the {a} and the {b}. Is that right?",
                    file_name(source)
                );
                r.say(
                    Level::Ask,
                    format!("twice:{a}:{b}"),
                    Some(*role),
                    Some(source),
                    text,
                );
            }
        }
    }
}

fn normal(r: &mut Report, known: &Known) {
    let Some(pick) = &r.set.normal else { return };
    let Some(Ok(facts)) = known.get(&pick.source) else {
        return;
    };
    let file = file_name(&pick.source).to_string();
    let source = Some(pick.source.as_str());
    let seen = facts.green();
    let strong = facts.green_up.map_or(0.0, |v| (v.abs() * 100.0).round());
    match (pick.green, seen) {
        (None, Some(seen)) => {
            let text = format!(
                "{file} doesn't say which way its green points. Its slopes fit {} ({strong} percent). Say which it is",
                seen.label()
            );
            r.say(
                Level::Stop,
                "green".into(),
                Some(Role::Normal),
                source,
                text,
            );
        }
        (None, None) => {
            let text = format!(
                "{file} doesn't say which way its green points, and its slopes don't tell. Say whether it is OpenGL or DirectX"
            );
            r.say(
                Level::Stop,
                "green".into(),
                Some(Role::Normal),
                source,
                text,
            );
        }
        (Some(said), Some(seen)) if said != seen => {
            let text = format!(
                "{file} is set to {}, but its slopes fit {} ({strong} percent). Keep {}?",
                said.label(),
                seen.label(),
                said.label()
            );
            r.say(
                Level::Ask,
                format!("green:{}:{file}", said.label()),
                Some(Role::Normal),
                source,
                text,
            );
        }
        (Some(_), None) if facts.green_up.is_some_and(|v| v.abs() < TELLING) => {
            let text = format!(
                "The slopes of {file} don't say which way green points, so look at it under a low light"
            );
            r.say(
                Level::Note,
                "green".into(),
                Some(Role::Normal),
                source,
                text,
            );
        }
        _ => {}
    }
}

/// Sizes that don't go together.
fn shapes(r: &mut Report, known: &Known) {
    let size = |source: &str| known.get(source)?.as_ref().ok().map(|f| f.size);
    let mut all: Vec<(Role, String, [u32; 2])> = Vec::new();
    if let Some(p) = &r.set.base_color {
        all.extend(size(&p.source).map(|s| (Role::BaseColor, p.source.clone(), s)));
    }
    if let Some(p) = &r.set.normal {
        all.extend(size(&p.source).map(|s| (Role::Normal, p.source.clone(), s)));
    }
    for (role, p) in scalars(r.set) {
        all.extend(size(&p.source).map(|s| (role, p.source.clone(), s)));
    }
    let Some((_, first, base)) = all.first().cloned() else {
        return;
    };
    for (role, source, [w, h]) in &all[1..] {
        let off = (f64::from(*w) * f64::from(base[1])) / (f64::from(*h) * f64::from(base[0]));
        if (off - 1.0).abs() > 0.01 {
            let text = format!(
                "{} is {w} by {h} and {} is {} by {}: they aren't the same shape, so one is stretched over the other. Go on?",
                file_name(source),
                file_name(&first),
                base[0],
                base[1]
            );
            r.say(
                Level::Ask,
                format!("shape:{}", file_name(source)),
                Some(*role),
                Some(source),
                text,
            );
        }
    }
    // Only maps that share a texture have to be brought to one size.
    let mut shared: Vec<&(Role, String, [u32; 2])> = all
        .iter()
        .filter(|(role, ..)| !matches!(role, Role::BaseColor | Role::Normal))
        .collect();
    shared.sort_by_key(|(.., s)| std::cmp::Reverse(u64::from(s[0]) * u64::from(s[1])));
    if let Some((_, _, top)) = shared.first() {
        for (role, source, [w, h]) in &shared[1..] {
            if [*w, *h] != *top {
                let text = format!(
                    "{} is {w} by {h} and is brought to {} by {}",
                    file_name(source),
                    top[0],
                    top[1]
                );
                r.say(
                    Level::Note,
                    format!("size:{}", file_name(source)),
                    Some(*role),
                    Some(source),
                    text,
                );
            }
        }
    }
    let [w, h] = base.map(f64::from);
    let [a, b] = r.set.coverage.map(f64::from);
    if r.set.mapping != Mapping::Unwrapped
        && a > 0.0
        && b > 0.0
        && ((w * b) / (h * a) - 1.0).abs() > 0.02
    {
        let text = format!(
            "The picture is {} by {} pixels over {a} by {b} metres, so it is stretched",
            base[0], base[1]
        );
        r.say(Level::Note, "stretched".into(), None, None, text);
    }
}

/// One line of what will be seen, or why it won't.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Drawn {
    pub role: Role,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// Whether it changes the picture.
    pub draws: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub slot: Option<Slot>,
    pub text: String,
}

/// Every map of a set and what comes of it.
pub fn drawn(set: &Set) -> Vec<Drawn> {
    let mut out = Vec::new();
    let mut line = |role: Role, source: Option<&String>, slot: Option<Slot>, text: String| {
        out.push(Drawn {
            role,
            source: source.cloned(),
            draws: slot.is_some(),
            slot,
            text,
        });
    };
    match &set.base_color {
        Some(p) => line(
            Role::BaseColor,
            Some(&p.source),
            Some(Slot::Color),
            "Drawn as sRGB color. The object's own color multiplies it".into(),
        ),
        None => line(
            Role::BaseColor,
            None,
            None,
            "None. The object's own color is drawn".into(),
        ),
    }
    match &set.normal {
        Some(p) => {
            let text = match p.green {
                Some(Green::DirectX) => {
                    "Drawn as relief. Green is turned round once, from DirectX to OpenGL"
                }
                Some(Green::OpenGl) => "Drawn as relief. Green is left as it is",
                None => "Waits for which way green points",
            };
            line(
                Role::Normal,
                Some(&p.source),
                Some(Slot::Normal),
                text.into(),
            );
        }
        None => line(
            Role::Normal,
            None,
            None,
            "None. The surface is smooth".into(),
        ),
    }
    let from = |p: &Pick| match p.invert {
        true => format!("the {} channel, turned round", p.channel.label()),
        false => format!("the {} channel", p.channel.label()),
    };
    match &set.roughness {
        Some(p) => line(
            Role::Roughness,
            Some(&p.source),
            Some(Slot::Surface),
            format!("Drawn from {}. The Roughness dial multiplies it", from(p)),
        ),
        None => line(
            Role::Roughness,
            None,
            None,
            "None. The Roughness dial alone is drawn".into(),
        ),
    }
    match &set.metallic {
        Some(p) => line(
            Role::Metallic,
            Some(&p.source),
            Some(Slot::Surface),
            format!("Drawn from {}. The Metallic dial multiplies it", from(p)),
        ),
        None => line(
            Role::Metallic,
            None,
            None,
            "None. Not metal unless the Metallic dial says so".into(),
        ),
    }
    match &set.occlusion {
        Some(p) => line(
            Role::AmbientOcclusion,
            Some(&p.source),
            Some(Slot::Surface),
            format!(
                "Drawn from {}. It darkens sky and ambient light only, never a lamp or the sun",
                from(p)
            ),
        ),
        None => line(
            Role::AmbientOcclusion,
            None,
            None,
            "None. Hollows are as bright as the rest".into(),
        ),
    }
    for kept in &set.kept {
        let why = match kept.role {
            Role::Height => {
                "Not drawn. It doesn't move the surface: relief comes from the normal map. Kept beside the project"
            }
            Role::Emissive => {
                "Not drawn. A material glows evenly, by its Glow strength. Kept beside the project"
            }
            Role::Opacity => "Not drawn. Materials are solid. Kept beside the project",
            Role::Specular => {
                "Not drawn. Shine comes from roughness and metal here. Kept beside the project"
            }
            Role::Other => "Not drawn. No material here has one of these. Kept beside the project",
            Role::Preview => {
                "A picture of the finished surface, not a map. Kept beside the project"
            }
            Role::Unknown | Role::Unused => {
                "Not drawn. Nobody said what it is. Kept beside the project"
            }
            _ => "Not drawn. Another file is used for this. Kept beside the project",
        };
        line(kept.role, Some(&kept.source), None, why.into());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::super::NormalPick;
    use super::*;

    fn facts(size: [u32; 2]) -> Facts {
        Facts {
            size,
            bits: 8,
            channels: 3,
            gray: true,
            alpha: false,
            low: [0.1, 0.1, 0.1, 1.0],
            high: [0.9, 0.9, 0.9, 1.0],
            mean: [0.5, 0.5, 0.5, 1.0],
            normals: 0.0,
            flat_blue: false,
            green_up: None,
            profile: false,
        }
    }

    fn pick(source: &str) -> Option<Pick> {
        Some(Pick {
            source: source.into(),
            channel: Channel::R,
            invert: false,
        })
    }

    fn levels(issues: &[Issue], level: Level) -> Vec<&str> {
        issues
            .iter()
            .filter(|i| i.level == level)
            .map(|i| i.id.as_str())
            .collect()
    }

    #[test]
    fn what_is_unsure_is_asked_and_what_is_wrong_stops_it() {
        let mut known = Known::new();
        known.insert("/a/wood_color.png".into(), Ok(facts([64, 64])));
        known.insert("/a/wood_r.png".into(), Ok(facts([64, 64])));
        let normals = Facts {
            gray: false,
            normals: 1.0,
            green_up: Some(-0.8),
            ..facts([64, 64])
        };
        known.insert("/a/wood_normal.png".into(), Ok(normals));
        let mut set = Set {
            name: "Wood".into(),
            base_color: pick("/a/wood_color.png"),
            roughness: pick("/a/wood_r.png"),
            normal: Some(NormalPick {
                source: "/a/wood_normal.png".into(),
                green: None,
            }),
            ..Set::default()
        };
        let issues = check(&set, &known);
        assert_eq!(levels(&issues, Level::Stop), ["green"]);
        assert!(
            issues[0].text.contains("DirectX (80 percent)"),
            "{}",
            issues[0].text
        );
        assert_eq!(levels(&issues, Level::Ask), ["name:roughness:wood_r.png"]);
        // Against the slopes, it is asked again under its own name.
        set.normal.as_mut().unwrap().green = Some(Green::OpenGl);
        set.confirmed = vec!["name:roughness:wood_r.png".into()];
        assert_eq!(
            levels(&check(&set, &known), Level::Ask),
            ["green:OpenGL:wood_normal.png"]
        );
        set.normal.as_mut().unwrap().green = Some(Green::DirectX);
        assert!(check(&set, &known).is_empty());
    }

    #[test]
    fn shapes_channels_and_missing_files_are_told() {
        let mut known = Known::new();
        known.insert("a_color.png".into(), Ok(facts([64, 64])));
        known.insert(
            "a_rough.png".into(),
            Ok(Facts {
                gray: false,
                ..facts([64, 32])
            }),
        );
        known.insert(
            "a_metal.png".into(),
            Err("a_metal.png can't be read".into()),
        );
        let set = Set {
            name: "A".into(),
            base_color: pick("a_color.png"),
            roughness: pick("a_rough.png"),
            metallic: pick("a_metal.png"),
            occlusion: pick("a_ao.png"),
            ..Set::default()
        };
        let issues = check(&set, &known);
        assert_eq!(
            levels(&issues, Level::Stop),
            [
                "unread:metallic:a_metal.png",
                "missing:ambient occlusion:a_ao.png"
            ]
        );
        assert_eq!(
            levels(&issues, Level::Ask),
            ["channel:roughness:a_rough.png", "shape:a_rough.png"]
        );
    }

    #[test]
    fn a_map_left_out_on_a_guess_is_asked_about() {
        let kept = |source: &str, role| super::super::Kept {
            source: source.into(),
            role,
        };
        let mut set = Set {
            name: "A".into(),
            base_color: pick("a_color.png"),
            kept: vec![
                kept("a_height.png", Role::Height),
                kept("a_mask.png", Role::Opacity),
                kept("a_old.png", Role::Unknown),
            ],
            ..Set::default()
        };
        let known = ["a_color.png", "a_height.png", "a_mask.png", "a_old.png"]
            .map(|file| (file.to_string(), Ok(facts([64, 64]))))
            .into();
        let asked = ["kept:a_mask.png", "kept:a_old.png"];
        assert_eq!(levels(&check(&set, &known), Level::Ask), asked);
        set.confirmed = asked.map(String::from).into();
        assert!(check(&set, &known).is_empty());
    }

    #[test]
    fn nothing_is_dropped_without_a_word() {
        let set = Set {
            base_color: pick("a_color.png"),
            kept: [Role::Height, Role::Emissive, Role::Opacity, Role::Unknown]
                .map(|role| super::super::Kept {
                    source: format!("{role:?}"),
                    role,
                })
                .into(),
            ..Set::default()
        };
        let lines = drawn(&set);
        assert_eq!(lines.len(), 9);
        assert!(
            lines
                .iter()
                .skip(5)
                .all(|l| !l.draws && l.text.contains("Kept beside"))
        );
        assert!(lines[5].text.contains("doesn't move the surface"));
    }
}
