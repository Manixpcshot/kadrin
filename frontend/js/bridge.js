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
};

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
    case "snapshot":
    case "load_settings":
    case "save_settings":
      return PREVIEW_STATE;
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
  event: listen,
  window: windowApi,
};
