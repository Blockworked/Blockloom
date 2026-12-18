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
const sensing = between("sensing: ({", "\n    })").slice("sensing: ".length) + "})";
scope.opts = names => names.map(value => ({ value, label: value }));
for (const [, name] of sensing.matchAll(/options: (\w+)/g)) {
    const start = "readonly property var " + name + ": ";
    const expression = between(start, "\n    " + (name === "keyOptions" ? "//" : "")).slice(start.length);
    scope[name] = runInNewContext(expression, scope);
}
const reporters = runInNewContext(sensing, scope);
const lines = items => items.map(item => "    " + JSON.stringify(item)).join(",\n");
writeFileSync(new URL("src/palette.json", import.meta.url), `{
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
