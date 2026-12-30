//! Only one CPU preview job per dialog. Edits discard both pixels and diagnostics.
use super::Panel;
use blockloom_core::simulation::{Frame, Graph, Plan, Shape, State};
use gpui::{App, Context, RenderImage};
use image::{Rgba, RgbaImage};
use std::sync::Arc;

pub(super) struct Reference {
    pub plan: Plan,
    pub frame: Frame,
    pub image: Arc<RenderImage>,
}

impl Reference {
    pub fn pick(&self, x: f32, y: f32) -> Option<usize> {
        if !x.is_finite() || !y.is_finite() {
            return None;
        }
        let cell = |position: f32, n: u32| ((position * n as f32) as u32).min(n - 1);
        match self.plan.shape {
            Shape::Grid { width, height } => {
                Some((cell(y, height) * width + cell(x, width)) as usize)
            }
            Shape::Particles { .. } => {
                let x = cell(x, 65536);
                let y = cell(y, 65536);
                self.frame
                    .output
                    .iter()
                    .enumerate()
                    .min_by_key(|&(_, &word)| {
                        let dx = u64::from(x.abs_diff(word & 65535)) * 16;
                        let dy = u64::from(y.abs_diff(word >> 16)) * 9;
                        dx * dx + dy * dy
                    })
                    .map(|(i, _)| i)
            }
        }
    }

    pub fn inspect(&self, index: usize) -> Option<([f32; 2], String)> {
        let &value = self.frame.output.get(index)?;
        let center = |n: u32, size: u32| (n as f32 + 0.5) / size as f32;
        Some(match self.plan.shape {
            Shape::Grid { width, height } => {
                let (x, y) = (index as u32 % width, index as u32 / width);
                (
                    [center(x, width), center(y, height)],
                    format!("Cell ({x}, {y}) = {value}"),
                )
            }
            Shape::Particles { .. } => {
                let (x, y) = (value & 65535, value >> 16);
                (
                    [center(x, 65536), center(y, 65536)],
                    format!("Point {index} at ({x}, {y})"),
                )
            }
        })
    }
}

pub(super) enum Job {
    Check(Graph),
    Advance(Plan, State, usize),
}

impl Job {
    pub fn run(self) -> Result<Reference, String> {
        let (plan, state, count) = match self {
            Job::Check(graph) => {
                let plan = graph.compile()?;
                let initial = plan.initial();
                (plan, initial, 1)
            }
            Job::Advance(plan, state, n) => (plan, state, n),
        };
        let mut frame = plan.reference(&state)?;
        for _ in 1..count {
            frame = plan.reference(&frame.next)?;
        }
        let pixels = pixels(&plan, &frame.output);
        let image = Arc::new(RenderImage::new(vec![image::Frame::new(pixels)]));
        Ok(Reference { plan, frame, image })
    }
}

// Match the player's widescreen projection, converting RGBA to GPUI's BGRA.
fn pixels(plan: &Plan, words: &[u32]) -> RgbaImage {
    const W: u32 = 320;
    const H: u32 = 180;
    match plan.shape {
        Shape::Grid { width, height } => RgbaImage::from_fn(W, H, |x, y| {
            let index = (y * height / H) * width + x * width / W;
            let [r, g, b, a] = plan.color(words[index as usize]);
            Rgba([b, g, r, a])
        }),
        Shape::Particles { .. } => {
            let mut image = RgbaImage::from_pixel(W, H, Rgba([45, 30, 22, 255]));
            for &xy in words {
                let x = (xy & 65535) * W / 65536;
                let y = (xy >> 16) * H / 65536;
                for j in y.saturating_sub(1)..=(y + 1).min(H - 1) {
                    for i in x.saturating_sub(1)..=(x + 1).min(W - 1) {
                        let pixel = image.get_pixel_mut(i, j);
                        if (i, j) == (x, y) {
                            *pixel = Rgba([128, 234, 255, 255]);
                        } else if pixel[2] < 128 {
                            *pixel = Rgba([70, 114, 128, 255]);
                        }
                    }
                }
            }
            image
        }
    }
}

impl Panel {
    pub(super) fn release(&mut self, cx: &mut App) {
        if let Some(old) = self.preview.take() {
            cx.drop_image(old.image, None);
        }
    }

    pub(super) fn check(&mut self, cx: &mut Context<Self>) {
        self.release(cx);
        self.sample = None;
        self.issue = None;
        self.source = false;
        let board = self.board.read(cx);
        if let Some(problem) = board.canvas.view.problems.first() {
            self.issue = Some(problem.text.clone());
        } else if !self.checking {
            let job = Job::Check(board.doc.graph.clone());
            self.launch(job, cx);
        }
        cx.notify();
    }

    pub(super) fn step(&mut self, count: usize, cx: &mut Context<Self>) {
        let Some(reference) = &self.preview else {
            return;
        };
        if self.checking {
            return;
        }
        let state = if count == 0 {
            reference.plan.initial()
        } else {
            reference.frame.next.clone()
        };
        let job = Job::Advance(reference.plan.clone(), state, count);
        self.launch(job, cx);
    }

    fn launch(&mut self, job: Job, cx: &mut Context<Self>) {
        self.checking = true;
        let revision = self.board.read(cx).doc.revision;
        let task = cx.background_executor().spawn(async move { job.run() });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.checking = false;
                if this.board.read(cx).doc.revision != revision {
                    this.check(cx);
                    return;
                }
                this.release(cx);
                match result {
                    Ok(preview) => this.preview = Some(preview),
                    Err(error) => this.issue = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}
