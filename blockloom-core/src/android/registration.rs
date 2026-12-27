//! A proof APK for manual Android developer verification. No game files.
use super::*;
use std::fs;
use std::io::{Read, Write};

const ASSET: &str = "adi-registration.properties";

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Request {
    app: String,
    keystore: String,
    alias: String,
    certificate_sha256: String,
    snippet: PathBuf,
    path: PathBuf,
}

fn fingerprint(value: &str) -> Result<String, String> {
    let hash = value.trim().replace(':', "").to_ascii_lowercase();
    if hash.len() != 64 || !hash.bytes().all(|c| c.is_ascii_hexdigit()) {
        return Err(
            "Invalid fingerprint: copy the SHA-256 for the eligible certificate from Play Console"
                .into(),
        );
    }
    Ok(hash)
}

fn read_snippet(path: &Path) -> Result<Vec<u8>, String> {
    let error = "Invalid registration snippet: choose a small UTF-8 text file containing only the Play Console snippet";
    if !path.is_file() {
        return Err(error.into());
    }
    let mut bytes = Vec::new();
    fs::File::open(path)
        .and_then(|f| f.take(65537).read_to_end(&mut bytes))
        .map_err(|_| error)?;
    if bytes.len() > 65536
        || bytes.contains(&0)
        || std::str::from_utf8(&bytes).map_or(true, |v| v.trim().is_empty())
    {
        return Err(error.into());
    }
    Ok(bytes)
}

pub fn build(request: Request) -> Result<PathBuf, String> {
    let dest = request.path;
    if dest
        .extension()
        .is_none_or(|ext| !ext.eq_ignore_ascii_case("apk"))
        || dest.exists()
    {
        return Err("Cannot write proof APK: choose a new .apk file outside the project".into());
    }
    let settings = AndroidSettings {
        application_id: request.app,
        keystore: request.keystore,
        key_alias: request.alias,
        ..Default::default()
    };
    play::check_settings(&settings, ARM64_TRIPLE)?;
    let expected = fingerprint(&request.certificate_sha256)?;
    let snippet = read_snippet(&request.snippet)?;
    let tools = apk_tools()?;
    let signing = resolve_signing(&settings, None, None)?;
    let parent = dest
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut builder = tempfile::Builder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(fs::Permissions::from_mode(0o700));
    }
    let temp = builder
        .prefix(".registration-")
        .tempdir_in(parent)
        .map_err(|e| format!("Cannot stage proof APK ({e}): choose a writable output folder"))?;
    let dir = temp.path();
    let manifest = dir.join("AndroidManifest.xml");
    let assets = dir.join("assets");
    let unsigned = dir.join("unsigned.apk");
    let signed = dir.join("signed.apk");
    let xml = format!(
        r#"<manifest xmlns:android="http://schemas.android.com/apk/res/android" package="{}" android:versionCode="1">
    <uses-sdk android:minSdkVersion="{MIN_SDK}" android:targetSdkVersion="{TARGET_SDK}" />
    <application android:hasCode="false" android:allowBackup="false" />
</manifest>"#,
        settings.application_id.trim()
    );
    fs::write(&manifest, xml)
        .and_then(|_| fs::create_dir(&assets))
        .and_then(|_| fs::write(assets.join(ASSET), snippet))
        .map_err(|e| format!("Cannot stage proof files ({e}): check the output folder"))?;
    run_tool(
        &tools.aapt2,
        &[
            "link".into(),
            "-o".into(),
            unsigned.display().to_string(),
            "-I".into(),
            tools.android_jar.display().to_string(),
            "--manifest".into(),
            manifest.display().to_string(),
            "-A".into(),
            assets.display().to_string(),
        ],
    )?;
    align_and_sign(&unsigned, dir, &tools, &signing, &signed)?;
    let certs = verify_apk(&tools, &signed)?;
    let actual = certs
        .lines()
        .find_map(|line| line.strip_prefix("Signer #1 certificate SHA-256 digest: "));
    if actual.and_then(|s| fingerprint(s).ok()).as_deref() != Some(expected.as_str()) {
        return Err("Signing certificate mismatch: use the private key for the eligible certificate shown by Play Console".into());
    }
    let mut output = tempfile::NamedTempFile::new_in(dir).map_err(|e| e.to_string())?;
    let bytes = fs::read(signed).map_err(|e| e.to_string())?;
    output.write_all(&bytes).map_err(|e| e.to_string())?;
    output
        .persist_noclobber(&dest)
        .map_err(|e| format!("Cannot save proof APK ({e}): choose a new .apk file"))?;
    Ok(dest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn proof_uses_the_exact_snippet_and_checks_the_expected_signer() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join(ASSET);
        assert!(check_asset_path(&file).is_err());
        assert!(read_snippet(&file).is_err());
        for invalid in [vec![0; 5], vec![b' '; 50], vec![b'x'; 65537], vec![0xff]] {
            fs::write(&file, invalid).unwrap();
            assert!(read_snippet(&file).is_err());
        }
        let content = b"sample=value\r\n";
        fs::write(&file, content).unwrap();
        assert_eq!(read_snippet(&file).unwrap(), content);
        assert_eq!(fingerprint(&["AE"; 32].join(":")).unwrap(), "ae".repeat(32));
        assert!(fingerprint(&"0".repeat(63)).is_err());
        assert!(fingerprint(&"z".repeat(64)).is_err());
    }
}
