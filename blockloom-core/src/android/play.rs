//! Google Play base module, upload signing and device delivery checks.
mod assets;
use super::*;
use crate::build_control::step;
use sha2::{Digest, Sha256};
use std::fs;

const VERSION: &str = "1.18.3";
const SHA256: &str = "a099cfa1543f55593bc2ed16a70a7c67fe54b1747bb7301f37fdfd6d91028e29";
const SYMBOLS: &str = "com.android.tools.build.debugsymbols";
const CONFIG: &str = r#"{"optimizations":{"uncompressNativeLibraries":{"enabled":true,"alignment":"PAGE_ALIGNMENT_16K"}}}"#;

fn jar_path() -> PathBuf {
    std::env::var_os("BLOCKLOOM_BUNDLETOOL")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            project::data_dir()
                .join("android-tools")
                .join(format!("bundletool-all-{VERSION}.jar"))
        })
}

pub(super) fn digest(path: &Path) -> Result<String, String> {
    let mut file = fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut hash = Sha256::new();
    std::io::copy(&mut file, &mut hash).map_err(|e| e.to_string())?;
    Ok(format!("{:x}", hash.finalize()))
}

fn verify(path: &Path) -> Result<(), String> {
    if digest(path)? != SHA256 {
        return Err(format!(
            "Unexpected bundletool checksum at {}: install Google's bundletool-all-{VERSION}.jar",
            path.display()
        ));
    }
    Ok(())
}

pub fn status() -> ToolStatus {
    let path = jar_path();
    if !path.is_file() {
        return missing(format!(
            "Install bundletool {VERSION} to export a Google Play bundle."
        ));
    }
    match verify(&path) {
        Ok(()) => ToolStatus {
            ok: true,
            detail: format!("bundletool {VERSION} at {}", path.display()),
        },
        Err(reason) => missing(reason),
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub fn install() -> Result<PathBuf, String> {
    let path = jar_path();
    if path.is_file() && verify(&path).is_ok() {
        return Ok(path);
    }
    if std::env::var_os("BLOCKLOOM_BUNDLETOOL").is_some() {
        return Err(format!(
            "Invalid BLOCKLOOM_BUNDLETOOL: supply bundletool-all-{VERSION}.jar or unset the override"
        ));
    }
    let dir = path
        .parent()
        .ok_or("Missing tools directory: check the Blockloom data directory")?;
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let tmp = dir.join(format!("{}.part", uuid::Uuid::new_v4()));
    let url = format!(
        "https://github.com/google/bundletool/releases/download/{VERSION}/bundletool-all-{VERSION}.jar"
    );
    let result = download(&url, &tmp)
        .and_then(|_| verify(&tmp))
        .and_then(|_| fs::rename(&tmp, &path).map_err(|e| e.to_string()));
    let _ = fs::remove_file(tmp);
    result.map(|_| path)
}

pub fn check_release(settings: &AndroidSettings) -> Result<(), String> {
    let id = settings.application_id.trim();
    if id.is_empty() || id == "com.example" || id.starts_with("com.example.") || id.len() > 150 {
        return Err(
            "Missing or invalid Play application ID: set a permanent ID under your own domain"
                .into(),
        );
    }
    validate_application_id(id)?;
    if !(1..=2_100_000_000).contains(&settings.version_code) {
        return Err("Invalid Play version code: choose a new number from 1 to 2100000000".into());
    }
    if settings
        .version_name_or_default()
        .chars()
        .any(char::is_control)
    {
        return Err("Invalid version name: enter a single line of text".into());
    }
    Ok(())
}

pub fn check_settings(settings: &AndroidSettings, triple: &str) -> Result<(), String> {
    if settings.headset {
        return Err(
            "Standalone VR uses a headset APK: turn off VR headset for Google Play or choose APK"
                .into(),
        );
    }
    if triple != ARM64_TRIPLE {
        return Err("Play bundles require arm64: select Android (arm64)".into());
    }
    check_release(settings)?;
    let key = Path::new(settings.keystore.trim());
    let alias = settings.key_alias.trim();
    if key.as_os_str().is_empty()
        || alias.is_empty()
        || alias.starts_with('-')
        || ["blockloom-debug", "androiddebugkey"]
            .iter()
            .any(|debug| alias.eq_ignore_ascii_case(debug))
        || key == debug_keystore_path()
    {
        return Err(
            "Play needs an upload key: set a release keystore and key alias in Project settings"
                .into(),
        );
    }
    Ok(())
}

pub fn check_tools() -> Result<(), String> {
    let tool = status();
    if !tool.ok {
        return Err(format!(
            "{} Use App settings or android-install-bundletool.",
            tool.detail
        ));
    }
    run_tool(Path::new(&exe("jarsigner")), &["-help".into()])
        .map_err(|e| format!("{e}: install a full JDK {JDK_MAJOR}"))?;
    Ok(())
}

fn bundletool(jar: &Path, args: &[String]) -> Result<String, String> {
    let mut cmd = vec!["-jar".to_string(), jar.display().to_string()];
    cmd.extend_from_slice(args);
    run_tool(Path::new(&exe("java")), &cmd)
}

/// BoringSSL and some engine plugins need the NDK's shared C++ runtime.
pub(crate) fn add_cpp(
    libraries: &mut Vec<(String, PathBuf)>,
    config: &AppConfig,
    multiplayer: bool,
) -> Result<(), String> {
    let prebuilt = ndk_dir(config)
        .join("toolchains/llvm/prebuilt")
        .join(host_tag());
    let reader = prebuilt.join("bin").join(exe("llvm-readelf"));
    let mut needed = std::collections::BTreeSet::new();
    if !reader.is_file() {
        return Ok(());
    }
    for (abi, path) in libraries.iter() {
        if needed.contains(abi) {
            continue;
        }
        let text = run_tool(
            &reader,
            &[
                "-dW".into(),
                "--dyn-syms".into(),
                path.display().to_string(),
            ],
        )?;
        if multiplayer
            && path
                .file_name()
                .is_some_and(|name| name == "libblockloom_runtime.so")
            && !text
                .lines()
                .any(|line| line.split_whitespace().last() == Some("BLOCKLOOM_ANDROID_MULTIPLAYER"))
        {
            return Err(format!(
                "The {abi} player lacks multiplayer: install the matching players or rebuild with the multiplayer feature"
            ));
        }
        if text
            .lines()
            .any(|l| l.contains("(NEEDED)") && l.contains("[libc++_shared.so]"))
        {
            needed.insert(abi.clone());
        }
    }
    for abi in needed {
        let triple = match abi.as_str() {
            "arm64-v8a" => ARM64_TRIPLE,
            "x86_64" => EMULATOR_TRIPLE,
            _ => {
                return Err(format!(
                    "Unknown ABI {abi}: supply an Android arm64 or x64 library"
                ));
            }
        };
        let cpp = prebuilt
            .join("sysroot/usr/lib")
            .join(triple)
            .join("libc++_shared.so");
        if !cpp.is_file() {
            return Err(format!(
                "Missing {}: reinstall the Android NDK",
                cpp.display()
            ));
        }
        libraries.push((abi, cpp));
    }
    Ok(())
}

fn inspect_headers(text: &str, abi: &str) -> Result<(), String> {
    let machine = match abi {
        "arm64-v8a" => "AArch64",
        "x86_64" => "X86-64",
        _ => return Err(format!("Unsupported ABI {abi}: rebuild for arm64")),
    };
    let mut loads = 0;
    let mut arch = false;
    let mut shared = false;
    for line in text.lines().map(str::trim) {
        if line.starts_with("Machine:") {
            arch = line.contains(machine);
        }
        if line.starts_with("Type:") {
            shared = line.contains("DYN");
        }
        if line.split_whitespace().next() == Some("LOAD") {
            let align = line.split_whitespace().last().unwrap_or_default();
            let n = u64::from_str_radix(align.trim_start_matches("0x"), 16).unwrap_or(0);
            if n < 16384 || !n.is_power_of_two() {
                return Err(
                    "ELF segment lacks 16 KB alignment: rebuild with -Wl,-z,max-page-size=16384"
                        .into(),
                );
            }
            loads += 1;
        }
    }
    if !arch || !shared || loads == 0 {
        return Err(format!(
            "Wrong native library: supply a shared object for {abi}"
        ));
    }
    Ok(())
}

fn make_module(proto: &Path, base: &Path) -> Result<(), String> {
    let mut input = zip::ZipArchive::new(fs::File::open(proto).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    let mut out = zip::ZipWriter::new(fs::File::create(base).map_err(|e| e.to_string())?);
    for i in 0..input.len() {
        let file = input.by_index(i).map_err(|e| e.to_string())?;
        if file.name() == "AndroidManifest.xml" {
            out.raw_copy_file_rename(file, "manifest/AndroidManifest.xml")
        } else {
            out.raw_copy_file(file)
        }
        .map_err(|e| e.to_string())?;
    }
    out.finish().map_err(|e| e.to_string())?;
    Ok(())
}

fn sign(signing: &Signing, unsigned: &Path, signed: &Path) -> Result<(), String> {
    let alias = signing
        .alias
        .as_deref()
        .filter(|_| signing.release)
        .ok_or("Debug signing is unavailable for Play: choose an upload key")?;
    let tool = PathBuf::from(exe("jarsigner"));
    for verify in [false, true] {
        let mut command = tool_command(&tool);
        command
            .arg("-keystore")
            .arg(&signing.keystore)
            .args(["-storepass:env", STORE_PASS_ENV])
            .env(STORE_PASS_ENV, &signing.store_pass);
        if verify {
            command.args(["-verify", "-strict"]).arg(signed);
        } else {
            command
                .args(["-keypass:env", KEY_PASS_ENV])
                .env(KEY_PASS_ENV, &signing.key_pass)
                .arg("-signedjar")
                .arg(signed)
                .arg(unsigned);
        }
        command.arg(alias);
        run_command(&tool, &mut command)?;
    }
    Ok(())
}

/// Read the leaf certificate from the verified bundle, even if the keystore has a chain.
fn upload_certificate(binary: &Path) -> Result<String, String> {
    let keytool = keytool()?;
    let text = run_command(
        &keytool,
        tool_command(&keytool)
            .args(["-printcert", "-rfc", "-jarfile"])
            .arg(binary),
    )?;
    let (pem, fingerprint) = parse_certificate(&text)?;
    fs::write(binary.with_file_name("upload-certificate.pem"), pem).map_err(|e| {
        format!("Cannot write the public upload certificate ({e}): check the output folder")
    })?;
    Ok(fingerprint)
}

fn parse_certificate(text: &str) -> Result<(String, String), String> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    const BEGIN: &str = "-----BEGIN CERTIFICATE-----";
    const END: &str = "-----END CERTIFICATE-----";
    let error = "Cannot read the signed AAB certificate: check keytool and the selected upload key";
    let data = text
        .split_once(BEGIN)
        .and_then(|(_, rest)| rest.split_once(END))
        .map(|(data, _)| data.trim().replace("\r\n", "\n"))
        .filter(|data| !data.is_empty())
        .ok_or(error)?;
    let der = STANDARD
        .decode(data.split_whitespace().collect::<String>())
        .map_err(|_| error)?;
    Ok((
        format!("{BEGIN}\n{data}\n{END}\n"),
        format!("{:x}", Sha256::digest(der)),
    ))
}

pub struct ReleaseReport {
    pub bytes: u64,
    pub warnings: Vec<String>,
    min: u64,
    max: u64,
    splits: usize,
    symbols: Vec<String>,
    identifiers: std::collections::BTreeMap<String, String>,
    abis: Vec<String>,
    packs: Vec<assets::Summary>,
}

pub struct Delivery<'a> {
    pub app: &'a str,
    pub asset_packs: bool,
}

/// The release details available to the editor and build scripts.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    pub application_id: String,
    pub version_code: u32,
    pub version_name: String,
    pub target_sdk: u32,
    pub upload_certificate_sha256: String,
    pub verified_splits: usize,
    pub estimated_download_bytes: Download,
    pub permissions: Vec<String>,
    pub abis: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Download {
    pub min: u64,
    pub max: u64,
}

impl ReleaseReport {
    pub fn write(
        &self,
        binary: &Path,
        settings: &AndroidSettings,
        multiplayer: bool,
    ) -> Result<Summary, String> {
        let permissions = if multiplayer {
            vec!["android.permission.INTERNET"]
        } else {
            Vec::new()
        };
        let data = serde_json::json!({
            "applicationId": settings.application_id.trim(),
            "versionCode": settings.version_code,
            "versionName": settings.version_name_or_default(),
            "orientation": settings.orientation,
            "keepScreenOn": settings.keep_screen_on,
            "allowBackup": settings.allow_backup,
            "minSdk": MIN_SDK,
            "targetSdk": TARGET_SDK,
            "abis": self.abis,
            "installTimeAssetPacks": self.packs,
            "permissions": permissions,
            "bundletool": VERSION,
            "bundleBytes": self.bytes,
            "bundleSha256": digest(binary)?,
            "uploadCertificateSha256": upload_certificate(binary)?,
            "estimatedDownloadBytes": {"min":self.min,"max":self.max},
            "verifiedSplits": self.splits,
            "nativePageSize": 16384,
            "nativeDebugSymbols": self.symbols,
            "nativeBuildIds": self.identifiers,
            "nativeDebugSymbolsSha256": if self.symbols.is_empty() {None} else {Some(digest(&binary.with_file_name("native-debug-symbols.zip"))?)},
            "warnings": self.warnings,
        });
        fs::write(
            binary.with_file_name("play-release.json"),
            serde_json::to_vec_pretty(&data).map_err(|e| e.to_string())?,
        )
        .map_err(|e| e.to_string())?;
        serde_json::from_value(data)
            .map_err(|e| format!("Invalid Play report ({e}): rebuild the release"))
    }
}

fn sizes(output: &str) -> Result<(u64, u64), String> {
    let parsed = output.lines().rev().find_map(|line| {
        let (min, max) = line.split_once(',')?;
        Some((
            min.trim().parse::<u64>().ok()?,
            max.trim().parse::<u64>().ok()?,
        ))
    });
    parsed
        .filter(|(min, max)| *min > 0 && min <= max)
        .ok_or_else(|| {
            "Couldn't read the estimated Play download size: check the installed bundletool version"
                .into()
        })
}

fn test_splits(jar: &Path, signed: &Path, tools: &ApkTools, apks: &Path) -> Result<(), String> {
    let debug = ensure_debug_keystore()?;
    bundletool(
        jar,
        &[
            "build-apks".into(),
            format!("--bundle={}", signed.display()),
            format!("--output={}", apks.display()),
            format!("--ks={}", debug.display()),
            "--ks-key-alias=blockloom-debug".into(),
            format!("--ks-pass=pass:{DEBUG_KEYSTORE_PASSWORD}"),
            format!("--key-pass=pass:{DEBUG_KEYSTORE_PASSWORD}"),
            format!("--aapt2={}", tools.aapt2.display()),
        ],
    )?;
    Ok(())
}

pub(super) fn bundle_id(bundle: &Path) -> Result<String, String> {
    let jar = jar_path();
    verify(&jar)?;
    let app = bundletool(
        &jar,
        &[
            "dump".into(),
            "manifest".into(),
            format!("--bundle={}", bundle.display()),
            "--xpath=/manifest/@package".into(),
        ],
    )?;
    validate_application_id(&app)?;
    Ok(app)
}

/// Uses the same split selection as Play for one explicitly selected device.
pub fn test_on_device(bundle: &Path, serial: &str) -> Result<ApkInstall, String> {
    test_bundle(bundle, serial, None)
}

pub(super) fn test_bundle(
    bundle: &Path,
    serial: &str,
    expected: Option<&str>,
) -> Result<ApkInstall, String> {
    let adb = adb_binary()?;
    if serial.is_empty()
        || !devices_with_adb(&adb)?
            .iter()
            .any(|d| d.serial == serial && d.state == "device")
    {
        return Err(
            "Device unavailable: choose an authorized serial from android-device-status".into(),
        );
    }
    let jar = jar_path();
    let tools = apk_tools()?;
    let app = bundle_id(bundle)?;
    if let Some(expected) = expected
        && expected != app
    {
        return Err(format!(
            "Unexpected bundle package: choose the AAB for {expected}"
        ));
    }
    let apks = project::data_dir().join(format!("test-{}.apks", uuid::Uuid::new_v4()));
    fs::create_dir_all(apks.parent().unwrap()).map_err(|e| e.to_string())?;
    let result = test_splits(&jar, bundle, &tools, &apks).and_then(|_| {
        bundletool(
            &jar,
            &[
                "install-apks".into(),
                format!("--apks={}", apks.display()),
                format!("--adb={}", adb.display()),
                format!("--device-id={serial}"),
            ],
        )
    });
    let _ = fs::remove_file(apks);
    result.map_err(|e|format!("{e}: check the device ABI and existing app signature. Local split tests use the Blockloom debug key"))?;
    launch_with_adb(&adb, &app, Some(serial))
}

/// Generate local test splits with the debug identity. The upload key signs only the AAB.
fn delivery(
    jar: &Path,
    signed: &Path,
    work: &Path,
    tools: &ApkTools,
    libraries: &[(String, PathBuf)],
    modules: &assets::Modules,
) -> Result<(u64, u64, usize), String> {
    step("Generating and checking Google Play splits")?;
    let apks = work.join("test.apks");
    test_splits(jar, signed, tools, &apks)?;
    let mut archive = zip::ZipArchive::new(fs::File::open(&apks).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    let apk = work.join("split.apk");
    let mut count = 0;
    let mut needed: std::collections::BTreeSet<_> = libraries
        .iter()
        .map(|(abi, path)| format!("lib/{abi}/{}", path.file_name().unwrap().to_string_lossy()))
        .collect();
    needed.insert(format!("assets/{}", crate::pack::PACK_FILE));
    needed.extend(modules.names().map(String::from));
    for i in 0..archive.len() {
        crate::build_control::check()?;
        let mut entry = archive.by_index(i).map_err(|e| e.to_string())?;
        if !entry.name().ends_with(".apk") {
            continue;
        }
        std::io::copy(
            &mut entry,
            &mut fs::File::create(&apk).map_err(|e| e.to_string())?,
        )
        .map_err(|e| e.to_string())?;
        verify_apk(tools, &apk)?;
        let split = zip::ZipArchive::new(fs::File::open(&apk).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
        for entry in split.file_names() {
            needed.remove(entry);
        }
        count += 1;
    }
    if !needed.is_empty() {
        return Err(format!(
            "Missing {} files in generated splits including {}: check the game's assets and rebuild with the stock Android runtime",
            needed.len(),
            needed.first().unwrap()
        ));
    }
    let (min, max) = sizes(&bundletool(
        jar,
        &[
            "get-size".into(),
            "total".into(),
            format!("--apks={}", apks.display()),
        ],
    )?)?;
    Ok((min, max, count))
}

struct Libraries {
    files: Vec<(String, PathBuf)>,
    symbols: Vec<String>,
    identifiers: std::collections::BTreeMap<String, String>,
    warnings: Vec<String>,
}

/// Check every library and strip copies. The cache retains the original symbols.
fn prepare_libraries(
    contents: &ApkContents,
    work: &Path,
    config: &AppConfig,
    dest: &Path,
) -> Result<Libraries, String> {
    let bin = ndk_dir(config)
        .join("toolchains/llvm/prebuilt")
        .join(host_tag())
        .join("bin");
    let mut files = Vec::new();
    let mut symbols = Vec::new();
    let mut identifiers = std::collections::BTreeMap::new();
    let mut warnings = Vec::new();
    let mut archive = None;
    let mut seen = std::collections::BTreeSet::new();
    for (abi, path) in &contents.native_libs {
        let name = path
            .file_name()
            .and_then(|p| p.to_str())
            .ok_or("Invalid library name: rebuild the native libraries")?;
        if seen.insert(abi) {
            if name != "libblockloom_runtime.so" {
                return Err("Android needs libblockloom_runtime.so: select the Blockloom native player for this target".into());
            }
            let exports = run_tool(
                &bin.join(exe("llvm-nm")),
                &[
                    "--dynamic".into(),
                    "--defined-only".into(),
                    path.display().to_string(),
                ],
            )?;
            if !exports
                .lines()
                .any(|l| l.split_whitespace().last() == Some("ANativeActivity_onCreate"))
            {
                return Err("NativeActivity entry point missing: rebuild the Android player with the Android NDK".into());
            }
        }
        let text = run_tool(
            &bin.join(exe("llvm-readelf")),
            &["-nhlWdS".into(), path.display().to_string()],
        )?;
        inspect_headers(&text, abi).map_err(|e| format!("{}: {e}", path.display()))?;
        let entry = format!("{abi}/{name}");
        if let Some(id) = text
            .lines()
            .find_map(|line| line.trim().strip_prefix("Build ID: "))
        {
            identifiers.insert(entry.clone(), id.trim().to_owned());
        } else {
            warnings.push(format!("{entry} has no build ID. Rebuild with -Wl,--build-id=sha1 for native crash reports."));
        }
        if !text
            .lines()
            .any(|line| line.contains(".symtab") && line.contains("SYMTAB"))
        {
            if name != "libc++_shared.so" {
                warnings.push(format!("{name} has no native symbols. Build without stripping to see function names in Play crash reports."));
            }
            files.push((abi.clone(), path.clone()));
            continue;
        }
        let stripped = work.join(abi).join(name);
        fs::create_dir_all(stripped.parent().unwrap()).map_err(|e| e.to_string())?;
        run_tool(
            &bin.join(exe("llvm-strip")),
            &[
                "--strip-unneeded".into(),
                "-o".into(),
                stripped.display().to_string(),
                path.display().to_string(),
            ],
        )?;
        files.push((abi.clone(), stripped));
        let sym = work.join(format!("{entry}.sym"));
        run_tool(
            &bin.join(exe("llvm-objcopy")),
            &[
                "--only-keep-debug".into(),
                "--strip-debug".into(),
                path.display().to_string(),
                sym.display().to_string(),
            ],
        )?;
        if archive.is_none() {
            let file = fs::File::create(dest.with_file_name("native-debug-symbols.zip"))
                .map_err(|e| e.to_string())?;
            archive = Some(zip::ZipWriter::new(file));
        }
        let writer = archive.as_mut().unwrap();
        writer
            .start_file(&entry, zip::write::SimpleFileOptions::default())
            .map_err(|e| e.to_string())?;
        std::io::copy(
            &mut fs::File::open(&sym).map_err(|e| e.to_string())?,
            writer,
        )
        .map_err(|e| e.to_string())?;
        symbols.push(entry);
    }
    if let Some(writer) = archive {
        writer.finish().map_err(|e| e.to_string())?;
    }
    Ok(Libraries {
        files,
        symbols,
        identifiers,
        warnings,
    })
}

pub fn assemble(
    contents: &ApkContents,
    work: &Path,
    tools: &ApkTools,
    config: &AppConfig,
    signing: &Signing,
    dest: &Path,
    options: Delivery<'_>,
) -> Result<ReleaseReport, String> {
    let jar = jar_path();
    verify(&jar)?;
    step("Checking 16 KB native libraries")?;
    fs::create_dir_all(work).map_err(|e| e.to_string())?;
    let Libraries {
        files,
        symbols,
        identifiers,
        mut warnings,
    } = prepare_libraries(contents, work, config, dest)?;
    let proto = link_resources(contents, work, tools, true)?;
    let base = work.join("base.zip");
    make_module(&proto, &base)?;
    let modules = assets::Modules::new(game_files(&contents.assets_dir)?, options.asset_packs)?;
    inject_files(&base, &files, &modules.base)?;
    let packs = modules.write(work, tools, options.app)?;
    let mut module_names = vec![String::from("base.zip")];
    module_names.extend(packs.iter().map(|p| format!("{}.zip", p.name)));
    let bundle_config = work.join("BundleConfig.json");
    fs::write(&bundle_config, CONFIG).map_err(|e| e.to_string())?;
    step("Building Android App Bundle")?;
    let unsigned = work.join("unsigned.aab");
    let mut args = vec![
        "build-bundle".into(),
        format!("--modules={}", module_names.join(",")),
        "--config=BundleConfig.json".into(),
        "--output=unsigned.aab".into(),
    ];
    for entry in &symbols {
        args.push(format!("--metadata-file={SYMBOLS}/{entry}.sym:{entry}.sym"));
    }
    // Keep host paths containing commas or drive letters out of the module list.
    let java = PathBuf::from(exe("java"));
    run_command(
        &java,
        tool_command(&java)
            .current_dir(work)
            .arg("-jar")
            .arg(std::path::absolute(&jar).map_err(|e| e.to_string())?)
            .args(args),
    )?;
    step("Signing and verifying the Play upload")?;
    let signed = work.join("signed.aab");
    sign(signing, &unsigned, &signed)?;
    bundletool(
        &jar,
        &["validate".into(), format!("--bundle={}", signed.display())],
    )?;
    {
        let mut bundle = zip::ZipArchive::new(fs::File::open(&signed).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
        for entry in &symbols {
            bundle
                .by_name(&format!("BUNDLE-METADATA/{SYMBOLS}/{entry}.sym"))
                .map_err(|_| format!("Missing crash metadata for {entry}: reinstall bundletool"))?;
        }
    }
    let (min, max, splits) = delivery(&jar, &signed, work, tools, &files, &modules)?;
    let abis = files
        .iter()
        .map(|(abi, _)| abi.clone())
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
    if max > 4_000_000_000 || (packs.is_empty() && max > 500_000_000) {
        warnings.push(format!("Estimated download is {max} bytes. Check the Play size limits and reduce the game's assets before publishing."));
    } else if max > 200_000_000 {
        warnings.push(format!("Estimated download is {max} bytes. Play may warn users on mobile data. Check module sizes in Play Console."));
    }
    let size = fs::metadata(&signed).map_err(|e| e.to_string())?.len();
    fs::rename(&signed, dest).map_err(|e| e.to_string())?;
    Ok(ReleaseReport {
        bytes: size,
        min,
        max,
        splits,
        symbols,
        identifiers,
        warnings,
        abis,
        packs,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_public_leaf_certificate_is_exported() {
        let leaf = "-----BEGIN CERTIFICATE-----\nYWJj\n-----END CERTIFICATE-----\n";
        let chain = format!(
            "Signer 1\r\n{}\r\nCertificate 2\r\n{leaf}",
            leaf.replace('\n', "\r\n")
        );
        let (pem, hash) = parse_certificate(&chain).unwrap();
        assert_eq!(pem, leaf);
        assert_eq!(hash, format!("{:x}", Sha256::digest(b"abc")));
        assert!(parse_certificate("no signer").is_err());
        assert!(parse_certificate(&leaf.replace("YWJj", "unknown*")).is_err());
    }
    #[test]
    fn play_needs_a_stable_id_arm64_release_key_and_valid_version() {
        let mut s = AndroidSettings::default();
        assert!(check_release(&s).is_err());
        s.application_id = "org.test.game".into();
        check_release(&s).unwrap();
        s.version_name = "1\n2".into();
        assert!(check_release(&s).is_err());
        s.version_name = "2.0".into();
        assert!(check_settings(&s, ARM64_TRIPLE).is_err());
        s.keystore = "upload.jks".into();
        s.key_alias = "upload".into();
        check_settings(&s, ARM64_TRIPLE).unwrap();
        s.headset = true;
        assert!(
            check_settings(&s, ARM64_TRIPLE)
                .unwrap_err()
                .contains("VR headset")
        );
        s.headset = false;
        assert!(check_settings(&s, EMULATOR_TRIPLE).is_err());
        s.version_code = 2_100_000_001;
        assert!(check_settings(&s, ARM64_TRIPLE).is_err());
        s.version_code = 5;
        s.key_alias = "AndroidDebugKey".into();
        assert!(check_settings(&s, ARM64_TRIPLE).is_err());
    }

    #[test]
    fn parse_device_download_range() {
        assert_eq!(sizes("MIN,MAX\r\n1024,8000\r\n").unwrap(), (1024, 8000));
        for bad in ["MIN,MAX", "0,0", "abc,12", "123,22", "-1,123"] {
            assert!(sizes(bad).is_err());
        }
    }

    #[test]
    fn check_every_load_segment_and_machine() {
        let text = "Machine: AArch64\nType: DYN\n LOAD 0x0 R E 0x4000\n LOAD 0x1 RW 0x10000";
        inspect_headers(text, "arm64-v8a").unwrap();
        for bad in [
            text.replace("0x10000", "0x1000"),
            text.replace("AArch64", "X86-64"),
            text.replace("LOAD", "NOTE"),
        ] {
            assert!(inspect_headers(&bad, "arm64-v8a").is_err());
        }
    }
}
