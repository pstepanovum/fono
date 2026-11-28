import { invoke as tauriInvoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

export type Status = "recording" | "saving" | "transcribing" | "ready" | "failed";

export type Call = {
  id: string;
  title: string;
  createdAt: string;
  durationSecs: number;
  status: Status;
  error?: string | null;
  warning?: string | null;
  devices?: string | null;
  folder?: string | null;
  pinned?: boolean;
  speakers: Record<string, string>;
  video?: string | null;
};

export type Utterance = { start: number; end: number; channel: number; speaker: number; text: string };

export type Hit = Call & { snippet?: string | null };

export type CallDetail = Call & { utterances: Utterance[]; path: string };

export type WindowChoice = { bundle: string; app: string; title: string };

export type Settings = {
  name: string;
  language: string;
  microphone?: string | null;
  roomSpeakers?: boolean;
  launchAtLogin?: boolean;
  recordVideo?: boolean;
  videoWindow?: WindowChoice | null;
  videoCamera?: string | null;
  videoCorner?: string | null;
  videoBubble?: string | null;
  syncEnabled?: boolean;
  syncDevice?: string | null;
  syncTranscribeIphone?: boolean;
};

export type SyncStatus = {
  enabled: boolean;
  state: "off" | "working" | "ok" | "waiting" | "problem";
  line: string;
  lastSynced?: string | null;
  pending: number;
  calls: number;
  device?: string | null;
  folder?: string | null;
  otherDevices: { device: string; name: string; lastSeen: string }[];
  transcribeIphone: boolean;
};

export type VideoSources = {
  windows: (WindowChoice & { width: number; height: number; onScreen: boolean })[];
  cameras: { id: string; name: string; isDefault: boolean }[];
  screen: "granted" | "denied";
  camera: "granted" | "denied" | "unknown";
};

export type Microphone = { name: string; isDefault: boolean };

export type McpTarget = { installed: boolean; connected: boolean; stale: boolean };
export type McpStatus = { command: string; claudeCode: McpTarget; claudeDesktop: McpTarget };

export type Overview = { hasKey: boolean; settings: Settings; folder: string; recordingCall: string | null; uiTest?: boolean };

export type LiveVideo = { window: string; cameraOn: boolean; camera?: string | null; corner: string; bubble: string; problem?: string | null };

export type Live = {
  callId: string;
  elapsedSecs: number;
  mic: number;
  system: number;
  systemSilent: boolean;
  systemDown: boolean;
  micSilent: boolean;
  micName: string;
  micRescue?: string | null;
  video?: LiveVideo | null;
};

export type Check = { systemOk: boolean; micOk: boolean; systemPeak: number; micPeak: number; output: string; microphone: string; error?: string | null };

const inTauri = typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

// Outside the app (a browser during development) the UI runs on sample data, for design work and screenshots.
const invoke: typeof tauriInvoke = inTauri || !import.meta.env.DEV ? tauriInvoke : (cmd, args) => import("./mock").then((m) => m.invoke(cmd, args)) as never;

/** Subscribes to an event from the core; returns the unsubscribe. */
export function on<T>(event: string, handler: (payload: T) => void): () => void {
  if (!inTauri) return () => {};
  const off = listen<T>(event, (e) => handler(e.payload));
  return () => void off.then((f) => f());
}

export const api = {
  overview: () => invoke<Overview>("overview"),
  saveSettings: (settings: Settings) => invoke<void>("save_settings", { settings }),
  saveApiKey: (key: string) => invoke<void>("save_api_key", { key }),
  removeApiKey: () => invoke<void>("remove_api_key"),
  start: () => invoke<Call>("start_recording"),
  videoSources: () => invoke<VideoSources>("video_sources"),
  videoTest: () => invoke<void>("video_test"),
  videoControl: (what: "start" | "camera" | "corner" | "bubble", value = "") => invoke<void>("video_control", { what, value }),
  openVideo: (id: string) => invoke<void>("open_video", { id }),
  stop: () => invoke<Call | null>("stop_recording"),
  live: () => invoke<Live | null>("recording_status"),
  list: () => invoke<Call[]>("list_calls"),
  search: (query: string) => invoke<Hit[]>("search_calls", { query }),
  get: (id: string) => invoke<CallDetail>("get_call", { id }),
  rename: (id: string, title: string) => invoke<Call>("rename_call", { id, title }),
  renameSpeaker: (id: string, key: string, name: string) => invoke<Call>("rename_speaker", { id, key, name }),
  remove: (id: string) => invoke<void>("delete_call", { id }),
  retranscribe: (id: string) => invoke<void>("retranscribe", { id }),
  checkAudio: () => invoke<Check>("check_audio"),
  openPrivacy: () => invoke<void>("open_privacy"),
  microphones: () => invoke<Microphone[]>("list_microphones"),
  previewStart: () => invoke<string>("mic_preview_start"),
  previewLevel: () => invoke<{ name: string; level: number } | null>("mic_preview_level"),
  previewStop: () => invoke<void>("mic_preview_stop"),
  mcpStatus: () => invoke<McpStatus>("mcp_status"),
  syncStatus: () => invoke<SyncStatus>("sync_status"),
  setSyncEnabled: (enabled: boolean) => invoke<SyncStatus>("set_sync_enabled", { enabled }),
  setSyncTranscribe: (enabled: boolean) => invoke<void>("set_sync_transcribe", { enabled }),
  removeIcloudCopy: () => invoke<SyncStatus>("remove_icloud_copy"),
  syncNow: () => invoke<void>("sync_now"),
  folders: () => invoke<string[]>("list_folders"),
  addFolder: (name: string) => invoke<string>("add_folder", { name }),
  renameFolder: (old: string, next: string) => invoke<void>("rename_folder", { old, new: next }),
  deleteFolder: (name: string) => invoke<void>("delete_folder", { name }),
  setCallFolder: (id: string, folder: string | null) => invoke<Call>("set_call_folder", { id, folder }),
  pinCall: (id: string, pinned: boolean) => invoke<Call>("pin_call", { id, pinned }),
  mergeSpeakers: (id: string, from: string, into: string) => invoke<Call>("merge_speakers", { id, from, into }),
  /** Joins calls into one; the result keeps the earliest call's id, and the originals go to the Trash. */
  mergeCalls: (ids: string[], title?: string) => invoke<Call>("merge_calls", { ids, title: title ?? null }),
  /** A blob URL the window can play: the mono listening copy, made on first use. Revoke it when done. */
  playbackUrl: async (id: string) => {
    if (!inTauri) return "";
    const bytes = await invoke<ArrayBuffer>("playback_audio", { id });
    return URL.createObjectURL(new Blob([bytes], { type: "audio/mp4" }));
  },
  waveform: (id: string, bins: number) => invoke<{ mic: number[]; system: number[] }>("waveform", { id, bins }),
  log: (message: string) => invoke<void>("ui_log", { message }).catch(() => {}),
  quit: () => invoke<void>("quit_app"),
  importFiles: (paths: string[]) => invoke<Call[]>("import_files", { paths }),
  /** Opens the file picker for audio and video; resolves to the chosen paths. */
  pickFiles: async () => {
    if (!inTauri) return [];
    const { open } = await import("@tauri-apps/plugin-dialog");
    const exts = await invoke<string[]>("import_extensions");
    const chosen = await open({ multiple: true, filters: [{ name: "Audio and video", extensions: exts }] });
    return chosen ? (Array.isArray(chosen) ? chosen : [chosen]) : [];
  },
  /** Files dropped on the window: `over` while dragging, then the paths on drop. */
  onFileDrop: async (handler: (event: { over: boolean; paths?: string[] }) => void) => {
    if (!inTauri) return () => {};
    const { getCurrentWebview } = await import("@tauri-apps/api/webview");
    return getCurrentWebview().onDragDropEvent((e) => {
      const p = e.payload;
      if (p.type === "enter" || p.type === "over") handler({ over: true });
      else if (p.type === "drop") handler({ over: false, paths: p.paths });
      else handler({ over: false });
    });
  },
  setLaunchAtLogin: (enabled: boolean) => invoke<boolean>("set_launch_at_login", { enabled }),
  switchMicrophone: (microphone: string | null) => invoke<void>("switch_microphone", { microphone }),
  mcpConnect: (which: "claude-code" | "claude-desktop") => invoke<McpStatus>("mcp_connect", { which }),
  reveal: (id?: string) => invoke<void>("reveal", { id: id ?? null }),
};
