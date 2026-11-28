// Sample data for the browser preview (development only). ?state=setup|recording changes the scene.
import type { Call, CallDetail, Live, Overview } from "./api";

const scene = new URLSearchParams(window.location.search).get("state") ?? "";
const started = Date.now() - 754_000;

const sample: CallDetail = {
  id: "sample",
  title: "Pilot pricing with Acme",
  createdAt: new Date(Date.now() - 3_600_000).toISOString(),
  durationSecs: 1932,
  status: "ready",
  folder: "Business",
  devices: "MacBook Pro Microphone · MacBook Pro Speakers",
  speakers: { "1:0": "John Carter" },
  path: "~/Library/Application Support/dev.pstepanov.fono/Calls/sample",
  utterances: [
    { start: 2.1, end: 6, channel: 0, speaker: 0, text: "Thanks for jumping on, John. I wanted to walk through the pilot pricing before Friday so nothing surprises your finance team." },
    { start: 6.5, end: 12, channel: 1, speaker: 0, text: "Yeah, sounds good. We looked at the numbers yesterday and the per-seat model works for us." },
    { start: 12.2, end: 15, channel: 1, speaker: 0, text: "The question is mostly about onboarding." },
    { start: 15.6, end: 22, channel: 1, speaker: 1, text: "And I'd add security review. Our team will need the SOC 2 report before we sign anything." },
    { start: 22.4, end: 31, channel: 0, speaker: 0, text: "Totally fair. I can send the report today, and onboarding is included for the first ninety days, so there's no extra cost there." },
    { start: 31.5, end: 38, channel: 1, speaker: 1, text: "Perfect. If that lands this week we can get it to legal on Monday." },
  ],
};

const calls: Call[] = [
  sample,
  { id: "b", folder: "Relvema", title: "Weekly sync with design", createdAt: new Date(Date.now() - 90_000_000).toISOString(), durationSecs: 1460, status: "ready", speakers: {} },
  { id: "c", folder: "Business", pinned: true, title: "Investor intro, Northwind", createdAt: new Date(Date.now() - 260_000_000).toISOString(), durationSecs: 2710, status: "ready", speakers: {} },
  { id: "d", title: "Call, Nov 8, 4:12 PM", createdAt: new Date(Date.now() - 350_000_000).toISOString(), durationSecs: 312, status: "failed", error: "Deepgram 402: Insufficient credits", speakers: {} },
];

const overview: Overview = {
  hasKey: scene !== "setup",
  settings: { name: "Pavel", language: "en" },
  folder: "~/Library/Application Support/dev.pstepanov.fono/Calls",
  recordingCall: scene === "recording" || scene === "silent" ? "live" : null,
};

export async function invoke(cmd: string, _args?: unknown): Promise<unknown> {
  switch (cmd) {
    case "overview":
      return overview;
    case "list_calls":
      return scene === "recording" || scene === "silent"
        ? [{ id: "live", title: "Call, Nov 12, 3:41 PM", createdAt: new Date(started).toISOString(), durationSecs: 0, status: "recording", speakers: {} }, ...calls]
        : calls;
    case "search_calls": {
      const q = String((_args as { query: string }).query).toLowerCase();
      return calls
        .filter((c) => c.title.toLowerCase().includes(q) || (c.id === "sample" && sample.utterances.some((u) => u.text.toLowerCase().includes(q))))
        .map((c) => ({ ...c, snippet: c.id === "sample" ? sample.utterances.find((u) => u.text.toLowerCase().includes(q))?.text ?? null : null }));
    }
    case "get_call":
      return sample;
    case "recording_status": {
      const t = Date.now() / 1000;
      const live: Live = {
        callId: "live",
        elapsedSecs: (Date.now() - started) / 1000,
        mic: Math.abs(Math.sin(t * 3.1)) * 0.35,
        system: Math.abs(Math.sin(t * 2.3 + 1)) * 0.25,
        systemSilent: scene === "silent",
        systemDown: false,
        micSilent: false,
        micName: "Scarlett Solo USB",
        micRescue: null,
      };
      return live;
    }
    case "list_folders":
      return ["Relvema", "Business", "Personal"];
    case "list_microphones":
      return [
        { name: "MacBook Pro Microphone", isDefault: true },
        { name: "Scarlett Solo USB", isDefault: false },
        { name: "AirPods Pro", isDefault: false },
      ];
    case "mic_preview_start":
      return "Scarlett Solo USB";
    case "mic_preview_level":
      return { name: "Scarlett Solo USB", level: Math.abs(Math.sin(Date.now() / 300)) * 0.4 };
    case "mcp_status":
      return {
        command: "/Applications/Fono.app/Contents/MacOS/fono",
        claudeCode: { installed: true, connected: true, stale: false },
        claudeDesktop: { installed: true, connected: false, stale: false },
      };
    case "sync_status":
      return {
        enabled: true,
        state: "ok",
        line: "Up to date",
        lastSynced: new Date(Date.now() - 90_000).toISOString(),
        pending: 0,
        calls: 15,
        device: "mac-3f9a2c",
        folder: "~/Library/Mobile Documents/com~apple~CloudDocs/Fono",
        otherDevices: [{ device: "iphone-81d0e4", name: "Pavel's iPhone", lastSeen: new Date(Date.now() - 300_000).toISOString() }],
        transcribeIphone: true,
      };
    case "waveform": {
      const bins = (_args as { bins: number }).bins;
      const mic = Array.from({ length: bins }, (_, i) => (Math.floor(i / 18) % 3 === 0 ? 0.25 + Math.abs(Math.sin(i * 0.7)) * 0.5 : 0.02));
      const system = Array.from({ length: bins }, (_, i) => (Math.floor(i / 18) % 3 !== 0 ? 0.2 + Math.abs(Math.sin(i * 0.9)) * 0.55 : 0.02));
      return { mic, system };
    }
    case "check_audio":
      await new Promise((r) => setTimeout(r, 1500));
      return { systemOk: true, micOk: true, systemPeak: 0.4, micPeak: 0.1, output: "External Headphones", microphone: "External Microphone" };
    default:
      return null;
  }
}
