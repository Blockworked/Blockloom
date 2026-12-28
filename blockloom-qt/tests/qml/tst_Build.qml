import QtQuick
import QtQuick.Window
import QtQuick.Controls
import QtTest
import "../../qml" as Editor

TestCase {
    id: test
    name: "Build"
    visible: true
    width: 1000; height: 900
    when: windowShown
    property var dialog: null
    property bool deferTargets: false
    property var targetsDone: null
    property var jobStatus: ({ id: 1, state: "running", step: "Creating shareable archive", detail: "" })
    property var calls: []
    property bool deferStart: false
    property var startDone: null
    property bool deferCancel: false
    property var rows: [
        { triple: "x86_64-unknown-linux-gnu", label: "Linux x64", host: true, ready: true, fast_ready: true, hdr: true, note: "This machine.", fast_note: "Native blocks available.", hdr_note: "HDR available." },
        { triple: "wasm32-unknown-unknown", label: "Web", host: false, ready: false, fast_ready: false, hdr: false, note: "No web player.", fast_note: "VM only.", hdr_note: "SDR only." }
    ]
    QtObject {
        id: backend
        property var appState: ({ project: { name: "Demo" }, default_build_location: "/tmp/build" })
        function toFileUrl(path) { return "file://" + path; }
        function fromFileUrl(path) { return String(path).replace("file://", ""); }
        function invoke(command, args, done, failed) {
            test.calls = test.calls.concat([{ command: command, args: args }]);
            if (command === "list_build_targets" && test.deferTargets) test.targetsDone = done;
            else if (command === "list_build_targets") done(test.rows);
            else if (command === "start_build_game" && test.deferStart) test.startDone = done;
            else if (command === "start_build_game") done(test.jobStatus);
            else if (command === "build_job_status") done(test.jobStatus);
            else if (command === "android_keyring_status") done({ available: true, key_saved: false, store_saved: false });
            else if (command === "android_device_status") done([{ serial: "phone", state: "device" }, { serial: "other", state: "unauthorized" }]);
            else if (command === "android_status") {
                const ok = { ok: true, detail: "Ready" };
                done({ sdk: ok, ndk: ok, jdk: ok, rust_arm64: ok, rust_emulator: ok, bundletool: ok, players: ok,
                    emulator: { page_image: false }, ready_arm64: true, ready_emulator: true, licenses_accepted: false });
            }
            else if (command === "crash_reports") done({ send: false });
            else if (command === "cancel_build_job") { if (!test.deferCancel) test.jobStatus = { id: args.id, state: "cancelled", step: "Cancelled" }; done({}); }
            else if (done) done({});
        }
    }
    Component { id: factory; Editor.BuildDialog { app: backend } }
    Component { id: settings; Editor.AppSettingsDialog { app: backend } }
    function init() {
        test.Window.window.width = 1000; test.Window.window.height = 900;
        backend.appState = { project: { name: "Demo" }, default_build_location: "/tmp/build" };
        calls = []; deferTargets = false; deferStart = false; deferCancel = false; targetsDone = null; startDone = null;
        jobStatus = { id: 1, state: "running", step: "Creating shareable archive", detail: "" };
        dialog = createTemporaryObject(factory, test);
        verify(dialog !== null);
        dialog.open();
        tryCompare(dialog, "opened", true);
    }
    function cleanup() { dialog.destroy(); dialog = null; }
    function test_androidSettingsDownloadControls() {
        dialog.close();
        const appSettings = createTemporaryObject(settings, test);
        appSettings.open();
        tryCompare(appSettings, "opened", true);
        verify(!appSettings.licensesAccepted);
        appSettings.installTool("android_install_bundletool", {}, "Ready");
        compare(appSettings.sdkResult, "Ready");
        compare(calls.filter(c => c.command === "android_install_bundletool").length, 1);
        compare(calls.filter(c => c.command === "android_accept_licenses").length, 0);
        appSettings.close();
    }
    function test_playBundleAndDesktopServer() {
        test.Window.window.height = 610;
        const android = { triple: "aarch64-linux-android", label: "Android (arm64)", host: false,
            ready: true, fast_ready: true, hdr: false, note: "Ready", fast_note: "Ready", hdr_note: "SDR" };
        dialog.targets = rows.concat([android]);
        dialog.triple = android.triple;
        verify(findChild(dialog, "playBundle").visible);
        dialog.playBundle = true;
        waitForRendering(dialog.contentItem);
        dialog.submit();
        verify(dialog.error.includes("upload key"));
        verify(!dialog.busy);
        const scroll = findChild(dialog, "buildFormScroll");
        tryVerify(() => scroll.contentItem.contentY > 0);
        backend.appState = { project: { name: "Demo", multiplayer: { enabled: true },
            android: { keystore: "/keys/upload.jks", key_alias: "upload" } }, default_build_location: "/tmp/build" };
        dialog.playX64 = true; dialog.playAssetPacks = true;
        waitForPolish(dialog.contentItem);
        verify(dialog.height <= test.Window.window.height - 32);
        const build = findChild(dialog, "buildGameButton");
        verify(build.visible && build.enabled);
        const point = build.mapToItem(test.Window.window.contentItem, 0, build.height);
        verify(point.y <= test.Window.window.height);
        mouseClick(build);
        verify(dialog.busy);
        const args = calls.filter(c => c.command === "start_build_game")[0].args;
        verify(args.playBundle && args.playX64 && args.playAssetPacks);
        verify(!args.dedicated && !args.hdr);
        const result = { binary: "/tmp/Demo.aab", archive: "/tmp/Demo.zip", application_id: "org.studio.demo",
            signed: "release", size: 512, play: { applicationId: "org.studio.demo", versionCode: 7,
                versionName: "1", targetSdk: 36, abis: ["arm64-v8a", "x86_64"], permissions: [],
                estimatedDownloadBytes: { max: 512 }, verifiedSplits: 7, uploadCertificateSha256: "ab".repeat(32) } };
        jobStatus = { id: 1, state: "complete", built: result };
        findChild(dialog, "gameBuildProgress").poll();
        const details = findChild(dialog, "releaseDetails");
        verify(details.text.includes("7 APK splits"));
        tryVerify(() => details.mapToItem(scroll, 0, details.height).y <= scroll.height);
        dialog.findDevices();
        compare(dialog.devices.length, 1);
        dialog.testDevice("phone");
        const smoke = calls.find(c => c.command === "android_smoke").args;
        compare(smoke.device, "phone");
        compare(smoke.path, result.binary);
        compare(smoke.app, result.application_id);
        dialog.storePass = "unsaved";
        dialog.triple = rows[0].triple;
        compare(dialog.storePass, "");
        compare(scroll.contentItem.contentY, 0);
        verify(!dialog.built && !dialog.playBundle);
        verify(findChild(dialog, "dedicatedBuild").visible);
        dialog.dedicated = true;
        jobStatus = { id: 2, state: "running" };
        dialog.submit();
        const server = calls.filter(c => c.command === "start_build_game")[1].args;
        verify(server.dedicated && !server.hdr && !server.playBundle && !server.storePass);
    }
    function test_platformList() {
        compare(dialog.targets.length, 2);
        compare(dialog.triple, rows[0].triple);
        verify(dialog.chosen !== null);
        const combo = findChild(dialog, "buildPlatform");
        compare(combo.count, 2);
        compare(combo.displayText, "Linux x64 (this machine)");
        combo.popup.open();
        tryCompare(combo.popup, "visible", true);
        verify(combo.popup.height > 32);
        combo.activated(1);
        compare(dialog.triple, rows[1].triple);
        verify(!findChild(dialog, "buildGameButton").enabled);
        combo.popup.close();
    }
    function test_downloadsTheOtherDesktopFirst() {
        const windows = { triple: "x86_64-pc-windows-msvc", label: "Windows x64", host: false, ready: false, download_mib: 90, fast_ready: false, hdr: true, note: "Not here yet.", fast_note: "", hdr_note: "" };
        dialog.targets = [rows[0], windows];
        dialog.triple = windows.triple;
        const build = findChild(dialog, "buildGameButton");
        compare(build.text, "Download and build");
        verify(build.enabled);
        dialog.submit();
        const started = calls.find(c => c.command === "start_build_game").args;
        compare(started.target, windows.triple);
        verify(started.addPlatform);
        verify(started.fast === undefined);
    }
    function test_delayedPlatforms() {
        dialog.close(); tryCompare(dialog, "opened", false);
        deferTargets = true;
        dialog.targets = []; dialog.triple = "";
        dialog.open(); tryCompare(dialog, "opened", true);
        const combo = findChild(dialog, "buildPlatform");
        compare(combo.displayText, "Loading platforms...");
        verify(!combo.enabled);
        targetsDone(rows);
        compare(combo.count, 2);
        compare(combo.displayText, "Linux x64 (this machine)");
        verify(combo.enabled);
    }
    function test_buildProgressCancelAndCompletion() {
        dialog.submit();
        const progress = findChild(dialog, "gameBuildProgress");
        verify(dialog.busy);
        verify(progress.visible);
        compare(progress.step, "Creating shareable archive");
        verify(!findChild(dialog, "buildPlatform").enabled);
        grabImage(test.Window.window.contentItem).save("/tmp/blockloom-build-progress.png");
        verify(findChild(progress, "buildProgressBar").indeterminate);
        mouseClick(findChild(progress, "cancelBuildButton"));
        verify(!dialog.busy);
        compare(dialog.error, "Build cancelled.");
        jobStatus = { id: 2, state: "running", step: "Copying game assets", detail: "" };
        dialog.submit();
        jobStatus = { id: 2, state: "complete", step: "Build complete", built: { binary: "/tmp/Demo", dir: "/tmp/Demo", archive: "/tmp/Demo.zip" } };
        progress.poll();
        verify(!dialog.busy);
        compare(dialog.built.archive, "/tmp/Demo.zip");
    }
    function test_cancelBeforeStartReply() {
        deferStart = true; deferCancel = true;
        dialog.submit();
        const progress = findChild(dialog, "gameBuildProgress");
        progress.cancel();
        verify(progress.cancelling);
        compare(calls.filter(c => c.command === "cancel_build_job").length, 0);
        startDone(jobStatus);
        compare(calls.filter(c => c.command === "cancel_build_job").length, 1);
        verify(dialog.busy);
        progress.cancel();
        compare(calls.filter(c => c.command === "cancel_build_job").length, 1);
        jobStatus = { id: 1, state: "cancelled", step: "Cancelled" };
        progress.poll();
        verify(!dialog.busy);
    }

}
