//! Keep screen input and decoded frames off the editor command queue.
use base64::{Engine, engine::general_purpose::STANDARD};
use blockloom_app::screen::{self, Input, Phase};
use gpui::{prelude::*, *};
use std::{cell::Cell, io::Cursor, rc::Rc, sync::Arc};

struct Picture {
    pixels: Arc<RenderImage>,
    ratio: f32,
    transport: &'static str,
}

fn decode(frame: screen::Frame) -> anyhow::Result<Picture> {
    let encoded = frame
        .image
        .strip_prefix("data:image/jpeg;base64,")
        .ok_or_else(|| anyhow::anyhow!("Expected a JPEG device frame"))?;
    let bytes = STANDARD.decode(encoded)?;
    let mut reader = image::ImageReader::with_format(Cursor::new(bytes), image::ImageFormat::Jpeg);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(128 * 1024 * 1024);
    reader.limits(limits);
    let mut pixels = reader.decode()?.into_rgba8();
    let ratio = pixels.width() as f32 / pixels.height() as f32;
    for pixel in pixels.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    Ok(Picture {
        pixels: Arc::new(RenderImage::new(vec![image::Frame::new(pixels)])),
        ratio,
        transport: frame.transport,
    })
}

fn fit(area: Bounds<Pixels>, ratio: f32) -> Bounds<Pixels> {
    let width = area.size.width.min(area.size.height * ratio);
    let height = width / ratio;
    Bounds::new(
        point(
            area.origin.x + (area.size.width - width) * 0.5,
            area.origin.y + (area.size.height - height) * 0.5,
        ),
        size(width, height),
    )
}

fn touch(b: Bounds<Pixels>, p: Point<Pixels>, phase: Phase) -> Option<Input> {
    if b.size.width <= px(0.)
        || b.size.height <= px(0.)
        || (phase == Phase::Down && !b.contains(&p))
    {
        return None;
    }
    Some(Input::Touch {
        phase,
        x: ((p.x - b.origin.x) / b.size.width).clamp(0., 1.),
        y: ((p.y - b.origin.y) / b.size.height).clamp(0., 1.),
    })
}

pub(super) struct Mirror {
    session: screen::Session,
    picture: Option<Picture>,
    bounds: Rc<Cell<Bounds<Pixels>>>,
    pressed: Option<Point<Pixels>>,
    error: Option<String>,
}

impl Mirror {
    pub fn new(serial: &str, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (tx, rx) = async_channel::bounded(1);
        let width = (f32::from(window.viewport_size().height) * window.scale_factor() * 0.5625)
            .clamp(240., 1080.) as u32;
        let wanted = serial.to_owned();
        let session = screen::Session::start(
            serial,
            width,
            Arc::new(move |event| {
                let result = match event {
                    screen::Event::Frame(f) if f.serial == wanted => {
                        decode(f).map_err(|e| e.to_string())
                    }
                    screen::Event::Frame(_) => return,
                    screen::Event::Failed(e) => Err(e),
                };
                let _ = tx.force_send(result);
            }),
        );
        cx.spawn_in(window, async move |view, cx| {
            while let Ok(result) = rx.recv().await {
                if view
                    .update_in(cx, |this, window, cx| {
                        this.clear(window);
                        match result {
                            Ok(picture) => {
                                this.picture = Some(picture);
                                this.error = None;
                            }
                            Err(error) => this.error = Some(error),
                        }
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        cx.on_release_in(window, |this, window, _| {
            this.release();
            this.clear(window);
        })
        .detach();
        cx.observe_window_activation(window, |this, window, _| {
            if !window.is_window_active() {
                this.release();
            }
        })
        .detach();
        Self {
            session,
            picture: None,
            bounds: Default::default(),
            pressed: None,
            error: None,
        }
    }

    pub fn key(&self, code: &str) {
        if self.picture.is_some() {
            self.session.send(Input::Key { code: code.into() });
        }
    }

    fn clear(&mut self, window: &mut Window) {
        if let Some(frame) = self.picture.take() {
            let _ = window.drop_image(frame.pixels);
        }
    }

    fn release(&mut self) {
        if let Some(last) = self.pressed.take()
            && let Some(input) = touch(self.bounds.get(), last, Phase::Up)
        {
            self.session.send(input);
        }
    }
}

impl Render for Mirror {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let root = div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_2();
        let Some(frame) = &self.picture else {
            return root.child(
                self.error
                    .clone()
                    .unwrap_or_else(|| "Connecting to screen…".into()),
            );
        };
        let pixels = frame.pixels.clone();
        let ratio = frame.ratio;
        let bounds = self.bounds.clone();
        root.child(
            div()
                .size_full()
                .flex_1()
                .min_h_0()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, e: &MouseDownEvent, _, _| {
                        if let Some(input) = touch(this.bounds.get(), e.position, Phase::Down) {
                            this.pressed = Some(e.position);
                            this.session.send(input);
                        }
                    }),
                )
                .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, _| {
                    if this.pressed.is_some() {
                        if e.pressed_button != Some(MouseButton::Left) {
                            this.release();
                            return;
                        }
                        if let Some(input) = touch(this.bounds.get(), e.position, Phase::Move) {
                            this.pressed = Some(e.position);
                            this.session.send(input);
                        }
                    }
                }))
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|this, e: &MouseUpEvent, _, _| {
                        if this.pressed.is_some() {
                            this.pressed = Some(e.position);
                        }
                        this.release();
                    }),
                )
                .on_mouse_up_out(
                    MouseButton::Left,
                    cx.listener(|this, _, _, _| this.release()),
                )
                .child(
                    canvas(
                        |_, _, _| (),
                        move |area, _, window, _| {
                            let fitted = fit(area, ratio);
                            bounds.set(fitted);
                            let _ = window.paint_image(
                                area,
                                fitted,
                                Default::default(),
                                pixels,
                                0,
                                false,
                            );
                        },
                    )
                    .size_full(),
                ),
        )
        .child(if frame.transport == "grpc" {
            "Live emulator stream"
        } else {
            "Live adb capture"
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Bounds, Engine, Input, Phase, STANDARD, decode, fit, point, px, screen, size, touch,
    };

    #[test]
    fn screen_frames_use_the_jpeg_aspect_and_preserve_transport() {
        let mut jpeg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new(&mut jpeg)
            .encode(&[0; 6], 1, 2, image::ExtendedColorType::Rgb8)
            .unwrap();
        let mut frame = screen::Frame {
            serial: "emulator-5554".into(),
            image: format!("data:image/jpeg;base64,{}", STANDARD.encode(jpeg)),
            width: 1,
            height: 2,
            device_width: 1080,
            device_height: 1920,
            seq: 0,
            transport: "grpc",
        };
        let picture = decode(frame.clone()).unwrap();
        assert_eq!(picture.ratio, 0.5);
        assert_eq!(picture.transport, "grpc");
        frame.image = "data:image/jpeg;base64,AA==".to_owned();
        assert!(decode(frame).is_err());
    }

    #[test]
    fn touches_ignore_bars_and_clamp_drag_release_to_the_screen() {
        let area = Bounds::new(point(px(180.), px(40.)), size(px(600.), px(400.)));
        let screen = fit(area, 0.5);
        assert_eq!(screen.origin, point(px(380.), px(40.)));
        assert_eq!(touch(screen, point(px(200.), px(50.)), Phase::Down), None);
        assert_eq!(
            touch(screen, point(px(480.), px(240.)), Phase::Down),
            Some(Input::Touch {
                phase: Phase::Down,
                x: 0.5,
                y: 0.5
            })
        );
        assert_eq!(
            touch(screen, point(px(720.), px(5.)), Phase::Up),
            Some(Input::Touch {
                phase: Phase::Up,
                x: 1.,
                y: 0.
            })
        );
    }
}
