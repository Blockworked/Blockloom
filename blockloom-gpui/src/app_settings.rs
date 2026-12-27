//! Editor preferences are separate from project settings and build options.
mod reports;
pub(super) use reports::Reports;

use crate::{Editor, dialogs::Content, frame};
use blockloom_core::{android, crash, hub, project};
use blockstitch_gpui::{
    controls::{ControlEvent, Kit, StitchControl},
    popups::StitchDialog,
};
use blockstitch_view::{
    controls::{Control, Field, Switch},
    popups::Dialog,
};
use gpui::{prelude::*, *};
use std::{path::PathBuf, rc::Rc};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) enum Appearance {
    #[default]
    System,
    Light,
    Dark,
}

impl Appearance {
    fn path() -> PathBuf {
        project::data_dir().join("editor-theme")
    }

    pub(super) fn load() -> Self {
        match std::fs::read_to_string(Self::path())
            .unwrap_or_default()
            .trim()
        {
            "light" => Self::Light,
            "dark" => Self::Dark,
            _ => Self::System,
        }
    }

    fn save(self) -> Result<(), String> {
        let text = match self {
            Self::Light => "light",
            Self::Dark => "dark",
            Self::System => "system",
        };
        hub::write_file_atomic(&Self::path(), text)
            .map_err(|e| format!("Could not save the theme. Check folder permissions. {e}"))
    }

    pub(super) fn is_dark(self, system: bool) -> bool {
        match self {
            Self::Light => false,
            Self::Dark => true,
            Self::System => system,
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Page {
    General,
    Android,
}

#[derive(Clone, Copy, PartialEq)]
enum Job {
    Check,
    Install,
    PageImage,
    Bundletool,
    Players,
    Licenses,
    Accept,
}

impl Job {
    fn progress(self) -> &'static str {
        match self {
            Self::Bundletool => "Downloading and verifying Google bundletool…",
            Self::Players => "Installing and verifying Android players…",
            Self::PageImage => "Installing Android 16 with 16 KB pages…",
            Self::Check => "Checking the Android toolchain…",
            Self::Install => {
                "Installing Android packages… The first download can take several minutes."
            }
            Self::Licenses => "Reading Android licenses…",
            Self::Accept => "Accepting licenses and installing packages…",
        }
    }
    fn run(self, archive: Option<&std::path::Path>) -> Result<String, String> {
        match self {
            Self::PageImage => android::install_page_image(),
            Self::Bundletool => {
                android::play::install().map(|path| format!("Installed {}.", path.display()))
            }
            Self::Players => {
                android::players::install(archive).map(|_| "Installed Android players.".to_string())
            }
            Self::Check => Ok(String::new()),
            Self::Licenses => Ok(android::accept_licenses(false)?.text),
            Self::Accept | Self::Install => {
                if self == Self::Accept {
                    android::accept_licenses(true)?;
                }
                let report = android::install_sdk()?;
                let mut text = if report.installed.is_empty() {
                    "No new packages installed.".into()
                } else {
                    format!("Installed {}.", report.installed.join(", "))
                };
                if !report.still_missing.is_empty() {
                    text.push_str(&format!(
                        " Still missing {}.",
                        report.still_missing.join(", ")
                    ));
                }
                Ok(text)
            }
        }
    }
}

type Input = Entity<StitchControl>;

#[derive(Clone, Debug, PartialEq)]
struct Paths([String; 2]);

impl Paths {
    fn load() -> Self {
        let config = android::load();
        Self([config.sdk_path, config.ndk_path].map(|p| {
            p.map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_default()
        }))
    }

    fn resolve(&self, mut config: android::AppConfig) -> Result<android::AppConfig, String> {
        let path = |text: &str| (!text.trim().is_empty()).then(|| PathBuf::from(text.trim()));
        let sdk = path(&self.0[0]);
        let ndk = path(&self.0[1]);
        if let Some(dir) = &sdk
            && dir.exists()
            && !dir.is_dir()
        {
            return Err("Choose a folder for the SDK.".into());
        }
        if let Some(dir) = &ndk
            && !dir.is_dir()
        {
            return Err(
                "Choose an existing NDK folder or leave it blank to use the SDK’s NDK.".into(),
            );
        }
        config.sdk_path = sdk;
        config.ndk_path = ndk;
        Ok(config)
    }
}

pub(super) struct Settings {
    kit: Rc<Kit>,
    page: Page,
    theme: Appearance,
    send: bool,
    send_switch: Input,
    paths: [Input; 2],
    saved: Paths,
    status: Option<android::AndroidStatus>,
    job: Option<Job>,
    license: String,
    result: String,
    error: String,
}

enum Action {
    Cancel,
    Save,
}
impl EventEmitter<Action> for Settings {}

impl Editor {
    pub(super) fn open_app_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.modal.is_some() {
            return;
        }
        let inset = frame::inset(window) * 2.;
        let width = (f64::from(window.viewport_size().width) - inset - 32.).clamp(420., 624.);
        let height = (f64::from(window.viewport_size().height) - inset - 130.).clamp(200., 440.);
        let form = cx.new(|cx| Settings::new(self, width - 44., window, cx));
        let spec = Dialog {
            title: "App settings".into(),
            width,
            content_height: height,
            buttons: vec![],
            show_close: true,
        };
        let dialog =
            cx.new(|cx| StitchDialog::new(self.kit.clone(), spec, form.clone().into(), window, cx));
        let id = dialog.entity_id();
        cx.subscribe_in(
            &form,
            window,
            move |this, src, event: &Action, window, cx| {
                if this.modal.as_ref().is_none_or(|m| m.view.entity_id() != id)
                    || src.read(cx).writing()
                {
                    return;
                }
                if matches!(event, Action::Save) {
                    let saved = src.update(cx, |form, cx| {
                        if let Err(e) = form.save(this.appearance, cx) {
                            form.error = e;
                            cx.notify();
                            return false;
                        }
                        true
                    });
                    if !saved {
                        return;
                    }
                    this.appearance = src.read(cx).theme;
                }
                this.dismiss_dialog(window, cx);
            },
        )
        .detach();
        self.show_dialog(dialog, Content::AppSettings(form), window, cx);
    }
}

impl Settings {
    fn new(editor: &Editor, width: f64, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let kit = editor.kit.clone();
        let send = crash::settings().send;
        let send_switch = cx.new(|cx| {
            let label = "Automatically send crash reports to Blockworked";
            let mut v = StitchControl::new(
                Control::Switch(Switch {
                    name: label.into(),
                    checked: send,
                    enabled: true,
                    ..Default::default()
                }),
                kit.clone(),
                window,
                cx,
            );
            v.size = Some((width, 30.));
            v.set_accessible_name(Some(label.into()), cx);
            v
        });
        cx.subscribe(&send_switch, |this, _, event: &ControlEvent, cx| {
            if let ControlEvent::Toggled(on) = event {
                this.send = *on;
                cx.notify();
            }
        })
        .detach();
        let saved = Paths::load();
        let paths = std::array::from_fn(|i| {
            let label = if i == 0 { "SDK folder" } else { "NDK folder" };
            let input = cx.new(|cx| {
                let mut v = StitchControl::new(
                    Control::Field(Field {
                        placeholder_text: if i == 0 {
                            "Default SDK location"
                        } else {
                            "NDK inside the SDK"
                        }
                        .into(),
                        enabled: true,
                        text: saved.0[i].clone(),
                        ..Default::default()
                    }),
                    kit.clone(),
                    window,
                    cx,
                );
                v.size = Some((width - 198., 32.));
                v.set_accessible_name(Some(label.into()), cx);
                v
            });
            cx.subscribe(&input, |this, _, event: &ControlEvent, cx| {
                if matches!(event, ControlEvent::Edited(_)) {
                    this.error.clear();
                    this.license.clear();
                    this.result.clear();
                    cx.notify();
                }
            })
            .detach();
            input
        });
        Self {
            kit,
            page: Page::General,
            theme: editor.appearance,
            send,
            send_switch,
            paths,
            saved,
            status: None,
            job: None,
            license: String::new(),
            result: String::new(),
            error: String::new(),
        }
    }

    pub(super) fn writing(&self) -> bool {
        matches!(
            self.job,
            Some(Job::Install | Job::Accept | Job::Bundletool | Job::Players | Job::PageImage)
        )
    }

    fn current(&self, cx: &App) -> Paths {
        Paths(std::array::from_fn(|i| {
            self.paths[i]
                .read(cx)
                .text()
                .unwrap_or_default()
                .trim()
                .to_owned()
        }))
    }

    fn save_paths(&mut self, cx: &App) -> Result<(), String> {
        let current = self.current(cx);
        if current != self.saved {
            let config = current.resolve(android::load())?;
            android::save(&config)?;
            self.saved = current;
            self.status = None;
            self.license.clear();
        }
        Ok(())
    }

    fn save(&mut self, old: Appearance, cx: &App) -> Result<(), String> {
        self.save_paths(cx)
            .inspect_err(|_| self.page = Page::Android)?;
        if self.theme != old {
            self.theme.save()?;
        }
        if self.send != crash::settings().send {
            crash::set_settings(&crash::Settings { send: self.send })?;
        }
        Ok(())
    }

    fn browse(&mut self, i: usize, cx: &mut Context<Self>) {
        let prompt = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(
                if i == 0 {
                    "Choose the SDK folder"
                } else {
                    "Choose the NDK folder"
                }
                .into(),
            ),
        });
        cx.spawn(async move |form, cx| {
            let result = prompt
                .await
                .map_err(|e| e.to_string())
                .and_then(|r| r.map_err(|e| e.to_string()));
            let _ = form.update(cx, |this, cx| {
                if this.writing() {
                    return;
                }
                match result {
                    Ok(Some(paths)) => {
                        if let Some(path) = paths.first() {
                            this.paths[i]
                                .update(cx, |v, cx| v.set_text(&path.to_string_lossy(), cx));
                            this.error.clear();
                            this.license.clear();
                            this.result.clear();
                        }
                    }
                    Ok(None) => return,
                    Err(e) => this.error = e,
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn browse_players(&mut self, cx: &mut Context<Self>) {
        let prompt = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Choose the Android players ZIP for this editor version".into()),
        });
        cx.spawn(async move |form, cx| {
            let result = prompt
                .await
                .map_err(|e| e.to_string())
                .and_then(|r| r.map_err(|e| e.to_string()));
            let _ = form.update(cx, |this, cx| match result {
                Ok(Some(mut paths)) if !paths.is_empty() => {
                    this.start_with(Job::Players, paths.pop(), cx)
                }
                Err(error) => {
                    this.error = error;
                    cx.notify();
                }
                _ => {}
            });
        })
        .detach();
    }

    fn start(&mut self, job: Job, cx: &mut Context<Self>) {
        self.start_with(job, None, cx);
    }

    fn start_with(&mut self, job: Job, archive: Option<PathBuf>, cx: &mut Context<Self>) {
        if self.job.is_some() {
            return;
        }
        if job == Job::Check {
            if let Err(e) = self.save_paths(cx) {
                self.error = e;
                cx.notify();
                return;
            }
        } else if self.saved != self.current(cx) || (job == Job::Accept && self.license.is_empty())
        {
            return;
        }
        self.job = Some(job);
        self.error.clear();
        self.result.clear();
        let task = cx.background_spawn(async move {
            let result = job.run(archive.as_deref());
            (result, android::status())
        });
        cx.spawn(async move |form, cx| {
            let (result, status) = task.await;
            let _ = form.update(cx, |this, cx| {
                this.job = None;
                this.status = Some(status);
                match result {
                    Ok(text) if job == Job::Licenses && this.current(cx) == this.saved => {
                        this.license = text
                    }
                    Ok(text) if job != Job::Licenses => {
                        this.license.clear();
                        this.result = text;
                    }
                    Ok(_) => {}
                    Err(e) => this.error = e,
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

#[cfg(test)]
mod tests;
mod view;
