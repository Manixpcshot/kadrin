/**
 * The thin seam between the interface and the Rust engine.
 *
 * In the app, `window.__TAURI__` is injected by `withGlobalTauri`. Opened as a
 * plain file for a design pass, every call resolves to a sensible preview value
 * so the layout can be inspected without the engine.
 */

const native = typeof window !== "undefined" && Boolean(window.__TAURI__?.core?.invoke);

export const isNative = native;

const PREVIEW_STATE = {
  version: "0.5.3",
  platform: "windows",
  state: "idle",
  frames: 0,
  elapsed: 0,
  halo: true,
  format: "mp4",
  fps: 30,
  outputDir: "C:\\Users\\you\\Videos\\Kadrin",
  countdown: 3,
  monitorIndex: 0,
  lastOutput: null,
  recordingDirExists: true,
  theme: "night",
  simpleMode: true,
  quality: 82,
  audioSystem: false,
  audioMicrophone: false,
  audioBitrate: 128000,
  systemGain: 1,
  micGain: 1,
};

const previewClips = [
  { path: "C:\\Videos\\Kadrin\\Kadrin-2026-12-10_14-03-22.mp4", name: "Kadrin-2026-12-10_14-03-22.mp4", bytes: 184_000_000, modified: 1765371200, format: "mp4", hasAudio: true },
  { path: "C:\\Videos\\Kadrin\\Kadrin-2026-12-09_20-11-07.mp4", name: "Kadrin-2026-12-09_20-11-07.mp4", bytes: 96_400_000, modified: 1765310000, format: "mp4", hasAudio: true },
  { path: "C:\\Videos\\Kadrin\\Kadrin-2026-12-08_09-42-55.mp4", name: "Kadrin-2026-12-08_09-42-55.mp4", bytes: 44_200_000, modified: 1765180000, format: "mp4", hasAudio: false },
];

const previewDisplays = [
  { index: 0, label: "نمایشگر ۱ — ۱۹۲۰×۱۰۸۰ · اصلی", width: 1920, height: 1080, left: 0, top: 0, primary: true },
  { index: 1, label: "نمایشگر ۲ — ۱۴۴۰×۲۵۶۰", width: 1440, height: 2560, left: 1920, top: 0, primary: false },
];

async function invoke(command, args = {}) {
  if (!native) return previewFallback(command, args);
  return window.__TAURI__.core.invoke(command, args);
}

function previewFallback(command) {
  switch (command) {
    case "list_monitors":
      return previewDisplays;
    case "list_clips":
      return previewClips;
    case "audio_devices":
      return { system: ["Speakers"], microphones: ["Microphone"] };
    case "snapshot":
    case "load_settings":
    case "save_settings":
      return PREVIEW_STATE;
    case "clip_size":
      return 184_000_000;
    case "play_clip":
      return "ok";
    case "check_updates":
    case "pick_folder":
      return null;
    default:
      return undefined;
  }
}

/** Subscribe to a Rust event. Returns an unsubscribe function. */
export async function listen(event, handler) {
  if (!native) return () => {};
  const unlisten = await window.__TAURI__.event.listen(event, (payload) => handler(payload.payload));
  return unlisten;
}

export async function emit(event, payload) {
  if (!native) return;
  await window.__TAURI__.event.emit(event, payload);
}

export const windowApi = {
  minimize: () => native && window.__TAURI__.window.getCurrentWindow().minimize(),
  toggleMaximize: () => native && window.__TAURI__.window.getCurrentWindow().toggleMaximize(),
  close: () => native && window.__TAURI__.window.getCurrentWindow().close(),
  startDragging: () => native && window.__TAURI__.window.getCurrentWindow().startDragging(),
};

export const bridge = {
  isNative,
  listMonitors: () => invoke("list_monitors"),
  snapshot: () => invoke("snapshot"),
  loadSettings: () => invoke("load_settings"),
  saveSettings: (settings) => invoke("save_settings", { settings }),
  pickFolder: () => invoke("pick_folder"),
  revealFolder: (path) => invoke("reveal_folder", { path }),
  start: () => invoke("start"),
  stop: () => invoke("stop"),
  checkUpdates: () => invoke("check_updates"),
  installUpdate: () => invoke("install_update"),
  ignoreUpdate: (tag) => invoke("ignore_update", { tag }),
  estimateSize: (width, height, seconds, fps) => invoke("estimate_size", { width, height, seconds, fps }),
  hideWindow: () => invoke("hide_window"),
  listClips: () => invoke("list_clips"),
  clipInfo: (path) => invoke("clip_info", { path }),
  playClip: (path) => invoke("play_clip", { path }),
  clipSize: (path) => invoke("clip_size", { path }),
  revealFile: (path) => invoke("reveal_file", { path }),
  deleteClip: (path) => invoke("delete_clip", { path }),
  audioDevices: () => invoke("audio_devices"),
  event: listen,
  window: windowApi,
};
