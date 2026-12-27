// Snapshot the Qt catalog without requiring Qt or Node in the Rust build.
import { readFileSync, writeFileSync } from "node:fs";
import { runInNewContext } from "node:vm";

const qml = readFileSync(new URL("../blockloom-qt/qml/Blocks.qml", import.meta.url), "utf8");
function between(start, end) {
    const i = qml.indexOf(start);
    const j = qml.indexOf(end, i + start.length);
    if (i < 0 || j < 0) throw Error("Blocks.qml changed: check " + start);
    return qml.slice(i, j);
}
const scope = { firstName: i => ["@variables", "@lists", "@dicts"][i] };
for (const name of ["listOperatorKinds", "dictOperatorKinds", "listCommandTypes", "dictCommandTypes"]) {
    scope[name] = JSON.parse(between(name + ": [", "\n").split(": ")[1]);
}
const categories = runInNewContext(between("appCategories: [", ".concat(pluginBlocks").slice("appCategories: ".length), scope);
const sections = runInNewContext(between("baseSections: [", "readonly property var paletteSections").slice("baseSections: ".length), scope);
const defaults = runInNewContext(between("function num(v)", "function uuid()") + "\ndefaults", scope);
const entries = sections.flatMap(section => section.items).map(name => [name, defaults(name)])
    .filter(([, fields]) => Object.keys(fields).length);
// A path to a nonexistent example sound looks like a playable file.
for (const [type, fields] of entries) {
    if (type === "MotorAct") fields.action = "Jump";
    if (["WhenUiClicked", "WhenUiChanged", "WhenUiEvent"].includes(type)) fields.element = "";
    if (["OpenScreen", "CloseScreen"].includes(type)) fields.screen.value = "";
    if (["SetUiProp", "SetElementTheme", "BindUi", "SetUiItems", "ScrollUi", "HideElement", "DeleteElement", "FocusElement"].includes(type)) fields.element.value = "";
    if (type === "PlaySound" || type === "PlaySoundAt") fields.sound.value = "";
}
const sensing = between("sensing: ({", "\n    })").slice("sensing: ".length) + "})";
scope.opts = names => names.map(value => ({ value, label: value }));
for (const [, name] of sensing.matchAll(/options: (\w+)/g)) {
    const start = "readonly property var " + name + ": ";
    const expression = between(start, "\n    " + (name === "keyOptions" ? "//" : "")).slice(start.length);
    scope[name] = runInNewContext(expression, scope);
}
const reporters = runInNewContext(sensing, scope);
for (const [key, prefix, ...infix] of [
    ["RayHit", "ray from x", "y", "z", "to x", "y", "z"],
    ["RayDistance", "ray distance from x", "y", "z", "to x", "y", "z"],
    ["CircleHit", "ball at x", "y", "z", "radius"],
    ["TileAt", "tile at x", "y", "z", "on map"],
    ["LightLevel", "light at x", "y"],
    ["WaterHeight", "water height at x", "z"],
    ["JointNumber", "joint", "of"],
]) {
    Object.assign(reporters[key], {prefix, infix});
}
delete reporters.TileAt.suffix;
reporters.KeyDown.suffix = "held?";
reporters.GamepadConnected.prefix = "controller connected?";
reporters.GamepadButtonDown.prefix = "controller button pressed";
delete reporters.GamepadButtonDown.suffix;
reporters.GamepadAxis.prefix = "controller axis";
// Materialize the same hand-written sentences the Qt editor draws. Project
// names stay editable. The GPUI host supplies their suggestions at runtime.
for (const [, name, expression] of qml.matchAll(/readonly property var (\w+Options): (.*)/g)) {
    if (!scope[name]) scope[name] = runInNewContext(expression, scope);
}
const icons = runInNewContext(between("icons: ({", "\n    })").slice(7) + "})", scope);
const buildRows = runInNewContext(between("function is3d()", "    readonly property var icons")
    + between("function buildRows()", "    // ─── Plugin blocks") + "\nbuildRows", Object.assign(scope, {
        icons, blocks: {}, pluginHead() {}, pluginHatHead() {}, verbHead() {},
        actionOptions() {}, attachableOptions() {}, detachableOptions() {}, componentFieldOptions() {},
}));
const collections = { variable: "variables", list: "lists", dict: "dicts" };
const editable = new Set(["WhenActionPressed", "WhenCollision", "CreateClone", "PointTowards",
    "SetComponentField", "AttachComponent", "DetachComponent"]);
const shared = new Set(["If", "IfElse", "While", "Repeat", "Forever", "SetVariable", "ChangeVariable", "AddToList", "DeleteOfList", "DeleteAllOfList",
    "ShiftList", "InsertIntoList", "ReplaceItemOfList", "ReverseList", "Return", "EscapeLoop", "ContinueLoop"]);
function rows(mode) {
    scope.blocks.mode = mode;
    const result = buildRows();
    for (const [name, row] of Object.entries(result)) {
        if (shared.has(name) || typeof row.head === "function") {
            delete result[name];
            continue;
        }
        row.head = row.head.filter(p => !p.when || p.when()).map(p => {
            delete p.when;
            if (typeof p.options !== "function") return p;
            if (editable.has(name) && !["phase", "scope"].includes(p.key)) {
                return {kind: "text", key: p.key, placeholder: p.placeholder || p.key};
            }
            if (p.key === "name") {
                p.options = collections[p.placeholder];
            } else {
                p.options = p.options();
            }
            if (!p.options) throw Error("Missing choices for " + name);
            return p;
        });
    }
    polish(result, mode);
    return result;
}
function polish(r, mode) {
    const label = text => ({kind: "label", text});
    // Match Blockwork's shapes, icon names and field order. Keep engine units.
    r.WhenStarted.icon = "play";
    r.WhenStarted.head = [label("WHEN RUN")];
    r.WhenMessage.icon = "corner-down-right";
    r.WhenMessage.head[0] = label("WHEN I RECEIVE");
    r.Broadcast.icon = "navigation";
    r.Broadcast.head[0] = label("send signal");
    r.Wait.head = [label("Wait"), {...r.Wait.head[1], unit:"seconds"}];
    r.WaitUntil.icon = "loader";
    r.PlaySound.icon = r.PlaySoundAt.icon = "music";
    r.SetDictValue.icon = "book-key";
    r.SetDictValue.head[0] = label("set key");
    r.DeleteDictKey.icon = "eraser";
    r.DeleteDictKey.head[0] = label("delete key");
    r.DeleteAllOfDict.head[0] = label("clear dict");
    r.LoadJsonIntoDict.head = [label("fill dict"), r.LoadJsonIntoDict.head[3], label("from JSON"), r.LoadJsonIntoDict.head[1]];
    r.SetTimeOfDay.head[0] = label("set time of day (hours) to");
    r.SetMoisture.head.push(label("(0 to 1)"));
    r.SetCameraPitch.head.push(label("degrees"));
    r.SetCameraFov.head[0] = label("set camera field of view to");
    r.SetCameraFov.head.push(label("degrees"));
    r.SetRotation.head[0] = label("set rotation");
    r.SetRotation.head.at(-2).text = "to";
    r.SetRotation.head.push(label("degrees"));
    r.TweenScale.head[0] = label("resize smoothly to");
    r.TweenRotation.head[0] = label("turn smoothly");
    r.TweenRotation.head.find(p => p.text === "rotation to").text = "to";
    r.TweenColor.head[0] = label("fade color to");
    r.StopTweens.head[0] = label("stop smooth changes");
    r.Hitstop.head[0] = label("freeze action for");
    r.SetGiBounces.head[0] = label("set light bounces to");
    r.SetGiSamples.head[0] = label("set lighting samples to");
    r.WhenCollision.head.splice(3, 1);
    r.WhenCollision.head.at(-1).options.forEach(o => {
        o.label = { Any:"all contacts", Collision:"solids only", Trigger:"triggers only" }[o.value];
    });
    r.SetUiTheme.head[0] = label("set interface theme");
    r.HideAllUi.head[0] = label("hide entire interface");
    r.BindUi.head[0] = label("connect");
    r.SetLetterbox.head[0] = label("set movie bars to");
    r.SetCollisionMask.head[0] = label("collide with");
    r.SetCollisionLayer.head[0] = label("put me on");
    r.SetMass.head.push(label("kg"));
    r.SetScoreIntensity.head[0] = label("set music intensity (%) to");
    r.RumbleGamepad.head[0] = label("vibrate controller at");
    r.RumbleGamepad.head[2] = label("% for");
    r.SetComponentField.head = [label("set"), r.SetComponentField.head[3], label("field"), r.SetComponentField.head[1], ...r.SetComponentField.head.slice(4)];
    for (const name of ["PlaySound", "PlaySoundAt", "RetuneEmitterSound", "SetSoundVolume", "SetBusVolume"]) {
        const parts = r[name].head;
        const volume = parts.findIndex(p => p.field === "SoundVolume");
        parts[volume - 1].text += " (%)";
    }
    const hints = { SoundAsset: "sound", SoundTarget: "myself", VolumeTarget: "volume",
        MoistureActor: "myself", TileMap: "map", ParentTarget: "no parent",
        SetDictKey: "key", DeleteDictKey: "key", UiTarget: "element", SceneName: "scene",
        CutsceneName: "cutscene", AnimClip: "clip", AnimTrigger: "trigger", RigSlot: "slot",
        RigAttachment: "attachment", IkConstraint: "target", ParallaxLayer: "layer", UiPropValue: "value",
        LoadJsonIntoListText: "list", LoadJsonIntoDictText: "dictionary" };
    r.OpenScreen.head.find(p => p.field === "UiTarget").placeholder = "screen";
    r.CloseScreen.head.find(p => p.field === "UiTarget").placeholder = "screen";
    for (const name of ["WhenUiClicked","WhenUiChanged","WhenUiEvent"]) {
        r[name].head.find(p=>p.key === "element").placeholder = "element";
    }
    for (const row of Object.values(r)) {
        for (const piece of row.head) {
            if (hints[piece.field] && !piece.placeholder) piece.placeholder = hints[piece.field];
            if (piece.kind === "label") piece.text = piece.text.replace(/\bsecs\b/g, "seconds").replace("deg in", "degrees in");
            if (Array.isArray(piece.options)) {
                for (const option of piece.options) {
                    if (option.label === option.value && /[a-z][A-Z]/.test(option.label))
                        option.label = option.label.replace(/([a-z])([A-Z])/g, "$1 $2").toLowerCase();
                }
            }
        }
    }
    const distance = mode === "TwoD" ? "px" : "m";
    const speed = distance + "/s";
    const accel = speed + "²";
    const settings = {
        SetController: {Radius:distance, Height:distance, SlopeLimit:"°", StepOffset:distance,
            SkinWidth:distance, MinMoveDistance:distance},
        SetMotor: {WalkSpeed:speed, SprintSpeed:speed, CrouchSpeed:speed, Acceleration:accel,
            Braking:accel, AirAcceleration:accel, TurnSpeed:"°/s", TerminalSpeed:speed, JumpHeight:distance,
            CoyoteTime:"s", JumpBuffer:"s"},
        SetEmitterDial: {Rate:"per second", Lifetime:"s", Spread:"°"},
    };
    for (const [type, units] of Object.entries(settings)) {
        const menu = r[type].head.find(p => p.kind === "dropdown");
        // Both dimensions share the option tables in the source.
        menu.options = menu.options.map(o => {
            const unit = units[o.value];
            const text = unit ? o.label + " (" + unit + ")" : o.label;
            return {...o, label:text};
        });
    }
    r.NavigateTo.head.push(label(speed));
    r.SetVelocity.head[0] = label("set velocity (" + speed + ")");
    r.SetGravity.head[0] = label("set world gravity (" + accel + ")");
    r.SetScale.head[0] = label("set size multiplier to");
    r.SetSoundVolume.head.at(-2).text = "to";
    r.SetSoundVolume.head.push(label("%"));
    r.SetBusVolume.head.at(-2).text = "volume to";
    r.SetBusVolume.head.push(label("%"));
    if (mode === "TwoD") {
        r.CastBall.head[0] = label("cast circle of radius");
        r.OverlapBall.head[0] = label("find everything in circle of radius");
        // In 2D rotation is around Z, unlike linear movement in X and Y.
        const z = full.AddTorque.head.at(-1);
        r.AddTorque.head = [label("spin"), r.AddTorque.head[1], label("by"), z];
    }
}

const full = rows("ThreeD");
const flat = Object.fromEntries(Object.entries(rows("TwoD")).filter(([k,v]) => JSON.stringify(full[k]) !== JSON.stringify(v)));
const fields = obj => Object.entries(obj).map(([name, spec]) => '    "' + name + '": ' + JSON.stringify(spec)).join(",\n");
const lines = items => items.map(item => "    " + JSON.stringify(item)).join(",\n");
writeFileSync(new URL("src/palette.json", import.meta.url), `{
  "rows": {
${fields(full)}
  },
  "flatRows": {
${fields(flat)}
  },
  "reporters": {
${Object.entries(reporters).map(([name, spec]) => '    "' + name + '": ' + JSON.stringify(spec)).join(",\n")}
  },
  "appCategories": [
${lines(categories)}
  ],
  "sections": [
${lines(sections)}
  ],
  "prefabs": {
${entries.map(([name, fields]) => '    "' + name + '": ' + JSON.stringify(fields)).join(",\n")}
  }
}
`);
