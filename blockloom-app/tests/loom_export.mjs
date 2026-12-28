import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { pathToFileURL } from "node:url";

const loom = process.env.LOOM_TEST_DIR
  ? pathToFileURL(resolve(process.env.LOOM_TEST_DIR) + "/")
  : new URL("../../../blockworked.com/apps/loom/", import.meta.url);
const { validateProject } = await import(new URL("src/validate.js", loom));
const { measure, withinBudget, parts, joinMedia } = await import(new URL("public/media.js", loom));
for (const project of JSON.parse(readFileSync(0, "utf8"))) {
  validateProject(project);
  validateProject(project, { publish: true });
  const pack = measure(project);
  withinBudget(pack);
  validateProject(pack.manifest, { publish: true, detached: true });
  const restored = joinMedia(structuredClone(pack.manifest), [...parts(pack.media)]);
  assert.deepEqual(restored, project);
}
