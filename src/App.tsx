import {
  ArrowClockwise,
  CheckCircle,
  CircleNotch,
  Copy,
  FolderSimple,
  GearSix,
  Key,
  Microphone,
  PencilSimple,
  SpeakerHigh,
  Stop,
  Trash,
  Warning,
  MagnifyingGlass,
  X,
  Play,
  Pause,
  ArrowsMerge,
  ClockClockwise,
  UploadSimple,
  PushPin,
  Plus,
  FolderSimplePlus,
  ClockCounterClockwise,
  VideoCamera,
  VideoCameraSlash,
  CloudCheck,
  CloudArrowUp,
  CloudSlash,
} from "@phosphor-icons/react";
import { useCallback, useEffect, useRef, useState } from "react";

import {
  api,
  on,
  type Check,
  type Hit,
  type McpStatus,
  type Microphone as Mic,
  type Call,
  type CallDetail,
  type Live,
  type Overview,
  type Settings,
  type SyncStatus,
  type VideoSources,
} from "./api";
import { blocks, clock, duration, speakerColor, speakerName, speakersOf, toText, when } from "./transcript";

type View = { kind: "call"; id: string } | { kind: "settings" } | { kind: "home" };
type Toast = { text: string; tone: "good" | "bad" } | null;
type Say = (text: string, tone?: "good" | "bad") => void;

const LANGUAGES: [string, string][] = [
  ["en", "English"],
  ["multi", "Auto: several languages"],
  ["ru", "Russian"],
  ["es", "Spanish"],
  ["de", "German"],
  ["fr", "French"],
  ["pt", "Portuguese"],
];

/** The browser preview can open a view directly: ?view=settings or ?view=call. */
function initialView(): View {
  const view = new URLSearchParams(window.location.search).get("view");
  if (view === "settings") return { kind: "settings" };
  if (view === "call") return { kind: "call", id: "sample" };
  return { kind: "home" };
}

export default function App() {
  const [overview, setOverview] = useState<Overview | null>(null);
  const [calls, setCalls] = useState<Call[]>([]);
  const [view, setView] = useState<View>(initialView);
  const [live, setLive] = useState<Live | null>(null);
  const [toast, setToast] = useState<Toast>(null);
  const [revision, setRevision] = useState(0);
  const [query, setQuery] = useState("");
  const [hits, setHits] = useState<Hit[] | null>(null);
  const searchRef = useRef<HTMLInputElement>(null);

  // Search runs in the core over titles, speaker names and every transcript; a short pause avoids a search per keystroke.
  useEffect(() => {
    const q = query.trim();
    if (!q) {
      setHits(null);
      return;
    }
    let alive = true;
    const t = setTimeout(() => {
      api.search(q).then((found) => alive && setHits(found));
    }, 120);
    return () => {
      alive = false;
      clearTimeout(t);
    };
  }, [query, revision]);

  // ⌘F jumps to search from anywhere in the window; Escape clears it.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.metaKey && e.key.toLowerCase() === "f") {
        e.preventDefault();
        searchRef.current?.focus();
        searchRef.current?.select();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  const say = useCallback<Say>((text, tone = "good") => setToast({ text, tone }), []);

  const [folders, setFolders] = useState<string[]>([]);
  const [folder, setFolder] = useState<string | null>(null);
  const refresh = useCallback(async () => {
    const [o, list, names] = await Promise.all([api.overview(), api.list(), api.folders().catch(() => [] as string[])]);
    setOverview(o);
    setCalls(list);
    setFolders(names);
    setRevision((r) => r + 1);
  }, []);

  useEffect(() => {
    refresh();
    const subs = [
      on("calls-changed", () => refresh()),
      on("recording-changed", () => refresh()),
      on<string>("fono-error", (message) => say(message, "bad")),
    ];
    // Calls are plain folders, so a change made in Finder shows up the next time the window comes forward.
    const onFocus = () => refresh();
    window.addEventListener("focus", onFocus);
    return () => {
      window.removeEventListener("focus", onFocus);
      subs.forEach((off) => off());
    };
  }, [refresh, say]);

  useEffect(() => {
    if (!toast) return;
    const t = setTimeout(() => setToast(null), toast.tone === "bad" ? 6000 : 2200);
    return () => clearTimeout(t);
  }, [toast]);

  const recording = overview?.recordingCall ?? null;

  // `Fono --ui-test-playback`: play the newest call muted through the real player path, log, quit.
  const uiTest = overview?.uiTest ?? false;
  useEffect(() => {
    if (!uiTest || calls.length === 0) return;
    (async () => {
      const id = calls[0].id;
      try {
        const url = await api.playbackUrl(id);
        const el = new Audio(url);
        el.muted = true;
        await el.play();
        await new Promise((r) => setTimeout(r, 2500));
        await api.log(`ui-test playback ${id}: currentTime=${el.currentTime.toFixed(2)} duration=${el.duration.toFixed(1)} paused=${el.paused} error=${el.error?.code ?? "none"}`);
        el.pause();
        const wave = await api.waveform(id, 240);
        await api.log(`ui-test waveform: bins=${wave.mic.length} youPeak=${Math.max(...wave.mic).toFixed(3)} themPeak=${Math.max(...wave.system).toFixed(3)}`);
      } catch (e) {
        await api.log(`ui-test failed: ${e}`);
      }
      await api.quit();
    })();
  }, [uiTest, calls]);

  // While recording, the timer and meters poll the core.
  useEffect(() => {
    if (!recording) {
      setLive(null);
      return;
    }
    let alive = true;
    const tick = async () => {
      const next = await api.live();
      if (alive) setLive(next);
    };
    tick();
    const t = setInterval(tick, 110);
    return () => {
      alive = false;
      clearInterval(t);
    };
  }, [recording]);

  const goHome = useCallback(() => setView({ kind: "home" }), []);

  // Import: the picker, or files dropped anywhere on the window.
  const [dropping, setDropping] = useState(false);
  const importPaths = useCallback(
    async (paths: string[]) => {
      if (paths.length === 0) return;
      try {
        const created = await api.importFiles(paths);
        if (created[0]) setView({ kind: "call", id: created[0].id });
        say(created.length === 1 ? "Importing. The transcript follows." : `Importing ${created.length} files`);
        await refresh();
      } catch (e) {
        say(String(e), "bad");
      }
    },
    [refresh, say],
  );
  useEffect(() => {
    let off: (() => void) | undefined;
    api.onFileDrop(({ over, paths }) => {
      setDropping(over);
      if (paths) importPaths(paths);
    }).then((f) => (off = f));
    return () => off?.();
  }, [importPaths]);
  const goSettings = useCallback(() => setView({ kind: "settings" }), []);

  const start = async () => {
    try {
      const call = await api.start();
      setView({ kind: "call", id: call.id });
      await refresh();
    } catch (e) {
      say(String(e), "bad");
    }
  };

  const stop = async () => {
    try {
      const call = await api.stop();
      if (call) setView({ kind: "call", id: call.id });
      await refresh();
    } catch (e) {
      say(String(e), "bad");
    }
  };

  // The list: search results or all calls, narrowed to the chosen folder, pinned first.
  const shown = (hits ?? (calls as Hit[]))
    .filter((c) => !folder || c.folder === folder)
    .slice()
    .sort((a, b) => Number(Boolean(b.pinned)) - Number(Boolean(a.pinned)));

  if (!overview) return <div className="app" />;

  return (
    <div className="app">
      <aside className="sidebar">
        <div className="drag" data-tauri-drag-region />
        <div className="brand" data-tauri-drag-region>
          <img src="/logo.svg" alt="" />
          <span className="brand-name">FONO</span>
        </div>

        <div className="record">
          {recording ? (
            <LiveCard live={live} onStop={stop} settings={overview.settings} onSaved={refresh} onSettings={goSettings} say={say} />
          ) : (
            <>
              <div className="record-row">
                <button className="record-btn" onClick={start}>
                  <Microphone size={18} weight="bold" />
                  Record
                  <span className="hint">⌥⌘R</span>
                </button>
                <VideoToggle settings={overview.settings} onSaved={refresh} onSettings={goSettings} say={say} />
              </div>
              <MicPicker settings={overview.settings} onSaved={refresh} compact />
              <button className="import-btn" onClick={async () => importPaths(await api.pickFiles())}>
                <UploadSimple size={14} /> Import audio or video
              </button>
            </>
          )}
        </div>

        <div className="search">
          <MagnifyingGlass size={15} className="search-icon" />
          <input
            ref={searchRef}
            className="search-input"
            placeholder="Search calls"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Escape") {
                setQuery("");
                e.currentTarget.blur();
              }
              if (e.key === "Enter" && hits?.[0]) setView({ kind: "call", id: hits[0].id });
            }}
            spellCheck={false}
          />
          {query ? (
            <button className="search-clear" title="Clear" onClick={() => setQuery("")}>
              <X size={12} weight="bold" />
            </button>
          ) : (
            <span className="search-kbd">⌘F</span>
          )}
        </div>

        <FolderBar
          folders={folders}
          active={folder}
          counts={calls.reduce<Record<string, number>>((acc, c) => (c.folder ? { ...acc, [c.folder]: (acc[c.folder] ?? 0) + 1 } : acc), {})}
          onPick={setFolder}
          onChanged={refresh}
          say={say}
        />

        <div className="section-label">
          {hits ? (shown.length === 1 ? "1 result" : `${shown.length} results`) : folder ?? "Calls"}
        </div>
        <div className="calls">
          {!hits && shown.length === 0 ? (
            <div className="no-calls">{folder ? `Nothing in ${folder} yet. File a call here from its page.` : "Your recorded calls will appear here."}</div>
          ) : null}
          {hits && shown.length === 0 ? <div className="no-calls">Nothing matches “{query.trim()}”.</div> : null}
          {shown.map((call) => (
            <button
              key={call.id}
              className={`call-item ${view.kind === "call" && view.id === call.id ? "active" : ""}`}
              onClick={() => setView({ kind: "call", id: call.id })}
            >
              <div className="call-title">
                {call.pinned ? <PushPin size={12} weight="fill" className="pin-mark" /> : null}
                <Marked text={call.title} query={hits ? query : ""} />
              </div>
              <div className="call-meta">
                <span>{[when(call.createdAt), duration(call.durationSecs), folder ? null : call.folder].filter(Boolean).join(" · ")}</span>
                <StatusChip status={call.status} />
              </div>
              {call.snippet ? (
                <div className="call-snippet">
                  <Marked text={call.snippet} query={query} />
                </div>
              ) : null}
            </button>
          ))}
        </div>

        <div className="sidebar-foot">
          <button className="btn ghost" onClick={goSettings}>
            <GearSix size={16} /> Settings
          </button>
          <button className="btn ghost icon" title="Show recordings in Finder" onClick={() => api.reveal()}>
            <FolderSimple size={16} />
          </button>
        </div>
      </aside>

      <main className="main">
        <div className="drag" data-tauri-drag-region />
        {view.kind === "settings" ? (
          <div className="main-scroll">
            <div className="main-inner">
              <SettingsPage overview={overview} onSaved={refresh} say={say} />
            </div>
          </div>
        ) : !overview.hasKey && view.kind === "home" ? (
          <div className="main-scroll">
            <Setup onSaved={refresh} say={say} />
          </div>
        ) : view.kind === "call" ? (
          <div className="main-scroll">
            <div className="main-inner">
              <CallView
                id={view.id}
                me={overview.settings.name}
                live={live?.callId === view.id ? live : null}
                revision={revision}
                query={hits ? query : ""}
                hasKey={overview.hasKey}
                say={say}
                onGone={goHome}
                onOpen={(id) => setView({ kind: "call", id })}
                onSettings={goSettings}
              />
            </div>
          </div>
        ) : (
          <Empty />
        )}
      </main>

      {dropping ? (
        <div className="drop">
          <div className="drop-box">
            <UploadSimple size={28} />
            <strong>Drop to transcribe</strong>
            <span>Audio or video: mp3, m4a, wav, mp4, mov and more</span>
          </div>
        </div>
      ) : null}

      {toast ? (
        <div className={`toast ${toast.tone}`}>
          {toast.tone === "good" ? <CheckCircle size={16} weight="fill" /> : <Warning size={16} />}
          {toast.text}
        </div>
      ) : null}
    </div>
  );
}

function LiveCard({
  live,
  onStop,
  settings,
  onSaved,
  onSettings,
  say,
}: {
  live: Live | null;
  onStop: () => void;
  settings: Settings;
  onSaved: () => void;
  onSettings: () => void;
  say: Say;
}) {
  // Peaks are read and reset every tick; a short decay keeps the meters calm.
  const smooth = useRef({ mic: 0, system: 0 });
  const mic = Math.max(live?.mic ?? 0, smooth.current.mic * 0.82);
  const system = Math.max(live?.system ?? 0, smooth.current.system * 0.82);
  smooth.current = { mic, system };
  const width = (v: number) => `${Math.min(100, Math.sqrt(v) * 130)}%`;

  return (
    <div className="live">
      <div className="live-top">
        <span className="dot" />
        <span className="live-time">{clock(live?.elapsedSecs ?? 0)}</span>
        <span className="live-label">Recording</span>
      </div>
      <div className="meters">
        <div className={`meter ${live?.micSilent ? "off" : ""}`}>
          <span>You</span>
          <div className="meter-track">
            <div className="meter-fill" style={{ width: width(mic) }} />
          </div>
        </div>
        <div className={`meter ${live && (live.systemSilent || live.systemDown) ? "off" : ""}`}>
          <span>Them</span>
          <div className="meter-track">
            <div className="meter-fill" style={{ width: width(system) }} />
          </div>
        </div>
      </div>
      <LiveMicPicker live={live} settings={settings} onSaved={onSaved} />
      <LiveVideoControls live={live} settings={settings} onSettings={onSettings} say={say} />
      <button className="stop-btn" onClick={onStop}>
        <Stop size={14} weight="fill" /> Stop
        <span className="mono" style={{ opacity: 0.7, fontSize: 11, letterSpacing: 0 }}>
          ⌥⌘R
        </span>
      </button>
      {live?.micRescue && !live.micSilent ? <div className="rescue">{live.micRescue}</div> : null}
      {live?.micSilent ? (
        <div className="alarm">
          <strong>Your microphone is silent</strong>
          <span>Fono is getting no sound at all from it and is looking for a microphone that hears you. You can also pick one above; the recording carries on.</span>
        </div>
      ) : null}
      {live && (live.systemSilent || live.systemDown) ? (
        <div className="alarm">
          <strong>{live.systemDown ? "Not recording your Mac's sound" : "Not hearing the call"}</strong>
          <span>
            {live.systemDown
              ? "Only your microphone is recording. Fono keeps retrying."
              : "Apps are playing sound but none reaches Fono. Check that Fono is allowed to record system audio."}
          </span>
          <button className="btn" onClick={() => api.openPrivacy()}>
            Open Privacy settings
          </button>
        </div>
      ) : null}
    </div>
  );
}

/** Video during a call: start it late, turn the webcam off and on, switch camera, move or resize the bubble. */
function LiveVideoControls({ live, settings, onSettings, say }: { live: Live | null; settings: Settings; onSettings: () => void; say: Say }) {
  const [cameras, setCameras] = useState<VideoSources["cameras"]>([]);
  const video = live?.video;
  useEffect(() => {
    if (video) api.videoSources().then((s) => setCameras(s.cameras)).catch(() => {});
  }, [Boolean(video)]); // eslint-disable-line react-hooks/exhaustive-deps
  const act = (what: "start" | "camera" | "corner" | "bubble", value = "") =>
    api.videoControl(what, value).catch((e) => say(String(e), "bad"));

  if (!live) return null;
  if (!video) {
    return (
      <button className="import-btn" onClick={() => (settings.videoWindow ? act("start") : (onSettings(), say("Choose the window to record under Video.")))}>
        <VideoCamera size={14} /> Add video from now
      </button>
    );
  }
  if (video.problem) {
    return (
      <div className="alarm">
        <strong>No video</strong>
        <span>{video.problem} The audio is still recording.</span>
        <button className="btn" onClick={() => act("start")}>
          Try again
        </button>
      </div>
    );
  }
  return (
    <div className="live-video">
      <div className="live-video-top">
        <VideoCamera size={13} weight="fill" />
        <span className="live-video-window" title={video.window}>
          {video.window}
        </span>
      </div>
      <div className="live-video-row">
        <button
          className={`seg-btn ${video.cameraOn ? "on" : ""}`}
          title={video.cameraOn ? "Hide the webcam" : "Show the webcam"}
          onClick={() => act("camera", video.cameraOn ? "off" : "on")}
        >
          {video.cameraOn ? <VideoCamera size={14} /> : <VideoCameraSlash size={14} />}
        </button>
        <select className="mic-select live-video-camera" value={video.camera ?? ""} onChange={(e) => act("camera", e.target.value)} title="Camera">
          <option value="">Mac's default camera</option>
          {cameras.map((c) => (
            <option key={c.id} value={c.id}>
              {c.name}
            </option>
          ))}
        </select>
      </div>
      <div className="live-video-row">
        <div className="seg" role="group" aria-label="Bubble corner">
          {[
            ["tl", "↖"],
            ["tr", "↗"],
            ["bl", "↙"],
            ["br", "↘"],
          ].map(([v, glyph]) => (
            <button key={v} className={`seg-btn ${video.corner === v ? "on" : ""}`} onClick={() => act("corner", v)} title={CORNERS.find((c) => c[0] === v)?.[1]}>
              {glyph}
            </button>
          ))}
        </div>
        <div className="seg" role="group" aria-label="Bubble size">
          {["s", "m", "l"].map((v) => (
            <button key={v} className={`seg-btn ${video.bubble === v ? "on" : ""}`} onClick={() => act("bubble", v)} title={BUBBLES.find((b) => b[0] === v)?.[1]}>
              {v.toUpperCase()}
            </button>
          ))}
        </div>
      </div>
    </div>
  );
}

function StatusChip({ status }: { status: Call["status"] }) {
  if (status === "recording") return <span className="chip rec">Recording</span>;
  if (status === "saving" || status === "transcribing")
    return (
      <span className="chip">
        <CircleNotch size={10} className="spin" /> {status === "saving" ? "Preparing" : "Transcribing"}
      </span>
    );
  if (status === "failed") return <span className="chip bad">Needs attention</span>;
  return null;
}

function CallView(props: {
  id: string;
  me: string;
  live: Live | null;
  revision: number;
  query: string;
  hasKey: boolean;
  say: Say;
  onGone: () => void;
  onOpen: (id: string) => void;
  onSettings: () => void;
}) {
  const { id, me, live, revision, query, hasKey, say, onGone, onOpen, onSettings } = props;
  const [call, setCall] = useState<CallDetail | null>(null);
  const [title, setTitle] = useState("");
  const [editing, setEditing] = useState<string | null>(null);
  const [draft, setDraft] = useState("");
  const audio = useRef<HTMLAudioElement | null>(null);
  const [playTime, setPlayTime] = useState(0);
  const [playing, setPlaying] = useState<boolean | null>(null);
  const seekRequest = useRef<number | null>(null);
  const seek = (t: number) => {
    const el = audio.current;
    if (el && el.src) {
      el.currentTime = t;
      el.play();
    } else {
      // Not loaded yet: the player picks this up once the listening copy is ready.
      seekRequest.current = t;
      window.dispatchEvent(new CustomEvent("fono-play", { detail: t }));
    }
  };

  useEffect(() => {
    let alive = true;
    api
      .get(id)
      .then((c) => {
        if (!alive) return;
        setCall(c);
        setTitle(c.title);
      })
      .catch(() => alive && onGone());
    return () => {
      alive = false;
    };
  }, [id, revision, onGone]);

  if (!call || call.id !== id) return null;

  const speakers = speakersOf(call.utterances);
  const turns = blocks(call.utterances);
  const activeTurn = turns.findLastIndex((t) => t.start <= playTime + 0.25);
  const busy = call.status === "saving" || call.status === "transcribing";

  const copy = async () => {
    await navigator.clipboard.writeText(toText(call, call.utterances, me));
    say("Transcript copied");
  };

  const saveTitle = async () => {
    if (title.trim() && title !== call.title) await api.rename(call.id, title);
  };

  const saveSpeaker = async (key: string) => {
    setEditing(null);
    await api.renameSpeaker(call.id, key, draft);
  };

  const remove = async () => {
    try {
      await api.remove(call.id);
      say("Moved to Trash");
      onGone();
    } catch (e) {
      say(String(e), "bad");
    }
  };

  const again = async () => {
    try {
      await api.retranscribe(call.id);
    } catch (e) {
      say(String(e), "bad");
    }
  };

  return (
    <>
      <div className="call-head">
        <label className="title-wrap" title="Rename">
        <input
          className="title-input"
          value={title}
          onChange={(e) => setTitle(e.target.value)}
          onBlur={saveTitle}
          onKeyDown={(e) => {
            if (e.key === "Enter") (e.target as HTMLInputElement).blur();
            if (e.key === "Escape") {
              setTitle(call.title);
              (e.target as HTMLInputElement).blur();
            }
          }}
          spellCheck={false}
        />
          <PencilSimple size={16} className="title-pen" />
        </label>
        <div className="meta">
          <span>{when(call.createdAt)}</span>
          {call.durationSecs ? <span className="mono">{clock(call.durationSecs)}</span> : null}
          {call.devices ? (
            <span>
              <SpeakerHigh size={13} /> {call.devices}
            </span>
          ) : null}
        </div>
      </div>

      {call.status !== "recording" ? (
        <div className="actions">
          <button className="btn primary" onClick={copy} disabled={turns.length === 0}>
            <Copy size={15} weight="bold" /> Copy transcript
          </button>
          <button className="btn" onClick={again} disabled={busy}>
            <ArrowClockwise size={15} /> Transcribe{call.status === "ready" ? " again" : ""}
          </button>
          {call.video ? (
            <button className="btn" onClick={() => api.openVideo(call.id).catch((e) => say(String(e), "bad"))}>
              <VideoCamera size={15} /> Video
            </button>
          ) : null}
          <span className="spacer" />
          <CallMergePicker call={call} say={say} onMerged={onOpen} disabled={busy} />
          <CallFolderPicker call={call} say={say} />
          <button
            className={`btn ghost icon ${call.pinned ? "pinned" : ""}`}
            title={call.pinned ? "Unpin" : "Pin to the top"}
            onClick={() => api.pinCall(call.id, !call.pinned)}
          >
            <PushPin size={16} weight={call.pinned ? "fill" : "regular"} />
          </button>
          <button className="btn ghost icon" title="Show in Finder" onClick={() => api.reveal(call.id)}>
            <FolderSimple size={16} />
          </button>
          <button className="btn ghost icon danger" title="Move to Trash" onClick={remove} disabled={busy}>
            <Trash size={16} />
          </button>
        </div>
      ) : (
        <div style={{ height: 26 }} />
      )}

      {call.warning ? (
        <div className="notice">
          <Warning size={18} color="var(--warn)" />
          <p>
            {call.warning}. Allow Fono under System Settings › Privacy &amp; Security › Screen &amp; System Audio Recording, then
            record again.
          </p>
        </div>
      ) : null}

      {call.status === "failed" && call.error ? (
        <div className="notice error">
          <Warning size={18} color="var(--rec)" />
          <div>
            <p>{call.error}</p>
            {!hasKey ? (
              <div className="notice-actions">
                <button className="btn primary" onClick={onSettings}>
                  <Key size={15} /> Add key
                </button>
              </div>
            ) : null}
          </div>
        </div>
      ) : null}

      {call.status === "recording" ? (
        <div className="working">
          <div className="bars">
            <i />
            <i />
            <i />
            <i />
            <i />
          </div>
          <h3>Recording {live ? clock(live.elapsedSecs) : ""}</h3>
          <div>Stop when the call ends. The transcript comes right after.</div>
        </div>
      ) : busy ? (
        <div className="working">
          <CircleNotch size={26} className="spin" color="var(--accent)" />
          <h3>{call.status === "saving" ? "Preparing the audio" : "Transcribing"}</h3>
          <div>{call.status === "transcribing" ? "Usually 10 to 30 seconds." : ""}</div>
        </div>
      ) : turns.length === 0 && call.status === "ready" ? (
        <div className="working">
          <h3>No speech found</h3>
          <div>Nothing was said loudly enough to transcribe.</div>
        </div>
      ) : (
        <>
          {speakers.length > 0 ? (
            <div className="speakers">
              {speakers.map((key) =>
                editing === key ? (
                  <span className="speaker" key={key}>
                    <span className="swatch" style={{ background: speakerColor(key) }} />
                    <input
                      autoFocus
                      value={draft}
                      onChange={(e) => setDraft(e.target.value)}
                      onBlur={() => saveSpeaker(key)}
                      onKeyDown={(e) => {
                        if (e.key === "Enter") saveSpeaker(key);
                        if (e.key === "Escape") setEditing(null);
                      }}
                    />
                  </span>
                ) : (
                  <button
                    className="speaker"
                    key={key}
                    title="Rename"
                    onClick={() => {
                      setDraft(speakerName(call, key, me));
                      setEditing(key);
                    }}
                  >
                    <span className="swatch" style={{ background: speakerColor(key) }} />
                    {speakerName(call, key, me)}
                    <PencilSimple size={13} className="pen" />
                  </button>
                ),
              )}
            </div>
          ) : null}
          {editing && speakers.length > 1 ? (
            <div className="merge-row">
              <span>
                <ArrowsMerge size={14} /> Same person as
              </span>
              {speakers
                .filter((k) => k !== editing)
                .map((k) => (
                  <button
                    key={k}
                    className="btn"
                    // mousedown, so the rename field keeps focus until the merge is done
                    onMouseDown={async (e) => {
                      e.preventDefault();
                      const from = editing;
                      setEditing(null);
                      await api.mergeSpeakers(call.id, from, k);
                      say(`Merged into ${speakerName(call, k, me)}`);
                    }}
                  >
                    <span className="swatch" style={{ background: speakerColor(k) }} />
                    {speakerName(call, k, me)}
                  </button>
                ))}
            </div>
          ) : null}
          <div className="transcript">
            {turns.map((turn, i) => (
              <div
                className={`turn ${playing !== null && activeTurn === i ? "now" : ""}`}
                key={i}
              >
                <button className="turn-time" title="Play from here" onClick={() => seek(turn.start)}>
                  {clock(turn.start)}
                </button>
                <div>
                  <div className="turn-name" style={{ color: speakerColor(turn.key) }}>
                    {speakerName(call, turn.key, me)}
                  </div>
                  <div className="turn-text">
                    <Marked text={turn.text} query={query} />
                  </div>
                </div>
              </div>
            ))}
          </div>
        </>
      )}
      {call.status !== "recording" && call.durationSecs > 0 && call.status !== "saving" ? (
        <Player callId={call.id} duration={call.durationSecs} audio={audio} onTime={setPlayTime} onPlaying={setPlaying} />
      ) : null}
    </>
  );
}

/** Highlights every word of the search query inside a piece of text. */
function Marked({ text, query }: { text: string; query: string }) {
  const terms = query
    .trim()
    .split(/\s+/)
    .filter(Boolean)
    .map((t) => t.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"));
  if (terms.length === 0) return <>{text}</>;
  const parts = text.split(new RegExp(`(${terms.join("|")})`, "gi"));
  return (
    <>
      {parts.map((part, i) => (i % 2 === 1 ? <mark key={i}>{part}</mark> : part))}
    </>
  );
}

/** Chooses the microphone; the list is read again whenever it is opened, so a newly plugged-in one appears. */
function MicPicker({ settings, onSaved, compact }: { settings: Settings; onSaved: () => void; compact?: boolean }) {
  const [mics, setMics] = useState<Mic[]>([]);
  const load = useCallback(() => {
    api.microphones().then(setMics).catch(() => {});
  }, []);
  useEffect(load, [load]);

  const chosen = settings.microphone ?? "";
  const fallback = mics.find((m) => m.isDefault)?.name;
  const missing = chosen && mics.length > 0 && !mics.some((m) => m.name === chosen);

  // In Settings the meter runs while the page is open; under Record it wakes for a few seconds after
  // a change (or a click on the picker), so the Mac's microphone light is not left on.
  const [awake, setAwake] = useState(!compact);
  const wakeTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const wake = () => {
    setAwake(true);
    if (wakeTimer.current) clearTimeout(wakeTimer.current);
    if (compact) wakeTimer.current = setTimeout(() => setAwake(false), 8000);
  };
  useEffect(() => () => {
    if (wakeTimer.current) clearTimeout(wakeTimer.current);
  }, []);

  const choose = async (value: string) => {
    await api.saveSettings({ ...settings, microphone: value || null });
    onSaved();
    wake();
  };

  return (
    <div className={compact ? "mic-box compact" : "mic-box"}>
    <div className={compact ? "mic-pick compact" : "mic-pick"}>
      {compact ? <Microphone size={14} className="mic-pick-icon" /> : null}
      <select
        className={compact ? "mic-select" : "select"}
        value={chosen}
        onMouseDown={() => {
          load();
          wake();
        }}
        onFocus={load}
        onChange={(e) => choose(e.target.value)}
        title="Microphone"
      >
        <option value="">{fallback ? `Default: ${fallback}` : "Mac default"}</option>
        {mics.map((m) => (
          <option key={m.name} value={m.name}>
            {m.name}
          </option>
        ))}
        {missing ? <option value={chosen}>{chosen} (not connected)</option> : null}
      </select>
    </div>
      {awake ? <MicMeter key={chosen} compact={compact} /> : null}
    </div>
  );
}

// Meters share one preview stream in the core: the first to appear starts it, the last to go stops it.
let meters = 0;
function meterOpened() {
  meters += 1;
  return api.previewStart();
}
function meterClosed() {
  meters = Math.max(0, meters - 1);
  if (meters === 0) api.previewStop();
}

/** The live input level of the chosen microphone, with a plain verdict. */
function MicMeter({ compact }: { compact?: boolean }) {
  const [level, setLevel] = useState(0);
  const [recent, setRecent] = useState(0);
  const [error, setError] = useState("");
  const history = useRef<number[]>([]);

  useEffect(() => {
    let alive = true;
    let timer: ReturnType<typeof setInterval> | null = null;
    meterOpened()
      .then(() => {
        timer = setInterval(async () => {
          const reading = await api.previewLevel();
          if (!alive || !reading) return;
          history.current = [...history.current.slice(-24), reading.level];
          setLevel((prev) => Math.max(reading.level, prev * 0.8));
          setRecent(Math.max(...history.current));
        }, 80);
      })
      .catch((e) => alive && setError(String(e)));
    return () => {
      alive = false;
      if (timer) clearInterval(timer);
      meterClosed();
    };
  }, []);

  if (error) return <div className="mic-meter-note bad">{error}</div>;
  const verdict =
    history.current.length < 6
      ? { text: "Listening…", tone: "" }
      : recent === 0
        ? { text: "No signal. This mic is muted, closed, or not the one you use.", tone: "bad" }
        : recent < 0.02
          ? { text: "Very quiet. Speak, or turn the gain up.", tone: "warn" }
          : recent > 0.97
            ? { text: "Too loud, it clips. Turn the gain down.", tone: "warn" }
            : { text: "Picking you up.", tone: "good" };

  return (
    <div className={compact ? "mic-meter compact" : "mic-meter"}>
      <div className="mic-meter-track">
        <div className="mic-meter-fill" style={{ width: `${Math.min(100, Math.sqrt(level) * 120)}%` }} />
      </div>
      <div className={`mic-meter-note ${verdict.tone}`}>{verdict.text}</div>
    </div>
  );
}

/** Lets agents read calls: shows whether Claude Code and Claude Desktop have Fono, and connects them. */
function McpSection({ say }: { say: Say }) {
  const [status, setStatus] = useState<McpStatus | null>(null);
  const [busy, setBusy] = useState("");
  useEffect(() => {
    api.mcpStatus().then(setStatus).catch(() => {});
  }, []);

  const connect = async (which: "claude-code" | "claude-desktop") => {
    setBusy(which);
    try {
      setStatus(await api.mcpConnect(which));
      say(which === "claude-desktop" ? "Added. Restart Claude Desktop to load Fono." : "Connected. New chats in Claude Code can read your calls.");
    } catch (e) {
      say(String(e), "bad");
    } finally {
      setBusy("");
    }
  };

  if (!status) return null;
  const rows: [string, "claude-code" | "claude-desktop", typeof status.claudeCode][] = [
    ["Claude Code", "claude-code", status.claudeCode],
    ["Claude Desktop", "claude-desktop", status.claudeDesktop],
  ];
  const line = `${status.command} --mcp`;

  return (
    <>
      <div className="mcp-rows">
        {rows.map(([label, which, t]) => (
          <div className="mcp-row" key={which}>
            <span className="mcp-name">{label}</span>
            {!t.installed ? (
              <span className="mcp-state muted">Not installed</span>
            ) : t.connected && !t.stale ? (
              <span className="mcp-state ok">
                <CheckCircle size={15} weight="fill" /> Connected
              </span>
            ) : (
              <button className="btn" onClick={() => connect(which)} disabled={busy !== ""}>
                {busy === which ? <CircleNotch size={14} className="spin" /> : null}
                {t.stale ? "Update" : "Connect"}
              </button>
            )}
          </div>
        ))}
      </div>
      <p className="field-help">For any other agent, run this command over stdio:</p>
      <div className="field-row">
        <code className="mcp-command">{line}</code>
        <button
          className="btn"
          onClick={async () => {
            await navigator.clipboard.writeText(line);
            say("Command copied");
          }}
        >
          <Copy size={14} /> Copy
        </button>
      </div>
      <p className="field-help">
        Agents can list and search calls, read transcripts, and rename calls and speakers. They cannot record, delete, or send anything
        anywhere; it all stays on this Mac.
      </p>
    </>
  );
}

/** "2 minutes ago" for an ISO time. */
function ago(iso: string | null | undefined): string {
  if (!iso) return "";
  const secs = Math.max(0, (Date.now() - new Date(iso).getTime()) / 1000);
  if (secs < 60) return "just now";
  const mins = Math.round(secs / 60);
  if (mins < 60) return `${mins} ${mins === 1 ? "minute" : "minutes"} ago`;
  const hours = Math.round(mins / 60);
  if (hours < 24) return `${hours} ${hours === 1 ? "hour" : "hours"} ago`;
  const days = Math.round(hours / 24);
  return `${days} ${days === 1 ? "day" : "days"} ago`;
}

/** Sync with iCloud: the switch, one status line, and removing the iCloud copy behind a confirm. */
function SyncSection({ say }: { say: Say }) {
  const [status, setStatus] = useState<SyncStatus | null>(null);
  const [busy, setBusy] = useState(false);
  const [confirming, setConfirming] = useState(false);
  const [, setTick] = useState(0);

  useEffect(() => {
    api.syncStatus().then(setStatus).catch(() => {});
    const off = on<SyncStatus>("sync-status", setStatus);
    // Keeps "2 minutes ago" current.
    const timer = setInterval(() => setTick((t) => t + 1), 30_000);
    return () => {
      off();
      clearInterval(timer);
    };
  }, []);

  if (!status) return null;

  const toggle = async (v: boolean) => {
    setBusy(true);
    try {
      setStatus(await api.setSyncEnabled(v));
      if (v) say("Sync with iCloud is on. Your calls are being copied.");
    } catch (e) {
      say(String(e), "bad");
    } finally {
      setBusy(false);
    }
  };

  const removeCopy = async () => {
    setBusy(true);
    try {
      setStatus(await api.removeIcloudCopy());
      setConfirming(false);
      say("Removed Fono's folder from iCloud Drive. Your calls on this Mac are untouched.");
    } catch (e) {
      say(String(e), "bad");
    } finally {
      setBusy(false);
    }
  };

  const icon =
    status.state === "problem" ? (
      <CloudSlash size={15} />
    ) : status.state === "ok" && status.pending === 0 ? (
      <CloudCheck size={15} />
    ) : status.state === "working" ? (
      <CircleNotch size={15} className="spin" />
    ) : (
      <CloudArrowUp size={15} />
    );
  const phone = status.otherDevices[0];

  return (
    <>
      <Toggle on={status.enabled} onChange={(v) => !busy && toggle(v)} label="Sync with iCloud" help="Off by default. Needs iCloud Drive on this Mac." />
      {status.enabled ? (
        <>
          <div className={`sync-line ${status.state}`}>
            {icon}
            <span>{status.line}</span>
            {status.lastSynced && status.state !== "working" ? <span className="sync-when">· checked {ago(status.lastSynced)}</span> : null}
          </div>
          <p className="field-help">
            {phone
              ? `Last seen from ${phone.name}, ${ago(phone.lastSeen)}. ${status.calls} ${status.calls === 1 ? "call" : "calls"} in iCloud.`
              : `${status.calls} ${status.calls === 1 ? "call" : "calls"} in iCloud. Open Fono on your iPhone and choose iCloud Drive › Fono to see them there.`}
          </p>
          <Toggle
            on={status.transcribeIphone}
            onChange={async (v) => {
              await api.setSyncTranscribe(v);
              setStatus({ ...status, transcribeIphone: v });
            }}
            label="Transcribe iPhone recordings"
            help="When the iPhone could not transcribe a recording (no key, or offline), this Mac does it with its Deepgram key."
          />
        </>
      ) : null}
      {status.folder ? (
        confirming ? (
          <div className="sync-confirm">
            <p className="field-help">
              This deletes the Fono folder from iCloud Drive, for every device, and turns sync off. The calls on this Mac and on your
              iPhone stay where they are.
            </p>
            <div className="field-row">
              <button className="btn danger" onClick={removeCopy} disabled={busy}>
                {busy ? <CircleNotch size={14} className="spin" /> : <Trash size={14} />} Remove from iCloud
              </button>
              <button className="btn ghost" onClick={() => setConfirming(false)} disabled={busy}>
                Cancel
              </button>
            </div>
          </div>
        ) : (
          <div className="folder-actions">
            <button className="link danger-link" onClick={() => setConfirming(true)}>
              Remove Fono's copy from iCloud
            </button>
          </div>
        )
      ) : null}
    </>
  );
}

/** Plays the call. The mono listening copy is fetched on the first press; the waveform shows who
 * spoke when (your channel green, theirs gold) and is the seek bar. */
function Player(props: {
  callId: string;
  duration: number;
  audio: React.MutableRefObject<HTMLAudioElement | null>;
  onTime: (t: number) => void;
  onPlaying: (p: boolean | null) => void;
}) {
  const { callId, duration, audio, onTime, onPlaying } = props;
  const [state, setState] = useState<"idle" | "loading" | "playing" | "paused">("idle");
  const [time, setTime] = useState(0);
  const [length, setLength] = useState(duration);
  const [rate, setRate] = useState(1);
  const [error, setError] = useState("");
  const [wave, setWave] = useState<{ mic: number[]; system: number[] } | null>(null);
  const [hover, setHover] = useState<number | null>(null);
  const loading = useRef<Promise<HTMLAudioElement | null> | null>(null);
  const BINS = 600;
  // As many bars as fit: 2 px bars with 2 px gaps, recounted when the window resizes.
  const waveBox = useRef<HTMLDivElement | null>(null);
  const [slots, setSlots] = useState(120);
  useEffect(() => {
    const box = waveBox.current;
    if (!box) return;
    const fit = () => setSlots(Math.max(20, Math.floor(box.clientWidth / 4)));
    fit();
    const observer = new ResizeObserver(fit);
    observer.observe(box);
    return () => observer.disconnect();
  }, []);

  useEffect(() => {
    setWave(null);
    api.waveform(callId, BINS).then(setWave).catch((e) => api.log(`waveform: ${e}`));
  }, [callId]);

  // A new call gets a fresh player.
  useEffect(() => {
    const el = new Audio();
    el.preload = "auto";
    audio.current = el;
    loading.current = null;
    setState("idle");
    setTime(0);
    const tick = () => {
      setTime(el.currentTime);
      onTime(el.currentTime);
    };
    el.addEventListener("timeupdate", tick);
    el.addEventListener("seeked", tick);
    el.addEventListener("loadedmetadata", () => isFinite(el.duration) && el.duration > 0 && setLength(el.duration));
    el.addEventListener("play", () => {
      setState("playing");
      onPlaying(true);
    });
    el.addEventListener("pause", () => {
      setState("paused");
      onPlaying(false);
    });
    el.addEventListener("ended", () => setState("paused"));
    el.addEventListener("error", () => {
      const code = el.error?.code;
      setError("This audio could not be played.");
      setState("idle");
      api.log(`audio element error ${code}: ${el.error?.message ?? ""}`);
    });
    return () => {
      el.pause();
      if (el.src.startsWith("blob:")) URL.revokeObjectURL(el.src);
      el.removeAttribute("src");
      audio.current = null;
      onPlaying(null);
      onTime(0);
    };
  }, [callId, audio, onTime, onPlaying]);

  const load = useCallback(() => {
    const el = audio.current;
    if (!el) return Promise.resolve(null);
    if (el.src) return Promise.resolve(el);
    if (loading.current) return loading.current;
    setState("loading");
    setError("");
    loading.current = api
      .playbackUrl(callId)
      .then((url) => {
        if (!url) throw new Error("Playback works in the app");
        el.src = url;
        el.playbackRate = rate;
        return el;
      })
      .catch((e) => {
        setError(String(e));
        setState("idle");
        api.log(`playback load: ${e}`);
        loading.current = null;
        return null;
      });
    return loading.current;
  }, [audio, callId, rate]);

  const play = useCallback(async (from?: number) => {
    const el = await load();
    if (!el) return;
    if (from !== undefined) el.currentTime = Math.max(0, Math.min(from, length));
    try {
      await el.play();
    } catch (e) {
      setError("This audio could not be played.");
      api.log(`play(): ${e}`);
    }
  }, [load, length]);

  const toggle = useCallback(async () => {
    const el = audio.current;
    if (el && el.src && !el.paused) el.pause();
    else play();
  }, [audio, play]);

  const skip = useCallback((by: number) => play((audio.current?.currentTime ?? 0) + by), [audio, play]);

  // A click on a line's time asks to play from there.
  useEffect(() => {
    const onPlay = (e: Event) => play((e as CustomEvent<number>).detail);
    window.addEventListener("fono-play", onPlay);
    return () => window.removeEventListener("fono-play", onPlay);
  }, [play]);

  // Space plays and pauses, the arrows skip 5 seconds, unless typing.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if ((e.target as HTMLElement)?.closest("input, textarea, select")) return;
      if (e.code === "Space") {
        e.preventDefault();
        toggle();
      } else if (e.code === "ArrowLeft" && audio.current?.src) {
        e.preventDefault();
        skip(-5);
      } else if (e.code === "ArrowRight" && audio.current?.src) {
        e.preventDefault();
        skip(5);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [toggle, skip, audio]);

  const setSpeed = () => {
    const next = rate === 1 ? 1.25 : rate === 1.25 ? 1.5 : rate === 1.5 ? 2 : 1;
    setRate(next);
    if (audio.current) audio.current.playbackRate = next;
  };

  const at = (e: React.MouseEvent<HTMLDivElement>) => {
    const box = e.currentTarget.getBoundingClientRect();
    return Math.max(0, Math.min(1, (e.clientX - box.left) / box.width)) * length;
  };

  const progress = length ? time / length : 0;
  // Fold the fetched peaks into the bars that fit, and scale to this call's loudest moment so a quiet call still reads.
  const bars = Array.from({ length: slots }, (_, i) => {
    if (!wave) return { m: 0, s: 0 };
    const from = Math.floor((i * wave.mic.length) / slots);
    const to = Math.max(from + 1, Math.floor(((i + 1) * wave.mic.length) / slots));
    let m = 0;
    let s = 0;
    for (let j = from; j < to; j++) {
      m = Math.max(m, wave.mic[j] ?? 0);
      s = Math.max(s, wave.system[j] ?? 0);
    }
    return { m, s };
  });
  const loudest = Math.max(0.001, ...bars.map((b) => Math.max(b.m, b.s)));
  const height = (v: number) => `${Math.max(8, Math.min(100, Math.pow(v / loudest, 0.65) * 100))}%`;

  return (
    <div className="player">
      <div className="player-controls">
        <button className="player-skip" onClick={() => skip(-15)} title="Back 15 seconds (←: 5 s)">
          <ClockCounterClockwise size={16} />
        </button>
        <button className="player-play" onClick={toggle} title={state === "playing" ? "Pause (Space)" : "Play (Space)"}>
          {state === "loading" ? <CircleNotch size={17} className="spin" /> : state === "playing" ? <Pause size={17} weight="fill" /> : <Play size={17} weight="fill" />}
        </button>
        <button className="player-skip" onClick={() => skip(15)} title="Forward 15 seconds (→: 5 s)">
          <ClockClockwise size={16} />
        </button>
      </div>
      <span className="player-time mono">{clock(time)}</span>
      <div
        className="wave"
        ref={waveBox}
        onClick={(e) => play(at(e))}
        onMouseMove={(e) => setHover(at(e))}
        onMouseLeave={() => setHover(null)}
      >
        {bars.map((b, i) => {
          const done = (i + 0.5) / bars.length <= progress;
          const theirs = b.s > b.m;
          return (
            <span
              key={i}
              className={`wave-bar ${theirs ? "them" : "you"} ${done ? "done" : ""}`}
              style={{ height: height(Math.max(b.m, b.s)) }}
            />
          );
        })}
        <span className="wave-head" style={{ left: `${progress * 100}%` }} />
        {hover !== null ? (
          <span className="wave-hover mono" style={{ left: `${(hover / (length || 1)) * 100}%` }}>
            {clock(hover)}
          </span>
        ) : null}
      </div>
      <span className="player-time mono">{clock(length)}</span>
      <button className="player-rate mono" onClick={setSpeed} title="Speed">
        {rate}×
      </button>
      {error ? <div className="player-error">{error}</div> : null}
    </div>
  );
}

/** The microphone while recording: shows which one is live and switches it on the spot. */
function LiveMicPicker({ live, settings, onSaved }: { live: Live | null; settings: Settings; onSaved: () => void }) {
  const [mics, setMics] = useState<Mic[]>([]);
  const load = useCallback(() => {
    api.microphones().then(setMics).catch(() => {});
  }, []);
  useEffect(load, [load]);
  const current = live?.micName ?? "";
  const value = settings.microphone ?? "";

  return (
    <div className={`mic-pick compact live-mic ${live?.micSilent ? "bad" : ""}`}>
      <Microphone size={14} className="mic-pick-icon" />
      <select
        className="mic-select"
        value={value}
        onMouseDown={load}
        onFocus={load}
        onChange={async (e) => {
          await api.switchMicrophone(e.target.value || null);
          onSaved();
        }}
        title="Switch microphone now"
      >
        <option value="">{value === "" && current ? `Default: ${current}` : "Mac default"}</option>
        {mics.map((m) => (
          <option key={m.name} value={m.name}>
            {m.name}
          </option>
        ))}
      </select>
    </div>
  );
}

function AudioCheck() {
  const [state, setState] = useState<"idle" | "running" | "done">("idle");
  const [result, setResult] = useState<Check | null>(null);
  const [error, setError] = useState("");

  const run = async () => {
    setState("running");
    setError("");
    try {
      setResult(await api.checkAudio());
      setState("done");
    } catch (e) {
      setError(String(e));
      setState("idle");
    }
  };

  return (
    <div className="check">
      <button className="btn" onClick={run} disabled={state === "running"}>
        {state === "running" ? <CircleNotch size={15} className="spin" /> : <SpeakerHigh size={15} />}
        {state === "running" ? "Listening…" : state === "done" ? "Check again" : "Check audio"}
      </button>
      {result ? (
        <div className="check-rows">
          <div className={`check-row ${result.systemOk ? "ok" : "bad"}`}>
            {result.systemOk ? <CheckCircle size={16} weight="fill" /> : <Warning size={16} weight="fill" />}
            <span>
              Mac sound: {result.systemOk ? `heard the chime on ${result.output}` : "did not hear the chime"}
            </span>
          </div>
          <div className={`check-row ${result.micOk ? "ok" : "bad"}`}>
            {result.micOk ? <CheckCircle size={16} weight="fill" /> : <Warning size={16} weight="fill" />}
            <span>Microphone: {result.micOk ? result.microphone : "no sound at all"}</span>
          </div>
          {!result.systemOk ? (
            <p className="field-help">
              Allow Fono under Privacy &amp; Security › Screen &amp; System Audio Recording, and make sure your Mac's volume is up.{" "}
              <button className="link" onClick={() => api.openPrivacy()}>
                Open Privacy settings
              </button>
            </p>
          ) : null}
        </div>
      ) : null}
      {error ? <p className="form-error">{error}</p> : null}
    </div>
  );
}

/** The folders as chips: All, each folder, and + to add one. The chosen folder can be renamed or deleted. */
function FolderBar(props: {
  folders: string[];
  active: string | null;
  counts: Record<string, number>;
  onPick: (f: string | null) => void;
  onChanged: () => void;
  say: Say;
}) {
  const { folders, active, counts, onPick, onChanged, say } = props;
  const [adding, setAdding] = useState(false);
  const [renaming, setRenaming] = useState(false);
  const [name, setName] = useState("");

  const add = async () => {
    setAdding(false);
    if (!name.trim()) return;
    try {
      const created = await api.addFolder(name);
      setName("");
      onChanged();
      onPick(created);
    } catch (e) {
      say(String(e), "bad");
    }
  };
  const rename = async () => {
    setRenaming(false);
    if (!active || !name.trim() || name.trim() === active) return;
    try {
      await api.renameFolder(active, name);
      onChanged();
      onPick(name.trim());
    } catch (e) {
      say(String(e), "bad");
    }
  };
  const remove = async () => {
    if (!active) return;
    await api.deleteFolder(active);
    say(`Deleted ${active}. Its calls are still in All.`);
    onPick(null);
    onChanged();
  };

  return (
    <div className="folders">
      <div className="folder-chips">
        <button className={`folder-chip ${active === null ? "on" : ""}`} onClick={() => onPick(null)}>
          All
        </button>
        {folders.map((f) =>
          renaming && active === f ? (
            <input
              key={f}
              className="folder-input"
              autoFocus
              value={name}
              onChange={(e) => setName(e.target.value)}
              onBlur={rename}
              onKeyDown={(e) => {
                if (e.key === "Enter") rename();
                if (e.key === "Escape") setRenaming(false);
              }}
            />
          ) : (
            <button
              key={f}
              className={`folder-chip ${active === f ? "on" : ""}`}
              onClick={() => onPick(active === f ? null : f)}
              onDoubleClick={() => {
                setName(f);
                setRenaming(true);
                onPick(f);
              }}
              title="Double-click to rename"
            >
              {f}
              {counts[f] ? <span className="folder-count">{counts[f]}</span> : null}
            </button>
          ),
        )}
        {adding ? (
          <input
            className="folder-input"
            autoFocus
            placeholder="Folder name"
            value={name}
            onChange={(e) => setName(e.target.value)}
            onBlur={add}
            onKeyDown={(e) => {
              if (e.key === "Enter") add();
              if (e.key === "Escape") setAdding(false);
            }}
          />
        ) : (
          <button
            className="folder-chip add"
            title="New folder"
            onClick={() => {
              setName("");
              setAdding(true);
            }}
          >
            <Plus size={12} weight="bold" />
          </button>
        )}
      </div>
      {active && !renaming ? (
        <div className="folder-actions">
          <button
            className="link"
            onClick={() => {
              setName(active);
              setRenaming(true);
            }}
          >
            Rename
          </button>
          <span>·</span>
          <button className="link danger-link" onClick={remove}>
            Delete folder
          </button>
        </div>
      ) : null}
    </div>
  );
}

/** Joins this call with another one (a meeting recorded in parts), after a confirmation. */
function CallMergePicker({ call, say, onMerged, disabled }: { call: Call; say: Say; onMerged: (id: string) => void; disabled: boolean }) {
  const [others, setOthers] = useState<Call[]>([]);
  const [pick, setPick] = useState<Call | null>(null);
  const [working, setWorking] = useState(false);
  const load = useCallback(() => {
    api
      .list()
      .then((all) => setOthers(all.filter((c) => c.id !== call.id && c.status === "ready" && !c.video).slice(0, 40)))
      .catch(() => {});
  }, [call.id]);
  useEffect(load, [load]);

  const merge = async () => {
    if (!pick) return;
    setWorking(true);
    try {
      const merged = await api.mergeCalls([call.id, pick.id]);
      say("Merged. The originals are in the Trash");
      setPick(null);
      onMerged(merged.id);
    } catch (e) {
      say(String(e), "bad");
    } finally {
      setWorking(false);
    }
  };

  if (pick)
    return (
      <div className="merge-confirm">
        <span>
          Merge with <b>{pick.title}</b>?
        </span>
        <button className="btn primary" onClick={merge} disabled={working}>
          {working ? <CircleNotch size={15} className="spin" /> : <ArrowsMerge size={15} />} Merge
        </button>
        <button className="btn ghost" onClick={() => setPick(null)} disabled={working}>
          Cancel
        </button>
      </div>
    );

  if (call.video || call.status !== "ready" || others.length === 0) return null;

  return (
    <div className="call-folder">
      <ArrowsMerge size={15} className="call-folder-icon" />
      <select
        value=""
        onMouseDown={load}
        disabled={disabled}
        onChange={(e) => setPick(others.find((c) => c.id === e.target.value) ?? null)}
        title="Merge with another call"
      >
        <option value="">Merge with…</option>
        {others.map((c) => (
          <option key={c.id} value={c.id}>
            {c.title} · {when(c.createdAt)}
          </option>
        ))}
      </select>
    </div>
  );
}

/** Which folder a call is in, with a way to start a new one from here. */
function CallFolderPicker({ call, say }: { call: Call; say: Say }) {
  const [folders, setFolders] = useState<string[]>([]);
  const [creating, setCreating] = useState(false);
  const [name, setName] = useState("");
  const load = useCallback(() => {
    api.folders().then(setFolders).catch(() => {});
  }, []);
  useEffect(load, [load, call.folder]);

  const file = async (folder: string | null) => {
    try {
      await api.setCallFolder(call.id, folder);
      say(folder ? `Filed in ${folder}` : "Removed from its folder");
    } catch (e) {
      say(String(e), "bad");
    }
  };

  if (creating)
    return (
      <input
        className="folder-input wide"
        autoFocus
        placeholder="New folder"
        value={name}
        onChange={(e) => setName(e.target.value)}
        onBlur={() => setCreating(false)}
        onKeyDown={(e) => {
          if (e.key === "Enter" && name.trim()) {
            setCreating(false);
            file(name.trim());
          }
          if (e.key === "Escape") setCreating(false);
        }}
      />
    );

  return (
    <div className="call-folder">
      <FolderSimplePlus size={15} className="call-folder-icon" />
      <select
        value={call.folder ?? ""}
        onMouseDown={load}
        onChange={(e) => {
          const v = e.target.value;
          if (v === "__new") {
            setName("");
            setCreating(true);
          } else file(v || null);
        }}
        title="Folder"
      >
        <option value="">No folder</option>
        {folders.map((f) => (
          <option key={f} value={f}>
            {f}
          </option>
        ))}
        <option value="__new">New folder…</option>
      </select>
    </div>
  );
}

/** The camera button beside Record: records video too, with the layout chosen in Settings. */
function VideoToggle({ settings, onSaved, onSettings, say }: { settings: Settings; onSaved: () => void; onSettings: () => void; say: Say }) {
  const on = Boolean(settings.recordVideo);
  const flip = async () => {
    if (!on && !settings.videoWindow) {
      onSettings();
      say("Choose the window to record under Video, then turn the camera on.");
      return;
    }
    await api.saveSettings({ ...settings, recordVideo: !on });
    onSaved();
  };
  const where = settings.videoWindow ? `${settings.videoWindow.app}: ${settings.videoWindow.title}` : "";
  return (
    <button
      className={`video-toggle ${on ? "on" : ""}`}
      onClick={flip}
      aria-pressed={on}
      title={on ? `Video on (${where}). Click to record audio only.` : "Also record video of a window with your webcam"}
    >
      <VideoCamera size={18} weight={on ? "fill" : "regular"} />
    </button>
  );
}

const CORNERS: [string, string][] = [
  ["br", "Bottom right"],
  ["bl", "Bottom left"],
  ["tr", "Top right"],
  ["tl", "Top left"],
];
const BUBBLES: [string, string][] = [
  ["s", "Small bubble"],
  ["m", "Medium bubble"],
  ["l", "Large bubble"],
];

function VideoSettings({ settings, onSaved, say }: { settings: Settings; onSaved: () => void; say: Say }) {
  const [sources, setSources] = useState<VideoSources | null>(null);
  const [testing, setTesting] = useState(false);
  const load = useCallback(() => {
    api.videoSources().then(setSources).catch((e) => say(String(e), "bad"));
  }, [say]);
  useEffect(load, [load]);

  const save = async (change: Partial<Settings>) => {
    await api.saveSettings({ ...settings, ...change });
    onSaved();
  };
  const key = (w: { bundle: string; title: string }) => `${w.bundle}\u0000${w.title}`;
  const chosen = settings.videoWindow;
  const windows = sources?.windows ?? [];
  const chosenOpen = chosen ? windows.some((w) => key(w) === key(chosen)) : false;

  const test = async () => {
    setTesting(true);
    try {
      await api.videoTest();
    } catch (e) {
      say(String(e), "bad");
    } finally {
      setTesting(false);
    }
  };

  return (
    <>
      {sources?.screen === "denied" ? (
        <p className="field-help warn">
          Fono may not record the screen yet. Allow it in System Settings › Privacy &amp; Security › Screen &amp; System Audio
          Recording, then press Refresh.
        </p>
      ) : null}
      <div className="field-row">
        <select
          className="select"
          value={chosen ? key(chosen) : ""}
          onChange={(e) => {
            const w = windows.find((x) => key(x) === e.target.value);
            if (w) save({ videoWindow: { bundle: w.bundle, app: w.app, title: w.title } });
          }}
        >
          <option value="" disabled>
            {sources ? "Choose a window" : "Looking for windows…"}
          </option>
          {chosen && !chosenOpen ? <option value={key(chosen)}>{`${chosen.app}: ${chosen.title} (not open now)`}</option> : null}
          {windows.map((w) => (
            <option key={key(w)} value={key(w)}>
              {`${w.app}: ${w.title}`}
            </option>
          ))}
        </select>
        <button className="btn ghost icon" title="Refresh the window list" onClick={load}>
          <ArrowClockwise size={15} />
        </button>
      </div>
      <p className="field-help">
        If that exact window is closed, Fono records the same app's largest window, so a Chrome window with a new title still works.
      </p>
      <div className="field-row">
        <select className="select" value={settings.videoCamera ?? ""} onChange={(e) => save({ videoCamera: e.target.value || null })}>
          <option value="">Mac's default camera</option>
          {(sources?.cameras ?? []).map((c) => (
            <option key={c.id} value={c.id}>
              {c.name}
            </option>
          ))}
          <option value="none">No webcam</option>
        </select>
        <select className="select" value={settings.videoCorner ?? "br"} onChange={(e) => save({ videoCorner: e.target.value })}>
          {CORNERS.map(([v, label]) => (
            <option key={v} value={v}>
              {label}
            </option>
          ))}
        </select>
        <select className="select" value={settings.videoBubble ?? "m"} onChange={(e) => save({ videoBubble: e.target.value })}>
          {BUBBLES.map(([v, label]) => (
            <option key={v} value={v}>
              {label}
            </option>
          ))}
        </select>
      </div>
      <div className="field-row">
        <button className="btn" onClick={test} disabled={!chosen || testing}>
          {testing ? <CircleNotch size={15} className="spin" /> : <Play size={15} />} {testing ? "Recording 5 seconds…" : "Test video"}
        </button>
      </div>
    </>
  );
}

function Toggle({ on, onChange, label, help }: { on: boolean; onChange: (v: boolean) => void; label: string; help?: string }) {
  return (
    <button className="toggle-row" role="switch" aria-checked={on} onClick={() => onChange(!on)}>
      <span className="toggle-text">
        <span>{label}</span>
        {help ? <span className="field-help">{help}</span> : null}
      </span>
      <span className={`toggle ${on ? "on" : ""}`}>
        <span className="toggle-knob" />
      </span>
    </button>
  );
}

function Empty() {
  return (
    <div className="empty">
      <div>
        <img className="empty-mark" src="/logo.svg" alt="" />
        <h2>Ready when the call starts</h2>
        <p>
          Press Record, or <span className="kbd">⌥⌘R</span> from any app. Fono records your microphone and your Mac's sound, then
          writes the transcript with every speaker. Or drop an audio or video file here.
        </p>
        <div className="empty-check">
          <AudioCheck />
        </div>
      </div>
    </div>
  );
}

function KeyField({ hasKey, onSaved, say }: { hasKey: boolean; onSaved: () => void; say: Say }) {
  const [key, setKey] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [replacing, setReplacing] = useState(false);

  const save = async () => {
    setBusy(true);
    setError("");
    try {
      await api.saveApiKey(key);
      setKey("");
      setReplacing(false);
      say("Deepgram key saved to Keychain");
      onSaved();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  };

  if (hasKey && !replacing)
    return (
      <div className="field-row">
        <div className="key-ok">
          <CheckCircle size={16} weight="fill" /> Connected. Stored in your Keychain.
        </div>
        <button className="btn" onClick={() => setReplacing(true)}>
          Replace
        </button>
        <button
          className="btn ghost danger"
          onClick={async () => {
            await api.removeApiKey();
            onSaved();
          }}
        >
          Remove
        </button>
      </div>
    );

  return (
    <>
      <div className="field-row">
        <input
          className="input secret"
          type="password"
          placeholder="Paste your Deepgram API key"
          value={key}
          onChange={(e) => setKey(e.target.value)}
          onKeyDown={(e) => e.key === "Enter" && save()}
          spellCheck={false}
          autoFocus={!hasKey}
        />
        <button className="btn primary" onClick={save} disabled={busy || !key.trim()}>
          {busy ? <CircleNotch size={15} className="spin" /> : <Key size={15} />} Save
        </button>
      </div>
      {error ? <p className="form-error">{error}</p> : null}
    </>
  );
}

function Setup({ onSaved, say }: { onSaved: () => void; say: Say }) {
  return (
    <div className="setup">
      <img className="empty-mark" src="/logo.svg" alt="" />
      <h2 className="page-title" style={{ marginTop: 22 }}>
        Connect Deepgram
      </h2>
      <p className="page-lead">Fono sends each call to Deepgram once it ends. One key, saved in your Mac's Keychain.</p>
      <ol>
        <li>Open console.deepgram.com and sign in.</li>
        <li>Go to API Keys and create a key with the Member role.</li>
        <li>Paste it below. Fono checks it with Deepgram before saving.</li>
      </ol>
      <KeyField hasKey={false} onSaved={onSaved} say={say} />
    </div>
  );
}

function SettingsPage({ overview, onSaved, say }: { overview: Overview; onSaved: () => void; say: Say }) {
  const [settings, setSettings] = useState<Settings>(overview.settings);

  // Merge with the latest saved settings, so changing one field never undoes another (the microphone is chosen elsewhere too).
  const update = async (change: Partial<Settings>) => {
    const next = { ...overview.settings, ...change };
    setSettings({ ...settings, ...change });
    await api.saveSettings(next);
    onSaved();
  };

  return (
    <>
      <h1 className="page-title">Settings</h1>
      <p className="page-lead">Recordings are kept in {overview.folder}.</p>

      <div className="field">
        <div className="field-label">Deepgram</div>
        <p className="field-help">Calls are transcribed with Nova-3 after you stop recording.</p>
        <KeyField hasKey={overview.hasKey} onSaved={onSaved} say={say} />
      </div>

      <div className="field">
        <div className="field-label">Microphone</div>
        <p className="field-help">The one you speak into. Default follows your Mac, including AirPods when they connect.</p>
        <MicPicker settings={overview.settings} onSaved={onSaved} />
      </div>

      <div className="field">
        <div className="field-label">Audio check</div>
        <p className="field-help">Plays a short chime and confirms Fono hears your Mac's sound and your microphone. Run it before an important call.</p>
        <AudioCheck />
      </div>

      <div className="field">
        <div className="field-label">Video</div>
        <p className="field-help">
          With the camera button beside Record on, Fono also makes a 1080p video of one window with your webcam in a corner, and adds
          the call's sound to it. It's saved with the call.
        </p>
        <VideoSettings settings={overview.settings} onSaved={onSaved} say={say} />
      </div>

      <div className="field">
        <div className="field-label">Your name</div>
        <p className="field-help">How you appear in transcripts. Everyone else starts as Speaker 1, 2, and so on.</p>
        <div className="field-row">
          <input
            className="input"
            value={settings.name}
            onChange={(e) => setSettings({ ...settings, name: e.target.value })}
            onBlur={() => update({ name: settings.name.trim() || "Me" })}
            spellCheck={false}
          />
        </div>
      </div>

      <div className="field">
        <div className="field-label">Language</div>
        <p className="field-help">Auto handles calls that switch between languages, at slightly lower accuracy.</p>
        <div className="field-row">
          <select className="select" value={settings.language} onChange={(e) => update({ language: e.target.value })}>
            {LANGUAGES.map(([code, label]) => (
              <option key={code} value={code}>
                {label}
              </option>
            ))}
          </select>
        </div>
      </div>

      <div className="field">
        <div className="field-label">Speakers</div>
        <Toggle
          on={Boolean(settings.roomSpeakers)}
          onChange={(v) => update({ roomSpeakers: v })}
          label="Others speak into my microphone too"
          help="Off: everything on your microphone is you, so you never show up twice. Turn on when people share your room."
        />
      </div>

      <div className="field">
        <div className="field-label">Start up</div>
        <Toggle
          on={Boolean(settings.launchAtLogin)}
          onChange={async (v) => {
            try {
              const on = await api.setLaunchAtLogin(v);
              setSettings({ ...settings, launchAtLogin: on });
              onSaved();
            } catch (e) {
              say(String(e), "bad");
            }
          }}
          label="Open Fono when you log in"
          help="It waits in the menu bar, ready for ⌥⌘R, without opening a window."
        />
      </div>

      <div className="field">
        <div className="field-label">iCloud</div>
        <p className="field-help">
          Keeps your calls on your iPhone too: transcripts, titles, folders, pins and the audio, through a Fono folder in iCloud Drive.
          Calls you record on the iPhone show up here. The original audio stays on this Mac; iCloud gets a smaller listening copy.
        </p>
        <SyncSection say={say} />
      </div>

      <div className="field">
        <div className="field-label">Agent access (MCP)</div>
        <p className="field-help">Let Claude read your calls directly, so you can ask “summarize my last call” instead of pasting.</p>
        <McpSection say={say} />
      </div>

      <div className="field">
        <div className="field-label">Shortcut</div>
        <p className="field-help">
          <span className="kbd">⌥⌘R</span> starts and stops a recording from any app. Closing the window keeps Fono in the menu bar.
        </p>
      </div>

      <div className="field">
        <div className="field-label">Good to know</div>
        <p className="field-help">
          Headphones give the cleanest transcript; on speakers Fono drops the other side's voice picked up by your microphone.
          Florida and several other states require everyone's consent to record a call.
        </p>
      </div>
    </>
  );
}
