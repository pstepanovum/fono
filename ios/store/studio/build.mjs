// Builds the Fono App Store screenshots: a caption over a framed, unedited
// simulator capture (the sample mirror in ios/Fixtures, dark mode) on Fono's
// near-black green. Rendered with headless Chrome, then a contact sheet per target.
//
// Targets: iphone-6.9 (1320 x 2868), duo-outer (1398 x 2034, iPhone Duo outer
// display) and duo-inner (2007 x 2853, iPhone Duo inner display, two screens
// side by side: the slide's capture and its `pair`).
//
//   node store/studio/build.mjs                      every target, every slide
//   node store/studio/build.mjs search               one slide, every target
//   node store/studio/build.mjs --target=duo-inner   one target (repeatable)
import { execFileSync } from "node:child_process";
import { mkdirSync, writeFileSync, readFileSync, existsSync, rmSync, mkdtempSync, statSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const root = join(here, "..");
const CHROME = "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome";
const SRGB = "/System/Library/ColorSync/Profiles/sRGB Profile.icc";

// *word* is drawn with the green marker. `pair` is the second screen on the Duo inner display.
const SLIDES = [
  { id: "transcript", raw: "transcript", pair: "search", title: "Know *who said what*", sub: "Each voice gets its own line. Name a speaker once and the name stays with the call." },
  { id: "record", raw: "record", pair: "calls", title: "Record *in one tap*", sub: "Fono keeps recording with the screen locked." },
  { id: "calls", raw: "calls", pair: "folders", title: "Every call from your *Mac and iPhone*", sub: "Synced through your own iCloud Drive folder." },
  { id: "search", raw: "search", pair: "transcript", title: "Find a call by *what was said*", sub: "Search every transcript for words, names and titles." },
  { id: "folders", raw: "folders", pair: "calls", title: "Sort calls *into folders*", sub: "Rename, pin and file the calls that matter." },
  { id: "widgets", raw: "widgets", pair: "record", title: "Record from *the Home Screen*", sub: "Widgets with your latest calls and a record button." },
];

// Layout per target. `s` scales type; positions are absolute pixels for that canvas.
const TARGETS = {
  "iphone-6.9": { W: 1320, H: 2868, s: 1, screenW: 940, phones: [[null, 690]], lockTop: 118, icon: 64,
    h1Top: 236, side: 80, pTop: 510, pSide: 150, glowTop: 1050, glow: 1600 },
  "duo-outer": { W: 1398, H: 2034, s: 0.84, screenW: 640, phones: [[null, 532]], lockTop: 80, icon: 54,
    h1Top: 166, side: 70, pTop: 400, pSide: 130, glowTop: 700, glow: 1400 },
  "duo-inner": { W: 2007, H: 2853, s: 1.12, screenW: 820, phones: [[74, 790], [1053, 860]], lockTop: 120, icon: 72,
    h1Top: 248, side: 160, pTop: 558, pSide: 260, glowTop: 980, glow: 2200 },
};

const mark = (size) => `<svg width="${size}" height="${size}" viewBox="0 0 1024 1024"><defs><linearGradient id="g" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#17A866"/><stop offset="1" stop-color="#0A6A41"/></linearGradient></defs><rect width="1024" height="1024" rx="230" fill="url(#g)"/><g transform="translate(220 220) scale(5.84)" fill="#fff"><path d="M43.7424 75.0687H12.5199V87.6028H100V100.137C66.6667 100.137 33.3333 100.137 0 100.137V62.53H31.2224V37.6121H12.5199V50.1508H0V25.0781H43.7424V75.0734V75.0687Z"/><path d="M100 37.6114H68.7025V62.5292H87.4801V49.9905H100V75.0633H56.2576C56.2576 58.3967 56.1825 41.7347 56.1825 25.068H87.4801V12.534H0V0H100V37.6067V37.6114Z"/></g></svg>`;

function caption(text) {
  return text.replace(/\*([^*]+)\*/g, '<span class="mark">$1</span>');
}

const dataUrl = (file) => `data:image/png;base64,${readFileSync(file).toString("base64")}`;

function html(slide, t) {
  const { W, H } = t;
  const px = (n) => Math.round(n * t.s);
  const ls = (n) => `${(n * t.s).toFixed(2)}px`;
  const SCREEN_W = t.screenW, SCREEN_H = Math.round((SCREEN_W * 2868) / 1320);
  const PT = SCREEN_W / 440;
  const BEZEL = Math.round(26 * PT / (940 / 440)), BAND = Math.round(8 * PT / (940 / 440));
  const RADIUS = Math.round(62 * PT);
  const outerW = SCREEN_W + 2 * (BEZEL + BAND);
  const raws = [slide.raw, slide.pair].slice(0, t.phones.length);
  const phones = t.phones.map(([left, top], i) => `<div class="frame" style="left:${left ?? (W - outerW) / 2}px;top:${top}px">` +
    `<div class="bezel"><div class="screen"><img src="${dataUrl(join(here, "raw", `${raws[i]}.png`))}"><div class="island"></div></div></div></div>`).join("");
  return `<!doctype html><html><head><meta charset="utf-8"><style>
@font-face{font-family:Bricolage;font-weight:200 800;src:url("file://${join(here, "fonts", "BricolageGrotesque-Variable.ttf")}")}
@font-face{font-family:Unbounded;font-weight:200 900;src:url("file://${join(here, "fonts", "Unbounded-Variable.ttf")}")}
*{margin:0;padding:0;box-sizing:border-box}
html,body{width:${W}px;height:${H}px;overflow:hidden}
body{font-family:Bricolage,sans-serif;color:#ECF3EE;position:relative;
  background:linear-gradient(180deg,#0E1A13 0%,#0A0F0C 40%,#0A0F0C 100%)}
.glow{position:absolute;left:50%;top:${t.glowTop}px;width:${t.glow}px;height:${t.glow}px;transform:translateX(-50%);
  border-radius:50%;background:radial-gradient(circle,rgba(25,179,107,.20) 0%,rgba(25,179,107,0) 62%)}
.lock{position:absolute;top:${t.lockTop}px;left:0;right:0;display:flex;justify-content:center;align-items:center;gap:${px(24)}px}
.lock span{font-family:Unbounded;font-weight:600;font-size:${px(40)}px;letter-spacing:${ls(9)}}
h1{position:absolute;top:${t.h1Top}px;left:${t.side}px;right:${t.side}px;text-align:center;font-weight:650;font-size:${px(104)}px;
  line-height:1.06;letter-spacing:${ls(-2)};text-wrap:balance}
.mark{background:linear-gradient(180deg,transparent 60%,rgba(25,179,107,.62) 60%,rgba(25,179,107,.62) 92%,transparent 92%);padding:0 ${px(6)}px;
  -webkit-box-decoration-break:clone;box-decoration-break:clone}
p{position:absolute;top:${t.pTop}px;left:${t.pSide}px;right:${t.pSide}px;text-align:center;font-size:${px(45)}px;line-height:1.3;
  color:#8B9C92;letter-spacing:${ls(-0.3)};text-wrap:balance}
.frame{position:absolute;width:${outerW}px;
  height:${SCREEN_H + 2 * (BEZEL + BAND)}px;border-radius:${RADIUS + BEZEL + BAND}px;
  background:linear-gradient(140deg,#3a4a41,#1a231e 40%,#2e3b34);padding:${BAND}px;
  box-shadow:0 ${px(40)}px ${px(90)}px rgba(0,0,0,.45)}
.bezel{width:100%;height:100%;border-radius:${RADIUS + BEZEL}px;background:#050706;padding:${BEZEL}px}
.screen{position:relative;width:${SCREEN_W}px;height:${SCREEN_H}px;border-radius:${RADIUS}px;overflow:hidden;background:#0A0F0C}
.screen img{width:100%;height:100%;display:block}
.island{position:absolute;top:${Math.round(11 * PT)}px;left:50%;transform:translateX(-50%);
  width:${Math.round(126 * PT)}px;height:${Math.round(37 * PT)}px;border-radius:999px;background:#000}
</style></head><body>
<div class="glow"></div>
<div class="lock">${mark(t.icon)}<span>FONO</span></div>
<h1>${caption(slide.title)}</h1>
<p>${slide.sub}</p>
${phones}
</body></html>`;
}

// A throwaway profile, so a running Chrome does not catch the call. Chrome can
// exit non-zero on teardown after writing the file, so the file decides.
const profile = mkdtempSync(join(tmpdir(), "store-studio-"));
function render(page, out, w, h) {
  rmSync(out, { force: true });
  try {
    execFileSync(CHROME, ["--headless=new", "--disable-gpu", "--hide-scrollbars", "--force-device-scale-factor=1",
      `--user-data-dir=${profile}`, `--window-size=${w},${h}`, `--screenshot=${out}`, "--allow-file-access-from-files",
      `file://${page}`], { stdio: "ignore" });
  } catch (error) {
    if (!existsSync(out) || statSync(out).size === 0) throw error;
  }
}

// Tag a Duo render as sRGB (it is already opaque RGB).
function tagSrgb(out) {
  if (existsSync(SRGB)) execFileSync("sips", ["--embedProfile", SRGB, out], { stdio: "ignore" });
}

const args = process.argv.slice(2);
const only = args.find((a) => !a.startsWith("--"));
const picked = args.filter((a) => a.startsWith("--target=")).map((a) => a.slice(9));
const targets = picked.length ? picked : Object.keys(TARGETS);
const tmpDir = join(here, ".html");
mkdirSync(tmpDir, { recursive: true });

for (const name of targets) {
  const t = TARGETS[name];
  if (!t) throw new Error(`Unknown target ${name}`);
  const outDir = join(root, "screenshots", name);
  mkdirSync(outDir, { recursive: true });
  const outputs = [];
  SLIDES.forEach((slide, i) => {
    const out = join(outDir, `${String(i + 1).padStart(2, "0")}-${slide.id}.png`);
    outputs.push(out);
    if (only && slide.id !== only) return;
    const page = join(tmpDir, `${name}-${slide.id}.html`);
    writeFileSync(page, html(slide, t));
    render(page, out, t.W, t.H);
    if (name !== "iphone-6.9") tagSrgb(out);
    console.log(out);
  });

  if (!only) {
    const cols = outputs.length <= 6 ? 3 : 4, tile = 430, gap = 24;
    const rows = Math.ceil(outputs.length / cols);
    const sw = cols * tile + (cols + 1) * gap;
    const sh = rows * Math.round((tile * t.H) / t.W) + (rows + 1) * gap;
    const page = join(tmpDir, `${name}-sheet.html`);
    writeFileSync(page, `<html><body style="margin:0;padding:${gap}px;display:flex;flex-wrap:wrap;gap:${gap}px;background:#fff;width:${sw - 2 * gap}px">
${outputs.map((o) => `<img src='file://${o}' style='width:${tile}px'>`).join("\n")}
</body></html>`);
    const sheet = join(root, "screenshots", name === "iphone-6.9" ? "contact-sheet.png" : `contact-sheet-${name}.png`);
    render(page, sheet, sw, sh);
    console.log(sheet);
  }
}
