// Run with an optional path to a Blockwork checkout. The app never needs it.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { fileURLToPath } from "node:url";

const path = process.argv[2] ?? fileURLToPath(new URL("../../Blockwork/", import.meta.url));
const source = readFileSync(resolve(path, "blockwork-qt/qml/BlockCatalogData.js"), "utf8");
const reference = JSON.parse(source.match(/^var data = (\{[\s\S]*?^\});/m)[1]);
const loom = JSON.parse(readFileSync(new URL("src/palette.json", import.meta.url)));
const names = new Set(loom.sections.flatMap(s => s.items));
const shared = [...names].filter(name => name in reference.help);
const custom = shared.filter(name => name in loom.rows || name in loom.reporters);
assert.deepEqual(custom.sort(), ["DeleteDictKey", "GamepadButtonDown", "GamepadConnected",
    "PlaySound", "Wait", "WaitUntil"], "Check new overrides against Blockwork's layout");
assert.ok(shared.length >= 66, "A shared entry is missing");
for (const name of shared.filter(n => !custom.includes(n))) {
    assert.ok(!(name in loom.flatRows), name);
    // Set/change variable name the same pieces explicitly in Blockwork.
    if (!["SetVariable", "ChangeVariable"].includes(name)) {
        assert.ok(!(name in reference.rows || name in reference.operators || name in reference.icons),
            "Blockwork now overrides " + name);
    }
}
const text = entry => entry?.$tr ?? entry ?? "";
function piece(p) {
    if (p.kind === "label") return text(p.text);
    if (p.kind === "dropdown") return "[" + ((Array.isArray(p.options) ? p.key : p.options.$options ?? p.options)) + "]";
    return p.bool ? "<condition>" : "[]";
}
function compare(name, target = name, adapt = p => p) {
    const ref = reference.rows[name];
    const row = loom.rows[target];
    assert.equal(row.shape, ref.shape, target);
    assert.equal(row.icon, ref.icon ?? reference.icons[name], target);
    assert.deepEqual(row.head.map(piece), adapt(ref.head.map(piece)), target);
}
// Blockwork spells out the variable controls. Blockloom uses the same
// slots from Blockstitch, also checked by the Rust registry test.
for (const [name, verb, relation] of [
    ["SetVariable", "set", "to"], ["ChangeVariable", "change", "by"],
]) {
    assert.deepEqual(reference.rows[name].head.map(piece),
        [verb, "[variables]", relation, "[]"], name);
    assert.equal(reference.rows[name].head[3].field, name + "Value", name);
}
compare("WhenRan", "WhenStarted");
compare("WhenSignal", "WhenMessage");
compare("SendSignal", "Broadcast", pieces => pieces.slice(0, 2)); // No wait mode.
compare("WhenKey", "WhenKeyPressed", () => [
    text(reference.rows.WhenKey.head[0].text), "[key]",
    text(reference.rows.WhenKey.head[2].options[0].label).toUpperCase(),
]);
compare("Wait"); // The same unit field, seconds in Blockloom.
assert.equal(loom.rows.Wait.head[1].unit, "seconds");
compare("WaitUntil");
compare("SetDictKey", "SetDictValue");
compare("DeleteDictKey");
compare("ClearDict", "DeleteAllOfDict");
compare("DictFromJson", "LoadJsonIntoDict");
const sound = reference.rows.PlaySound;
assert.equal(loom.rows.PlaySound.icon, sound.icon);
assert.deepEqual(loom.rows.PlaySound.head.slice(0, 2).map(piece), sound.head.map(piece));
assert.equal(loom.rows.StopAll.icon, reference.rows.Stop.icon);
assert.equal(loom.rows.Say.icon, reference.rows.ShowMessage.icon);
for (const [name, target] of [["KeyHeld", "KeyDown"], ["GamepadConnected", "GamepadConnected"],
    ["GamepadButtonDown", "GamepadButtonDown"], ["GamepadAxisValue", "GamepadAxis"]]) {
    const ref = reference.operators[name];
    const op = loom.reporters[target];
    // The runtime reports a single controller. Omit its index.
    const words = o => [o.prefix, o.infix, o.suffix].map(text).filter(Boolean).join(" ");
    assert.equal(words(op), words(ref), target);
    assert.equal(op.result, ref.result, target);
    if (ref.enumArg) assert.equal(op.enumArg.index, ref.enumArg.index - 1, target);
}
for (const axis of ["X", "Y"]) {
    const ref = reference.operators.MousePosition;
    assert.equal(loom.reporters["Mouse" + axis].prefix, text(ref.prefix) + " " + axis.toLowerCase());
}
console.log(shared.length + " common names, " + (shared.length - custom.length)
    + " using Blockstitch's built-ins. Host rows and equivalents checked.");
