//! CPU equivalent of the graph shader's surface_uv and base_color on a flat tile.
use super::Form;
use crate::assets::thumbnails::read_image;
use blockloom_core::{
    material::{SurfaceMaterial, TextureSampler, hex_to_linear},
    scene::Visual,
};
use gpui::{AppContext, Context, Task};
use std::{path::Path, sync::Arc};

type Color = [f32; 4];

struct Texture {
    width: usize,
    height: usize,
    pixels: Vec<Color>,
}

impl Texture {
    fn load(root: &Path, path: &str) -> Result<Self, &'static str> {
        // Reuse the asset panel's path checks, decoder limits and small thumbnail.
        let image = read_image(root, path)?.pixels;
        let size = image.size(0);
        let linear = std::array::from_fn::<_, 256, _>(|i| {
            let c = i as f32 / 255.;
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        });
        let pixels = image
            .as_bytes(0)
            .ok_or("Empty texture.")?
            .chunks_exact(4)
            .map(|p| {
                [
                    linear[p[2] as usize],
                    linear[p[1] as usize],
                    linear[p[0] as usize],
                    p[3] as f32 / 255.,
                ]
            })
            .collect();
        Ok(Self {
            width: size.width.into(),
            height: size.height.into(),
            pixels,
        })
    }

    fn sample(&self, uv: [f32; 2], mode: TextureSampler) -> Color {
        // Address the two neighbors independently so repeats filter across seams.
        let axis = |coord: f32, size: usize| {
            let normalized = match mode {
                TextureSampler::Repeat => coord.rem_euclid(1.),
                TextureSampler::Mirror => 1. - (coord.rem_euclid(2.) - 1.).abs(),
                TextureSampler::Clamp => coord.clamp(0., 1.),
            };
            let pos = normalized * size as f32 - 0.5;
            let left = pos.floor() as i32;
            let address = |i: i32| match mode {
                TextureSampler::Repeat => i.rem_euclid(size as i32) as usize,
                _ => i.clamp(0, size as i32 - 1) as usize,
            };
            (address(left), address(left + 1), pos - pos.floor())
        };
        let (x, right, dx) = axis(uv[0], self.width);
        let (y, below, dy) = axis(uv[1], self.height);
        let row = |j: usize, i: usize| {
            let start = j * self.width;
            self.pixels[start + x][i] * (1. - dx) + self.pixels[start + right][i] * dx
        };
        std::array::from_fn(|i| row(y, i) * (1. - dy) + row(below, i) * dy)
    }
}

#[derive(Clone)]
pub(super) struct Surface {
    tint: Color,
    pub(super) rounded: bool,
    projection: Option<f32>,
    scale: [f32; 2],
    offset: [f32; 2],
    rotation: (f32, f32),
    sampler: TextureSampler,
    texture: Option<Arc<Texture>>,
}

impl Default for Surface {
    fn default() -> Self {
        Self::new(None, false, SurfaceMaterial::default()).0
    }
}

// The runtime accepts three, four, six and eight hex digits for a Look.
fn tint(value: &str) -> Color {
    let hex = value.strip_prefix('#').unwrap_or(value);
    if !hex.bytes().all(|c| c.is_ascii_hexdigit()) || !matches!(hex.len(), 3 | 4 | 6 | 8) {
        return [1., 0., 1., 1.];
    }
    let full;
    let hex = if hex.len() <= 4 {
        full = hex.chars().flat_map(|c| [c, c]).collect::<String>();
        full.as_str()
    } else {
        hex
    };
    let mut color = hex_to_linear(hex);
    if hex.len() == 8 {
        color[3] = u8::from_str_radix(&hex[6..], 16).unwrap_or(255) as f32 / 255.;
    }
    color
}

impl Surface {
    pub(super) fn new(
        look: Option<&Visual>,
        three_d: bool,
        mut material: SurfaceMaterial,
    ) -> (Self, String) {
        material.normalize();
        let path = match look {
            Some(Visual::Image { path, .. }) if !three_d => path.clone(),
            _ => material.albedo_texture,
        };
        let projection = (three_d && material.box_projection).then_some(material.texel_density);
        let density = if projection.is_some() {
            1.
        } else {
            material.texel_density
        };
        (
            Self {
                tint: look.and_then(Visual::color).map(tint).unwrap_or([1.; 4]),
                rounded: !three_d && matches!(look, Some(Visual::Circle { .. })),
                projection,
                scale: material.tiling.map(|t| t * density),
                offset: material.offset,
                rotation: material.rotation.to_radians().sin_cos(),
                sampler: material.sampler,
                texture: None,
            },
            path,
        )
    }

    // The shader sees untransformed mesh UVs except on box-projected surfaces.
    pub(super) fn graph_uv(&self, u: f32, v: f32) -> [f32; 2] {
        let density = self.projection.unwrap_or(1.);
        [u * density, v * density]
    }

    pub(super) fn base(&self, u: f32, v: f32) -> Color {
        let Some(texture) = &self.texture else {
            return self.tint;
        };
        let (s, c) = self.rotation;
        let x = u * self.scale[0];
        let y = v * self.scale[1];
        let uv = [
            x * c - y * s + self.offset[0],
            x * s + y * c + self.offset[1],
        ];
        let texel = texture.sample(uv, self.sampler);
        std::array::from_fn(|i| self.tint[i] * texel[i])
    }
}

#[derive(Default)]
pub(in crate::scene_tools) struct Preview {
    pub(super) surface: Arc<Surface>,
    status: Option<&'static str>,
    task: Option<Task<()>>,
}

impl Preview {
    pub(super) fn caption(&self) -> &'static str {
        self.status.unwrap_or(if self.surface.projection.is_some() {
            "Box projection preview shows one flat face."
        } else if self.surface.texture.is_some() {
            "Base samples the actor’s texture and tint."
        } else {
            "Base uses the actor’s tint."
        })
    }
}

impl Form {
    pub(super) fn load_preview(&mut self, cx: &mut Context<Self>) {
        // Switching pages or resetting the graph cancels a stale completion.
        // Edits within the graph reuse the decoded pixels and UV transform.
        self.preview.task = None;
        let material = self
            .sheet
            .data()
            .ok()
            .and_then(|mut data| serde_json::from_value(data["material"].take()).ok());
        let invalid = material.is_none();
        let (surface, path) = Surface::new(
            self.sheet.look.as_ref(),
            self.sheet.three_d,
            material.unwrap_or_default(),
        );
        self.preview.surface = Arc::new(surface);
        self.preview.status = None;
        if invalid {
            self.preview.status = Some("Check the material settings. Preview shows tint only.");
        } else if !path.is_empty() {
            self.preview.status = Some("Loading texture…");
            let root = self.folder.clone();
            let read = cx.background_spawn(async move { Texture::load(&root, &path) });
            self.preview.task = Some(cx.spawn(async move |form, cx| {
                let texture = read.await;
                let _ = form.update(cx, |this, cx| {
                    this.preview.status = match texture {
                        Ok(texture) => {
                            Arc::make_mut(&mut this.preview.surface).texture =
                                Some(Arc::new(texture));
                            None
                        }
                        Err(_) => Some("Texture unavailable. Preview shows tint only."),
                    };
                    cx.notify();
                });
            }));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_look_precedes_albedo_in_2d_only() {
        let look = Visual::Image {
            path: "assets/cat.png".into(),
            size: [8.; 2],
        };
        let material = SurfaceMaterial {
            albedo_texture: "assets/wood.png".into(),
            ..Default::default()
        };
        assert_eq!(
            Surface::new(Some(&look), false, material.clone()).1,
            "assets/cat.png"
        );
        assert_eq!(
            Surface::new(Some(&look), true, material).1,
            "assets/wood.png"
        );
        assert_eq!(tint("#0f08"), [0., 1., 0., 136. / 255.]);
        assert_eq!(tint("invalid"), [1., 0., 1., 1.]);
    }

    #[test]
    fn linear_texture_sampling_wraps_and_preserves_alpha() {
        use TextureSampler::*;
        let dir = tempfile::tempdir().unwrap();
        let mut file = image::RgbaImage::new(2, 1);
        file.put_pixel(0, 0, image::Rgba([255, 0, 0, 255]));
        file.put_pixel(1, 0, image::Rgba([0, 0, 128, 0]));
        file.save(dir.path().join("stripe.png")).unwrap();
        let texture = Texture::load(dir.path(), "stripe.png").unwrap();
        let red = [1., 0., 0., 1.];
        let blue = [0., 0., hex_to_linear("#000080")[2], 0.];
        let mixed = [0.5, 0., blue[2] * 0.5, 0.5];
        assert_eq!(texture.sample([0.5, 0.5], Clamp), mixed);
        assert_eq!(texture.sample([0., 0.5], Repeat), mixed);
        assert_eq!(texture.sample([1.25, 0.5], Repeat), red);
        assert_eq!(texture.sample([1.25, 0.5], Mirror), blue);
        assert_eq!(texture.sample([-0.25, 0.5], Mirror), red);
        assert_eq!(texture.sample([-0.25, 0.5], Repeat), blue);
        assert_eq!(texture.sample([-0.25, 0.5], Clamp), red);
        std::fs::write(dir.path().join("stripe.png"), b"broken").unwrap();
        for file in ["stripe.png", "../outside.png", "missing.png"] {
            assert!(Texture::load(dir.path(), file).is_err());
        }
    }

    #[test]
    fn scale_rotate_translate_and_project_density_once() {
        let look = Visual::Cuboid {
            color: "#804020".into(),
            size: [1.; 3],
        };
        let material = SurfaceMaterial {
            tiling: [2., 1.],
            texel_density: 2.,
            rotation: 90.,
            offset: [1., 0.],
            box_projection: true,
            ..Default::default()
        };
        for three_d in [true, false] {
            let (mut surface, _) = Surface::new(Some(&look), three_d, material.clone());
            surface.texture = Some(Arc::new(Texture {
                width: 2,
                height: 2,
                pixels: vec![[0.; 4], [0.; 4], [1.; 4], [0.; 4]],
            }));
            let [u, v] = surface.graph_uv(0.1875, 0.375);
            assert_eq!(
                [u, v],
                if three_d {
                    [0.375, 0.75]
                } else {
                    [0.1875, 0.375]
                }
            );
            // (0.75,0.75) rotates about the origin then shifts to (0.25,0.75).
            let expected = hex_to_linear("#804020");
            let actual = surface.base(u, v);
            for i in 0..4 {
                assert!((actual[i] - expected[i]).abs() < 1e-5);
            }
        }
    }
}
