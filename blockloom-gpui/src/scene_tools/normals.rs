//! Keep the lit thumbnail in memory. Bake only writes a new project asset.
use super::{Action, Editor, Form, model::Sheet};
use crate::{assets::thumbnails, frame};
use base64::{Engine, engine::general_purpose::STANDARD};
use blockloom_app::Backend;
use blockloom_core::{normalmap, pipeline};
use gpui::{prelude::*, *};
use image::{Frame, RgbaImage};
use serde_json::{Value, json};
use std::{
    cell::Cell,
    fs::File,
    io::{BufWriter, ErrorKind, Write},
    path::Path,
    rc::Rc,
    sync::Arc,
};

pub(super) const TITLE: &str = "Normal map";
const EDGE: u32 = 160;
pub(super) const BAKE: &str = "_gpui_bake_normal";

fn generate(root: &Path, path: &str, strength: f32) -> Result<RgbaImage, String> {
    if !(0.0..=normalmap::MAX_STRENGTH).contains(&strength) {
        return Err("Choose a strength between 0 and 32.".into());
    }
    let image = thumbnails::decode_source(&thumbnails::source(root, path)?)?;
    let heights = normalmap::Heights::from_image(&image);
    drop(image);
    RgbaImage::from_raw(
        heights.width,
        heights.height,
        normalmap::bake(&heights, strength),
    )
    .ok_or_else(|| "Could not prepare the normal map. Try a smaller image.".into())
}

fn thumbnail(image: RgbaImage) -> RgbaImage {
    image::DynamicImage::ImageRgba8(image)
        .thumbnail(EDGE, EDGE)
        .into_rgba8()
}

fn bake_file(root: &Path, source: &str, strength: f32) -> Result<(String, RgbaImage), String> {
    let normals = generate(root, source, strength)?;
    let first = normalmap::output_name(source);
    let stem = first.trim_end_matches(".png");
    for n in 1..=10000 {
        let path = if n == 1 {
            first.clone()
        } else {
            format!("{stem}_{n}.png")
        };
        let target = root.join(&path);
        let file = match File::create_new(&target) {
            Ok(f) => f,
            Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("Could not create {path}: {e}")),
        };
        let mut output = BufWriter::new(file);
        if let Err(e) = normals
            .write_to(&mut output, image::ImageFormat::Png)
            .and_then(|_| Ok(output.flush()?))
        {
            drop(output);
            let _ = std::fs::remove_file(target);
            return Err(format!("Could not save {path}: {e}"));
        }
        drop(output);
        let _ = pipeline::note_imported(root, &path, "baked normal map");
        return Ok((path, thumbnail(normals)));
    }
    Err("No available filename. Rename the height image and try again.".into())
}

pub(super) fn dispatch(backend: &Backend, args: Value) -> Result<Value, String> {
    let state = backend.dispatch("get_state", json!({}))?;
    if state["running"] == true
        || state["paused"] == true
        || state["project_path"] != args["project"]
        || state["selected_actor"] != args["actor"]
        || state["project"]["active_scene"] != args["scene"]
    {
        return Err("Stop playback and reopen Material for the selected actor.".into());
    }
    let root = state["project_path"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or("Reopen your project.")?;
    let (path, preview) = bake_file(
        Path::new(root),
        args["source"].as_str().unwrap_or_default(),
        args["strength"].as_f64().unwrap_or(-1.) as f32,
    )?;
    // Pass the small preview back with the command reply, without reopening a large PNG.
    Ok(json!({
        "path": path, "width":preview.width(), "height":preview.height(),
        "pixels":STANDARD.encode(preview.as_raw())
    }))
}

pub(super) fn unpack(reply: &Value) -> Option<RgbaImage> {
    let width = u32::try_from(reply["width"].as_u64()?).ok()?;
    let height = u32::try_from(reply["height"].as_u64()?).ok()?;
    let pixels = STANDARD.decode(reply["pixels"].as_str()?).ok()?;
    RgbaImage::from_raw(width, height, pixels)
}

#[derive(Default)]
pub(super) struct Preview {
    task: Option<Task<()>>,
    normals: Option<Arc<RgbaImage>>,
    light: Option<[f32; 2]>,
    bounds: Rc<Cell<Bounds<Pixels>>>,
    dragging: bool,
    output: Option<String>,
}

impl Sheet {
    fn bump(&self) -> Result<(String, f32), String> {
        let path = self.draft("/_tool/height_image");
        if path.is_empty() {
            return Err("Choose a height image in this project.".into());
        }
        let strength = self
            .draft("/_tool/bump")
            .parse::<f32>()
            .ok()
            .filter(|n| (0.0..=normalmap::MAX_STRENGTH).contains(n))
            .ok_or("Choose a strength between 0 and 32.")?;
        Ok((path.to_owned(), strength))
    }
}

impl Form {
    pub(super) fn bake(&mut self, editor: &Editor, cx: &mut Context<Self>) {
        if self.busy() || self.sheet.pages[self.page].name != TITLE {
            return;
        }
        let (source, strength) = match self
            .sheet
            .check(&editor.state)
            .and_then(|_| self.sheet.bump())
        {
            Ok(args) => args,
            Err(e) => {
                self.error = e;
                cx.notify();
                return;
            }
        };
        let args = json!({
            "source":source, "strength":strength, "project":self.folder,
            "actor":self.sheet.actor, "scene":self.sheet.scene
        });
        self.send(editor, (BAKE, args), cx);
        self.authoring.baking = self.busy();
    }

    pub(super) fn baked(&mut self, result: Value) {
        let preview = &mut self.authoring.normals;
        preview.output = result["path"].as_str().map(str::to_owned);
        preview.task = None;
        preview.dragging = false;
        preview.normals = unpack(&result).map(Arc::new);
    }

    fn preview_normal(&mut self, cx: &mut Context<Self>) {
        let root = self.folder.clone();
        let preview = &mut self.authoring.normals;
        let params = self.sheet.bump();
        self.error.clear();
        let compute = cx.background_spawn(async move {
            let (path, strength) = params?;
            generate(&root, &path, strength).map(thumbnail)
        });
        preview.normals = None;
        preview.dragging = false;
        preview.task = Some(cx.spawn(async move |form, cx| {
            let result = compute.await;
            let _ = form.update(cx, |this, cx| {
                let preview = &mut this.authoring.normals;
                preview.task = None;
                match result {
                    Ok(image) => preview.normals = Some(Arc::new(image)),
                    Err(e) => this.error = e,
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(super) fn normal_panel(&self, cx: &Context<Self>) -> Div {
        let preview = &self.authoring.normals;
        let kit = &self.kit;
        let mut panel = div().flex().flex_col().gap_2().flex_none();
        let mut bar = div().flex().flex_wrap().items_center().gap_2();
        if preview.task.is_some() {
            bar = bar.child("Preparing preview…");
        } else {
            bar = bar
                .child(
                    frame::button(kit, "Preview", false)
                        .on_click(cx.listener(|this, _, _, cx| this.preview_normal(cx))),
                )
                .child(
                    frame::button(kit, "Bake normal map", false)
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(Action::Bake))),
                );
        }
        panel = panel.child(bar);
        if let Some(normals) = &preview.normals {
            panel = panel.child(preview.image(normals.clone(), cx)).child(
                div()
                    .text_color(kit.c("textDim"))
                    .text_size(px(12.))
                    .child("Drag across the preview to move the light."),
            );
        }
        if let Some(path) = &preview.output {
            panel = panel.child(format!("Saved {path}"));
            if !self.sheet.three_d {
                panel = panel.child("2D lighting does not use normal maps.");
            } else if self.sheet.draft("/material/normal_texture") == path {
                panel = panel.child("Apply the material to keep this map.");
            } else {
                let path = path.clone();
                panel = panel.child(div().flex().child(
                    frame::button(kit, "Use as normal texture", false).on_click(cx.listener(
                        move |this, _, _, cx| {
                            if let Some((page, i)) = this.sheet.location("/material/normal_texture")
                            {
                                this.sheet.drafts[page][i] = path.clone();
                                cx.notify();
                            }
                        },
                    )),
                ));
            }
        }
        panel
    }
}

struct Cached {
    normals: Arc<RgbaImage>,
    light: [f32; 2],
    image: Arc<RenderImage>,
}

impl Preview {
    fn set_light(&mut self, p: Point<Pixels>, cx: &mut Context<Form>) {
        let area = self.bounds.get();
        if area.size.width <= px(0.) || area.size.height <= px(0.) {
            return;
        }
        let offset = p - area.origin;
        self.light = Some([
            (offset.x / area.size.width).clamp(0., 1.),
            (offset.y / area.size.height).clamp(0., 1.),
        ]);
        cx.notify();
    }
    fn image(&self, normals: Arc<RgbaImage>, cx: &Context<Form>) -> Stateful<Div> {
        let light = self.light.unwrap_or([0.2, 0.2]);
        let width = normals.width() as f32;
        let height = normals.height() as f32;
        let bounds = self.bounds.clone();
        let release = |this: &mut Form, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Form>| {
            this.authoring.normals.dragging = false
        };
        div()
            .id("normal-preview")
            .relative()
            .flex_none()
            .w(px(width))
            .h(px(height))
            .cursor(CursorStyle::Crosshair)
            .child(
                canvas(
                    move |area, window, cx| {
                        bounds.set(area);
                        let cache = window.use_state::<Option<Cached>>(cx, |_, cx| {
                            cx.on_release(|item, cx| {
                                if let Some(old) = item.take() {
                                    cx.drop_image(old.image, None);
                                }
                            })
                            .detach();
                            None
                        });
                        if let Some(old) = cache.read(cx)
                            && old.light == light
                            && Arc::ptr_eq(&old.normals, &normals)
                        {
                            return old.image.clone();
                        }
                        let pixels = normalmap::preview(
                            &normals,
                            normalmap::light_toward(light[0], light[1], 0.6),
                            0.15,
                        );
                        let frame = Frame::new(
                            RgbaImage::from_raw(normals.width(), normals.height(), pixels).unwrap(),
                        );
                        let image = Arc::new(RenderImage::new(vec![frame]));
                        cache.update(cx, |old, cx| {
                            if let Some(old) = old.replace(Cached {
                                normals,
                                light,
                                image: image.clone(),
                            }) {
                                cx.drop_image(old.image, Some(window));
                            }
                        });
                        image
                    },
                    |area, image, window, _| {
                        let _ = window.paint_image(area, area, px(4.).into(), image, 0, false);
                    },
                )
                .size_full(),
            )
            .child(
                div()
                    .absolute()
                    .left(px(width * light[0] - 5.))
                    .top(px(height * light[1] - 5.))
                    .size(px(10.))
                    .rounded_full()
                    .border_1()
                    .border_color(rgb(0))
                    .bg(rgb(0xffd060)),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, e: &MouseDownEvent, _, cx| {
                    this.authoring.normals.dragging = true;
                    this.authoring.normals.set_light(e.position, cx);
                }),
            )
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, cx| {
                if this.authoring.normals.dragging && e.dragging() {
                    this.authoring.normals.set_light(e.position, cx);
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(release))
            .on_mouse_up_out(MouseButton::Left, cx.listener(release))
    }
}

#[cfg(test)]
mod tests {
    use super::{bake_file, generate, normalmap};
    use image::{GrayImage, Luma};
    use std::fs;

    #[test]
    fn preview_matches_bake_and_lighting_tracks_the_pointer_without_overwriting_prior_maps() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let file = root.join("ramp.png");
        GrayImage::from_fn(13, 7, |x, _| Luma([(x * 20) as u8]))
            .save(&file)
            .unwrap();
        let preview = generate(root, "ramp.png", 4.).unwrap();
        let shade = |x| normalmap::preview(&preview, normalmap::light_toward(x, 0.5, 0.6), 0.15);
        assert!(shade(0.)[32] > shade(1.)[32]);
        assert!(!root.join("ramp_n.png").exists());
        let (baked, thumb) = bake_file(root, "ramp.png", 4.).unwrap();
        assert_eq!(thumb.width(), super::EDGE);
        assert_eq!(baked, "ramp_n.png");
        let bytes = fs::read(root.join(&baked)).unwrap();
        assert_eq!(
            image::load_from_memory(&bytes).unwrap().into_rgba8(),
            preview
        );
        let (next, _) = bake_file(root, "ramp.png", 0.).unwrap();
        assert_eq!(next, "ramp_n_2.png");
        assert_eq!(fs::read(root.join(baked)).unwrap(), bytes);
        assert_ne!(fs::read(root.join(next)).unwrap(), bytes);
    }

    #[test]
    fn rejected_input_never_creates_an_asset() {
        let tmp = tempfile::tempdir().unwrap();
        let project = tmp.path().join("project");
        fs::create_dir(&project).unwrap();
        let file = tmp.path().join("height.png");
        GrayImage::new(2, 2).save(&file).unwrap();
        assert!(bake_file(&project, "../height.png", 1.).is_err());
        assert!(!tmp.path().join("height_n.png").exists());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&file, project.join("alias.png")).unwrap();
            assert!(bake_file(&project, "alias.png", 1.).is_err());
            assert!(!project.join("alias_n.png").exists());
        }
        for strength in [-1., f32::NAN, 33.] {
            assert!(bake_file(tmp.path(), "height.png", strength).is_err());
        }
        assert!(!tmp.path().join("height_n.png").exists());
    }
}
