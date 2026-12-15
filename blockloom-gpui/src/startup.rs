//! Command-line launch requests shared with the Hub's installed editors.
use serde_json::{Value, json};
use std::{ffi::OsString, path::PathBuf};

#[derive(Debug, PartialEq)]
pub(super) enum Startup {
    Library,
    Open(PathBuf),
    NewForm,
    Create(Value),
}

pub(super) fn parse(args: impl IntoIterator<Item = OsString>) -> Startup {
    let mut args = args.into_iter();
    match args.next() {
        Some(flag) if flag == "--project" => args
            .next()
            .map(|path| Startup::Open(path.into()))
            .unwrap_or(Startup::Library),
        Some(flag) if flag == "--new-project" => {
            let Some(name) = args.next() else {
                return Startup::NewForm;
            };
            let mut request = json!({"name": name.to_string_lossy(), "mode": "TwoD"});
            while let Some(key) = args.next() {
                match key.to_str() {
                    Some("--mode") => {
                        if args
                            .next()
                            .is_some_and(|mode| mode == "3d" || mode == "ThreeD")
                        {
                            request["mode"] = "ThreeD".into();
                        }
                    }
                    Some("--location" | "--sample") => {
                        if let Some(value) = args.next() {
                            let field = if key == "--location" {
                                "location"
                            } else {
                                "sample"
                            };
                            request[field] = value.to_string_lossy().into_owned().into();
                        }
                    }
                    _ => {}
                }
            }
            Startup::Create(request)
        }
        Some(path) if !path.to_string_lossy().starts_with("--") => Startup::Open(path.into()),
        _ => Startup::Library,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn launch(args: &[&str]) -> Startup {
        parse(args.iter().map(OsString::from))
    }

    #[test]
    fn open_accepts_the_hub_flag_and_positional_folder() {
        assert_eq!(launch(&[]), Startup::Library);
        assert_eq!(launch(&["--project"]), Startup::Library);
        assert_eq!(
            launch(&["--project", "My Game"]),
            Startup::Open("My Game".into())
        );
        assert_eq!(launch(&["My Game"]), launch(&["--project", "My Game"]));
    }

    #[test]
    fn bare_new_opens_the_form_and_named_new_creates_the_requested_template() {
        assert_eq!(launch(&["--new-project"]), Startup::NewForm);
        assert_eq!(
            launch(&["--new-project", "New"]),
            Startup::Create(json!({"name":"New","mode":"TwoD"}))
        );
        for mode in ["3d", "ThreeD"] {
            assert_eq!(
                launch(&[
                    "--new-project",
                    "My Game",
                    "--mode",
                    mode,
                    "--location",
                    "/some dir",
                    "--sample",
                    "physics-playground"
                ]),
                Startup::Create(
                    json!({"name":"My Game","mode":"ThreeD","location":"/some dir","sample":"physics-playground"})
                )
            );
        }
    }
}
