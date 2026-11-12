import type { Call, Utterance } from "./api";

/** "channel:speaker": channel 0 is your microphone, channel 1 is everyone on the call. */
export const speakerKey = (u: Pick<Utterance, "channel" | "speaker">) => `${u.channel}:${u.speaker}`;

export function speakerName(call: Pick<Call, "speakers">, key: string, me: string): string {
  const named = call.speakers[key];
  if (named) return named;
  const [channel, speaker] = key.split(":").map(Number);
  if (channel === 0) return speaker === 0 ? me || "Me" : `${me || "Me"} (room ${speaker + 1})`;
  return `Speaker ${speaker + 1}`;
}

/** Speakers in order of first appearance. */
export function speakersOf(utterances: Utterance[]): string[] {
  const seen: string[] = [];
  for (const u of utterances) {
    const key = speakerKey(u);
    if (!seen.includes(key)) seen.push(key);
  }
  return seen;
}

export type Block = { key: string; start: number; text: string };

/** Consecutive lines from one speaker read as one paragraph. */
export function blocks(utterances: Utterance[]): Block[] {
  const out: Block[] = [];
  for (const u of utterances) {
    const key = speakerKey(u);
    const last = out[out.length - 1];
    if (last && last.key === key) last.text += ` ${u.text}`;
    else out.push({ key, start: u.start, text: u.text });
  }
  return out;
}

export function clock(secs: number): string {
  const s = Math.max(0, Math.floor(secs));
  const h = Math.floor(s / 3600);
  const m = Math.floor((s % 3600) / 60);
  const r = s % 60;
  const mm = String(m).padStart(2, "0");
  const ss = String(r).padStart(2, "0");
  return h > 0 ? `${h}:${mm}:${ss}` : `${mm}:${ss}`;
}

export function duration(secs: number): string {
  if (!secs) return "";
  const m = Math.round(secs / 60);
  if (m < 1) return `${Math.round(secs)} sec`;
  if (m < 60) return `${m} min`;
  return `${Math.floor(m / 60)} h ${m % 60} min`;
}

export function when(iso: string): string {
  const d = new Date(iso);
  const today = new Date();
  const yesterday = new Date(today.getTime() - 86_400_000);
  const time = d.toLocaleTimeString(undefined, { hour: "numeric", minute: "2-digit" });
  if (d.toDateString() === today.toDateString()) return `Today, ${time}`;
  if (d.toDateString() === yesterday.toDateString()) return `Yesterday, ${time}`;
  return `${d.toLocaleDateString(undefined, { month: "short", day: "numeric", year: d.getFullYear() === today.getFullYear() ? undefined : "numeric" })}, ${time}`;
}

/** The text that lands on the clipboard: a header, then one line per turn. */
export function toText(call: Call, utterances: Utterance[], me: string): string {
  const head = [call.title, [when(call.createdAt), duration(call.durationSecs)].filter(Boolean).join(" · ")].join("\n");
  const body = blocks(utterances)
    .map((b) => `[${clock(b.start)}] ${speakerName(call, b.key, me)}: ${b.text}`)
    .join("\n\n");
  return `${head}\n\n${body}\n`;
}

const PALETTE = ["#E9B949", "#5AA9E6", "#E3735E", "#B48EF0", "#4FC1B6", "#D98ACB"];

export function speakerColor(key: string): string {
  const [channel, speaker] = key.split(":").map(Number);
  if (channel === 0 && speaker === 0) return "var(--accent)";
  const index = channel === 0 ? PALETTE.length - 1 - (speaker % PALETTE.length) : speaker % PALETTE.length;
  return PALETTE[index];
}
