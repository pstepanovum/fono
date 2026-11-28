// Builds the Fono App Store screenshots: a caption over a framed, unedited
// simulator capture (the sample mirror in ios/Fixtures, dark mode) on Fono's
// near-black green. Rendered with headless Chrome, then a contact sheet.
//
//   node store/studio/build.mjs            every slide and the contact sheet
//   node store/studio/build.mjs search     one slide
import { execFileSync } from "node:child_process";
import { mkdirSync, writeFileSync, readFileSync, existsSync, rmSync, mkdtempSync, statSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const root = join(here, "..");
const CHROME = "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome";

// *word* is drawn with the green marker.
const SLIDES = [
  { id: "transcript", raw: "transcript", title: "Know *who said what*", sub: "Each voice gets its own line. Name a speaker once and the name stays with the call." },
  { id: "record", raw: "record", title: "Record *in one tap*", sub: "Fono keeps recording with the screen locked." },
  { id: "calls", raw: "calls", title: "Every call from your *Mac and iPhone*", sub: "Synced through your own iCloud Drive folder." },
  { id: "search", raw: "search", title: "Find a call by *what was said*", sub: "Search every transcript for words, names and titles." },
  { id: "folders", raw: "folders", title: "Sort calls *into folders*", sub: "Rename, pin and file the calls that matter." },
  { id: "widgets", raw: "widgets", title: "Record from *the Home Screen*", sub: "Widgets with your latest calls and a record button." },
];

const W = 1320, H = 2868;
const SCREEN_W = 940, SCREEN_H = Math.round((SCREEN_W * 2868) / 1320);
const PT = SCREEN_W / 440;
const BEZEL = 26, BAND = 8;
const RADIUS = Math.round(62 * PT);
const FRAME_TOP = 690;

const mark = `<svg width="64" height="64" viewBox="0 0 1024 1024"><defs><linearGradient id="g" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#17A866"/><stop offset="1" stop-color="#0A6A41"/></linearGradient></defs><rect width="1024" height="1024" rx="230" fill="url(#g)"/><g transform="translate(220 220) scale(5.84)" fill="#fff"><path d="M43.7424 75.0687H12.5199V87.6028H100V100.137C66.6667 100.137 33.3333 100.137 0 100.137V62.53H31.2224V37.6121H12.5199V50.1508H0V25.0781H43.7424V75.0734V75.0687Z"/><path d="M100 37.6114H68.7025V62.5292H87.4801V49.9905H100V75.0633H56.2576C56.2576 58.3967 56.1825 41.7347 56.1825 25.068H87.4801V12.534H0V0H100V37.6067V37.6114Z"/></g></svg>`;

function caption(text) {
  return text.replace(/\*([^*]+)\*/g, '<span class="mark">$1</span>');
}

function html(slide) {
  const raw = join(here, "raw", `${slide.raw}.png`);
  const img = `data:image/png;base64,${readFileSync(raw).toString("base64")}`;
  const outerW = SCREEN_W + 2 * (BEZEL + BAND);
  return `<!doctype html><html><head><meta charset="utf-8"><style>
@font-face{font-family:Bricolage;font-weight:200 800;src:url("file://${join(here, "fonts", "BricolageGrotesque-Variable.ttf")}")}
@font-face{font-family:Unbounded;font-weight:200 900;src:url("file://${join(here, "fonts", "Unbounded-Variable.ttf")}")}
*{margin:0;padding:0;box-sizing:border-box}
html,body{width:${W}px;height:${H}px;overflow:hidden}
body{font-family:Bricolage,sans-serif;color:#ECF3EE;position:relative;
  background:linear-gradient(180deg,#0E1A13 0%,#0A0F0C 40%,#0A0F0C 100%)}
.glow{position:absolute;left:50%;top:1050px;width:1600px;height:1600px;transform:translateX(-50%);
  border-radius:50%;background:radial-gradient(circle,rgba(25,179,107,.20) 0%,rgba(25,179,107,0) 62%)}
.lock{position:absolute;top:118px;left:0;right:0;display:flex;justify-content:center;align-items:center;gap:24px}
.lock span{font-family:Unbounded;font-weight:600;font-size:40px;letter-spacing:9px}
h1{position:absolute;top:236px;left:80px;right:80px;text-align:center;font-weight:650;font-size:104px;
  line-height:1.06;letter-spacing:-2px;text-wrap:balance}
.mark{background:linear-gradient(180deg,transparent 60%,rgba(25,179,107,.62) 60%,rgba(25,179,107,.62) 92%,transparent 92%);padding:0 6px;
  -webkit-box-decoration-break:clone;box-decoration-break:clone}
p{position:absolute;top:510px;left:150px;right:150px;text-align:center;font-size:45px;line-height:1.3;
  color:#8B9C92;letter-spacing:-.3px;text-wrap:balance}
.frame{position:absolute;top:${FRAME_TOP}px;left:${(W - outerW) / 2}px;width:${outerW}px;
  height:${SCREEN_H + 2 * (BEZEL + BAND)}px;border-radius:${RADIUS + BEZEL + BAND}px;
  background:linear-gradient(140deg,#3a4a41,#1a231e 40%,#2e3b34);padding:${BAND}px;
  box-shadow:0 40px 90px rgba(0,0,0,.45)}
.bezel{width:100%;height:100%;border-radius:${RADIUS + BEZEL}px;background:#050706;padding:${BEZEL}px}
.screen{position:relative;width:${SCREEN_W}px;height:${SCREEN_H}px;border-radius:${RADIUS}px;overflow:hidden;background:#0A0F0C}
.screen img{width:100%;height:100%;display:block}
.island{position:absolute;top:${Math.round(11 * PT)}px;left:50%;transform:translateX(-50%);
  width:${Math.round(126 * PT)}px;height:${Math.round(37 * PT)}px;border-radius:999px;background:#000}
</style></head><body>
<div class="glow"></div>
<div class="lock">${mark}<span>FONO</span></div>
<h1>${caption(slide.title)}</h1>
<p>${slide.sub}</p>
<div class="frame"><div class="bezel"><div class="screen"><img src="${img}"><div class="island"></div></div></div></div>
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

const only = process.argv[2];
const outDir = join(root, "screenshots", "iphone-6.9");
const tmpDir = join(here, ".html");
mkdirSync(outDir, { recursive: true });
mkdirSync(tmpDir, { recursive: true });
const outputs = [];
SLIDES.forEach((slide, i) => {
  const out = join(outDir, `${String(i + 1).padStart(2, "0")}-${slide.id}.png`);
  outputs.push(out);
  if (only && slide.id !== only) return;
  const page = join(tmpDir, `${slide.id}.html`);
  writeFileSync(page, html(slide));
  render(page, out, W, H);
  console.log(out);
});

if (!only) {
  const cols = outputs.length <= 6 ? 3 : 4, tile = 430, gap = 24;
  const rows = Math.ceil(outputs.length / cols);
  const sw = cols * tile + (cols + 1) * gap;
  const sh = rows * Math.round((tile * H) / W) + (rows + 1) * gap;
  const page = join(tmpDir, "sheet.html");
  writeFileSync(page, `<html><body style="margin:0;padding:${gap}px;display:flex;flex-wrap:wrap;gap:${gap}px;background:#fff;width:${sw - 2 * gap}px">
${outputs.map((o) => `<img src='file://${o}' style='width:${tile}px'>`).join("\n")}
</body></html>`);
  const sheet = join(root, "screenshots", "contact-sheet.png");
  render(page, sheet, sw, sh);
  console.log(sheet);
}
