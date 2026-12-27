import QtQuick
import QtQuick.Controls
import QtTest
import "../../qml" as Editor
import "fixtures/Registry3d.js" as Registry
import "SettingsFixture.js" as Fixture

TestCase {
    id: test
    name: "Settings"
    visible: true
    when: windowShown
    width: 1000; height: 900
    property var calls: []
    property var panel: null
    readonly property var lightingEntry: ({ name: "Sunset.blocklighting", path: "assets/Sunset.blocklighting", kind: "lighting", size: 100, modified: 0, protected: false })
    function projectState() {
        const world = Fixture.world(); world.mode = "ThreeD";
        return { project_path: "/tmp/Demo", selected_actor: null, project: {
            world: world, actors: [], icon: "", active_scene: "one", default_scene: "one",
            scenes: [{ id: "one", name: "Scene 1", path: "assets/Scene 1.blockscene", world: world },
                     { id: "two", name: "Scene 2", path: "assets/Scene 2.blockscene", world: Fixture.world() }]
        } };
    }
    property var pluginImports: []
    QtObject {
        property var typeRegistry: null
        id: backend
        property var appState: test.projectState()
        property var openActor: null
        property var status: null
        property var assetTargets: []
        property var assetDrag: null
        property string inspectedLighting: ""
        property bool inspectScene: false
        property string inspectedScene: ""
        function selectScene(id) { inspectedLighting = ""; inspectedScene = id; inspectScene = true; }
        function selectLighting(path) { inspectedScene = ""; inspectScene = false; inspectedLighting = path; }
        function invoke(command, args, done, failed) {
            test.calls = test.calls.concat([{ command: command, args: args }]);
            if (command === "read_lighting_asset" && done) done(Fixture.world().lighting);
            else if (command === "create_asset" && done) done("assets/Scene Lighting.blocklighting");
            else if (command === "list_assets" && done) done([test.lightingEntry,
                { name: "Scene 2.blockscene", path: "assets/Scene 2.blockscene", kind: "scene", size: 100, modified: 0, protected: false }]);
            else if (command === "pipeline_status" && done) done([]);
            else if (command === "plugin_imports" && done) done({ imports: test.pluginImports });
            else if (done) done({});
        }
        function assetUrl(path) { return ""; }
        function fromFileUrl(path) { return String(path); }
    }
    Component { id: assetFieldFactory; Editor.AssetField { app: backend } }
    Component { id: factory; Editor.SettingsFields { app: backend } }
    Component { id: inspectorFactory; Editor.InspectorPanel { app: backend } }
    Component { id: dialogFactory; Editor.ProjectSettingsDialog { app: backend } }
    Component {
        id: editorFactory
        Item {
            width: 1000; height: 900
            Editor.ActorList { objectName: "hierarchy"; app: backend; width: 220; height: 690 }
            Editor.InspectorPanel { objectName: "inspector"; app: backend; x: 640; width: 360; height: 690 }
            Editor.AssetTray { objectName: "tray"; app: backend; y: 690; width: 1000; height: 200 }
        }
    }
    function init() {
        calls = []; backend.appState = projectState(); backend.openActor = null;
        backend.inspectedLighting = ""; backend.inspectedScene = ""; backend.inspectScene = false;
        panel = createTemporaryObject(factory, test, { width: 360, height: 720 });
        verify(panel !== null);
    }
    function test_vrGraphicsKeepTheRestOfTheQualitySettings() {
        panel.page = "game";
        const mode = findChild(panel, "vr-graphics-mode");
        const hz = findChild(panel, "vr-refresh-hz");
        const edges = findChild(panel, "vr-edges");
        compare(mode.value, "Default");
        compare(hz.value, 0);
        compare(edges.value, "Full");
        const state = projectState();
        state.project.settings = {
            input: { actions: [], touch_controls: true },
            quality: { preset: "Low", vr_mode: "Balanced", vr_edges: "Softer", vr_refresh_hz: 80 }
        };
        backend.appState = state;
        compare(mode.value, "Balanced");
        compare(hz.value, 80);
        mode.chosen("Performance");
        let call = calls[calls.length - 1];
        compare(call.command, "set_quality");
        compare(call.args.quality.vr_mode, "Performance");
        compare(call.args.quality.vr_edges, "Softer");
        compare(call.args.quality.vr_refresh_hz, 80);
        compare(call.args.quality.preset, "Low");
        hz.committed(119.9);
        compare(calls[calls.length - 1].args.quality.vr_refresh_hz, 120);
        hz.committed(-1);
        compare(calls[calls.length - 1].args.quality.vr_refresh_hz, 0);
        edges.chosen("Softest");
        compare(calls[calls.length - 1].args.quality.vr_edges, "Softest");
    }
    function test_roomSurfacesRequireAnExplicitChoiceForAHeadset() {
        panel.page = "android";
        const surfaces = findChild(panel, "android-room-surfaces");
        verify(!surfaces.visible);
        const state = projectState();
        state.project.android = { headset: true, application_id: "org.example.game", version_code: 7 };
        backend.appState = state;
        verify(surfaces.visible);
        compare(surfaces.value, false);
        surfaces.toggled(true);
        const call = calls[calls.length - 1];
        compare(call.command, "set_android_settings");
        compare(call.args.roomSurfaces, true);
        compare(call.args.headset, true);
        compare(call.args.versionCode, 7);
        compare(call.args.applicationId, "org.example.game");
    }
    function test_assetDropTypeIcons() {
        const field = createTemporaryObject(assetFieldFactory, test, { width: 220, accept: ["lighting"] });
        const icon = findChild(field, "asset-type-icon");
        compare(icon.name, "sun");
        field.accept = ["image"]; compare(icon.name, "image");
        field.accept = ["audio"]; compare(icon.name, "music");
        field.accept = ["model"]; compare(icon.name, "box");
        field.accept = ["script"]; compare(icon.name, "file-code");
        field.accept = ["image", "volume"];
        backend.assetDrag = { kind: "volume" }; compare(icon.name, "layers");
        backend.assetDrag = null; compare(icon.name, "image");
        verify(field.leftPadding >= icon.width + icon.anchors.leftMargin);
    }
    function test_leftNavigationInOneWindow() {
        const dialog = createTemporaryObject(dialogFactory, test);
        verify(dialog !== null); dialog.open();
        tryCompare(dialog, "opened", true);
        tryVerify(() => findChild(dialog.contentItem, "settings-app-info") !== null);
        mouseClick(findChild(dialog.contentItem, "settings-app-info"));
        compare(dialog.page, "publishing");
        wait(50);
        grabImage(test.Window.window.contentItem).save("/tmp/blockloom-settings-navigation.png");
        verify(findChild(dialog, "settings-App Info").visible);
        verify(!findChild(dialog, "settings-Project").visible);
        mouseClick(findChild(dialog.contentItem, "settings-android"));
        compare(dialog.page, "android");
        verify(findChild(dialog, "settings-Android").visible);
        mouseClick(findChild(dialog.contentItem, "settings-general"));
        compare(dialog.page, "project");
        dialog.close();
    }
    function test_worldPagesComeFromTheRegistry() {
        backend.typeRegistry = Registry.registry;
        const dialog = createTemporaryObject(dialogFactory, test);
        dialog.open();
        tryCompare(dialog, "opened", true);
        tryVerify(() => findChild(dialog.contentItem, "settings-page-world:fog") !== null);
        findChild(dialog.contentItem, "settings-page-world:fog").clicked();
        compare(dialog.page, "world:fog");
        const form = findChild(dialog.contentItem, "world-page-form");
        tryVerify(() => findChild(form, "property-row-height") !== null);
        const height = findChild(form, "property-row-height");
        tryVerify(() => findChild(height, "property-row-enabled") !== null);
        findChild(findChild(height, "property-row-enabled"), "property-switch").toggle();
        const call = calls[calls.length - 1];
        compare(call.command, "set_property");
        compare(call.args.target, "world");
        compare(call.args.path, "fog");
        verify(call.args.value.volumetric !== undefined, "the whole setting goes back");
        findChild(dialog.contentItem, "settings-filter").text = "density";
        verify(dialog.shownPages.some(p => p.id === "world:fog"), "a page is found by a field it holds");
        verify(!dialog.shownPages.some(p => p.id === "project"));
        dialog.close();
    }
    function test_sceneUsesOpenComponentCards() {
        const physics = findChild(panel, "settings-Physics");
        verify(physics.visible);
        compare(physics.expanded, undefined);
        verify(findChild(panel, "scene-lighting-field").visible);
        verify(!panel.showSection("Sun and ambient"));
        panel.invoke("set_fixed_rate", { fixedRate: 120 });
        compare(calls[calls.length - 1].command, "set_fixed_rate");
        panel.sceneId = "two";
        panel.invoke("set_fixed_rate", { fixedRate: 90 });
        const call = calls[calls.length - 1];
        compare(call.command, "set_scene_component");
        compare(call.args.sceneId, "two");
        compare(call.args.component.component, "Physics");
        compare(call.args.component.fixed_rate, 90);
        compare(backend.appState.project.active_scene, "one");
    }
    function test_soundscapeEditsGoOutAsOneDocument() {
        const base = panel.soundscapeOf();
        compare(base.weather.length, 0);
        compare(base.occlusion.enabled, false);
        panel.writeSoundscapePart("occlusion", { enabled: true });
        let call = calls[calls.length - 1];
        compare(call.command, "set_soundscape");
        compare(call.args.soundscape.occlusion.enabled, true);
        compare(call.args.soundscape.reverb.mix, 0);
        panel.addSoundscapeItem("ducking", { trigger: "Paused", target: "Music", amount: 0.5, attack: 0.1, release: 0.5 });
        call = calls[calls.length - 1];
        compare(call.args.soundscape.ducking.length, 1);
        compare(call.args.soundscape.ducking[0].trigger, "Paused");
        panel.writeSoundscapePart("reverb", panel.reverbPresetValues["Cave"]);
        call = calls[calls.length - 1];
        compare(call.args.soundscape.reverb.decay, 3.5);
        // Scenes edit through their own component.
        panel.sceneId = "two";
        panel.writeSoundscapePart("underwater", { buses: ["Sfx"] });
        call = calls[calls.length - 1];
        compare(call.command, "set_scene_component");
        compare(call.args.component.component, "Soundscape");
        compare(call.args.component.soundscape.underwater.buses[0], "Sfx");
    }
    function test_inspectorFollowsSelection() {
        const inspector = createTemporaryObject(inspectorFactory, test, { width: 360, height: 720 });
        verify(inspector !== null);
        backend.selectScene("two");
        verify(inspector.settingsVisible);
        backend.selectLighting("assets/Sun.blocklighting");
        verify(inspector.settingsVisible);
        backend.appState = Object.assign({}, backend.appState, { selected_actor: "actor" });
        compare(backend.inspectedLighting, "");
        compare(inspector.settingsVisible, false);
    }
    function test_dragLightingOntoSceneInspector() {
        panel.visible = false;
        const editor = createTemporaryObject(editorFactory, test);
        verify(editor !== null);
        const inspector = findChild(editor, "inspector");
        backend.selectScene("one");
        const tile = findChild(editor, "asset-assets/Sunset.blocklighting");
        const field = findChild(inspector, "scene-lighting-field");
        tryVerify(() => tile.visible && field.visible && tile.width > 0 && field.width > 0);
        wait(50);
        grabImage(editor).save("/tmp/blockloom-scene-inspector.png");
        const target = field.mapToItem(tile, field.width / 2, field.height / 2);
        mousePress(tile, tile.width / 2, tile.height / 2);
        compare(backend.inspectedScene, "one");
        mouseMove(tile, tile.width / 2 + 20, tile.height / 2, 20);
        compare(backend.inspectedLighting, "");
        verify(inspector.settingsVisible);
        verify(backend.assetDrag !== null);
        mouseMove(tile, target.x, target.y, 20);
        mouseRelease(tile, target.x, target.y);
        const assigned = calls.find(c => c.command === "set_scene_lighting_asset");
        verify(!!assigned, JSON.stringify({ calls: calls, target: target, field: field.mapToItem(null, 0, 0), tile: tile.mapToItem(null, 0, 0) }));
        compare(assigned.args.path, lightingEntry.path);
        compare(assigned.args.sceneId, "one");
        compare(backend.inspectedScene, "one");
        compare(backend.inspectedLighting, "");
    }
    function test_dropOnHierarchySceneAndSelectAssets() {
        panel.visible = false;
        const editor = createTemporaryObject(editorFactory, test);
        verify(editor !== null);
        const header = findChild(editor, "hierarchy-scene");
        const point = header.mapToItem(null, header.width / 2, header.height / 2);
        verify(header.takeDrop(lightingEntry, point.x, point.y));
        compare(backend.inspectedScene, "one");
        const tray = findChild(editor, "tray");
        tray.selectEntry(lightingEntry);
        compare(backend.inspectedLighting, lightingEntry.path);
        tray.selectEntry({ kind: "scene", path: "assets/Scene 2.blockscene" });
        compare(backend.inspectedScene, "two");
        compare(backend.appState.project.active_scene, "one");
    }
    function test_lightingAssetEdits() {
        panel.page = "lighting"; panel.lightingPath = lightingEntry.path;
        verify(panel.showSection("Sun and ambient"));
        verify(panel.showSection("Shadows"));
        verify(!panel.showSection("Physics"));
        panel.writeLighting({ illuminance: 456 });
        panel.writeLighting({ ambient_brightness: 12 });
        const writes = calls.filter(c => c.command === "write_lighting_asset");
        compare(writes[1].args.lighting.illuminance, 456);
        compare(writes[1].args.lighting.ambient_brightness, 12);
    }
    function test_convertInlineLighting() {
        panel.createLighting();
        compare(calls[0].command, "create_asset");
        compare(calls[1].command, "write_lighting_asset");
        compare(calls[2].command, "set_scene_lighting_asset");
        compare(backend.inspectedLighting, "assets/Scene Lighting.blocklighting");
    }
    function test_trayShowsWhetherAPluginImportIsCurrent() {
        pluginImports = [
            { source: "assets/a.gpl", plugin: "com.example.palette", importer: "gpl", state: "fresh", outputs: [], warnings: [] },
            { source: "assets/b.gpl", plugin: "com.example.palette", importer: "gpl", state: "source_changed", outputs: [], warnings: [] }
        ];
        panel.visible = false;
        const editor = createTemporaryObject(editorFactory, test);
        const tray = findChild(editor, "tray");
        tray.refresh();
        tryVerify(() => tray.staleImports.length === 1);
        compare(tray.staleImports[0].source, "assets/b.gpl");
        verify(!tray.importStale({ path: "assets/a.gpl" }));
        verify(tray.importStale({ path: "assets/b.gpl" }));
        verify(!tray.imported({ path: "assets/other.png" }));
        verify(tray.importText(pluginImports[1]).indexOf("changed") >= 0);
        pluginImports = [];
    }
}
