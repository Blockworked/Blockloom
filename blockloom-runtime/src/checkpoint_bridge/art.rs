//! The three moving parts have their own sprites. Everything else is one backdrop.

use crate::engine::ActorId;
use bevy::image::ImageSampler;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};

#[derive(Resource)]
pub(super) struct Installation(pub [Entity; 3]);

#[derive(Component)]
pub(super) struct Ghost(&'static str);

#[derive(Component)]
pub(super) struct Cargo(i64);

pub(super) fn stock(game: Res<super::Game>, mut crates: Query<(&Cargo, &mut Visibility)>) {
    if !game.is_changed() {
        return;
    }
    let stock = game.display().supply.as_ref().map_or(0, |s| s.stock());
    for (item, mut visible) in &mut crates {
        *visible =
            if !game.revoked && game.session.custody().destination().is_none() && item.0 <= stock {
                Visibility::Inherited
            } else {
                Visibility::Hidden
            };
    }
}

pub(super) fn spawn(commands: &mut Commands, supply: bool) {
    let [bridge, cart, player] = ["bridge", "cart", "player"].map(|id| {
        commands
            .spawn((
                ActorId(id.into()),
                Transform::default(),
                Visibility::Inherited,
            ))
            .id()
    });
    commands.insert_resource(Installation([bridge, cart, player]));
    commands.entity(player).insert(super::Control::default());
    let ghosts = ["bridge", "cart", "player"].map(|id| {
        commands
            .spawn((Ghost(id), Transform::default(), Visibility::Hidden))
            .id()
    });
    commands.queue(move |world: &mut World| {
        if !world.contains_resource::<Assets<Image>>() {
            return;
        }
        if supply {
            let mut p = Pixels::new(17, 14);
            p.rect(0, 0, 17, 14, INK);
            p.rect(1, 1, 15, 12, 0xb66e46);
            p.rect(2, 2, 13, 10, 0x824534);
            for i in 0..12 {
                p.rect(2 + i, 10 - i * 3 / 4, 2, 2, 0xe3ad63);
            }
            p.rect(1, 1, 15, 1, 0xffd888);
            p.rect(1, 2, 1, 10, 0xedbb70);
            for x in [2, 14] {
                p.rect(x, 3, 1, 1, INK);
                p.rect(x, 11, 1, 1, INK);
            }
            let texture = world.resource_mut::<Assets<Image>>().add(p.image());
            for (index, (x, y)) in [
                (-450., 0.),
                (-416., 0.),
                (-382., 0.),
                (-433., 28.),
                (-399., 28.),
            ]
            .into_iter()
            .enumerate()
            {
                world.spawn((
                    Cargo(index as i64 + 1),
                    Sprite::from_image(texture.clone()),
                    Transform::from_xyz(x, y, 0.5).with_scale(Vec3::splat(2.)),
                    Visibility::Hidden,
                ));
            }
        }
        for (index, (parent, art, y)) in [
            (None, valley(supply), 0.0),
            (Some(bridge), span(), -1.0),
            (Some(cart), wagon(), 35.0),
            (Some(player), courier(), 43.0),
        ]
        .into_iter()
        .enumerate()
        {
            let texture = world.resource_mut::<Assets<Image>>().add(art.image());
            let mut sprite = world.spawn((
                Sprite::from_image(texture.clone()),
                Transform::from_xyz(0., y, 0.).with_scale(Vec3::splat(2.)),
            ));
            if let Some(parent) = parent {
                sprite.insert(ChildOf(parent));
                world.spawn((
                    Sprite::from_image(texture),
                    Transform::from_xyz(0., y, 0.).with_scale(Vec3::splat(2.)),
                    ChildOf(ghosts[index - 1]),
                ));
            }
        }
    });
}

pub(super) fn pose(room: &super::Room, id: &str) -> (Vec3, Visibility) {
    let (place, z) = match id {
        "bridge" => (0, 1.),
        "cart" => (room.cart, 2.),
        "player" => (room.player, 3.),
        _ => unreachable!(),
    };
    let visible = if id == "bridge" && room.broken {
        Visibility::Hidden
    } else {
        Visibility::Inherited
    };
    (Vec3::new(80. * f32::from(place), -35., z), visible)
}

pub(super) fn ghosts(
    room: Option<&super::Room>,
    query: &mut Query<(&Ghost, &mut Transform, &mut Visibility), Without<ActorId>>,
) {
    for (ghost, mut transform, mut visible) in query.iter_mut() {
        if let Some(room) = room {
            (transform.translation, *visible) = pose(room, ghost.0);
        } else {
            *visible = Visibility::Hidden;
            transform.translation = Vec3::ZERO;
        }
    }
}

struct Pixels {
    w: i32,
    h: i32,
    data: Vec<u8>,
}

impl Pixels {
    fn new(w: i32, h: i32) -> Self {
        Self {
            w,
            h,
            data: vec![0; (w * h * 4) as usize],
        }
    }

    fn image(self) -> Image {
        let size = Extent3d {
            width: self.w as u32,
            height: self.h as u32,
            depth_or_array_layers: 1,
        };
        let mut image = Image::new(
            size,
            TextureDimension::D2,
            self.data,
            TextureFormat::Rgba8UnormSrgb,
            default(),
        );
        image.sampler = ImageSampler::nearest();
        image
    }

    fn rect(&mut self, x: i32, y: i32, w: i32, h: i32, color: u32) {
        let [_, r, g, b] = color.to_be_bytes();
        for v in y.max(0)..(y + h).min(self.h) {
            for u in x.max(0)..(x + w).min(self.w) {
                let i = ((v * self.w + u) * 4) as usize;
                self.data[i..i + 4].copy_from_slice(&[r, g, b, 255]);
            }
        }
    }

    fn disk(&mut self, x: i32, y: i32, radius: i32, color: u32) {
        for row in -radius..=radius {
            let half = ((radius * radius - row * row) as f32).sqrt() as i32;
            self.rect(x - half, y + row, half * 2 + 1, 1, color);
        }
    }

    fn fir(&mut self, x: i32, base: i32, h: i32, dark: u32, light: u32) {
        self.rect(x - 1, base - h, 2, h, dark);
        for row in 0..h * 9 / 10 {
            let breadth = row / 6 + row % (h / 5) / 2;
            self.rect(x - breadth, base - h + row, breadth * 2 + 1, 1, dark);
            self.rect(x + breadth / 3, base - h + row, breadth * 2 / 3, 1, light);
        }
    }
}

fn valley(supply: bool) -> Pixels {
    let mut p = Pixels::new(520, 320);
    for (y, color) in [
        (0, if supply { 0x8178a0 } else { 0x72b9d7 }),
        (73, if supply { 0xbc8492 } else { 0x87cbdf }),
        (89, if supply { 0xf2a482 } else { 0xb0e0df }),
        (105, if supply { 0xffbf8c } else { 0xfadfb8 }),
        (120, if supply { 0xffd08a } else { 0xffcf99 }),
    ] {
        p.rect(0, y, 520, 152 - y, color);
    }
    p.disk(286, 94, 20, 0xffe3ad);
    p.disk(286, 94, 17, 0xfff3cb);
    for (x, y, size) in [
        (23, 84, 8),
        (149, 95, 6),
        (223, 74, 4),
        (315, 104, 6),
        (434, 78, 9),
    ] {
        p.disk(x + size * 3, y, size, 0xfff5da);
        p.disk(x + size * 4, y, size / 2, 0xfff5da);
        p.rect(x, y, size * 7, size / 2, 0xfff5da);
        p.rect(x + size * 2, y + size / 2, size * 4, size / 2 + 1, 0xffe2bd);
    }
    for (x, y) in [(208, 89), (221, 86), (233, 91), (337, 77), (345, 73)] {
        p.rect(x, y, 3, 1, 0x436177);
        p.rect(x + 2, y + 1, 3, 1, 0x436177);
        p.rect(x + 4, y, 2, 1, 0x436177);
    }
    for (x, top) in [
        (38, 81),
        (78, 92),
        (194, 103),
        (411, 79),
        (479, 94),
        (332, 92),
        (131, 69),
    ] {
        for d in 0..110 {
            let edge = top + d * 3 / 4 + d / 11 % 3 - d / 9 % 2;
            for (side, body, snow) in [(-1, 0x7599b1, 0xc5d9e1), (1, 0x96bcc8, 0xfff5da)] {
                let at = x + side * d;
                p.rect(at, edge, 1, 160 - edge, body);
                p.rect(at, edge, 1, top + 13 + d % 6 - edge, snow);
            }
        }
    }
    for (level, shade, sun) in [
        (122, 0x548598, 0x608e9c),
        (135, 0x356c78, 0x467d82),
        (152, 0x285662, 0x316469),
    ] {
        for x in (0..524).step_by(4) {
            let y = level + (x.min(520 - x)) / 9 + (x / 10 + level) % 9;
            p.rect(x, y, 4, 191 - y, shade);
            p.fir(x, y + 3, 13 + (x * 31 + level) % 15, shade, sun);
        }
    }

    banks(&mut p);
    p
}

fn banks(p: &mut Pixels) {
    let mut seed = 6u32;
    let mut jitter = |range: u32| {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        ((seed >> 16) % range) as i32
    };
    for (y, color) in [
        (179, 0xa5dfd8),
        (191, 0x5eb5bc),
        (212, 0x3e94a5),
        (238, 0x327684),
    ] {
        p.rect(0, y, 520, 320 - y, color);
    }
    for _ in 0..104 {
        let x = 180 + jitter(150);
        let y = 183 + jitter(75);
        let glint = if (x - 280i32).abs() < 13 {
            0xffe9b2
        } else {
            0x84d9d2
        };
        p.rect(x, y, 3 + jitter(10), 1, glint);
    }
    for (x, h) in [
        (8, 100),
        (97, 64),
        (123, 82),
        (153, 45),
        (365, 56),
        (391, 81),
        (425, 60),
        (510, 93),
    ] {
        p.fir(x, 174, h, 0x193843, 0x24534f);
    }
    for x in [56, 468] {
        lodge(p, x);
    }
    for side in [-1, 1] {
        for d in 0..190 {
            let x = if side < 0 { d } else { 519 - d };
            let face = [0x433e4d, 0x564b54, 0x624e54, 0x3e3948][(d / 11 % 4) as usize];
            p.rect(x, 178, 1, 142, face);
            p.rect(x, 178, 1, 15 + jitter(4) + d / 8 % 5, 0x8a6453);
            p.rect(x, 170, 1, 8, 0xe8ba74);
            p.rect(x, 168 - jitter(4), 1, 5, 0x8cac58);
            p.rect(x, 178, 1, 4 + jitter(3), 0x657f46);
            if jitter(15) == 1 {
                p.rect(x, 165, 1, 4, 0xcfde67);
                p.rect(x, 163, 2, 2, 0xffd86b);
            }
        }
        for i in 0..33 {
            let x = if side < 0 { i * 5 } else { 519 - i * 5 };
            p.rect(x, 173 + jitter(4), 1 + jitter(3), 1, 0xab7c50);
            p.rect(x, 200 + jitter(55), 2 + jitter(5), 2, 0x302f41);
        }
        for i in 0..7 {
            let x = 260 + side * (72 + jitter(14));
            let y = 249 + jitter(7);
            p.disk(x, y, 5 + jitter(8), 0x273c4a);
            p.disk(x - 1, y - 2, 3 + jitter(4), 0x406372);
            p.rect(x - 6, y + 2, 12, 2, 0x91d6ca);
            p.rect(x - 3, y + 4, 16, 1, 0x6db4b3);
            let vine = 260 + side * (70 + i * 2);
            p.rect(vine, 181, 2, 7 + jitter(18), 0x4a6745);
        }
        let x = 260 + side * 73;
        p.rect(x - 3, 147, 7, 47, INK);
        p.rect(x - 2, 148, 4, 44, 0xae6741);
        p.rect(x - 2, 148, 1, 42, 0xedb862);
        p.rect(x - 3, 151, 7, 3, 0xecd392);
        p.rect(x - 3, 177, 7, 4, INK);
    }
}

const INK: u32 = 0x231f34;

fn lodge(p: &mut Pixels, x: i32) {
    let roof = if x < 260 { 0xa7493b } else { 0x397790 };
    p.rect(x - 25, 120, 50, 48, 0x603c3b);
    for y in (123..167).step_by(5) {
        p.rect(x - 23, y, 46, 4, 0xa55f40);
    }
    p.rect(x + 12, 98, 7, 22, 0x76494a);
    p.rect(x + 11, 96, 9, 3, INK);
    for i in 0..25 {
        let w = i * 5 / 4;
        p.rect(x - w - 2, 100 + i, 2 * w + 5, 4, INK);
        p.rect(x - w, 100 + i, 2 * w + 1, 1, roof);
    }
    if x > 260 {
        p.rect(x - 1, 83, 2, 21, INK);
        for i in 0..8 {
            p.rect(x + 1 + i, 84 + i / 2, 1, 9 - i, 0xf15e36);
        }
    }
    p.rect(x - 5, 109, 10, 10, INK);
    p.rect(x - 3, 111, 6, 6, 0xfbd67c);
    p.rect(x - 7, 142, 14, 26, INK);
    for dx in [-20, 10] {
        p.rect(x + dx, 136, 11, 15, INK);
        p.rect(x + dx + 1, 137, 9, 13, 0xffd783);
        p.rect(x + dx + 5, 137, 1, 13, 0x794435);
        p.rect(x + dx + 1, 142, 9, 1, 0x794435);
    }
}

fn span() -> Pixels {
    let mut p = Pixels::new(148, 72);
    for x in 0..148 {
        let drop = 12 - (x - 74) * (x - 74) / 440;
        p.rect(x, 10 + drop, 1, 3, INK);
        p.rect(x, 10 + drop, 1, 1, 0xfce59d);
        if x % 12 == 0 {
            p.rect(x, 12 + drop, 2, 24 - drop, 0x614333);
        }
        p.rect(x, 29, 1, 11, INK);
        if x % 9 != 0 {
            p.rect(x, 30, 1, 5, 0xd0914e);
            p.rect(x, 30, 1, 1, 0xffd982);
            p.rect(x, 36, 1, 3, 0x9a5439);
        }
    }
    p
}

fn wagon() -> Pixels {
    let mut p = Pixels::new(58, 36);
    for x in [14, 43] {
        p.disk(x, 29, 6, INK);
        p.disk(x, 29, 4, 0xc77d49);
        p.disk(x, 29, 3, 0x46303b);
        p.disk(x, 29, 1, 0xffde8c);
    }
    for (x, y) in [(7, 10), (27, 10), (17, 0)] {
        p.rect(x, y, 21, 13, INK);
        p.rect(x + 1, y + 1, 19, 11, 0xeb9840);
        p.rect(x + 1, y + 1, 19, 2, 0xffdf8d);
        for dx in [4, 14] {
            p.rect(x + dx, y + 1, 2, 11, 0x774338);
        }
    }
    p.rect(2, 18, 53, 9, INK);
    p.rect(4, 20, 49, 5, 0xa44e30);
    p.rect(4, 20, 49, 1, 0xfdb360);
    for x in [7, 27, 48] {
        p.rect(x, 18, 3, 9, INK);
        p.rect(x + 1, 20, 1, 3, 0xdad6cc);
    }
    p
}

fn courier() -> Pixels {
    let mut p = Pixels::new(24, 44);
    for i in (0..6).rev() {
        p.rect(6 + i, i, 12 - 2 * i, 2, INK);
        if i < 4 {
            p.rect(8 + i, i + 2, 8 - 2 * i, 1, 0xfff4bc);
        }
    }
    // Cap, face, scarf, coat and satchel.
    p.rect(4, 12, 15, 13, INK);
    p.rect(9, 16, 10, 7, 0xffce91);
    p.rect(16, 18, 2, 3, INK);
    p.rect(3, 11, 15, 6, INK);
    p.rect(6, 9, 10, 4, INK);
    p.rect(5, 12, 12, 4, 0xe83b35);
    p.rect(7, 10, 8, 3, 0xff6743);
    p.rect(11, 14, 12, 3, INK);
    p.rect(11, 14, 11, 1, 0xff7950);
    p.rect(5, 24, 14, 15, INK);
    p.rect(7, 26, 10, 10, 0x4886c2);
    p.rect(8, 29, 3, 6, 0x85d4fa);
    p.rect(4, 24, 16, 4, 0xf49024);
    p.rect(6, 24, 13, 2, 0xffe169);
    p.rect(0, 25, 6, 3, 0xffc13a);
    p.rect(1, 28, 7, 9, INK);
    p.rect(2, 29, 5, 6, 0xaa5832);
    p.rect(2, 29, 5, 2, 0xeda052);
    p.rect(9, 34, 3, 2, 0xffce91);
    for x in [5, 13] {
        p.rect(x, 38, 6, 6, INK);
        p.rect(x + 4, 41, 4, 3, INK);
        p.rect(x + 1, 38, 3, 2, 0x465284);
    }
    p
}
