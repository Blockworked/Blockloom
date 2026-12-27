//! The Android CLI no longer prints terms for sdkmanager --licenses.
use super::{AppConfig, PLATFORM, sdk_dir, tool_command};
use std::{
    io::Write,
    path::Path,
    process::{Output, Stdio},
};

const REPOSITORY: &str = "https://dl.google.com/android/repository/repository2-3.xml";

fn terms(xml: &str) -> Option<String> {
    let doc = roxmltree::Document::parse(xml).ok()?;
    doc.root_element()
        .children()
        .find(|node| {
            node.has_tag_name("license") && node.attribute("id") == Some("android-sdk-license")
        })?
        .text()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

pub(super) fn review(config: &AppConfig) -> Result<String, String> {
    let sdk = sdk_dir(config);
    for package in [
        sdk.join("platforms").join(PLATFORM),
        sdk.join("cmdline-tools/latest"),
        sdk.join("platform-tools"),
    ] {
        if let Ok(xml) = std::fs::read_to_string(package.join("package.xml"))
            && let Some(text) = terms(&xml)
        {
            return Ok(text);
        }
    }
    let xml = ureq::get(REPOSITORY)
        .call()
        .and_then(|mut response| {
            response
                .body_mut()
                .with_config()
                .limit(8 * 1024 * 1024)
                .read_to_string()
        })
        .map_err(|e| {
            format!("Cannot read the Android SDK license ({e}): check the connection and retry.")
        })?;
    terms(&xml).ok_or_else(|| {
        "Missing Android SDK license: check the installed SDK or retry later.".into()
    })
}

pub(super) fn require(config: &AppConfig) -> Result<(), String> {
    if !config.licenses_accepted {
        return Err("Android SDK license pending: review it in App settings under Android or run android-accept-licenses.".into());
    }
    Ok(())
}

/// Legacy managers prompt for the requested stable packages. Keep shell input private.
pub(super) fn install(
    manager: &Path,
    sdk: &Path,
    args: &[&str],
    config: &AppConfig,
) -> Result<Output, String> {
    require(config)?;
    let mut child = tool_command(manager)
        .arg(format!("--sdk_root={}", sdk.display()))
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Couldn't run {}: {e}", manager.display()))?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(b"y\n");
    }
    child
        .wait_with_output()
        .map_err(|e| format!("Couldn't finish installing the SDK: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn review_only_the_stable_sdk_agreement() {
        let xml = r#"<repository><license id="android-sdk-preview-license">Other</license>
            <license id="android-sdk-license">Terms &amp; conditions</license></repository>"#;
        assert_eq!(terms(xml).as_deref(), Some("Terms & conditions"));
        assert!(terms("<repository/>").is_none());
        assert!(terms(r#"<r><license id="android-sdk-license"> </license></r>"#).is_none());
    }

    #[test]
    fn no_install_process_is_started_without_an_explicit_choice() {
        let path = Path::new("missing-sdk");
        let err = install(path, path, &["--install"], &AppConfig::default()).unwrap_err();
        assert!(err.contains("license pending"));
    }
}
