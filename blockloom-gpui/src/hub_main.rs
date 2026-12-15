#![cfg_attr(
    all(target_os = "windows", not(debug_assertions)),
    windows_subsystem = "windows"
)]

//! The project and installation manager has its own process and no editor backend.
mod hub;

use blockloom_gpui::frame;
use blockstitch_gpui::{FONT_FAMILY, controls::Kit, load_fonts};
use gpui::{prelude::*, *};
use std::{cell::Cell, rc::Rc};

struct Launcher {
    kit: Rc<Kit>,
    hub: hub::Hub,
    focus: FocusHandle,
    moving: Rc<Cell<bool>>,
}

fn dark(window: &Window) -> bool {
    matches!(
        window.appearance(),
        WindowAppearance::Dark | WindowAppearance::VibrantDark
    )
}

impl Launcher {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let mut app = Self {
            kit: frame::kit(cx, dark(window)),
            hub: Default::default(),
            focus,
            moving: Default::default(),
        };
        app.load_projects(cx);
        cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                this.refresh_projects(cx);
            }
        })
        .detach();
        cx.spawn_in(window, async move |launcher, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(3))
                    .await;
                if launcher
                    .update_in(cx, |this, window, cx| {
                        if window.is_window_active() {
                            this.refresh_projects(cx);
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        app
    }
}

impl Render for Launcher {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.kit.dark != dark(window) {
            self.kit = frame::kit(cx, dark(window));
        }
        let content = div()
            .size_full()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::hub_key))
            .font_family(FONT_FAMILY)
            .text_color(self.kit.c("text"))
            .child(self.hub_view(window, cx));
        frame::frame(content.into_any_element(), &self.kit, window)
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    if args.next().as_deref() == Some("--hubctl") {
        std::process::exit(blockloom_hub_state::cli::run(&args.collect::<Vec<_>>()));
    }
    Application::with_platform(gpui_platform::current_platform(false)).run(|cx| {
        load_fonts(cx).expect("Load Blockstitch fonts");
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit()
            }
        })
        .detach();
        cx.open_window(
            frame::options("Blockloom Hub", "blockloom-hub", cx),
            |window, cx| cx.new(|cx| Launcher::new(window, cx)),
        )
        .detach_and_log_err(cx);
        cx.activate(true);
    });
}
