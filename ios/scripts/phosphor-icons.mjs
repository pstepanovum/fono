// Copies the Phosphor icons the iPhone app uses out of @phosphor-icons/react (the same set the Mac
// app draws with) into the asset catalog as vector template images.
// Run from the repo root: node ios/scripts/phosphor-icons.mjs
import { readFileSync, mkdirSync, writeFileSync, rmSync, existsSync } from "node:fs";
import { join } from "node:path";

const ICONS = {
  Waveform: ["regular", "fill"],
  FolderSimple: ["regular", "fill"],
  FolderSimplePlus: ["regular"],
  MagnifyingGlass: ["regular", "bold"],
  GearSix: ["regular", "fill"],
  Play: ["fill"],
  Pause: ["fill"],
  PushPin: ["regular", "fill"],
  PushPinSlash: ["regular"],
  CloudArrowDown: ["regular"],
  CloudCheck: ["regular"],
  CloudSlash: ["regular"],
  Key: ["regular"],
  CheckCircle: ["regular", "fill"],
  Warning: ["regular"],
  ArrowClockwise: ["regular"],
  ArrowCounterClockwise: ["regular"],
  Trash: ["regular"],
  X: ["regular"],
  DotsThree: ["bold"],
  VideoCamera: ["regular"],
  Copy: ["regular"],
  CaretRight: ["regular"],
  Check: ["bold"],
  DeviceMobile: ["regular"],
  Laptop: ["regular"],
  Microphone: ["regular", "fill"],
  MicrophoneSlash: ["regular"],
  PencilSimple: ["regular"],
  Export: ["regular"],
  ArrowsMerge: ["regular"],
};

// The home screen widget and the Live Activity draw these few, from their own catalog.
const WIDGET_ICONS = ["microphone", "microphone-fill", "pause-fill", "push-pin-fill", "waveform"];
const widgetOut = "ios/FonoWidgets/Assets.xcassets/Icons";

const defs = "node_modules/@phosphor-icons/react/dist/defs";
const out = "ios/Fono/Resources/Assets.xcassets/Icons";
if (existsSync(out)) rmSync(out, { recursive: true });
mkdirSync(out, { recursive: true });
writeFileSync(join(out, "Contents.json"), JSON.stringify({ info: { author: "xcode", version: 1 }, properties: { "provides-namespace": true } }, null, 2));

const kebab = (s) => s.replace(/([a-z0-9])([A-Z])/g, "$1-$2").toLowerCase();
for (const [name, weights] of Object.entries(ICONS)) {
  const src = readFileSync(join(defs, `${name}.es.js`), "utf8");
  for (const weight of weights) {
    const start = src.indexOf(`"${weight}"`);
    if (start < 0) throw new Error(`${name} has no ${weight}`);
    const end = src.indexOf("\n  ]", start);
    const block = src.slice(start, end);
    const paths = [...block.matchAll(/d: "([^"]+)"/g)].map((m) => m[1]);
    const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 256 256">${paths.map((d) => `<path d="${d}" fill="#000"/>`).join("")}</svg>\n`;
    const asset = `${kebab(name)}${weight === "regular" ? "" : "-" + weight}`;
    const dir = join(out, `${asset}.imageset`);
    mkdirSync(dir, { recursive: true });
    writeFileSync(join(dir, `${asset}.svg`), svg);
    writeFileSync(join(dir, "Contents.json"), JSON.stringify({
      images: [{ filename: `${asset}.svg`, idiom: "universal" }],
      info: { author: "xcode", version: 1 },
      properties: { "preserves-vector-representation": true, "template-rendering-intent": "template" },
    }, null, 2));
  }
}
if (existsSync(widgetOut)) rmSync(widgetOut, { recursive: true });
mkdirSync(widgetOut, { recursive: true });
writeFileSync(join(widgetOut, "Contents.json"), JSON.stringify({ info: { author: "xcode", version: 1 }, properties: { "provides-namespace": true } }, null, 2));
for (const asset of WIDGET_ICONS) {
  const from = join(out, `${asset}.imageset`);
  const to = join(widgetOut, `${asset}.imageset`);
  mkdirSync(to, { recursive: true });
  for (const file of [`${asset}.svg`, "Contents.json"]) writeFileSync(join(to, file), readFileSync(join(from, file)));
}
console.log("icons written to", out, "and", widgetOut);
