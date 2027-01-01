//! What a texture map's file name says it is. Names only ever suggest: a word
//! that could mean two things is told as such, and nothing here looks at a
//! pixel.

use super::{Channel, Green, Role};
use serde::Serialize;

/// How much a name settles.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Sure {
    /// The name says nothing of it.
    No,
    /// A letter or a word that could mean something else too.
    Maybe,
    /// A word that means just this.
    Yes,
}

/// What is read out of one file name.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Named {
    /// The name without the word for the map, its size and its format, which
    /// is what the maps of one set share. Empty when nothing is left.
    pub set: String,
    /// The same, written the way the file has it.
    pub title: String,
    pub role: Role,
    pub sure: Sure,
    /// Which way green points, where the name says so.
    pub green: Option<Green>,
    /// The size the name claims, such as 2048 for `2K`.
    pub claims: Option<u32>,
    /// The tile number of a UDIM set.
    pub udim: Option<u32>,
}

/// One word of a name and where it stands in it.
struct Word {
    text: String,
    from: usize,
    to: usize,
}

/// Splits at anything that is no letter or digit, and where a capital starts
/// a new word (`RoughnessMap`, `NormalGL`).
fn words(stem: &str) -> Vec<Word> {
    let chars: Vec<(usize, char)> = stem.char_indices().collect();
    let mut out: Vec<Word> = Vec::new();
    let mut open = false;
    for (n, (at, c)) in chars.iter().enumerate() {
        if !c.is_alphanumeric() {
            open = false;
            continue;
        }
        let before = n.checked_sub(1).map(|n| chars[n].1);
        let after = chars.get(n + 1).map(|c| c.1);
        let hump = c.is_uppercase()
            && before.is_some_and(|b| {
                b.is_lowercase() || (b.is_uppercase() && after.is_some_and(char::is_lowercase))
            });
        let end = at + c.len_utf8();
        match out.last_mut().filter(|_| open && !hump) {
            Some(word) => {
                word.text.extend(c.to_lowercase());
                word.to = end;
            }
            None => out.push(Word {
                text: c.to_lowercase().collect(),
                from: *at,
                to: end,
            }),
        }
        open = true;
    }
    out
}

const PACKED: [(&str, [Role; 4]); 9] = {
    use Role::{AmbientOcclusion as A, Gloss as S, Metallic as M, Roughness as R, Unused as U};
    [
        ("orm", [A, R, M, U]),
        ("arm", [A, R, M, U]),
        ("aorm", [A, R, M, U]),
        ("rma", [R, M, A, U]),
        ("mra", [M, R, A, U]),
        ("rmo", [R, M, A, U]),
        ("mro", [M, R, A, U]),
        // Unity's two: metal in red, and smoothness in alpha.
        ("maskmap", [M, A, U, S]),
        ("metallicsmoothness", [M, U, U, S]),
    ]
};

/// What each channel of a packed map holds, by the word it goes by.
pub fn packed(word: &str) -> Option<[Role; 4]> {
    if ["metallicroughness", "metalroughness", "metalrough"].contains(&word) {
        // glTF's, whose red is left open.
        return Some([Role::Unused, Role::Roughness, Role::Metallic, Role::Unused]);
    }
    if ["occlusionroughnessmetallic", "aoroughnessmetallic"].contains(&word) {
        return packed("orm");
    }
    let found = PACKED.iter().find(|(name, _)| *name == word);
    found.map(|(_, channels)| *channels)
}

/// Words that mean a map, the longest first where one holds another.
const WORDS: [(&str, Role, Sure); 77] = {
    use Role::*;
    use Sure::*;
    [
        ("basecolor", BaseColor, Yes),
        ("basecolour", BaseColor, Yes),
        ("albedo", BaseColor, Yes),
        ("diffuse", BaseColor, Yes),
        ("color", BaseColor, Yes),
        ("colour", BaseColor, Yes),
        ("diff", BaseColor, Yes),
        ("alb", BaseColor, Yes),
        ("col", BaseColor, Yes),
        ("bc", BaseColor, Maybe),
        ("d", BaseColor, Maybe),
        ("c", BaseColor, Maybe),
        ("a", BaseColor, Maybe),
        ("normalopengl", Normal, Yes),
        ("normaldirectx", Normal, Yes),
        ("normalgl", Normal, Yes),
        ("normalogl", Normal, Yes),
        ("normaldx", Normal, Yes),
        ("normals", Normal, Yes),
        ("normal", Normal, Yes),
        ("nrml", Normal, Yes),
        ("nrm", Normal, Yes),
        ("norm", Normal, Yes),
        ("nor", Normal, Yes),
        ("nml", Normal, Yes),
        ("n", Normal, Maybe),
        ("roughness", Roughness, Yes),
        ("rough", Roughness, Yes),
        ("rgh", Roughness, Yes),
        ("r", Roughness, Maybe),
        ("glossiness", Gloss, Yes),
        ("gloss", Gloss, Yes),
        ("smoothness", Gloss, Yes),
        ("gls", Gloss, Maybe),
        ("g", Gloss, Maybe),
        ("metalness", Metallic, Yes),
        ("metallic", Metallic, Yes),
        ("metal", Metallic, Yes),
        ("met", Metallic, Yes),
        ("mtl", Metallic, Maybe),
        ("m", Metallic, Maybe),
        ("ambientocclusion", AmbientOcclusion, Yes),
        ("occlusion", AmbientOcclusion, Yes),
        ("ao", AmbientOcclusion, Yes),
        ("occ", AmbientOcclusion, Yes),
        ("displacement", Height, Yes),
        ("height", Height, Yes),
        ("disp", Height, Yes),
        ("bump", Height, Yes),
        ("depth", Height, Maybe),
        ("h", Height, Maybe),
        ("emissive", Emissive, Yes),
        ("emission", Emissive, Yes),
        ("emit", Emissive, Yes),
        ("opacity", Opacity, Yes),
        ("transparency", Opacity, Yes),
        ("alpha", Opacity, Maybe),
        ("mask", Opacity, Maybe),
        ("specular", Specular, Yes),
        ("spec", Specular, Yes),
        ("reflection", Specular, Maybe),
        ("sheen", Other, Yes),
        ("clearcoat", Other, Yes),
        ("coat", Other, Yes),
        ("fuzz", Other, Yes),
        ("anisotropy", Other, Yes),
        ("anisotropic", Other, Yes),
        ("thickness", Other, Yes),
        ("transmission", Other, Yes),
        ("translucency", Other, Yes),
        ("subsurface", Other, Yes),
        ("sss", Other, Yes),
        ("scattering", Other, Yes),
        ("curvature", Other, Yes),
        ("cavity", Other, Yes),
        ("iridescence", Other, Yes),
        ("preview", Preview, Yes),
    ]
};

/// The map a word, or a few words run together, stands for.
fn meaning(word: &str) -> Option<(Role, Sure)> {
    if packed(word).is_some() {
        return Some((Role::Packed, Sure::Yes));
    }
    let found = WORDS.iter().find(|(name, ..)| *name == word);
    found.map(|(_, role, sure)| (*role, *sure))
}

fn green(word: &str) -> Option<Green> {
    match word {
        "gl" | "ogl" | "opengl" => Some(Green::OpenGl),
        "dx" | "directx" | "d3d" => Some(Green::DirectX),
        _ if word.ends_with("opengl") || word.ends_with("gl") => Some(Green::OpenGl),
        _ if word.ends_with("directx") || word.ends_with("dx") => Some(Green::DirectX),
        _ => None,
    }
}

/// `2k`, `2048` or `2048x2048`, as a number of pixels.
fn size(word: &str) -> Option<u32> {
    if let Some(k) = word.strip_suffix('k') {
        return k
            .parse()
            .ok()
            .filter(|k| (1..=32).contains(k))
            .map(|k: u32| k * 1024);
    }
    let side = word.split_once('x').map_or(word, |(side, _)| side);
    let side: u32 = side.parse().ok()?;
    (side.is_power_of_two() && (256..=32768).contains(&side)).then_some(side)
}

const FORMATS: [&str; 15] = [
    "png", "jpg", "jpeg", "exr", "tif", "tiff", "tga", "webp", "bmp", "8bit", "16bit", "32bit",
    "8b", "16b", "map",
];

/// Reads a file's name. `stem` is the name without its extension.
pub fn read(stem: &str) -> Named {
    let all = words(stem);
    let mut used = vec![false; all.len()];
    let (mut claims, mut udim, mut facing) = (None, None, None);
    for (n, word) in all.iter().enumerate() {
        if n > 0
            && let Some(side) = size(&word.text)
        {
            claims = Some(side);
            used[n] = true;
        } else if n > 0 && FORMATS.contains(&word.text.as_str()) {
            used[n] = true;
        } else if n + 1 == all.len()
            && word.text.len() == 4
            && let Some(tile) = word.text.parse().ok().filter(|t| (1001..=1999).contains(t))
        {
            udim = Some(tile);
            used[n] = true;
        }
    }
    // The last word that means a map is the one: `rusty_metal_diff` is a
    // color, whatever it is the color of. A single letter only counts at the
    // very end.
    let mut found: Option<(usize, usize, Role, Sure)> = None;
    let mut last = all.len();
    while last > 0 && found.is_none() {
        last -= 1;
        if used[last] {
            continue;
        }
        if green(&all[last].text).is_some() && meaning(&all[last].text).is_none() {
            continue;
        }
        for first in last.saturating_sub(2)..=last {
            if used[first..=last].contains(&true) {
                continue;
            }
            let run: String = all[first..=last].iter().map(|w| w.text.as_str()).collect();
            if let Some((role, sure)) = meaning(&run) {
                let ends = (last + 1..all.len()).all(|n| used[n] || green(&all[n].text).is_some());
                if sure == Sure::Maybe && !ends {
                    continue;
                }
                found = Some((first, last, role, sure));
                break;
            }
        }
    }
    let (role, mut sure) = match found {
        Some((first, last, role, sure)) => {
            used[first..=last].fill(true);
            if role == Role::Normal {
                facing = all[first..=last].iter().rev().find_map(|w| green(&w.text));
                for n in last + 1..all.len() {
                    if let Some(said) = green(&all[n].text) {
                        facing = Some(said);
                        used[n] = true;
                    }
                }
            }
            (role, sure)
        }
        None => (Role::Unknown, Sure::No),
    };
    let left: Vec<&Word> = all
        .iter()
        .zip(&used)
        .filter(|(_, u)| !**u)
        .map(|(w, _)| w)
        .collect();
    // `Metal_2K.png` is more likely a picture of metal than a metal mask.
    if left.is_empty() && all.len() > 1 && sure == Sure::Yes && role != Role::Packed {
        sure = Sure::Maybe;
    }
    let set: Vec<&str> = left.iter().map(|w| w.text.as_str()).collect();
    let title = match (left.first(), left.last()) {
        (Some(a), Some(b)) => stem[a.from..b.to].to_string(),
        _ => String::new(),
    };
    Named {
        set: set.join(" "),
        title,
        role,
        sure,
        green: facing,
        claims,
        udim,
    }
}

/// The channels of a packed map, going by the last word that names an order.
pub fn packing(stem: &str) -> Option<[Role; 4]> {
    let all = words(stem);
    (0..all.len()).rev().find_map(|last| {
        (last.saturating_sub(2)..=last).find_map(|first| {
            let run: String = all[first..=last].iter().map(|w| w.text.as_str()).collect();
            packed(&run)
        })
    })
}

/// The channel a role sits in.
pub fn channel_of(order: &[Role; 4], role: Role) -> Option<Channel> {
    let at = order.iter().position(|r| *r == role)?;
    Some([Channel::R, Channel::G, Channel::B, Channel::A][at])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(stem: &str) -> (Role, Sure, String) {
        let n = read(stem);
        (n.role, n.sure, n.set)
    }

    #[test]
    fn names_from_the_usual_places_are_read() {
        let yes = |stem: &str, role, set: &str| {
            assert_eq!(said(stem), (role, Sure::Yes, set.to_string()), "{stem}");
        };
        yes("rusty_metal_02_diff_1k", Role::BaseColor, "rusty metal 02");
        yes("rusty_metal_02_nor_gl_1k", Role::Normal, "rusty metal 02");
        yes("rusty_metal_02_arm_1k", Role::Packed, "rusty metal 02");
        yes("rusty_metal_02_disp_1k", Role::Height, "rusty metal 02");
        yes(
            "technicalFabricSmall_sheen_256",
            Role::Other,
            "technical fabric small",
        );
        yes("Bricks097_2K-JPG_Color", Role::BaseColor, "bricks097");
        yes("Bricks097_2K-JPG_NormalDX", Role::Normal, "bricks097");
        yes(
            "Bricks097_2K-JPG_AmbientOcclusion",
            Role::AmbientOcclusion,
            "bricks097",
        );
        yes("Metal032_2K-PNG_Metalness", Role::Metallic, "metal032");
        yes("Wall BaseColor", Role::BaseColor, "wall");
        yes("wall-base-color", Role::BaseColor, "wall");
        yes("T_Crate_ORM", Role::Packed, "t crate");
        yes("Crate_MetallicSmoothness", Role::Packed, "crate");
        yes("Crate_Glossiness", Role::Gloss, "crate");
    }

    #[test]
    fn green_is_read_only_where_the_name_says_it() {
        assert_eq!(read("a_nor_gl_1k").green, Some(Green::OpenGl));
        assert_eq!(read("Bricks097_2K_NormalDX").green, Some(Green::DirectX));
        assert_eq!(read("a_normal_directx").green, Some(Green::DirectX));
        assert_eq!(read("a_normal").green, None);
        assert_eq!(read("jungle_normal").green, None);
    }

    #[test]
    fn a_letter_is_only_a_maybe() {
        assert_eq!(
            said("T_Crate_N"),
            (Role::Normal, Sure::Maybe, "t crate".into())
        );
        assert_eq!(said("crate_m_side").0, Role::Unknown);
        assert_eq!(said("crate_mask").1, Sure::Maybe);
        // A picture of metal and nothing else.
        assert_eq!(said("Metal_2K").1, Sure::Maybe);
        assert_eq!(said("crate"), (Role::Unknown, Sure::No, "crate".into()));
    }

    #[test]
    fn packed_orders_are_told_apart() {
        use Role::*;
        assert_eq!(
            packing("crate_ORM").unwrap()[..3],
            [AmbientOcclusion, Roughness, Metallic]
        );
        assert_eq!(
            packing("crate_RMA").unwrap()[..3],
            [Roughness, Metallic, AmbientOcclusion]
        );
        assert_eq!(
            packing("crate_MaskMap").unwrap(),
            [Metallic, AmbientOcclusion, Unused, Gloss]
        );
        assert_eq!(packing("crate_metallicRoughness").unwrap()[1], Roughness);
        assert_eq!(packing("crate_roughness"), None);
        assert_eq!(
            channel_of(&packing("x_rma").unwrap(), AmbientOcclusion),
            Some(Channel::B)
        );
    }

    #[test]
    fn sizes_and_tiles_are_kept_apart_from_the_name() {
        assert_eq!(read("a_2048x2048_color").claims, Some(2048));
        assert_eq!(read("a_4k_color").claims, Some(4096));
        assert_eq!(read("wood_color_1002").udim, Some(1002));
        assert_eq!(read("brick_1907_color").set, "brick 1907");
    }
}
