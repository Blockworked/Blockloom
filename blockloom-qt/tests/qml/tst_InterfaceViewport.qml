import QtQuick
import QtTest
import "../../qml" as Editor

TestCase {
    id: test
    name: "InterfaceViewport"
    visible: true
    width: 1200; height: 800
    when: windowShown
    property var panel: null
    property var calls: []
    property var draft: null
    property var lastReply: null
    property bool deferBegin: false
    property bool deferUpdate: false
    property var pendingBegin: null
    property var pendingUpdate: null
    QtObject {
        id: backend
        property var appState: ({running: false, runtime_embedded: true, project: {world: {interface: {
            widgets: [{element: {id: "back", kind: "Panel"}}, {element: {id: "front", kind: "Label"}}]
        }}}})
        property var assetTargets: []
        property var assetDrag: null
        property string previewFrame: ""
        property string previewLayout: ""
        function invoke(command, args, done, failed) {
            test.calls.push({command: command, args: args});
            if (command === "interface_properties") {
                if (done) done([{path: "element.modal", kinds: ["Panel"]}, {path: "items", kinds: ["List", "Select"]}]);
            } else if (command === "begin_interface_edit") {
                test.draft = JSON.parse(JSON.stringify(appState.project.world.interface));
                if (test.deferBegin) test.pendingBegin = done;
                else if (done) done("draft-token");
            } else if (command === "update_interface_edit") {
                const next = JSON.parse(JSON.stringify(test.draft));
                const w = next.widgets.find(w => w.element.id === args.edit.id);
                const structural = edit => {
                    const target = next.widgets.find(item => item.element.id === edit.id);
                    if (edit.kind === "Create") next.widgets.push(edit.widget);
                    if (edit.kind === "Delete") next.widgets = next.widgets.filter(item => item.element.id !== edit.id);
                    if (edit.kind === "Duplicate") {
                        const copy = JSON.parse(JSON.stringify(target));
                        copy.element.id = edit.new_id;
                        if (edit.offset) copy.element.offset = edit.offset;
                        next.widgets.push(copy);
                    }
                };
                if (args.edit.kind === "Batch") args.edit.edits.forEach(structural); else structural(args.edit);
                if (args.edit.kind === "Move" || args.edit.kind === "Resize") w.element.offset = args.edit.offset;
                if (args.edit.kind === "Resize") w.element.size = args.edit.size;
                if (args.edit.kind === "SetProperty") {
                    const property = args.edit.property;
                    if (property.path === "layout" || property.path === "touch") w[property.path] = property.value;
                    else w.element[property.path.split(".")[1]] = property.value;
                }
                if (args.edit.kind === "Reorder") {
                    const slots = next.widgets.map((item,index) => (item.element.parent || "") === (w.element.parent || "") ? index : -1).filter(index => index >= 0);
                    const siblings = slots.map(index => next.widgets[index]);
                    siblings.splice(args.edit.index,0,siblings.splice(siblings.findIndex(item => item.element.id === w.element.id),1)[0]);
                    slots.forEach((slot,index) => next.widgets[slot] = siblings[index]);
                }
                if (args.edit.kind === "Reparent") {
                    w.element.parent = args.edit.parent;
                    if (args.edit.placement.mode === "Free") {
                        w.element.offset = args.edit.placement.offset;
                        w.element.size = args.edit.placement.size;
                    } else w.element.offset = [0,0];
                }
                const reply = !args.patch ? next : (() => {
                    const before = {}; test.draft.widgets.forEach(w => { before[w.element.id] = JSON.stringify(w); });
                    const rest = JSON.parse(JSON.stringify(next)); rest.widgets = [];
                    return {document: rest, order: next.widgets.map(w => w.element.id),
                            widgets: next.widgets.filter(w => before[w.element.id] !== JSON.stringify(w))};
                })();
                test.lastReply = reply;
                if (test.deferUpdate) test.pendingUpdate = () => done(reply);
                else if (done) done(reply);
            } else if (command === "screen_document") {
                if (done) done({widgets: [{element: {id: "hud", kind: "Panel", offset: [10,10], size: [80,40], anchor: "TopLeft"}}]});
            } else if (command === "commit_interface_edit") {
                appState = {running: false, runtime_embedded: true, sync: {revision: 2}, project: {world: {interface: panel.copy(panel.document)}}};
                if (done) done();
            } else if (done) done();
        }
    }
    Component { id: workspace; Editor.UiDesigner { app: backend } }
    function init() {
        calls = []; deferBegin = false; deferUpdate = false; pendingBegin = null; pendingUpdate = null;
        backend.appState = {running: false, runtime_embedded: true, sync: {revision: 1}, project: {world: {interface: {
            widgets: [{element: {id: "back", kind: "Panel", offset: [200,200], size: [200,200], anchor: "TopLeft"}},
                {element: {id: "front", kind: "Label", offset: [250,270], size: [100,60], anchor: "Center"}}]
        }}}};
        panel = workspace.createObject(test, {width: test.width, height: test.height});
        verify(panel !== null);
        tryVerify(() => calls.some(c => c.command === "preview_interface" && !!c.args.design));
    }
    function cleanup() { panel.destroy(); panel = null; }
    function geometry(revision, generation) {
        return {revision: revision, generation: generation, viewport: [960,720], widgets: [
            {id: "front", size: [100,60], transform: [0,1,-1,0,300,300], visible: true, paint_order: 2, clips: []},
            {id: "back", size: [200,200], transform: [1,0,0,1,300,300], visible: true, paint_order: 1, clips: []}
        ]};
    }
    function test_a_screen_file_is_edited_in_place_of_the_scene() {
        backend.appState = {running: false, runtime_embedded: true, sync: {revision: 1}, project: {
            world: {interface: backend.appState.project.world.interface, screens: [{screen: "assets/ui/Hud.blockui"}]},
            settings: {screens: [{screen: "assets/ui/Hud.blockui"}, {screen: "assets/ui/Menu.blockui"}]}}};
        compare(panel.targets, ["assets/ui/Hud.blockui", "assets/ui/Menu.blockui"]);
        panel.target = "assets/ui/Hud.blockui";
        tryCompare(panel.document.widgets, "length", 1);
        compare(panel.document.widgets[0].element.id, "hud");
        panel.selectedId = "hud";
        deferBegin = true;
        panel.change("content", "Score");
        const begin = calls.filter(c => c.command === "begin_interface_edit").pop();
        compare(begin.args.screen, "assets/ui/Hud.blockui");
        // Switching files drops the draft.
        panel.target = "";
        verify(!panel.gesture);
        tryCompare(panel.document.widgets, "length", 2);
    }
    function test_typed_properties_and_layout_allow_flow_children() {
        const d = panel.copy(panel.document);
        d.widgets[1].element.parent = "back";
        panel.document = d;
        backend.appState.project.world.interface = d;
        panel.selectedId = "front";
        verify(!panel.editable(panel.widget));
        panel.propertyEdit("layout", {width: {Percent: 50}, gap: 12});
        compare(panel.document.widgets[1].layout.width.Percent, 50);
        compare(calls.filter(c => c.command === "commit_interface_edit").length, 1);
        panel.change("content", "Hello");
        compare(panel.document.widgets[1].element.content, "Hello");
        verify(!calls.some(c => c.command === "set_interface"));
    }
    function test_reparent_preserves_canvas_bounds_and_flow_is_explicit() {
        const d = panel.copy(panel.document);
        d.widgets[0].element.kind = "Canvas";
        panel.document = d; backend.appState.project.world.interface = d;
        panel.selectedId = "front";
        const g = geometry(panel.revision, panel.generation);
        g.widgets[0].transform = [1,0,0,1,300,300];
        panel.receiveLayout(JSON.stringify(g));
        panel.reparent("back");
        const edit = calls.find(c => c.command === "update_interface_edit").args.edit;
        compare(edit.kind, "Reparent"); compare(edit.placement.mode, "Free");
        compare(edit.placement.offset, [50,70]); compare(edit.placement.size, [100,60]);
        compare(panel.document.widgets[1].element.parent, "back");
        verify(panel.descendant("front", "back"));
        verify(!panel.descendant("back", "front"));
        panel.reparent("");
        verify(panel.error.indexOf("geometry") >= 0);
        const flow = panel.copy(panel.document); flow.widgets[0].element.kind = "VerticalBox";
        flow.widgets[1].element.parent = "";
        panel.document = flow; backend.appState.project.world.interface = flow;
        panel.reparent("back");
        compare(calls.filter(c => c.command === "update_interface_edit").slice(-1)[0].args.edit.placement.mode, "Flow");
    }
    function test_reparent_uses_canvas_scale_and_safe_area() {
        const d = panel.copy(panel.document);
        d.scale = "ScaleWithSize"; d.reference_size = [480,360]; d.safe_area = [10,20,10,20];
        d.widgets[0].element.kind = "Canvas";
        panel.document = d; backend.appState.project.world.interface = d;
        panel.selectedId = "front";
        const scale = panel.designScale;
        function frame() {
            const g = geometry(panel.revision, panel.generation);
            g.widgets[0].transform = [scale,0,0,scale,10+150*scale,20+140*scale];
            g.widgets[1].transform = [scale,0,0,scale,10+200*scale,20+150*scale];
            panel.receiveLayout(JSON.stringify(g));
        }
        frame(); panel.reparent("back");
        const free = calls.filter(c => c.command === "update_interface_edit").slice(-1)[0].args.edit.placement;
        fuzzyCompare(free.offset[0], 0, 0.001); fuzzyCompare(free.offset[1], 60, 0.001);
        compare(free.size, [100,60]);
        frame(); panel.reparent("");
        const root = calls.filter(c => c.command === "update_interface_edit").slice(-1)[0].args.edit.placement;
        fuzzyCompare(root.offset[0], 100, 0.001); fuzzyCompare(root.offset[1], 110, 0.001);
        compare(root.size, [100,60]);
    }
    function test_reparent_rejects_unrepresentable_transform() {
        panel.selectedId = "front";
        panel.receiveLayout(JSON.stringify(geometry(panel.revision, panel.generation)));
        panel.reparent(""); // Already a root, so no edit.
        const d = panel.copy(panel.document); d.widgets[0].element.kind = "Canvas";
        panel.document = d;
        panel.receiveLayout(JSON.stringify(geometry(panel.revision, panel.generation)));
        panel.reparent("back");
        verify(panel.error.indexOf("transform") >= 0);
        verify(!calls.some(c => c.command === "begin_interface_edit"));
    }
    function test_pick_matches_runtime_order_and_never_saves() {
        panel.receiveLayout(JSON.stringify(geometry(panel.revision, panel.generation)));
        verify(panel.layoutReady);
        const canvas = findChild(panel, "interfaceCanvas");
        mouseClick(canvas, 300, 300);
        compare(panel.selectedId, "front");
        verify(findChild(panel, "interfaceSelection").visible);
        mouseClick(canvas, 390, 390);
        compare(panel.selectedId, "back");
        mouseClick(canvas, 600, 500);
        compare(panel.selectedId, "");
        verify(!calls.some(c => c.command === "set_interface" || c.command === "preview_input"));
    }
    function test_stale_geometry_and_resolution_change_disable_picking() {
        panel.receiveLayout(JSON.stringify(geometry(panel.revision-1, panel.generation)));
        verify(!panel.layoutReady);
        verify(!findChild(panel, "interfacePicking").enabled);
        panel.receiveLayout(JSON.stringify(geometry(panel.revision, panel.generation)));
        verify(panel.layoutReady);
        panel.previewWidth = 1280;
        verify(!panel.layoutReady);
        verify(!findChild(panel, "interfaceSelection").visible);
    }
    function test_tab_exit_cancels_preview() {
        panel.visible = false;
        verify(calls.some(c => c.command === "preview_interface" && !c.args.design));
    }
    function test_screen_isolation_invalidates_geometry_without_saving() {
        panel.selectedId = "front";
        panel.receiveLayout(JSON.stringify(geometry(panel.revision, panel.generation)));
        verify(panel.layoutReady);
        const oldRevision = panel.revision;
        panel.screenId = "back";
        panel.receiveLayout(JSON.stringify(geometry(oldRevision, panel.generation)));
        verify(!panel.layoutReady);
        compare(panel.selectedId, "");
        compare(panel.screenWidgets.length, 1);
        const revision = panel.revision;
        tryVerify(() => panel.revision > revision);
        compare(calls[calls.length - 1].args.design.screen, "back");
        compare(calls[calls.length - 1].args.design.document.widgets.length, 2);
        verify(!calls.some(c => c.command === "set_interface" || c.command === "preview_input"));
        panel.document = {widgets: [{element: {id: "front", kind: "Label"}}]};
        compare(panel.screenId, "");
    }
    function test_screen_membership_follows_nested_parents_and_ids() {
        panel.document = {widgets: [
            {element: {id: "child", parent: "parent"}},
            {element: {id: "front"}},
            {element: {id: "parent", parent: "back"}},
            {element: {id: "back"}}
        ]};
        panel.selectedId = "child";
        panel.screenId = "back";
        compare(panel.selectedId, "child");
        compare(panel.screenWidgets.map(w => w.element.id).join(","), "child,parent,back");
        panel.screenId = "front";
        compare(panel.selectedId, "");
        compare(panel.screenWidgets.length, 1);
        panel.screenId = "";
        compare(panel.screenWidgets.length, 4);
    }
    function test_move_previews_and_commits_once_on_release() {
        panel.receiveLayout(JSON.stringify(geometry(panel.revision, panel.generation)));
        const canvas = findChild(panel, "interfaceCanvas");
        mousePress(canvas,390,390);
        mouseMove(canvas,410,420);
        verify(panel.gesture !== null);
        fuzzyCompare(panel.document.widgets[0].element.offset[0],220,1.5);
        fuzzyCompare(panel.document.widgets[0].element.offset[1],230,1.5);
        verify(!calls.some(c => c.command === "commit_interface_edit" || c.command === "set_interface"));
        verify(findChild(panel,"interfacePicking").enabled);
        mouseMove(canvas,430,440);
        mouseRelease(canvas,430,440);
        compare(panel.gesture, null);
        compare(calls.filter(c => c.command === "begin_interface_edit").length, 1);
        compare(calls.filter(c => c.command === "commit_interface_edit").length, 1);
        fuzzyCompare(panel.document.widgets[0].element.offset[0],240,1.5);
        fuzzyCompare(panel.document.widgets[0].element.offset[1],250,1.5);
    }
    function test_resize_uses_runtime_transform_and_escape_discards() {
        panel.receiveLayout(JSON.stringify(geometry(panel.revision, panel.generation)));
        panel.selectedId = "front";
        verify(panel.startEdit("Resize",300,300));
        panel.dragEdit(300,320);
        compare(panel.document.widgets[1].element.size.join(","), "120,60");
        compare(panel.document.widgets[1].element.offset.join(","), "250,280");
        keyClick(Qt.Key_Escape);
        compare(panel.gesture,null);
        compare(panel.document.widgets[1].element.size.join(","), "100,60");
        verify(calls.some(c => c.command === "cancel_interface_edit"));
        verify(!calls.some(c => c.command === "commit_interface_edit" || c.command === "set_interface"));
    }
    function test_resize_handle_retains_grab_during_preview() {
        panel.receiveLayout(JSON.stringify(geometry(panel.revision, panel.generation)));
        panel.selectedId = "back";
        const handle = findChild(panel,"interfaceResizeHandle");
        verify(handle.visible);
        mousePress(handle,handle.width/2,handle.height/2);
        mouseMove(handle,handle.width/2+30,handle.height/2+20);
        verify(panel.gesture !== null);
        verify(handle.visible);
        fuzzyCompare(panel.document.widgets[0].element.size[0],230,1.5);
        fuzzyCompare(panel.document.widgets[0].element.size[1],220,1.5);
        mouseRelease(handle,handle.width/2+30,handle.height/2+20);
        compare(calls.filter(c => c.command === "commit_interface_edit").length,1);
    }
    function test_nudge_groups_repeats_and_multiple_arrow_keys() {
        panel.selectedId = "back"; panel.forceActiveFocus(); panel.snapGrid = true;
        keyPress(Qt.Key_Right); keyPress(Qt.Key_Right); keyPress(Qt.Key_Down,Qt.ShiftModifier);
        compare(panel.document.widgets[0].element.offset,[202,210]);
        compare(calls.filter(c=>c.command === "begin_interface_edit").length,1);
        compare(calls.filter(c=>c.command === "commit_interface_edit").length,0);
        keyRelease(Qt.Key_Right);
        compare(calls.filter(c=>c.command === "commit_interface_edit").length,0);
        keyRelease(Qt.Key_Down,Qt.ShiftModifier);
        compare(calls.filter(c=>c.command === "commit_interface_edit").length,1);
        compare(panel.gesture,null);
        verify(!calls.some(c=>c.command === "set_interface"));
    }
    function test_nudge_delayed_reply_escape_and_focus_loss() {
        panel.selectedId = "back"; panel.forceActiveFocus(); deferBegin = true;
        keyPress(Qt.Key_Left); keyPress(Qt.Key_Up); keyRelease(Qt.Key_Left); keyRelease(Qt.Key_Up);
        verify(panel.gesture.released); compare(calls.filter(c=>c.command === "commit_interface_edit").length,0);
        pendingBegin("draft-token"); compare(panel.document.widgets[0].element.offset,[199,199]);
        compare(calls.filter(c=>c.command === "commit_interface_edit").length,1);
        deferBegin = false;
        keyPress(Qt.Key_Right); keyClick(Qt.Key_Escape); keyRelease(Qt.Key_Right);
        compare(panel.document.widgets[0].element.offset,[199,199]); compare(panel.gesture,null);
        keyPress(Qt.Key_Right);
        findChild(panel,"interfaceLater").forceActiveFocus();
        compare(panel.gesture,null); compare(panel.document.widgets[0].element.offset,[199,199]);
    }
    function test_nudge_rejects_flow_and_inspector_focus() {
        panel.selectedId = "back";
        findChild(panel,"interfaceLater").forceActiveFocus();
        keyClick(Qt.Key_Right);
        verify(!calls.some(c=>c.command === "begin_interface_edit"));
        const d = panel.copy(panel.document); d.widgets[1].element.parent = "back";
        panel.document = d; panel.selectedId = "front"; panel.forceActiveFocus();
        keyClick(Qt.Key_Left); keyClick(Qt.Key_Right,Qt.ControlModifier);
        verify(!calls.some(c=>c.command === "begin_interface_edit"));
    }
    function test_sibling_order_controls_use_typed_transaction_and_keep_selection() {
        panel.selectedId = "back";
        verify(!findChild(panel,"interfaceEarlier").enabled);
        verify(findChild(panel,"interfaceLater").enabled);
        mouseClick(findChild(panel,"interfaceLater"));
        compare(panel.document.widgets.map(w=>w.element.id),["front","back"]);
        compare(panel.selectedId,"back");
        verify(!findChild(panel,"interfaceLater").enabled);
        verify(findChild(panel,"interfaceEarlier").enabled);
        compare(calls.filter(c=>c.command === "commit_interface_edit").length,1);
        const edit = calls.find(c=>c.command === "update_interface_edit").args.edit;
        compare(edit,{kind:"Reorder",id:"back",index:1});
        verify(!calls.some(c=>c.command === "set_interface"));
    }
    function test_nudge_reopens_release_while_update_is_pending() {
        deferUpdate = true; panel.selectedId = "back"; panel.forceActiveFocus();
        keyClick(Qt.Key_Right);
        verify(panel.gesture.released);
        keyPress(Qt.Key_Right);
        verify(!panel.gesture.released);
        deferUpdate = false; pendingUpdate();
        compare(panel.document.widgets[0].element.offset,[202,200]);
        compare(calls.filter(c=>c.command === "commit_interface_edit").length,0);
        keyRelease(Qt.Key_Right);
        compare(calls.filter(c=>c.command === "commit_interface_edit").length,1);
    }
    function test_create_duplicate_and_delete_use_typed_transactions_and_select_the_result() {
        panel.add("Button", 20, 20);
        let edit = calls.find(c=>c.command === "update_interface_edit").args.edit;
        compare(edit.kind, "Create");
        compare(edit.widget.element.id, "button1");
        compare(panel.selectedId, "button1");
        compare(panel.document.widgets.length, 3);
        panel.selectedId = "back";
        panel.duplicateSelected();
        edit = calls.filter(c=>c.command === "update_interface_edit").pop().args.edit;
        compare(edit, {kind:"Duplicate", id:"back", new_id:"back-copy", offset:[216,216]});
        compare(panel.selectedId, "back-copy");
        panel.removeSelected();
        compare(panel.selectedId, "");
        compare(panel.document.widgets.map(w=>w.element.id), ["back","front","button1"]);
        compare(calls.filter(c=>c.command === "commit_interface_edit").length, 3);
        verify(!calls.some(c=>c.command === "set_interface"));
    }
    function test_hierarchy_is_a_searchable_collapsible_tree() {
        const d = {widgets:[{element:{id:"menu"}}, {element:{id:"title",parent:"menu",content:"Hello"}}, {element:{id:"play",parent:"menu"}}, {element:{id:"hud"}}]};
        panel.document = d;
        compare(panel.treeRows.map(r=>r.id+":"+r.depth), ["menu:0","title:1","play:1","hud:0"]);
        panel.toggleCollapsed("menu");
        compare(panel.treeRows.map(r=>r.id), ["menu","hud"]);
        panel.search = "hello";
        compare(panel.treeRows.map(r=>r.id), ["menu","title"]);
        panel.search = "";
        panel.toggleCollapsed("menu");
        compare(panel.treeRows.length, 4);
    }
    function test_editor_hide_is_sent_with_the_preview_and_never_saved() {
        calls = [];
        panel.toggleHidden("front");
        tryVerify(() => calls.some(c => c.command === "preview_interface" && !!c.args.design));
        const design = calls.filter(c => c.command === "preview_interface").pop().args.design;
        compare(design.hidden, ["front"]);
        compare(design.document.widgets.map(w => w.element.id), ["back", "front"]);
        panel.toggleHidden("front");
        compare(panel.hiddenList, []);
        verify(!calls.some(c => c.command === "set_interface"));
    }
    function test_multiselection_deletes_and_duplicates_as_one_batch() {
        panel.selectOnly("back");
        panel.toggleSelected("front");
        compare(panel.selectionIds, ["back", "front"]);
        panel.duplicateSelected();
        let edit = calls.filter(c=>c.command === "update_interface_edit").pop().args.edit;
        compare(edit.kind, "Batch");
        compare(edit.edits.map(e=>e.id+">"+e.new_id), ["back>back-copy", "front>front-copy"]);
        compare(calls.filter(c=>c.command === "commit_interface_edit").length, 1);
        panel.removeSelected();
        edit = calls.filter(c=>c.command === "update_interface_edit").pop().args.edit;
        compare(edit.kind, "Batch");
        verify(edit.edits.every(e=>e.kind === "Delete"));
        panel.toggleSelected("front");
        panel.toggleSelected("front");
        compare(panel.selectionIds, panel.selectedId ? [panel.selectedId] : []);
    }
    function test_marquee_selects_unlocked_widgets_whose_centers_fall_inside() {
        panel.receiveLayout(JSON.stringify(geometry(panel.revision, panel.generation)));
        panel.toggleLock("front");
        panel.finishMarquee({x0: 0, y0: 0, x1: 960, y1: 720});
        compare(panel.selectionIds, ["back"]);
        panel.toggleLock("front");
        panel.finishMarquee({x0: 0, y0: 0, x1: 960, y1: 720});
        compare(panel.selectionIds.length, 2);
        panel.finishMarquee({x0: 0, y0: 0, x1: 10, y1: 10});
        compare(panel.selectionIds, []);
    }
    function test_align_and_distribute_send_one_batch_of_moves() {
        const d = {widgets: [
            {element: {id: "a", kind: "Panel", offset: [0,0], size: [100,50], anchor: "TopLeft"}},
            {element: {id: "b", kind: "Panel", offset: [200,30], size: [100,50], anchor: "TopLeft"}},
            {element: {id: "c", kind: "Panel", offset: [300,60], size: [100,50], anchor: "TopLeft"}}]};
        panel.document = d; backend.appState.project.world.interface = d;
        const box = (id, x, y) => ({id: id, size: [100,50], transform: [1,0,0,1,x+50,y+25], visible: true, paint_order: 1, clips: []});
        panel.receiveLayout(JSON.stringify({revision: panel.revision, generation: panel.generation, viewport: [960,720], widgets: [box("a",0,0), box("b",200,30), box("c",300,60)]}));
        panel.selectOnly("a"); panel.toggleSelected("b"); panel.toggleSelected("c");
        verify(panel.arrange("top"));
        let edit = calls.filter(c=>c.command === "update_interface_edit").pop().args.edit;
        compare(edit.kind, "Batch");
        compare(edit.edits.map(e=>e.id+":"+e.offset[1]), ["b:0", "c:0"]);
        compare(calls.filter(c=>c.command === "commit_interface_edit").length, 1);
        panel.receiveLayout(JSON.stringify({revision: panel.revision, generation: panel.generation, viewport: [960,720], widgets: [box("a",0,0), box("b",200,0), box("c",300,0)]}));
        verify(panel.arrange("hdist"));
        edit = calls.filter(c=>c.command === "update_interface_edit").pop().args.edit;
        compare(edit.kind, "Move");
        compare(edit.id, "b"); compare(edit.offset[0], 150);
    }
    function test_content_style_and_document_options_use_typed_transactions() {
        panel.selectedId = "front";
        panel.extra("tooltip", "Hi");
        let edit = calls.filter(c=>c.command === "update_interface_edit").pop().args.edit;
        compare(edit, {kind:"SetProperty", id:"front", property:{path:"tooltip", value:"Hi"}});
        panel.extra("bindings", []);
        panel.structuralEdit({kind:"SetDocument", theme:"Light"}, panel.selectedId, []);
        edit = calls.filter(c=>c.command === "update_interface_edit").pop().args.edit;
        compare(edit.kind, "SetDocument");
        compare(panel.selectedId, "front");
        verify(!calls.some(c=>c.command === "set_interface"));
    }
    function test_style_classes_are_saved_and_deleted_as_one_batch() {
        const d = {styles: {}, widgets: [{element: {id: "a"}, style: {normal: {background: "#102030"}}}, {element: {id: "b"}, class: "title"}]};
        panel.document = d; backend.appState.project.world.interface = d;
        panel.selectedId = "a";
        panel.saveClass("title");
        let edit = calls.filter(c=>c.command === "update_interface_edit").pop().args.edit;
        compare(edit.kind, "Batch");
        compare(edit.edits[0], {kind:"SetClass", name:"title", styles:{normal:{background:"#102030"}}});
        compare(edit.edits[1].property, {path:"class", value:"title"});
        panel.deleteClass("title");
        edit = calls.filter(c=>c.command === "update_interface_edit").pop().args.edit;
        compare(edit.edits.map(e=>e.kind), ["SetClass", "SetProperty"]);
        compare(edit.edits[1].id, "b");
        verify(!calls.some(c=>c.command === "set_interface"));
    }
    function test_safe_area_and_reference_overlays_are_editor_only_toggles() {
        verify(!panel.showSafeArea && !panel.showReference);
        mouseClick(findChild(panel, "interfaceSafeArea"));
        verify(panel.showSafeArea);
        panel.showReference = true;
        verify(!calls.some(c => c.command === "set_interface" || c.command === "begin_interface_edit"));
    }
    function test_events_and_bindings_edit_through_typed_properties() {
        panel.selectedId = "front";
        panel.addAction({on: "Click", run: {Broadcast: {message: "start"}}});
        let edit = calls.filter(c=>c.command === "update_interface_edit").pop().args.edit;
        compare(edit, {kind:"SetProperty", id:"front", property:{path:"actions", value:[{on:"Click", run:{Broadcast:{message:"start"}}}]}});
        compare(panel.describeAction({on:"Change", run:{SetVariable:{actor:"", name:"vol", value:"$value"}}}), "Change: set vol to $value");
        compare(panel.describeBinding({property:"Text", source:{Variable:{actor:"", name:"score"}}, two_way:false}), "Text <- score");
        panel.removeBinding(0);
        verify(!calls.some(c=>c.command === "set_interface"));
    }
    function test_exposed_properties_and_slots_read_and_write_through_typed_edits() {
        const d = {widgets:[{element:{id:"a.card",content:"Card"}, instance_of:"card"}, {element:{id:"a.title",parent:"a.card",content:"Hello"}}],
            prefabs:{card:[{element:{id:"card"}}, {element:{id:"title",parent:"card"}}]},
            exports:{card:[{name:"title",widget:"title",path:"element.content",slot:false},{name:"body",widget:"card",path:"",slot:true}]}};
        panel.document = d; backend.appState.project.world.interface = d; panel.selectedId = "a.card";
        compare(panel.exposedRows().map(r => r.name + ":" + r.slot + ":" + r.value), ["title:false:Hello", "body:true:"]);
        panel.setExposed("title", "Bye");
        let edit = calls.filter(c=>c.command === "update_interface_edit").pop().args.edit;
        compare(edit, {kind:"SetExposed", instance:"a.card", name:"title", value:"Bye"});
        verify(!calls.some(c=>c.command === "set_interface"));
    }
    function test_zoom_keeps_the_point_under_the_pointer_and_fit_restores_the_view() {
        panel.fitView();
        const fit = panel.zoom;
        const before = panel.stageToCanvas(0, 200);
        panel.zoomAt(200, 150, 2);
        fuzzyCompare(panel.zoom, Math.min(8, fit * 2), 0.0001);
        fuzzyCompare(panel.stageToCanvas(0, 200), before, 0.001);
        panel.actualSize();
        compare(panel.zoom, 1);
        compare(panel.panX, 0);
        panel.fitView();
        fuzzyCompare(panel.zoom, fit, 0.0001);
        verify(!calls.some(c => c.command === "set_interface" || c.command === "begin_interface_edit"));
    }
    function test_variants_edit_through_typed_properties() {
        panel.selectedId = "front";
        panel.addVariant({min_width: null, max_width: 600, min_height: null, max_height: null}, false, false);
        let edit = calls.filter(c=>c.command === "update_interface_edit").pop().args.edit;
        compare(edit.property.path, "variants");
        compare(edit.property.value[0].visible, false);
        compare(panel.describeVariant({when:{max_width:600}, visible:false}), "w <= 600: hidden");
        compare(panel.describeVariant({when:{}, layout:{}}), "any size: own layout");
        verify(!calls.some(c=>c.command === "set_interface"));
    }
    function test_animations_edit_whole_through_set_animation() {
        panel.selectedId = "front";
        const d = panel.copy(panel.document);
        d.animations = {pulse: {duration: 1, looping: false, tracks: []}};
        panel.document = d; backend.appState.project.world.interface = d;
        compare(panel.animationNames(), ["pulse"]);
        panel.addKey("pulse", "front", "Width", "0.5", "120", "EaseIn");
        let edit = calls.filter(c=>c.command === "update_interface_edit").pop().args.edit;
        compare(edit.kind, "SetAnimation");
        compare(edit.name, "pulse");
        compare(edit.animation.tracks, [{widget:"front", property:"Width", keys:[{time:0.5, value:120, ease:"EaseIn"}]}]);
        // A color track keeps its text, and a key past the end stretches the animation.
        panel.cancelEdit();
        panel.addKey("pulse", "front", "Background", "2", "#ff000080", "Linear");
        edit = calls.filter(c=>c.command === "update_interface_edit").pop().args.edit;
        compare(edit.animation.duration, 2);
        compare(edit.animation.tracks[0].keys[0].value, "#ff000080");
        compare(panel.describeTrack({widget:"front", property:"Width", keys:[{}, {}]}), "front Width (2 keys)");
        compare(panel.describeAction({on:"Click", run:{PlayAnimation:{name:"pulse"}}}), "Click: play pulse");
        verify(!calls.some(c=>c.command === "set_interface"));
    }
    function test_animation_preview_scrubs_in_the_runtime_and_pauses_editing() {
        panel.selectedId = "front";
        const d = panel.copy(panel.document);
        d.animations = {fade: {duration: 2, looping: false, tracks: []}};
        panel.document = d; backend.appState.project.world.interface = d;
        verify(panel.editable(panel.widget));
        compare(panel.animatableProps.indexOf("Opacity") >= 0, true);
        compare(panel.animatableProps.indexOf("Rotation") >= 0, true);
        panel.previewAnimation("fade", 0.5);
        verify(panel.animPreviewing);
        verify(!panel.editable(panel.widget));
        panel.requestPreview();
        let design = calls.filter(c => c.command === "preview_interface").pop().args.design;
        compare(design.animation, {name: "fade", time: 0.5});
        panel.previewAnimation("fade", 1.5);
        panel.requestPreview();
        design = calls.filter(c => c.command === "preview_interface").pop().args.design;
        compare(design.animation.time, 1.5);
        panel.stopAnimationPreview();
        panel.requestPreview();
        design = calls.filter(c => c.command === "preview_interface").pop().args.design;
        compare(design.animation, null);
        verify(panel.editable(panel.widget));
        verify(!calls.some(c => c.command === "set_interface" || c.command === "begin_interface_edit"));
    }
    function test_generated_property_form_formats_and_parses_by_type() {
        compare(panel.formatProperty("range", [0, 100]), "0, 100");
        compare(panel.parseProperty("range", "5, 10"), [5, 10]);
        compare(panel.formatProperty("lines", ["a", "b"]), "a\nb");
        compare(panel.parseProperty("lines", "a\nb"), ["a", "b"]);
        compare(panel.parseProperty("lines", ""), []);
        compare(panel.parseProperty("int", " 3 "), 3);
        compare(panel.parseProperty("int", ""), null);
        compare(panel.formatProperty("layout", null), "null");
        compare(panel.parseProperty("layout", "null"), null);
        compare(panel.parseProperty("actions", '[{"on":"Click"}]'), [{on: "Click"}]);
        let failed = false;
        try { panel.parseProperty("range", "1"); } catch (e) { failed = true; }
        verify(failed);
        panel.selectedId = "front";
        compare(panel.propertyValue("element.id"), "front");
        panel.propertyEdit("element.content", "Hi");
        const edit = calls.filter(c=>c.command === "update_interface_edit").pop().args.edit;
        compare(edit.property, {path: "element.content", value: "Hi"});
    }
    function test_guides_are_editor_only_and_snap_targets_follow_the_frame() {
        compare(panel.guides.length, 0);
        const a = panel.addGuide(0, 100);
        const b = panel.addGuide(1, 40);
        compare(panel.guides.length, 2);
        panel.moveGuide(a, 120);
        compare(panel.guides[a].pos, 120);
        // Frame: scale 2 at an origin of (10, 20); guides land in frame units.
        compare(panel.guideTargets([2, 0, 0, 2, 10, 20], 0), [55]);
        compare(panel.guideTargets([2, 0, 0, 2, 10, 20], 1), [10]);
        // A rotated frame gets none.
        compare(panel.guideTargets([0, 1, -1, 0, 0, 0], 0), []);
        compare(panel.stageToCanvas(0, panel.canvasToStage(0, 300)), 300);
        panel.removeGuide(b);
        compare(panel.guides.length, 1);
        mouseClick(findChild(panel, "interfaceRulers"));
        verify(panel.showRulers);
        verify(!calls.some(c => c.command === "set_interface" || c.command === "begin_interface_edit"));
    }
    function test_locked_widgets_are_not_picked_or_edited_but_nothing_is_saved() {
        panel.selectedId = "back";
        verify(panel.editable(panel.widget));
        panel.toggleLock("back");
        verify(!panel.editable(panel.widget));
        panel.receiveLayout(JSON.stringify(geometry(panel.revision, panel.generation)));
        compare(panel.pickable.map(b=>b.id), ["front"]);
        panel.toggleLock("back");
        verify(panel.editable(panel.widget));
        verify(!calls.some(c=>c.command === "set_interface" || c.command === "begin_interface_edit"));
    }
    function test_flow_sibling_reorder_keeps_other_tree_slots() {
        const d = {widgets:[{element:{id:"root",kind:"VerticalBox"}}, {element:{id:"a",parent:"root"}}, {element:{id:"other"}}, {element:{id:"b",parent:"root"}}]};
        panel.document = d; backend.appState.project.world.interface = d; panel.selectedId = "a";
        verify(!panel.editable(panel.widget));
        mouseClick(findChild(panel,"interfaceLater"));
        compare(panel.document.widgets.map(w=>w.element.id),["root","b","other","a"]);
        compare(panel.selectedId,"a");
        compare(calls.filter(c=>c.command === "commit_interface_edit").length,1);
    }
    function test_all_resize_handles_data() {
        return [
            {tag:"TopLeft", direction:{x:-1,y:-1}, size:[190,180], offset:[210,220]},
            {tag:"Top", direction:{x:0,y:-1}, size:[200,180], offset:[200,220]},
            {tag:"TopRight", direction:{x:1,y:-1}, size:[210,180], offset:[200,220]},
            {tag:"Right", direction:{x:1,y:0}, size:[210,200], offset:[200,200]},
            {tag:"BottomRight", direction:{x:1,y:1}, size:[210,220], offset:[200,200]},
            {tag:"Bottom", direction:{x:0,y:1}, size:[200,220], offset:[200,200]},
            {tag:"BottomLeft", direction:{x:-1,y:1}, size:[190,220], offset:[210,200]},
            {tag:"Left", direction:{x:-1,y:0}, size:[190,200], offset:[210,200]}
        ];
    }
    function test_all_resize_handles(data) {
        panel.receiveLayout(JSON.stringify(geometry(panel.revision,panel.generation)));
        panel.selectedId = "back";
        const handle = findChild(panel,data.tag === "BottomRight" ? "interfaceResizeHandle" : "interfaceResize"+data.tag);
        verify(handle.visible);
        mousePress(handle,handle.width/2,handle.height/2);
        mouseMove(handle,handle.width/2+10,handle.height/2+20);
        verify(panel.gesture !== null);
        verify(handle.visible);
        for (let i=0;i<2;++i) {
            fuzzyCompare(panel.document.widgets[0].element.size[i],data.size[i],1.5);
            fuzzyCompare(panel.document.widgets[0].element.offset[i],data.offset[i],1.5);
        }
        mouseRelease(handle,handle.width/2+10,handle.height/2+20);
        compare(calls.filter(c => c.command === "commit_interface_edit").length,1);
        verify(!calls.some(c => c.command === "set_interface"));
    }
    function test_left_resize_anchor_and_minimum_size() {
        const d = panel.copy(panel.document);
        d.widgets[0].element.anchor = "BottomRight";
        panel.document = d; backend.appState.project.world.interface = d;
        panel.receiveLayout(JSON.stringify(geometry(panel.revision,panel.generation)));
        panel.selectedId = "back";
        verify(panel.startEdit("Resize",200,300,{x:-1,y:0}));
        panel.dragEdit(210,330);
        compare(panel.document.widgets[0].element.size,[190,200]);
        compare(panel.document.widgets[0].element.offset,[200,200]);
        panel.dragEdit(700,300);
        compare(panel.document.widgets[0].element.size,[1,200]);
        compare(panel.document.widgets[0].element.offset,[200,200]);
        panel.cancelEdit();
    }
    function test_resize_in_transformed_parent_keeps_opposite_corner() {
        const d = panel.copy(panel.document);
        d.widgets[0].element.kind = "Canvas";
        d.widgets[1].element.parent = "back";
        d.widgets[1].layout = {absolute:true};
        panel.document = d; backend.appState.project.world.interface = d;
        const g = geometry(panel.revision,panel.generation);
        g.widgets[0].transform = [0,2,-2,0,300,300];
        g.widgets[1].transform = [0,2,-2,0,300,300];
        panel.receiveLayout(JSON.stringify(g)); panel.selectedId = "front";
        compare(panel.resizeCursor({x:0,y:-1}),Qt.SizeHorCursor);
        verify(panel.startEdit("Resize",300,300,{x:-1,y:-1}));
        panel.dragEdit(260,320);
        compare(panel.document.widgets[1].element.size,[90,40]);
        compare(panel.document.widgets[1].element.offset,[260,290]);
        panel.cancelEdit();
    }
    function test_grid_move_resize_and_shift_bypass() {
        panel.snapGrid = true; panel.snapStep = 8;
        panel.receiveLayout(JSON.stringify(geometry(panel.revision,panel.generation)));
        panel.selectedId = "back";
        verify(panel.startEdit("Move",300,300));
        panel.dragEdit(311,314);
        compare(panel.document.widgets[0].element.offset,[208,216]);
        panel.dragEdit(311,314,Qt.ShiftModifier);
        compare(panel.document.widgets[0].element.offset,[211,214]);
        panel.cancelEdit();
        panel.receiveLayout(JSON.stringify(geometry(panel.revision,panel.generation)));
        verify(panel.startEdit("Resize",200,200,{x:-1,y:-1}));
        panel.dragEdit(211,214);
        compare(panel.document.widgets[0].element.size,[192,184]);
        compare(panel.document.widgets[0].element.offset,[208,216]);
        panel.finishEdit();
        compare(calls.filter(c => c.command === "commit_interface_edit").length,1);
        compare(panel.snapLines.length,0);
    }
    function test_alignment_uses_frozen_siblings_and_guides() {
        panel.snapAlign = true;
        panel.receiveLayout(JSON.stringify(geometry(panel.revision,panel.generation)));
        panel.selectedId = "back";
        verify(panel.startEdit("Move",300,300));
        panel.dragEdit(369,300);
        compare(panel.document.widgets[0].element.offset,[270,200]);
        verify(panel.snapLines.some(line => line.a.x === 270 && line.b.x === 270));
        verify(findChild(panel,"interfaceSelection").visible);
        verify(!panel.layoutReady);
        panel.dragEdit(369,300,Qt.ShiftModifier);
        compare(panel.document.widgets[0].element.offset,[269,200]);
        compare(panel.snapLines.length,0);
        panel.cancelEdit();
        panel.receiveLayout(JSON.stringify(geometry(panel.revision,panel.generation)));
        verify(panel.startEdit("Resize",200,300,{x:-1,y:0}));
        panel.dragEdit(269,300);
        compare(panel.document.widgets[0].element.size,[130,200]);
        compare(panel.document.widgets[0].element.offset,[270,200]);
        verify(panel.snapLines.length > 0);
        panel.cancelEdit(); compare(panel.snapLines.length,0);
        compare(calls.filter(c => c.command === "commit_interface_edit").length,0);
    }
    function test_snapping_in_parent_coordinates_and_screen_tolerance() {
        const d = panel.copy(panel.document);
        d.widgets[0].element.kind = "Canvas";
        d.widgets[1].element.parent = "back";
        d.widgets[1].layout = {absolute:true};
        panel.document = d; backend.appState.project.world.interface = d;
        const g = geometry(panel.revision,panel.generation);
        g.widgets[0].transform = [0,2,-2,0,300,300];
        g.widgets[1].transform = [0,2,-2,0,300,300];
        panel.snapGrid = true; panel.snapStep = 8;
        panel.receiveLayout(JSON.stringify(g)); panel.selectedId = "front";
        verify(panel.startEdit("Move",300,300)); panel.dragEdit(280,322);
        compare(panel.document.widgets[1].element.offset,[264,280]); panel.cancelEdit();
        d.widgets[1].element.parent = "";
        panel.document = d; backend.appState.project.world.interface = d;
        panel.receiveLayout(JSON.stringify(geometry(panel.revision,panel.generation)));
        panel.selectedId = "back"; panel.snapGrid = false; panel.snapAlign = true;
        panel.zoom = 2;
        verify(panel.startEdit("Move",300,300)); panel.dragEdit(366,300);
        compare(panel.document.widgets[0].element.offset[0],266); // Four logical pixels exceed six screen pixels.
        panel.dragEdit(368,300); compare(panel.document.widgets[0].element.offset[0],270);
        panel.cancelEdit();
    }
    function test_resize_grid_preserves_inactive_dimension_and_clamped_edge() {
        panel.snapGrid = true; panel.snapStep = 8;
        const d = panel.copy(panel.document); d.widgets[0].element.size = [203,201];
        panel.document = d; backend.appState.project.world.interface = d;
        const g = geometry(panel.revision,panel.generation); g.widgets[1].size = [203,201];
        panel.receiveLayout(JSON.stringify(g)); panel.selectedId = "back";
        verify(panel.startEdit("Resize",300,200,{x:0,y:-1})); panel.dragEdit(330,208);
        compare(panel.document.widgets[0].element.size,[203,192]);
        compare(panel.document.widgets[0].element.offset,[200,209]);
        panel.dragEdit(300,1000);
        compare(panel.document.widgets[0].element.size,[203,1]);
        compare(panel.document.widgets[0].element.offset,[200,400]);
        panel.cancelEdit();
    }
    function test_resize_limits_preserve_opposite_corner_with_grid() {
        const d = panel.copy(panel.document); d.widgets[0].layout = {min_size:[80,60],max_size:[240,230]};
        panel.document = d; backend.appState.project.world.interface = d;
        panel.snapGrid = true; panel.snapStep = 8;
        panel.receiveLayout(JSON.stringify(geometry(panel.revision,panel.generation))); panel.selectedId = "back";
        verify(panel.startEdit("Resize",200,200,{x:-1,y:-1}));
        panel.dragEdit(700,700);
        compare(panel.document.widgets[0].element.size,[80,60]);
        compare(panel.document.widgets[0].element.offset,[320,340]);
        panel.dragEdit(-300,-300);
        compare(panel.document.widgets[0].element.size,[240,230]);
        compare(panel.document.widgets[0].element.offset,[160,170]);
        panel.cancelEdit();
    }
    function test_alignment_excludes_hidden_and_other_parent_widgets() {
        panel.snapAlign = true;
        const d = panel.copy(panel.document); d.widgets[1].element.parent = "missing";
        panel.document = d;
        panel.receiveLayout(JSON.stringify(geometry(panel.revision,panel.generation)));
        panel.selectedId = "back";
        verify(panel.startEdit("Move",300,300)); panel.dragEdit(369,300);
        compare(panel.document.widgets[0].element.offset,[269,200]); panel.cancelEdit();
        const g = geometry(panel.revision,panel.generation); g.widgets[0].visible = false;
        panel.receiveLayout(JSON.stringify(g));
        verify(panel.startEdit("Move",300,300)); panel.dragEdit(369,300);
        compare(panel.document.widgets[0].element.offset,[269,200]); panel.cancelEdit();
    }
    function test_inspector_uses_typed_edit_and_flow_widgets_are_disabled() {
        panel.selectedId = "back";
        panel.editDimension(0,123);
        compare(panel.document.widgets[0].element.offset[0],123);
        verify(calls.some(c => c.command === "update_interface_edit" && c.args.edit.kind === "Move"));
        verify(!calls.some(c => c.command === "set_interface"));
        const next = panel.copy(panel.document);
        next.widgets[1].element.parent = "back";
        panel.document = next;
        panel.selectedId = "front";
        verify(!panel.editable(panel.widget));
        verify(!panel.startEdit("Move",null,null));
    }
    function test_screen_and_viewport_changes_cancel_gestures() {
        panel.receiveLayout(JSON.stringify(geometry(panel.revision, panel.generation)));
        panel.selectedId = "back";
        verify(panel.startEdit("Move",390,390));
        panel.dragEdit(410,410);
        panel.previewWidth = 1280;
        compare(panel.gesture,null);
        compare(panel.document.widgets[0].element.offset.join(","),"200,200");
        verify(calls.some(c => c.command === "cancel_interface_edit"));
    }

    function test_release_before_begin_reply_flushes_final_edit() {
        deferBegin = true;
        panel.receiveLayout(JSON.stringify(geometry(panel.revision,panel.generation)));
        panel.selectedId = "back";
        verify(panel.startEdit("Move",300,300));
        panel.dragEdit(320,330);
        panel.dragEdit(340,350);
        panel.finishEdit();
        verify(!calls.some(c => c.command === "update_interface_edit"));
        pendingBegin("draft-token");
        compare(panel.gesture,null);
        compare(panel.document.widgets[0].element.offset.join(","),"240,250");
        compare(calls.filter(c => c.command === "update_interface_edit").length,1);
        compare(calls.filter(c => c.command === "commit_interface_edit").length,1);
    }
    function test_inflight_update_coalesces_and_cancel_ignores_reply() {
        deferUpdate = true;
        panel.receiveLayout(JSON.stringify(geometry(panel.revision,panel.generation)));
        panel.selectedId = "back";
        verify(panel.startEdit("Move",300,300));
        panel.dragEdit(310,310);
        panel.dragEdit(330,330);
        panel.dragEdit(350,350);
        compare(calls.filter(c => c.command === "update_interface_edit").length,1);
        panel.finishEdit();
        deferUpdate = false;
        pendingUpdate();
        compare(panel.document.widgets[0].element.offset.join(","),"250,250");
        compare(calls.filter(c => c.command === "update_interface_edit").length,2);
        compare(calls.filter(c => c.command === "commit_interface_edit").length,1);
        deferBegin = true;
        panel.receiveLayout(JSON.stringify(geometry(panel.revision,panel.generation)));
        verify(panel.startEdit("Move",300,300));
        panel.dragEdit(310,310);
        panel.cancelEdit();
        pendingBegin("late-token");
        compare(panel.gesture,null);
        verify(calls.some(c => c.command === "cancel_interface_edit" && c.args.token === "late-token"));
        compare(calls.filter(c => c.command === "commit_interface_edit").length,1);
    }

    function test_inspector_rows_follow_property_metadata() {
        panel.loadPropertyKinds();
        const next = panel.copy(panel.document);
        next.widgets[0].element.kind = "Label";
        panel.document = next;
        panel.selectedId = "back";
        verify(!panel.applies("element.modal"));
        verify(!panel.applies("items"));
        verify(panel.applies("tooltip"));
        const again = panel.copy(panel.document);
        again.widgets[0].element.kind = "Panel";
        panel.document = again;
        verify(panel.applies("element.modal"));
    }

    function test_components_send_prefab_edits() {
        panel.selectedId = "back";
        const before = test.calls.length;
        panel.saveComponent("pad", true);
        const sent = test.calls.slice(before).filter(c => c.command === "update_interface_edit").map(c => c.args.edit.kind);
        verify(sent.indexOf("SavePrefab") >= 0);
    }

    function test_image_fit_encodes_serde_shapes() {
        panel.selectedId = "back";
        const before = test.calls.length;
        panel.setImageFit("sliced", [1,2,3,4]);
        panel.setImageFit("tiled");
        const kinds = test.calls.slice(before).filter(c => c.command === "update_interface_edit");
        verify(kinds.length >= 1);
        const fit = kinds[0].args.edit.property.value.normal.image_fit;
        compare(JSON.stringify(fit), JSON.stringify({Sliced: {border: [1,2,3,4]}}));
    }

    function test_moves_use_canvas_scale_and_parent_transform() {
        const next = panel.copy(panel.document);
        next.scale = "ScaleWithSize"; next.reference_size = [480,360];
        next.widgets[0].element.kind = "Canvas";
        panel.document = next;
        panel.receiveLayout(JSON.stringify(geometry(panel.revision,panel.generation)));
        panel.selectedId = "back";
        verify(panel.startEdit("Move",300,300));
        panel.dragEdit(320,340);
        compare(panel.document.widgets[0].element.offset.join(","),"210,220");
        panel.cancelEdit();
        const nested = panel.copy(panel.document);
        nested.widgets[0].element.kind = "Canvas";
        nested.widgets[1].element.parent = "back";
        panel.document = nested;
        const frame = geometry(panel.revision,panel.generation);
        frame.widgets[1].transform = [0,2,-2,0,300,300];
        panel.receiveLayout(JSON.stringify(frame));
        panel.selectedId = "front";
        verify(panel.startEdit("Move",300,300));
        panel.dragEdit(320,340);
        compare(panel.document.widgets[1].element.offset.join(","),"270,260");
        panel.cancelEdit();
    }
    function test_continuous_drag_sends_previews_and_cancel_ignores_update_reply() {
        panel.receiveLayout(JSON.stringify(geometry(panel.revision,panel.generation)));
        panel.selectedId = "back";
        verify(panel.startEdit("Move",300,300));
        const before = calls.filter(c => c.command === "preview_interface").length;
        for (let i=0;i<6;++i) { panel.dragEdit(310+i,310+i); wait(30); }
        verify(calls.filter(c => c.command === "preview_interface").length > before);
        deferUpdate = true;
        panel.dragEdit(350,350);
        panel.cancelEdit();
        pendingUpdate();
        compare(panel.document.widgets[0].element.offset.join(","),"200,200");
        verify(!calls.some(c => c.command === "commit_interface_edit"));
    }

    function inside(item, host) {
        const a = item.mapToItem(host, 0, 0);
        return a.x >= -0.5 && a.y >= -0.5 && a.x + item.width <= host.width + 0.5 && a.y + item.height <= host.height + 0.5;
    }
    function test_panels_fit_a_small_window() {
        panel.destroy();
        panel = workspace.createObject(test, {width: 1100, height: 700});
        verify(panel !== null);
        const inspector = findChild(panel, "interfaceInspector"), tree = findChild(panel, "interfaceHierarchy");
        const viewport = findChild(panel, "interfaceViewport"), toolbar = findChild(panel, "interfaceToolbar");
        verify(inspector.width >= 240);
        verify(inside(inspector, panel));
        verify(inside(tree, panel));
        verify(inside(viewport, panel));
        verify(viewport.width >= 280);
        // The toolbar wraps inside the centre column instead of widening it.
        verify(toolbar.mapToItem(panel, toolbar.width, 0).x <= panel.width - inspector.width);
        findChild(panel, "interfaceSafeArea").clicked();
        verify(inside(findChild(panel, "interfaceSafeArea"), panel));
    }
    function test_dropping_adds_at_the_pointer_and_clicking_adds_into_the_selected_container() {
        const d = panel.copy(panel.document);
        d.widgets[0].element.kind = "Canvas";
        panel.document = d; backend.appState.project.world.interface = d;
        panel.selectedId = "back";
        panel.add("Label", 20, 20, true);
        let edit = calls.filter(c => c.command === "update_interface_edit").pop().args.edit;
        compare(edit.widget.element.parent, "");
        compare(edit.widget.element.offset, [20, 20]);
        panel.cancelEdit();
        panel.selectedId = "back";
        panel.add("Button", 20, 20, false);
        edit = calls.filter(c => c.command === "update_interface_edit").pop().args.edit;
        compare(edit.widget.element.parent, "back");
    }
    function test_delete_removes_the_selection_but_backspace_does_not() {
        panel.selectedId = "front";
        panel.forceActiveFocus();
        keyClick(Qt.Key_Backspace);
        verify(!calls.some(c => c.command === "begin_interface_edit"));
        compare(panel.document.widgets.length, 2);
        keyClick(Qt.Key_Delete);
        compare(panel.document.widgets.map(w => w.element.id), ["back"]);
    }
    function test_marquee_selects_widgets_it_touches() {
        panel.receiveLayout(JSON.stringify(geometry(panel.revision, panel.generation)));
        // "back" spans 200..400; a marquee over only its corner still takes it.
        panel.finishMarquee({x0: 380, y0: 380, x1: 500, y1: 500});
        verify(panel.selectionIds.indexOf("back") >= 0);
        panel.finishMarquee({x0: 600, y0: 600, x1: 700, y1: 700});
        compare(panel.selectionIds, []);
    }
    function test_world_actor_is_a_typed_property_edit() {
        panel.selectedId = "front";
        panel.extra("world_actor", "hero");
        const edit = calls.filter(c => c.command === "update_interface_edit").pop().args.edit;
        compare(edit, {kind: "SetProperty", id: "front", property: {path: "world_actor", value: "hero"}});
        verify(!calls.some(c => c.command === "set_interface"));
    }
    function test_an_edit_during_a_gesture_is_not_dropped_silently() {
        panel.receiveLayout(JSON.stringify(geometry(panel.revision, panel.generation)));
        panel.selectedId = "back";
        verify(panel.startEdit("Move", 300, 300));
        const before = calls.filter(c => c.command === "begin_interface_edit").length;
        panel.extra("tooltip", "hi");
        compare(calls.filter(c => c.command === "begin_interface_edit").length, before);
        panel.cancelEdit();
    }
    function test_bindings_and_fx_use_typed_properties() {
        panel.selectedId = "front";
        panel.addBinding("Text", "", "score", false);
        let edit = calls.filter(c => c.command === "update_interface_edit").pop().args.edit;
        compare(edit.property.path, "bindings");
        compare(edit.property.value, [{property: "Text", source: {Variable: {actor: "", name: "score"}}, two_way: false}]);
        panel.cancelEdit();
        panel.setFx("opacity", 3);
        edit = calls.filter(c => c.command === "update_interface_edit").pop().args.edit;
        compare(edit.property.path, "fx");
        compare(edit.property.value, {opacity: 1, offset: [0, 0], rotation: 0});
        panel.cancelEdit();
        panel.setFx("rotation", 15);
        edit = calls.filter(c => c.command === "update_interface_edit").pop().args.edit;
        compare(edit.property.value.rotation, 15);
    }
    function test_keys_move_retime_and_take_a_current_value() {
        panel.selectedId = "front";
        const d = panel.copy(panel.document);
        d.animations = {pulse: {duration: 2, looping: false, tracks: [{widget: "front", property: "Width", keys: [
            {time: 0, value: 10, ease: "Linear"}, {time: 1, value: 20, ease: "Linear"}]}]}};
        panel.document = d; backend.appState.project.world.interface = d;
        panel.setKey("pulse", 0, 0, {time: 1.5});
        let edit = calls.filter(c => c.command === "update_interface_edit").pop().args.edit;
        compare(edit.animation.tracks[0].keys.map(k => k.time), [1, 1.5]);
        panel.cancelEdit();
        panel.setKey("pulse", 0, 0, {time: 1});
        edit = calls.filter(c => c.command === "update_interface_edit").pop().args.edit;
        compare(edit.animation.tracks[0].keys.length, 1);
        panel.cancelEdit();
        panel.setKey("pulse", 0, 0, {ease: "EaseIn", value: 99});
        edit = calls.filter(c => c.command === "update_interface_edit").pop().args.edit;
        compare(edit.animation.tracks[0].keys[0], {time: 0, value: 99, ease: "EaseIn"});
        compare(panel.currentValue("Opacity"), 1);
        compare(panel.currentValue("Width"), 100);
    }
    function test_variants_report_whether_they_match_the_preview_size() {
        panel.previewWidth = 500; panel.previewHeight = 800;
        verify(panel.variantActive({when: {max_width: 599}}));
        verify(!panel.variantActive({when: {min_width: 600}}));
        verify(panel.variantActive({when: {}}));
    }
    function test_tree_arrow_keys_move_the_selection() {
        panel.selectedId = "back";
        const tree = findChild(panel, "interfaceTree");
        tree.forceActiveFocus();
        keyClick(Qt.Key_Down);
        compare(panel.selectedId, "front");
        keyClick(Qt.Key_Up);
        compare(panel.selectedId, "back");
    }
    function test_updates_ask_for_patches_and_unchanged_widgets_keep_their_objects() {
        panel.receiveLayout(JSON.stringify(geometry(panel.revision, panel.generation)));
        panel.selectedId = "back";
        const frontBefore = panel.document.widgets[1];
        verify(panel.startEdit("Move", 300, 300));
        panel.dragEdit(320, 310);
        const call = calls.filter(c => c.command === "update_interface_edit").pop();
        compare(call.args.patch, true);
        verify(Array.isArray(lastReply.order));
        compare(lastReply.widgets.map(w => w.element.id), ["back"]);
        compare(panel.document.widgets[0].element.offset, [220, 210]);
        verify(panel.document.widgets[1] === frontBefore);
        panel.cancelEdit();
    }
    function test_a_reply_naming_an_unknown_widget_fails_the_gesture() {
        verify(panel.applyUpdate({document: {}, order: ["back", "ghost"], widgets: []}) === null);
        const ok = panel.applyUpdate({document: {theme: "Light"}, order: ["front", "back"], widgets: []});
        compare(ok.widgets.map(w => w.element.id), ["front", "back"]);
        compare(ok.theme, "Light");
        compare(panel.applyUpdate({widgets: []}).widgets, []);
    }
    function test_rename_is_one_typed_edit_and_keeps_the_selection_on_the_widget() {
        panel.selectedId = "front";
        verify(!panel.renameWidget("front", "back"));
        verify(panel.error.indexOf("already exists") >= 0);
        panel.error = "";
        verify(panel.renameWidget("front", "title"));
        const edit = calls.filter(c => c.command === "update_interface_edit").pop().args.edit;
        compare(edit, {kind: "Rename", id: "front", new_id: "title"});
        verify(!calls.some(c => c.command === "set_interface"));
        verify(!panel.renameWidget("title", " "));
        verify(!panel.renameWidget("title", "title"));
    }
    function test_one_override_resets_through_a_typed_edit() {
        const d = panel.copy(panel.document);
        d.widgets[0].instance_of = "card";
        panel.document = d; backend.appState.project.world.interface = d;
        panel.selectedId = "back";
        verify(!panel.resetOverride("back: added"));
        verify(panel.error !== "");
        verify(panel.resetOverride("front: element.content"));
        const edit = calls.filter(c => c.command === "update_interface_edit").pop().args.edit;
        compare(edit, {kind: "ResetField", instance: "back", widget: "front", path: "element.content"});
    }
    function test_a_touch_control_is_set_a_field_at_a_time() {
        panel.selectedId = "front";
        const last = () => calls.filter(c => c.command === "update_interface_edit").pop().args.edit;
        findChild(panel, "interfaceTouchControl").chosen("Hold");
        compare(last(), {kind: "SetProperty", id: "front", property: {path: "touch", value: {control: "Hold"}}});
        const action = findChild(panel, "interfaceTouchaction");
        compare(action.options.map(o => o.value)[0], "");
        action.chosen("Jump");
        compare(last().property.value, {control: "Hold", action: "Jump"});
        verify(!findChild(panel, "interfaceTouchleft"));
        const only = findChild(panel, "interfaceTouchOnly");
        only.checked = true;
        only.toggled();
        compare(last().property.value, {control: "Hold", action: "Jump", touch_only: true});
    }
    function test_the_world_behind_the_interface_is_a_preview_only_switch() {
        const last = () => calls.filter(c => c.command === "preview_interface" && c.args.design).pop().args.design;
        compare(last().world, true);
        findChild(panel, "interfaceWorld").toggled();
        panel.showWorld = false;
        tryVerify(() => last().world === false);
        verify(!calls.some(c => c.command === "set_interface" || c.command === "begin_interface_edit"));
        panel.showWorld = true;
        tryVerify(() => last().world === true);
    }
}
