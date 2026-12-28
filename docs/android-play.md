# Android and Google Play

Use a signed APK to try your game directly on a device. For a Play release
build an Android App Bundle (AAB). Blockloom stages the game, signs the AAB
with your upload key, checks the generated APK splits and writes a release
report. Building a game never contacts Play Console.

## Set up the editor

1. In the Hub, install Java, the Android SDK and NDK, and the Android Rust
   targets for this editor. From a checkout use JDK 25 on PATH and run
   `rustup target add aarch64-linux-android x86_64-linux-android`.
2. Open **App settings > Android**. Use **Check tools**. If needed, select
   the SDK root and a specific NDK installation, then **Save paths and
   check**. Choose **Show licenses**, read the terms, and select **Accept
   licenses and install** only if you agree. If the Hub has already recorded
   acceptance, use **Install or update SDK** to get any missing packages.
3. Select **Install bundletool**. Blockloom checks the SHA-256 of Google's
   bundletool 1.18.3 on install and before use. To work offline, point
   `BLOCKLOOM_BUNDLETOOL` at that same JAR.
4. In a release editor, choose **Install Android players**. The matching
   release archive includes arm64 and x86_64 players, each with an offline
   and a multiplayer variant. A private release can be installed from a
   local archive with **From ZIP…** or `android-install-players path="/path/to/archive.zip"`
   in `blockloom-shell`. Blockloom checks the archive and individual
   libraries against the index inside the editor. A source checkout can
   compile its own players. The first build can take a while.

The build uses Android platform 36, build-tools 36.0.0, platform-tools and
NDK 27. It targets API 36 and requires Android 10 (API 29) or later. The
default emulator image is API 35 with the host's ABI. On an x86_64 host
you can also install the Android 16 image with 16 KB pages. Test the
graphics driver on each type of device you plan to support.
Check the [current target API requirements](https://support.google.com/googleplay/android-developer/answer/11926878)
before a release.

## Prepare a game

- Set a **Game icon** in **Project settings > App info**. Use an original
  square image that reads well at launcher sizes. Blockloom also generates
  [adaptive and themed launcher icons](https://developer.android.com/develop/ui/compose/system/icon_design_adaptive).
  Check the 512 px export
  against the [Play listing asset guidelines](https://support.google.com/googleplay/android-developer/answer/9866151).
- In **Project settings > Android** enter a permanent **Application ID**
  under a domain you control. Use the existing ID for updates. Start with
  version code 1, increase it for every upload and choose a player-facing
  version name. The maximum code is 2100000000.
  See [Android versioning](https://developer.android.com/studio/publish/versioning).
- Leave **Orientation** on **Automatic** to follow the device, or prefer
  **Landscape** or **Portrait**. [Large screens and multi-window mode](https://developer.android.com/guide/topics/manifest/activity-element)
  may override the preference. Check both layouts.
- Turn on **Keep screen on** if players watch long sequences without
  touching the screen. This [keeps the display awake](https://developer.android.com/develop/background-work/background-tasks/awake/screen-on)
  while the game is visible and uses more battery.
- Decide whether saves belong in [Android backups](https://developer.android.com/identity/data/autobackup).
  **Allow Android backup** is on by default. Turning it off opts out of
  cloud backup. Device makers can still support direct device transfers.
- For a phone or tablet, leave **VR headset** off. For immersive games
  see [Android XR](#android-xr).
- Use a sealed project. Android supports compiled or interpreted blocks,
  native Rust actor scripts, C scripts and prebuilt core WebAssembly
  scripts. Game systems run in the sandbox and support Rust, C and prebuilt
  core modules. From a checkout install `wasm32-unknown-unknown` for Rust
  systems. Install Clang with `wasm-ld` for C. Use the editor's guest kit
  for prebuilt modules. WebAssembly components require a different target.
- Use portable plugins for the stock Android player. For an engine plugin
  such as VOXEL, see [Build a custom player](#build-a-custom-player).
- For network play, enable **LAN multiplayer** under **Multiplayer** before
  building. The offline player requests no network permission. A multiplayer
  build includes the native QUIC transport and declares INTERNET. Leave
  **Announce on LAN** off for private invites. The **LAN co-op** template
  announces to the entire LAN. See [multiplayer setup](multiplayer-lan.md)
  for hosting, touch controls and dedicated servers. For phones on different
  networks, try a [private relay](multiplayer-lan.md#private-relay).
  To share through a messaging app, copy the invite while the room is empty
  and return within 60 seconds. With players connected, stay in the game.
  Keep host passes out of the app and Play listing. The relay operator sees
  network addresses and traffic volumes. Include your actual server setup,
  any retained data and your game's own behavior in the privacy review.

Google's [local network permission guide](https://developer.android.com/privacy-and-security/local-network-permission)
explains how Android handles LAN traffic. With the current target (API 36)
INTERNET covers local UDP. Targeting API 37 or higher changes that. Before
raising the target, add the ACCESS_LOCAL_NETWORK runtime request to the
multiplayer player and test permission denial, revocation, hosting and
discovery on Android 17. Keep the offline player permission-free.

Before distributing a game, review the [Blockloom engine license](../LICENSE)
and the terms for each plugin and asset. Android builds include a copy of
the engine license in `assets/Blockloom-LICENSE.txt`. Keep the matching
source and build instructions and review the source distribution terms
for your release. The export does not publish source code for you.

## Build a custom player

An engine plugin adds native code to your game. Review its source and
approve the exact package in the Plugin Manager if prompted. A modified
package requires another review. Install the Android tools above. For a
multiplayer build also install CMake 3.22 or newer and the libclang
development files. On Ubuntu use `sudo apt install cmake libclang-dev`.

For plugins that check project assets, open **Plugins** and choose
**Build runtime** if prompted. Blockloom uses a matching desktop player
to check the assets before export. The full editor includes a ready-made
player for the bundled version of VOXEL.

Build the APK or App Bundle as usual. Blockloom compiles the plugin into
the player for each selected ABI. The full editor uses its bundled Rust
tools, engine sources and vendored dependencies offline. If you only have
a desktop player, install the full editor. For dependencies outside the
kit, set `BLOCKLOOM_ENGINE_SOURCE` to a matching checkout before opening
the editor. Allow extra time and disk space on the first build.

Rebuild every player from the same project after changing the plugin or
multiplayer settings. Host co-op from one of the players. For a plugin
that supports headless simulation, you can also [host from a desktop
export](multiplayer-lan.md#host-an-exported-game-without-a-window) with
`--dedicated`. The stock dedicated server cannot load engine plugins.

## Sign and export

Open **Project > Build a standalone game**, select **Android (arm64)** and choose a
separate output folder. For a quick test with the debug key leave **Release
key** blank and build an APK. For Play, check
**Google Play App Bundle (.aab)**. If the application ID or version is
missing, enter it here and choose **Save app details**. To prepare an
update, choose **Edit app details** and increase the version code. These
changes also appear in Project settings. Choose how to sign the game.

- **First release**. Choose a new keystore file outside the project, set
  the alias, enter a strong password twice and choose **Create and use key**.
  Keep a separate backup of the file, alias and password.
- **Existing app**. Use **Project settings > Android > Release key** and
  **Key alias** for the registered upload key. If the key has been lost,
  follow [Play App Signing](https://developer.android.com/studio/publish/app-signing)
  for the recovery procedure before sending an update.

Arm64 is always included. Select
**Include x86_64 for emulator testing** if wanted. The build includes both
versions of each compiled library, and Play selects the matching ABI per
device. **Install art and audio in Play asset packs** uses install-time
[Play Asset Delivery](https://developer.android.com/guide/playcore/asset-delivery).
Media files retain their original paths and are ready at launch. Blockloom
also enables this automatically when staged assets reach 350 MB. Each pack
holds up to 1.4 GB before compression. Code, game logic, plugins and the
game pack stay in the base module.

Blockloom checks each player's script, compiled block, game pack and plugin
versions before it signs a build. If a check fails, reinstall the players
for this editor. For a custom player, rebuild it from the same source as
the editor and update any runtime library overrides.

Enter the keystore password and, if different, the key password.
**Remember passwords** is optional. On a trusted machine you can save them
in Windows Credential Manager, macOS Keychain or Linux Secret Service
(with `secret-tool` installed). **Forget saved passwords**
removes the saved entries. The project stores the key path and alias, so
choose a private location and review those fields before sharing a project.
Builds omit both from the game pack.

Select **Build**. The result shows the app ID, version code, target API,
ABIs, permissions, checked split count and estimated download size.
Choose **Copy upload key SHA-256** to compare the public certificate
fingerprint with Play Console. **Open report** shows full details. For a project
named Pond at version code 7 the output folder is `Pond (Google Play 7)`. Keep the release folder and its ZIP for
your records. Upload the **.aab** to Google Play.

| File | Purpose |
| --- | --- |
| `Pond.aab` | Signed bundle with manifest, game assets, native libraries and available symbol tables |
| `play-release.json` | ID, version, permissions, ABIs, SDK levels, build IDs, checksums, split count, estimated download range and warnings |
| `native-debug-symbols.zip` | Copy of available symbol tables for [native crash reports](https://developer.android.com/build/include-native-symbols) |
| `upload-certificate.pem` | Public upload certificate for comparison with Play Console. The report includes its SHA-256 fingerprint. |
| `play-icon.png` | 512 by 512 listing icon to review |

Blockloom checks ELF machine types, native dependencies and 16 KB load alignment, signs and
verifies the AAB with jarsigner, validates it with bundletool, generates
splits, and checks their contents, signatures and ZIP alignment. Review
warnings, especially missing symbols and downloads near the
[Play size limits](https://support.google.com/googleplay/android-developer/answer/9859372).
The report estimates the compressed download for the base module (500 MB
limit) and the full installation including asset packs (4 GB limit).
Check the final download size in Play Console.
Blockloom stages a new release before replacing an earlier export of the
same version. Keep copies of all versions you submit.

## Test before upload

Start an emulator or connect a USB-debugging device and authorize it.
For a quick APK test, open **Devices**, select the phone or emulator
and choose **Build and run**. Check the selected serial, ABI and page
size. Choose **Show screen** if the preview is paused. Click and drag
inside it for touch input. Use **Home** and **Recent apps** to test
backgrounding and resuming the game. **Pause screen** stops the preview
while the device keeps running.

After either build choose **Find test devices**, then **Install and run**
beside the desired serial. Match the ABI if you built an APK. For an AAB
Blockloom uses [bundletool](https://developer.android.com/tools/bundletool)
to install the splits for that device with the local debug key. An existing
install signed by a different key can block the test. Use a separate test
device or profile with no existing installation. Preserve player saves.
Test Play-signed updates through a Play testing track.

Blockloom installs the whole APK. If an older build crashes in the system
linker on a 16 KB emulator, reinstall with `adb install -r --no-incremental game.apk`.
This avoids loading extracted libraries from Android's incremental filesystem.

Check the cold start, touch input, cutouts, rotation, background and resume,
audio, saving and relaunch. Test on a [16 KB page-size device or emulator](https://developer.android.com/guide/practices/page-sizes).
For multiplayer use two builds of the same project and test private invites,
discovery if enabled, input, disconnect, late join and recovery after sleep.

For a managed 16 KB emulator on x86_64 choose **Install 16 KB image**
under **App settings > Android**. In **Devices**, create an emulator named
Loom16 and select **16 (16 KB pages)**. The equivalent command from the
editor installation is `python3 android-export.py avd-create Loom16 --page-16k`.
Start Loom16 in Devices. The device details include the ABI,
API level and page size. Check for 16 KB and build with x86_64 selected.
An emulator test still leaves GPU, thermal and touch testing on real phones.

If Android closes the game to free memory, let a newly created emulator
finish setting up its apps before retrying. Use 4 GB of guest RAM if the
host has room. On a phone, repeat the cold start after closing other apps
and check peak memory use on a representative device.

If the emulator fails to draw on the host GPU, stop it and set
`BLOCKLOOM_EMULATOR_GPU=software` before starting Blockloom again. For
an explicit backend, use one of the emulator's
[graphics modes](https://developer.android.com/studio/run/emulator-acceleration)
such as `swangle`, `swiftshader` or `lavapipe`. This changes the emulator
process only. It does not change the game you export.

The Android 10 x86_64 emulator uses OpenGL ES with `swangle`. Use a recent
Vulkan device to check the full 3D effects. On Android OpenGL ES the player
uses single-sample rendering, simpler shadows and CPU particles. Some effects
that read the depth buffer, including volumetric clouds, are unavailable.
After a graphics error, run `adb -s SERIAL logcat -d --pid=PID` with the
process number from the smoke test to read the driver's full message.

## Read a native crash

Keep the whole release folder. For a crash on your test device, save the
[Android native stack trace](https://developer.android.com/ndk/guides/ndk-stack)
as text. For example, run `adb -s SERIAL logcat -b crash -d > crash.txt`
and keep the relevant crash. Device logs can include other apps and private
information. Keep them local.

After building an AAB, click **Read crash log** and choose the file. For
an older release run the helper beside the editor.

```bash
python3 android-export.py symbolize "/builds/Pond (Google Play 7)/Pond.aab" crash.txt
```

Blockloom verifies the bundle and symbol archive checksums. It uses the
[NDK symbolizer](https://llvm.org/docs/CommandGuide/llvm-symbolizer.html)
to show game function names for frames with a matching library and BuildId.
Keep the BuildId and the relative PC on each frame line. Use a text log
under 16 MB with up to 256 matching frames. System frames are omitted.
The exported [symbol tables](https://developer.android.com/build/include-native-symbols)
support function names. A source line requires the original full debug build.

## Android XR

For a 3D game, turn on **VR headset** in **Project settings > Android**.
The format selects the destination.

| Build | Target |
| --- | --- |
| APK | [Standalone Quest](architecture/vr.md). This is where the Meta room plugin can request physical surfaces. |
| Play bundle | Android XR with OpenXR and tracked controllers. Use the dedicated Android XR track. |

Turn off room surface requests for Android XR. The bundle requires OpenXR
and 6DoF controllers. It launches in immersive full space with a large
boundary recommendation. It does not request hand joint or room scan
access. Check the [manifest requirements](https://developer.android.com/develop/xr/openxr/get-started)
and [Android XR distribution guide](https://developer.android.com/develop/xr/package-and-distribute).
The exporter checks the Khronos loader and its native alignment, distinguishes
the release folder with `Google Play XR` and sets `androidXr` in the report.

Test the signed bundle on real Android XR hardware with controllers.
The [XR emulator does not run OpenXR apps](https://developer.android.com/develop/xr/openxr).
Confirm tracking, in-game actions, pause, resume, networking and frame
timing. Use Play Console for XR listing assets and device eligibility.
For a separate mobile version, turn **VR headset** off and choose
a different unused version code.

## Prepare a phone listing

After an AAB build, select **Open listing**. The editor prepares a folder
next to the versioned release, named after the application ID. Opening it
again preserves your edits, including any replacement icon. Select **Find
test devices**, run the game, and click **Screenshot** beside the chosen
serial during gameplay. Blockloom checks for the game in the foreground and
saves full-resolution RGB PNGs. Review each shot for private information,
system overlays, invites and notifications before sharing it.

| File | Contents |
| --- | --- |
| `title.txt` | App name, up to 30 characters |
| `short_description.txt` | One line, up to 80 characters |
| `full_description.txt` | Up to 4000 characters |
| `images/icon.png` | 512 by 512 PNG with alpha, up to 1 MB |
| `images/featureGraphic.png` or `.jpg` | 1024 by 500 feature graphic |
| `images/phoneScreenshots/` | Two to eight different gameplay screenshots |

Use JPEG or 24-bit PNG without alpha for the feature graphic and screenshots.
For phones, use 320 to 3840 pixels on each side and a maximum aspect ratio
of 2.3 to 1. For game recommendations, try at least three 1920 by 1080
landscape or 1080 by 1920 portrait screenshots. See Google's
[preview asset requirements](https://support.google.com/googleplay/android-developer/answer/9866151)
and [listing text limits](https://support.google.com/googleplay/android-developer/answer/9859152).

**Check listing** checks these local files. Copy the folder per language
and use `android-export.py check-listing <folder>` for additional locales.
Review content and device-specific requirements in Play Console. Enter the
text and upload the artwork there. These controls never publish a listing.

## Shell and CI

An installed editor includes `blockloom-shell`, `android-export.py` and
`play-internal.py`. The Python helpers use Python 3.11 or newer. From a
checkout the following recipes use the same build commands.

```bash
just android-check
just android-licenses
# After review and acceptance in App settings
just android-sdk-install
just android-bundletool-install
just android-page-image-install
just android-avd-create Loom16 true
just android-build "/projects/Pond" "/builds"
just android-build "/projects/Pond" "/builds" x86_64-linux-android
just android-play "/projects/Pond" "/builds" true true
just android-test-bundle "/builds/Pond (Google Play 7)/Pond.aab" emulator-5554
just android-smoke "/builds/Pond (Google Play 7)/Pond.aab" org.studio.pond emulator-5554
just android-listing "/builds/Pond (Google Play 7)/Pond.aab"
just android-capture "/builds/Pond (Google Play 7)/Pond.aab" emulator-5554
just android-check-listing "/builds/org.studio.pond (Play listing)"
just android-symbolize "/builds/Pond (Google Play 7)/Pond.aab" crash.txt
just android-forget-passwords "/projects/Pond"
```

The two `true` arguments to `android-play` enable x86_64 and force media
packs, in that order. Both are optional. The smoke test checks the package
name before installation. It launches the game and waits up to two minutes
for startup and two frame markers from the new process. A crash, restart,
shader failure, rendering error or timeout fails the test. The device log
stays intact. Check the visible game and input on the device as well.
Use the serial shown by `android-device-status`.
For example, from an editor installation run
`python3 android-export.py play "/projects/Pond" --out "/builds" --x64`.
Use `--vm` for interpreted blocks and `--asset-packs` to test asset delivery
with a small game. Pass `--shell /path/to/blockloom-shell`
before the subcommand to pick another editor.

Inject `BLOCKLOOM_ANDROID_STORE_PASS` through a secret manager for unattended
signing. Supply `BLOCKLOOM_ANDROID_KEY_PASS` only when needed. Never include
passwords in shell history, project files, command arguments or logs.
For a new project, example commands on standard input to
`blockloom-shell --no-state` are shown below. Skip key creation for updates.

```text
open-project path="/projects/Pond"
android-create-keystore path="/private/pond.jks" alias=upload
set-android-settings applicationId=org.studio.pond versionCode=7 versionName=1.2.0 keystore=/private/pond.jks keyAlias=upload
build-game path="/builds" target=aarch64-linux-android playBundle=true playX64=true
```

For SDK licenses, `android-accept-licenses` shows the terms. After review,
`android-accept-licenses accept=true` accepts them.

For engine maintainers, `just android-runtime-check` checks the two ABIs
with and without multiplayer, plus the arm64 headset plugin. Use
`just android-players` to build and package those four stock players.
Both commands take an optional NDK 27 directory argument. If omitted,
they look for the Hub's NDK, then `ANDROID_NDK_HOME`, then App settings.

To compile the multiplayer player from source, install the
[native build dependencies](#build-a-custom-player). Leave the compiler choice to
Blockloom. It uses [NDK Clang with an explicit target](https://developer.android.com/ndk/guides/other_build_systems)
for C and C++ and the matching Android linker for Rust. The prebuilt
player archive lets game developers skip this native compilation.

`just android-release-test` exercises the
installed-player path with a temporary upload key and isolated projects.
It asks bundletool to select splits for API 29 and 36 for each included
ABI and compares the game files and libraries with the signed bundle.
The selected base APK on a recent device can have a higher minimum SDK
than the bundle. The older devices receive a different base APK.
To test a device as well, pass its serial, for example
`just android-release-test emulator-5554`. This installs the offline debug
APK and the signed multiplayer bundle's matching splits on the selected
device. It checks two frames from each, installs an update over the game
and checks saved data and broadcasts from a Rust game system and its
prebuilt module. It then replaces the Android task, checks the old process
for crashes, verifies the save in the new process and removes both samples.
Each run creates fresh package IDs to protect existing installations.

For a multiplayer test use two unlocked test devices on the same isolated
network. Run `just android-release-test emulator-5554 emulator-5556` with
their serials. This announces the sample on the LAN and sends key events to
the game. The first device hosts the updated game. The second discovers it,
joins, moves Player 2 and goes to the home screen. The test reopens the
guest and repeats the join. The host's script checks the player count,
remote input, movement and disconnection on both visits. Keep both
devices unlocked and let the test switch apps.

For [emulator networking](https://developer.android.com/studio/run/emulator-networking),
use a recent Android Emulator and let both devices connect to AndroidWifi.
Run `adb -s SERIAL shell ip -4 addr show wlan0` for each serial. They need
different Wi-Fi addresses. If one device loses Wi-Fi when its peer restarts,
stop both test emulators and start them together before retrying.

For a portable plugin test, build the example module first. The game script
adds coins through a plugin call, handles the plugin event and checks the
new count on each launch. The optional `--c-script` flag adds a C actor
script and checks its broadcast. Use a disposable test device.

```bash
rustup target add wasm32-unknown-unknown
cargo build --locked --release -p blockloom-example-tally --target wasm32-unknown-unknown
python3 scripts/test-android-export.py --shell target/release/blockloom-shell \
  --xr --c-script --tally target/wasm32-unknown-unknown/release/blockloom_example_tally.wasm \
  --device emulator-5554 --peer emulator-5556
```

The optional `--xr` check exports the 3D VR co-op sample as a Play bundle
and a Quest APK. It checks the loader, permissions and signatures without
installing either headset build.

For an engine plugin test, add `--engine-kit /path/to/editor/engine`.
Use the shell, kit and player archive from the same build. The test
checks that a desktop-only install fails before signing. It then builds
the VOXEL dock co-op sample offline with the full kit, compares the
packaged world and both native players with the project, and launches
the bundle if you passed `--device`. Allow space for two Cargo targets
in the temporary folder.

Package workflows build and index the Android players. To run the Linux
signed export test in package CI, the repository owner can set the variable
`BLOCKLOOM_ANDROID_LICENSES_ACCEPTED` to `true` after reviewing and accepting
the SDK terms. The test signs with a disposable key and makes no Play edit.

## Send to Play

1. Use a verified Play developer account. [Create the app](https://support.google.com/googleplay/android-developer/answer/9859152)
   in Play Console, select the game category, configure signing and complete
   the agreements. Check the ID and upload certificate. In **Android
   developer verification**, check the [package registration status](https://support.google.com/googleplay/android-developer/answer/16984799).
   Google attempts automatic registration. A draft that still requires
   proof has a separate [manual registration](#manual-package-registration) step.
2. Prepare the listing, screenshots, feature graphic, support contact,
   countries, pricing and tester access. Complete the [app content declarations](https://support.google.com/googleplay/android-developer/answer/9859455),
   privacy policy, data safety, content rating, target audience, ads and
   review instructions for the actual game and its plugins. Explain how a
   reviewer can reach multiplayer and supply any required test access.
3. Start with an internal release in Play Console. Upload the AAB, review
   the device catalog, pre-launch report, size and policy warnings, and
   verify installation through Play. Test upgrading a previous release.
4. Follow your account's [production access requirements](https://support.google.com/googleplay/android-developer/answer/14151465).
   New personal accounts created after November 13, 2023 require a closed
   test with at least 12 testers continuously opted in for 14 days before
   applying for production access. Internal testing does not replace it.

### Manual package registration

Only use this step if Play Console [requests a signed proof APK](https://support.google.com/googleplay/android-developer/answer/16761053).
Select the eligible certificate for the exact package. Save the snippet as
a UTF-8 text file in a private folder outside the project. Use the private
key corresponding to that certificate. A Play upload key may be a
different key. If a platform holds the signing key, follow Play Console's
instructions for that platform.

Set the same signing password environment variables as for a release build
or use the saved keyring entry. Run this command with the SHA-256 fingerprint
shown in Play Console and a new output filename.

```bash
python3 scripts/android-export.py registration --app org.studio.pond \
  --keystore "$HOME/private/pond.jks" --alias signing \
  --certificate-sha256 "$CERTIFICATE_SHA256" \
  --snippet "$HOME/private/snippet.txt" --out "$HOME/private/proof.apk"
```

This creates a small, signed APK containing the manifest and
`assets/adi-registration.properties`. It checks alignment, signature and
certificate fingerprint. The proof contains no game code. Keep it private
and upload it only to the verification prompt. Use the AAB for releases.

### Optional internal updates

For an existing app, run a local check beside the original report first.

```bash
python3 scripts/play-internal.py "/builds/Pond (Google Play 7)/Pond.aab" --verify-signature
```

The optional local signature check uses JDK 25's `keytool` and
[`jarsigner`](https://docs.oracle.com/en/java/javase/25/docs/specs/man/jarsigner.html)
and only needs the public certificate beside each AAB. Remote operations
always verify the signatures before opening an edit.

Supply `--upload-sha256` with the expected **upload key** certificate
fingerprint from Play Console to catch accidental key changes. The
Play app signing certificate can be different. The default check is local.
To check an update, add `--previous` with the previous AAB path and keep
its original report beside it. This checks the app ID, upload key, version
code and target SDK. It flags new permissions and reduced device coverage.
If you reset your upload key through Play Console, check the new fingerprint
with `--upload-sha256` instead.

For Android XR, the helper looks for Google's [dedicated internal track](https://developers.google.com/android-publisher/tracks)
(`android_xr:qa`). If that track is missing it stops before uploading the bundle.
Compare releases from the same device track.

For remote operations, finish other Play Console and
API edits first. [Play edits](https://developers.google.com/android-publisher/edits)
can invalidate each other. Provide a short-lived authorized Android Publisher
OAuth access token through `BLOCKLOOM_PLAY_ACCESS_TOKEN`, and add
`--app org.studio.pond --version-code 7` plus **one** of these flags.

- `--validate` uploads the bundle, prepares and validates an internal edit
  and then requests its deletion. This sends the build to Google.
- `--send-internal` uploads, validates and commits an update to the existing
  internal track. Use `--notes notes.txt --locale en-US` for release notes.

The helper uses [resumable uploads](https://developers.google.com/android-publisher/upload)
to recover from an interrupted transfer within the current run. It does not
retry a commit. Review Play Console after a failed request. The helper
checks track state, version code and returned SHA-256. It cannot publish
to production. Use Play Console for initial setup, managed publishing and
production rollout.
