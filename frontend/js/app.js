/**
 * Kadrin — interface controller.
 *
 * One small store, one render pass per change, and a handful of event
 * subscriptions from the Rust engine. Everything the user sees is derived from
 * `state`; nothing is read back out of the DOM.
 */

import { bridge } from "./bridge.js";
import { clock, fileSize, clipDate, toPersian, clamp } from "./format.js";

const $ = (selector, root = document) => root.querySelector(selector);
const $$ = (selector, root = document) => Array.from(root.querySelectorAll(selector));

const state = {
  panel: "record",
  displays: [],
  selectedDisplay: 0,
  status: "idle",
  settings: {
    outputDir: "",
    halo: true,
    format: "mp4",
    fps: 30,
    countdown: 3,
    monitorIndex: 0,
    rememberLastDisplay: true,
    language: "fa",
    theme: "night",
    simpleMode: true,
    quality: 82,
    audioSystem: false,
    audioMicrophone: false,
    audioBitrate: 128000,
    systemGain: 1,
    micGain: 1,
  },
  playing: null,
  version: "0.5.3",
  platform: "windows",
  elapsed: 0,
  frames: 0,
  library: [],
  update: { status: "checking", tag: "", notes: [] },
  lastOutput: null,
};

let countdownTimer = null;
let recordingStartedAt = 0;
let clockTimer = null;
let starFrames = null;

/** Cancels every timer and engine subscription when the window goes away. */
const lifespan = new AbortController();
const alive = () => !lifespan.signal.aborted;

function stopEverything() {
  lifespan.abort();
  if (starFrames) cancelAnimationFrame(starFrames);
  starFrames = null;
  if (countdownTimer) clearInterval(countdownTimer);
  if (clockTimer) clearInterval(clockTimer);
  countdownTimer = null;
  clockTimer = null;
}

window.addEventListener("pagehide", stopEverything, { once: true });
window.addEventListener("beforeunload", stopEverything, { once: true });

/* ── boot ─────────────────────────────────────────────────────────────────── */

async function boot() {
  drawStars();
  bindWindowChrome();
  bindNavigation();
  bindRecordControls();
  bindSettings();
  bindLibrary();
  bindShortcuts();
  bindThemeAndMode();
  bindAudio();
  bindPlayer();

  const [snapshot, displays, settings] = await Promise.all([
    bridge.snapshot().catch(() => null),
    bridge.listMonitors().catch(() => []),
    bridge.loadSettings().catch(() => null),
  ]);

  if (snapshot) applySnapshot(snapshot);
  if (settings) applySnapshot(settings);
  applyDisplays(displays);
  applyTheme();
  applyMode();
  refreshLibrary();
  $('#version-chip').textContent = `v${state.version}`;
  $('#version-chip').setAttribute("dir", "ltr");
  $('#about-version').textContent = toPersian(state.version);
  $('#about-os').textContent = state.platform === "windows" ? "ویندوز" : state.platform;

  render();
  subscribeEngine();
  document.body.dataset.ready = "1";
  checkForUpdates({ silent: true });
}

function applySnapshot(snapshot) {
  state.version = snapshot.version ?? state.version;
  state.platform = snapshot.platform ?? state.platform;
  state.status = snapshot.state ?? "idle";
  state.lastOutput = snapshot.lastOutput ?? state.lastOutput;
  state.settings = {
    outputDir: snapshot.outputDir ?? state.settings.outputDir,
    halo: snapshot.halo ?? state.settings.halo,
    format: snapshot.format ?? state.settings.format,
    fps: snapshot.fps ?? state.settings.fps,
    countdown: snapshot.countdown ?? state.settings.countdown,
    monitorIndex: snapshot.monitorIndex ?? state.settings.monitorIndex,
    rememberLastDisplay: state.settings.rememberLastDisplay,
    language: "fa",
    theme: snapshot.theme ?? state.settings.theme,
    simpleMode: snapshot.simpleMode ?? state.settings.simpleMode,
    quality: snapshot.quality ?? state.settings.quality,
    audioSystem: snapshot.audioSystem ?? state.settings.audioSystem,
    audioMicrophone: snapshot.audioMicrophone ?? state.settings.audioMicrophone,
    audioBitrate: snapshot.audioBitrate ?? state.settings.audioBitrate,
    systemGain: snapshot.systemGain ?? state.settings.systemGain,
    micGain: snapshot.micGain ?? state.settings.micGain,
  };
  state.selectedDisplay = state.settings.monitorIndex ?? 0;
}

function applyDisplays(displays) {
  state.displays = Array.isArray(displays) && displays.length ? displays : [];
  if (state.displays.length <= state.selectedDisplay) state.selectedDisplay = 0;
}

/* ── rendering ────────────────────────────────────────────────────────────── */

function render() {
  renderDisplays();
  renderRail();
  renderAudio();
  renderActiveDisplay();
  renderRecordButton();
  renderStatus();
  renderStorage();
  renderUpdate();
  renderSettings();
  applyTheme();
  applyMode();
}

function renderDisplays() {
  const list = $('#display-list');
  if (!state.displays.length) {
    list.innerHTML = `<div class="library-empty" style="padding:18px 10px;border-radius:13px">
      <p>نمایشگری پیدا نشد</p></div>`;
    return;
  }
  list.innerHTML = state.displays
    .map((display) => {
      const active = display.index === state.selectedDisplay ? "is-active" : "";
      return `<button class="display-item ${active}" data-index="${display.index}">
        <span class="display-screen"></span>
        <span class="display-meta">
          <strong>نمایشگر ${toPersian(display.index + 1)}${display.primary ? " · اصلی" : ""}</strong>
          <span dir="ltr">${display.width} × ${display.height}</span>
        </span>
        <svg class="check" viewBox="0 0 15 15"><path d="M3 7.6l3 3 6-6.4"/></svg>
      </button>`;
    })
    .join("");

  $$(".display-item", list).forEach((item) => {
    item.addEventListener("click", () => {
      if (state.status !== "idle") return toast("در حال ضبط", "برای عوض کردن نمایشگر اول ضبط را متوقف کن.", "info");
      state.selectedDisplay = Number(item.dataset.index);
      state.settings.monitorIndex = state.selectedDisplay;
      persistSettings();
      render();
    });
  });
}

function renderActiveDisplay() {
  const display = state.displays[state.selectedDisplay];
  if (!display) return;
  $('#chip-res').textContent = `${display.width} × ${display.height}`;
  $('#chip-res').setAttribute("dir", "ltr");
  $('#preview-res').textContent = `${display.width} × ${display.height}`;
  $('#preview-display').textContent = `نمایشگر ${toPersian(display.index + 1)}`;
}

function renderRail() {
  setSegmented('#format-group', state.settings.format);
  setSegmented('#fps-group', String(state.settings.fps));
  setSegmented('#countdown-group', String(state.settings.countdown));
  $('#toggle-halo').checked = Boolean(state.settings.halo);
  $('#chip-fps').textContent = `${toPersian(state.settings.fps)} فریم`;
  $('#chip-format').textContent = state.settings.format.toUpperCase();
  const halo = $('#preview-halo');
  halo.textContent = state.settings.halo ? "هاله روشن" : "هاله خاموش";
  halo.classList.toggle("is-off", !state.settings.halo);
}

function renderRecordButton() {
  const button = $('#record-btn');
  const text = $('#record-btn-text');
  const icon = $('.record-btn-icon svg', button);
  const hint = $('.record-btn-hint', button);
  button.classList.toggle("is-recording", state.status === "recording" || state.status === "stopping");
  button.classList.toggle("is-stopping", state.status === "stopping");

  if (state.status === "recording") {
    text.textContent = "پایان ضبط";
    icon.innerHTML = `<rect x="6" y="6" width="12" height="12" rx="2.4" />`;
    hint.textContent = clock(state.elapsed);
  } else if (state.status === "stopping") {
    text.textContent = "در حال بستن فایل…";
    icon.innerHTML = `<rect x="6" y="6" width="12" height="12" rx="2.4" />`;
    hint.textContent = "…";
  } else {
    text.textContent = "شروع ضبط";
    icon.innerHTML = `<circle cx="12" cy="12" r="6" />`;
    hint.textContent = "R";
  }

  $('#preview').classList.toggle("is-live", state.status === "recording" || state.status === "stopping");
  $('#rec-badge').hidden = state.status !== "recording" && state.status !== "stopping";
  $('#helper-title').textContent =
    state.status === "idle" ? "همه‌چیز آماده است" : "ضبط در جریان است";
  $('#helper-sub').textContent =
    state.status === "idle"
      ? "محدودیت زمانی نداری؛ هر وقت خواستی متوقف کن."
      : "فایل موقت نوشته می‌شود و هنگام توقف، کامل ذخیره می‌شود.";
}

function renderStatus() {
  const pill = $('#status-pill');
  pill.dataset.state = state.status;
  $('#status-label').textContent =
    state.status === "recording" ? "در حال ضبط" : state.status === "stopping" ? "در حال ذخیره" : "آماده";
}

function renderStorage() {
  const path = state.settings.outputDir || "…";
  $('#output-path').textContent = path;
  $('#output-path').title = path;
  $('#settings-dir').value = path;
}

function renderUpdate() {
  const card = $('#update-card');
  const text = $('#update-text');
  const action = $('#update-action');
  card.dataset.state = state.update.status;
  action.hidden = true;
  $('#update-skip').hidden = true;

  switch (state.update.status) {
    case "checking":
      text.textContent = "بررسی نسخه…";
      break;
    case "current":
      text.textContent = "آخرین نسخه را داری";
      break;
    case "available":
      text.textContent = `نسخهٔ ${toPersian(state.update.tag)} آماده است`;
      action.hidden = false;
      action.textContent = "به‌روزرسانی";
      $('#update-skip').hidden = false;
      break;
    case "ignored":
      text.textContent = "این نسخه را رد کردی";
      break;
    case "downloading":
      text.textContent = state.update.message || "در حال دانلود…";
      break;
    case "installing":
      text.textContent = "نصب و راه‌اندازی دوباره…";
      break;
    case "error":
      // The command's own error text when there is one: "check failed" and
      // "saved to your Temp folder, open that file" are very different news.
      text.textContent = state.update.message || "بررسی نسخه ممکن نشد";
      break;
    default:
      text.textContent = "بررسی نسخه…";
  }
}

function renderSettings() {
  $('#settings-halo').checked = Boolean(state.settings.halo);
  $('#settings-remember').checked = Boolean(state.settings.rememberLastDisplay);
  $('#settings-simple').checked = Boolean(state.settings.simpleMode);
  setSegmented('#settings-format', state.settings.format);
  setSegmented('#settings-fps', String(state.settings.fps));
  setSegmented('#settings-quality', String(state.settings.quality));
  setSegmented('#settings-bitrate', String(state.settings.audioBitrate));
  setSegmented('#settings-theme', state.settings.theme);
}

function setSegmented(selector, value) {
  const group = $(selector);
  if (!group) return;
  $$(".seg", group).forEach((seg) => {
    seg.classList.toggle("is-active", seg.dataset.value === String(value));
  });
}

/* ── library ──────────────────────────────────────────────────────────────── */

function renderLibrary() {
  const host = $('#library');
  const count = $('#library-count');
  count.textContent = toPersian(state.library.length);

  if (!state.library.length) {
    host.innerHTML = `<div class="library-empty">
      <svg viewBox="0 0 34 34"><rect x="4" y="8" width="26" height="18" rx="4"/><path d="M13 14l6 3-6 3z"/></svg>
      <p>هنوز ضبطی اینجا نیست. اولین ضبط که تمام شود، همین‌جا فهرست می‌شود.</p>
    </div>`;
    return;
  }

  host.innerHTML = state.library
    .map(
      (clip, index) => `<article class="clip" data-index="${index}">
        <span class="clip-thumb" data-act="play" title="پخش">
          <svg viewBox="0 0 14 14"><path d="M4 2.6l7 4.4-7 4.4z"/></svg>
        </span>
        <div>
          <p class="clip-name" title="${clip.name}">${clip.name}</p>
          <p class="clip-sub">
            <span>${fileSize(clip.bytes)}</span>
            <span class="dot-sep"></span>
            <span>${clipDate(clip.name) || "—"}</span>
            ${clip.hasAudio ? '<span class="badge-audio">صدا</span>' : ""}
          </p>
        </div>
        <div class="clip-actions">
          <button class="icon-btn" data-act="reveal" title="نمایش در پوشه">
            <svg viewBox="0 0 16 16"><path d="M2.4 4.6h4l1.4 1.8h6.2v5.4a1 1 0 01-1 1H3.4a1 1 0 01-1-1z"/></svg>
          </button>
        </div>
      </article>`
    )
    .join("");

  $$("[data-act]", host).forEach((element) => {
    element.addEventListener("click", (event) => {
      const article = event.target.closest(".clip");
      const clip = state.library[Number(article?.dataset.index ?? 0)];
      if (!clip) return;
      const act = element.dataset.act;
      if (act === "play") playClip(clip);
      else if (act === "reveal") bridge.revealFile(clip.path).catch(() => {});
    });
  });
}

/** The engine has no listing command yet; the folder is offered where it lives. */
function bindLibrary() {
  $('#refresh-library')?.addEventListener("click", refreshLibrary);
  renderLibrary();
}

/* ── interactions ─────────────────────────────────────────────────────────── */

function bindWindowChrome() {
  $('#win-min')?.addEventListener("click", () => bridge.window.minimize());
  $('#win-max')?.addEventListener("click", () => bridge.window.toggleMaximize());
  $('#win-close')?.addEventListener("click", () => bridge.window.close());
  const bar = $('.titlebar');
  bar?.addEventListener("dblclick", (event) => {
    if (event.target.closest('.win-btn')) return;
    bridge.window.toggleMaximize();
  });
}

function bindNavigation() {
  $$('.side-item').forEach((item) => {
    item.addEventListener("click", () => switchPanel(item.dataset.panel));
  });
}

function switchPanel(panel) {
  if (!panel || panel === state.panel) return;
  state.panel = panel;
  $$('.side-item').forEach((item) => item.classList.toggle("is-active", item.dataset.panel === panel));
  $$('.panel').forEach((section) => {
    const active = section.id === `panel-${panel}`;
    section.classList.toggle("is-visible", active);
  });
}

function bindRecordControls() {
  $('#record-btn')?.addEventListener("click", () => {
    if (state.status === "idle") beginRecording();
    else if (state.status === "recording") endRecording();
  });

  $('#toggle-halo')?.addEventListener("change", (event) => {
    state.settings.halo = event.target.checked;
    persistSettings();
    renderRail();
  });

  bindSegmented('#format-group', (value) => {
    state.settings.format = value;
    persistSettings();
    render();
  });
  bindSegmented('#fps-group', (value) => {
    state.settings.fps = Number(value);
    persistSettings();
    render();
  });
  bindSegmented('#countdown-group', (value) => {
    state.settings.countdown = Number(value);
    persistSettings();
    render();
  });

  $('#reveal-folder')?.addEventListener("click", () => {
    if (state.settings.outputDir) bridge.revealFolder(state.settings.outputDir).catch(() => {});
  });

  $('#update-action')?.addEventListener("click", () => runUpdate());

  $('#update-skip')?.addEventListener("click", async () => {
    const tag = state.update.tag;
    if (!tag) return;
    state.update = { status: "ignored", tag: "", notes: [] };
    renderUpdate();
    await bridge.ignoreUpdate(tag).catch(() => {});
    toast("رد شد", `نسخهٔ ${toPersian(tag)} دیگر پیشنهاد نمی‌شود.`, "info");
  });
}

function bindSegmented(selector, onPick) {
  const group = $(selector);
  if (!group) return;
  $$('.seg', group).forEach((seg) => {
    seg.addEventListener("click", () => {
      if (state.status !== "idle" && selector !== '#settings-format' && selector !== '#settings-fps') {
        return toast("در حال ضبط", "این تنظیم پس از پایان ضبط اعمال می‌شود.", "info");
      }
      onPick(seg.dataset.value);
    });
  });
}

function bindSettings() {
  $('#settings-pick')?.addEventListener("click", async () => {
    const picked = await bridge.pickFolder().catch(() => null);
    if (!picked) return;
    state.settings.outputDir = picked;
    await persistSettings();
    render();
    toast("پوشه عوض شد", picked, "good");
  });

  $('#settings-halo')?.addEventListener("change", (event) => {
    state.settings.halo = event.target.checked;
    persistSettings();
    render();
  });

  $('#settings-remember')?.addEventListener("change", (event) => {
    state.settings.rememberLastDisplay = event.target.checked;
    persistSettings();
  });

  bindSegmented('#settings-format', (value) => {
    state.settings.format = value;
    persistSettings();
    render();
  });
  bindSegmented('#settings-fps', (value) => {
    state.settings.fps = Number(value);
    persistSettings();
    render();
  });

  $('#about-update')?.addEventListener("click", () => checkForUpdates({ silent: false }));
}

function bindShortcuts() {
  document.addEventListener("keydown", (event) => {
    const typing = event.target instanceof HTMLElement && /^(INPUT|TEXTAREA)$/.test(event.target.tagName);

    if (event.ctrlKey && event.key === "ArrowLeft") {
      event.preventDefault();
      switchPanel("library");
      return;
    }
    if (event.ctrlKey && event.key === "ArrowRight") {
      event.preventDefault();
      switchPanel("record");
      return;
    }
    if (event.ctrlKey && event.key === "ArrowUp") {
      event.preventDefault();
      switchPanel("settings");
      return;
    }
    // A bare R toggles recording, the way a media app expects.
    if (!typing && !event.ctrlKey && !event.altKey && !event.metaKey && event.key.toLowerCase() === "r") {
      event.preventDefault();
      if (state.status === "idle") beginRecording();
      else if (state.status === "recording") endRecording();
    }
  });
}

/* ── recording flow ───────────────────────────────────────────────────────── */

async function beginRecording() {
  const countdown = clamp(state.settings.countdown, 0, 10);
  if (countdown > 0) {
    // Guard against a second click (or a repeated keyboard shortcut) while the
    // countdown runs: the engine must be asked to start exactly once.
    if (state.status !== "idle") return;
    state.status = "counting";
    renderForCountdown();
    await runCountdown(countdown);
    state.status = "idle";
  }
  if (state.status !== "idle") return;
  try {
    await bridge.start();
    state.status = "recording";
    state.elapsed = 0;
    state.frames = 0;
    recordingStartedAt = Date.now();
    startClock();
    render();
  } catch (error) {
    state.status = "idle";
    render();
    toast("ضبط شروع نشد", String(error?.message ?? error ?? ""), "bad");
  }
}

function renderForCountdown() {
  $('#countdown').hidden = false;
  $('#helper-title').textContent = "آماده باش…";
  $('#helper-sub').textContent = "ضبط تا چند لحظهٔ دیگر شروع می‌شود.";
  $('#record-btn-text').textContent = "در حال آماده‌سازی…";
  $('#record-btn').classList.add("is-stopping");
}

async function endRecording() {
  try {
    await bridge.stop();
    state.status = "stopping";
    render();
  } catch (error) {
    toast("توقف انجام نشد", String(error?.message ?? error ?? ""), "bad");
  }
}

function runCountdown(seconds) {
  return new Promise((resolve) => {
    const layer = $('#countdown');
    const number = $('#countdown-number');
    if (!layer || !number) {
      resolve();
      return;
    }
    let remaining = seconds;
    layer.hidden = false;
    number.textContent = toPersian(remaining);
    number.style.animation = "none";
    void number.offsetWidth;
    number.style.animation = "";

    countdownTimer = setInterval(() => {
      if (!alive()) {
        clearInterval(countdownTimer);
        countdownTimer = null;
        layer.hidden = true;
        resolve();
        return;
      }
      remaining -= 1;
      if (remaining <= 0) {
        clearInterval(countdownTimer);
        countdownTimer = null;
        layer.hidden = true;
        resolve();
        return;
      }
      number.textContent = toPersian(remaining);
      number.style.animation = "none";
      void number.offsetWidth;
      number.style.animation = "";
    }, 1000);
  });
}

function startClock() {
  // Nothing to count before the take begins: a meter test would otherwise leave
  // a timer behind for a whole second.
  if (state.status !== "recording") return;
  stopClock();
  clockTimer = setInterval(() => {
    if (!alive() || state.status !== "recording") return;
    state.elapsed = Math.floor((Date.now() - recordingStartedAt) / 1000);
    $('#rec-clock').textContent = clock(state.elapsed);
    $('.record-btn-hint').textContent = clock(state.elapsed);
  }, 500);
}

function stopClock() {
  if (clockTimer) clearInterval(clockTimer);
  clockTimer = null;
}


/* ── theme & mode ─────────────────────────────────────────────────────────── */

const prefersLight = () =>
  typeof window.matchMedia === "function" &&
  window.matchMedia("(prefers-color-scheme: light)").matches;

/** Resolves "auto" against the operating system, then paints the document. */
function applyTheme() {
  const choice = state.settings.theme || "night";
  const resolved = choice === "auto" ? (prefersLight() ? "dawn" : "night") : choice;
  document.documentElement.dataset.theme = resolved;
  document.documentElement.style.colorScheme = resolved === "dawn" ? "light" : "dark";
  setSegmented("#settings-theme", choice);
}

function applyMode() {
  document.body.dataset.mode = state.settings.simpleMode ? "simple" : "advanced";
}

function bindThemeAndMode() {
  $('#theme-toggle')?.addEventListener("click", () => {
    // The title button flips straight between the two, and leaves "auto" behind.
    state.settings.theme = document.documentElement.dataset.theme === "dawn" ? "night" : "dawn";
    applyTheme();
    persistSettings();
  });

  $('#mode-toggle')?.addEventListener("click", () => {
    state.settings.simpleMode = !state.settings.simpleMode;
    applyMode();
    render();
    persistSettings();
    toast(
      state.settings.simpleMode ? "حالت ساده" : "حالت پیشرفته",
      state.settings.simpleMode ? "فقط گزینه‌های ضروری" : "همهٔ تنظیمات باز شد",
      "info"
    );
  });

  $('#settings-simple')?.addEventListener("change", (event) => {
    state.settings.simpleMode = event.target.checked;
    applyMode();
    persistSettings();
  });

  bindSegmented('#settings-theme', (value) => {
    state.settings.theme = value;
    applyTheme();
    persistSettings();
  });

  bindSegmented('#settings-quality', (value) => {
    state.settings.quality = Number(value);
    persistSettings();
  });

  bindSegmented('#settings-bitrate', (value) => {
    state.settings.audioBitrate = Number(value);
    persistSettings();
  });

  // "auto" should follow the system while the app is open.
  if (typeof window.matchMedia === "function") {
    const query = window.matchMedia("(prefers-color-scheme: light)");
    const onChange = () => state.settings.theme === "auto" && applyTheme();
    if (query.addEventListener) query.addEventListener("change", onChange);
    else if (query.addListener) query.addListener(onChange);
  }
}

/* ── audio ────────────────────────────────────────────────────────────────── */

function anyAudio() {
  return Boolean(state.settings.audioSystem || state.settings.audioMicrophone);
}

function renderAudio() {
  const system = $('#audio-system');
  const mic = $('#audio-mic');
  const master = $('#audio-master');
  if (!system || !mic || !master) return;

  system.checked = Boolean(state.settings.audioSystem);
  mic.checked = Boolean(state.settings.audioMicrophone);
  master.checked = anyAudio();

  $('#audio-strip').classList.toggle("is-muted", !anyAudio());
  $('#audio-system-row').classList.toggle("is-off", !state.settings.audioSystem);
  $('#audio-mic-row').classList.toggle("is-off", !state.settings.audioMicrophone);

  const systemSlider = $('#gain-system');
  const micSlider = $('#gain-mic');
  systemSlider.value = String(Math.round(state.settings.systemGain * 100));
  micSlider.value = String(Math.round(state.settings.micGain * 100));
  paintSlider(systemSlider);
  paintSlider(micSlider);
  $('#gain-system-value').textContent = `${toPersian(Math.round(state.settings.systemGain * 100))}٪`;
  $('#gain-mic-value').textContent = `${toPersian(Math.round(state.settings.micGain * 100))}٪`;
}

/** Fills the track up to the thumb, so the slider reads like a level. */
function paintSlider(slider) {
  const min = Number(slider.min || 0);
  const max = Number(slider.max || 100);
  const percent = ((Number(slider.value) - min) / (max - min)) * 100;
  slider.style.setProperty("--fill", `${percent}%`);
}

function bindAudio() {
  $('#audio-master')?.addEventListener("change", (event) => {
    const on = event.target.checked;
    state.settings.audioSystem = on;
    state.settings.audioMicrophone = false;
    if (!on) state.settings.audioMicrophone = false;
    // Turning audio on with MKV selected would be a silent file.
    if (on && state.settings.format !== "mp4") {
      state.settings.format = "mp4";
      toast("قالب MP4", "صدا فقط در MP4 ذخیره می‌شود.", "info");
    }
    render();
    persistSettings();
  });

  $('#audio-system')?.addEventListener("change", (event) => {
    state.settings.audioSystem = event.target.checked;
    if (event.target.checked && state.settings.format !== "mp4") {
      state.settings.format = "mp4";
      toast("قالب MP4", "صدا فقط در MP4 ذخیره می‌شود.", "info");
    }
    render();
    persistSettings();
  });

  $('#audio-mic')?.addEventListener("change", (event) => {
    state.settings.audioMicrophone = event.target.checked;
    if (event.target.checked) {
      state.settings.format = "mp4";
    }
    render();
    persistSettings();
  });

  const gains = [
    ['#gain-system', 'systemGain', '#gain-system-value'],
    ['#gain-mic', 'micGain', '#gain-mic-value'],
  ];
  for (const [selector, key, label] of gains) {
    const slider = $(selector);
    slider?.addEventListener("input", () => {
      state.settings[key] = Number(slider.value) / 100;
      paintSlider(slider);
      $(label).textContent = `${toPersian(Math.round(state.settings[key] * 100))}٪`;
    });
    slider?.addEventListener("change", () => persistSettings());
  }

  // A format switch away from MP4 has to turn audio off, or the take would be
  // rejected by the engine.
  document.querySelectorAll('#format-group [data-value]').forEach((button) => {
    button.addEventListener("click", () => {
      if (button.dataset.value !== "mp4" && anyAudio()) {
        state.settings.audioSystem = false;
        state.settings.audioMicrophone = false;
        toast("صدا خاموش شد", "MKV فعلاً صدا را نگه نمی‌دارد.", "info");
      }
    });
  });
}

function renderMeters(systemPeak, micPeak) {
  const system = document.querySelector('.meter[data-for="system"] span');
  const mic = document.querySelector('.meter[data-for="mic"] span');
  if (system) system.style.width = `${Math.min(100, Math.round(systemPeak * 100))}%`;
  if (mic) mic.style.width = `${Math.min(100, Math.round(micPeak * 100))}%`;
}

/* ── library & player ─────────────────────────────────────────────────────── */

async function refreshLibrary() {
  const clips = await bridge.listClips().catch(() => []);
  state.library = Array.isArray(clips) ? clips : [];
  renderLibrary();
}

async function playClip(clip) {
  if (!clip) return;
  state.playing = clip;
  const player = $('#player');
  const video = $('#player-video');
  if (!player || !video) return;

  // The scope starts empty: the engine has to grant this exact file before the
  // WebView is allowed to read it.
  await bridge.playClip(clip.path).catch((error) => {
    toast("پخش نشد", String(error?.message ?? error ?? ""), "bad");
  });

  // The asset protocol is what lets the WebView read a file outside the bundle.
  video.src = assetUrl(clip.path);
  video.load();
  const attempt = video.play?.();
  if (attempt && typeof attempt.catch === "function") {
    attempt.catch(() => {
      toast("پخش آماده است", "دکمهٔ پخش را بزن.", "info");
    });
  }
  $('#player-name').textContent = clip.name;
  $('#player-sub').textContent = `${fileSize(clip.bytes)} · ${clipDate(clip.name) || "—"}`;
  player.hidden = false;
  // Older WebViews and test DOMs may not implement this.
  player.scrollIntoView?.({ behavior: "smooth", block: "nearest" });
}

/** A path on disk → the URL the WebView can actually load. */
function assetUrl(path) {
  const converted = String(path).replace(/\\/g, "/");
  if (window.__TAURI__?.core?.convertFileSrc) return window.__TAURI__.core.convertFileSrc(path);
  return `asset://localhost/${encodeURIComponent(converted)}`;
}

function stopPlaying() {
  const video = $('#player-video');
  if (video) {
    video.pause?.();
    video.removeAttribute("src");
    video.load?.();
  }
  state.playing = null;
  $('#player').hidden = true;
}

function bindPlayer() {
  $('#player-close')?.addEventListener("click", stopPlaying);

  $('#player-open-folder')?.addEventListener("click", () => {
    if (state.playing) bridge.revealFile(state.playing.path).catch(() => {});
  });

  $('#player-delete')?.addEventListener("click", async () => {
    const clip = state.playing;
    if (!clip) return;
    try {
      await bridge.deleteClip(clip.path);
      stopPlaying();
      await refreshLibrary();
      toast("حذف شد", clip.name, "good");
    } catch (error) {
      toast("حذف نشد", String(error?.message ?? error ?? ""), "bad");
    }
  });

  $('#preview-expand')?.addEventListener("click", () => {
    $('#preview').classList.toggle("is-expanded");
  });
  document.addEventListener("keydown", (event) => {
    if (event.key === "Escape") {
      $('#preview').classList.remove("is-expanded");
      stopPlaying();
    }
  });
}

/* ── engine events ────────────────────────────────────────────────────────── */

async function subscribeEngine() {
  await bridge.event("kadrin://progress", (payload) => {
    if (!alive()) return;
    if (!payload) return;
    state.frames = payload.frames ?? state.frames;
    if (typeof payload.seconds === "number" && state.status === "recording") {
      state.elapsed = payload.seconds;
    }
  });

  await bridge.event("kadrin://preview", (dataUrl) => {
    if (!alive()) return;
    if (!dataUrl) return;
    const image = $('#preview-frame');
    const empty = $('#preview-empty');
    image.setAttribute("src", `data:image/jpeg;base64,${dataUrl}`);
    image.removeAttribute("hidden");
    image.hidden = false;
    empty.hidden = true;
  });

  await bridge.event("kadrin://saved", (payload) => {
    if (!alive()) return;
    stopClock();
    state.status = "idle";
    state.elapsed = 0;
    if (payload) {
      state.lastOutput = payload.path;
      state.library.unshift({
        name: payload.name,
        path: payload.path,
        bytes: payload.bytes,
        seconds: payload.seconds,
      });
      toast("ضبط ذخیره شد", `${payload.name} · ${fileSize(payload.bytes)}`, "good");
    }
    resetPreview();
    renderMeters(0, 0);
    render();
    refreshLibrary();
  });

  await bridge.event("kadrin://failed", (message) => {
    if (!alive()) return;
    stopClock();
    state.status = "idle";
    resetPreview();
    render();
    toast("ضبط ناتمام ماند", String(message ?? ""), "bad");
  });

  await bridge.event("kadrin://levels", (payload) => {
    if (!alive() || !payload) return;
    renderMeters(payload.system ?? 0, payload.mic ?? 0);
  });

  await bridge.event("kadrin://warning", (message) => {
    if (!alive()) return;
    toast("هشدار", String(message ?? ""), "info");
  });

  await bridge.event("kadrin://update-progress", (payload) => {
    if (!alive()) return;
    if (!payload) return;
    const percent = payload.total ? Math.round((payload.downloaded / payload.total) * 100) : 0;
    state.update = { ...state.update, status: "downloading", message: `دانلود ${toPersian(percent)}٪` };
    renderUpdate();
  });

  await bridge.event("kadrin://restarting", () => {
    state.update = { ...state.update, status: "installing" };
    renderUpdate();
  });
}

function resetPreview() {
  const image = $('#preview-frame');
  image.hidden = true;
  image.removeAttribute("src");
  $('#preview-empty').hidden = false;
  $('#rec-clock').textContent = clock(0);
}

/* ── updates ──────────────────────────────────────────────────────────────── */

async function checkForUpdates({ silent }) {
  state.update = { ...state.update, status: "checking" };
  renderUpdate();
  try {
    const result = await bridge.checkUpdates();
    if (result && result.tag) {
      state.update = { status: "available", tag: result.tag, notes: [] };
      if (!silent) toast("نسخهٔ تازه", String(result.tag), "info");
    } else {
      state.update = { status: "current", tag: "", notes: [] };
    }
  } catch {
    state.update = { status: "error", tag: "", notes: [] };
  }
  renderUpdate();
}

async function runUpdate() {
  state.update = { ...state.update, status: "downloading", message: "شروع دانلود…" };
  renderUpdate();
  try {
    await bridge.installUpdate();
  } catch (error) {
    const message = String(error?.message ?? error ?? "").trim();
    state.update = { ...state.update, status: "error", message };
    renderUpdate();
    toast("به‌روزرسانی نشد", message, "bad");
  }
}

/* ── persistence ──────────────────────────────────────────────────────────── */

let persistTimer = null;

function persistSettings() {
  if (persistTimer) clearTimeout(persistTimer);
  persistTimer = setTimeout(() => {
    // The window may have gone away between the change and this flush.
    if (!alive()) return;
    const payload = {
      outputDir: state.settings.outputDir,
      halo: state.settings.halo,
      format: state.settings.format,
      fps: state.settings.fps,
      monitorIndex: state.settings.monitorIndex,
      countdown: state.settings.countdown,
      language: "fa",
      rememberLastDisplay: state.settings.rememberLastDisplay,
      theme: state.settings.theme,
      simpleMode: state.settings.simpleMode,
      quality: state.settings.quality,
      audioSystem: state.settings.audioSystem,
      audioMicrophone: state.settings.audioMicrophone,
      audioBitrate: state.settings.audioBitrate,
      systemGain: state.settings.systemGain,
      micGain: state.settings.micGain,
    };
    bridge.saveSettings(payload).catch(() => {});
  }, 220);
}

/* ── toast ────────────────────────────────────────────────────────────────── */

const TOAST_ICONS = {
  good: `<path d="M3.6 8.4l3 3 5.8-6.2"/>`,
  bad: `<path d="M8 4.4v4.2M8 11.4v.2"/>`,
  info: `<path d="M8 4.2v.2M8 7v4.6"/>`,
};

function toast(title, message, tone = "info") {
  const host = $('#toasts');
  const element = document.createElement("div");
  element.className = "toast";
  element.dataset.tone = tone;
  element.innerHTML = `<span class="toast-icon"><svg viewBox="0 0 16 16">${TOAST_ICONS[tone] ?? TOAST_ICONS.info}</svg></span>
    <div class="toast-body"><strong>${title}</strong><span>${message}</span></div>`;
  host.appendChild(element);
  setTimeout(() => {
    element.classList.add("is-leaving");
    setTimeout(() => element.remove(), 240);
  }, 4200);
}

/* ── starfield ────────────────────────────────────────────────────────────── */

function drawStars() {
  const canvas = $('#stars');
  if (!canvas) return;
  const context = canvas.getContext("2d");
  if (!context) return;

  const dpr = Math.min(window.devicePixelRatio || 1, 2);
  const stars = Array.from({ length: 90 }, () => ({
    x: Math.random(),
    y: Math.random(),
    r: Math.random() * 1.1 + 0.25,
    phase: Math.random() * Math.PI * 2,
    speed: 0.15 + Math.random() * 0.5,
  }));

  function resize() {
    canvas.width = canvas.clientWidth * dpr;
    canvas.height = canvas.clientHeight * dpr;
  }

  function frame(time) {
    if (!alive()) return;
    const { width, height } = canvas;
    context.clearRect(0, 0, width, height);
    const t = time / 1000;
    for (const star of stars) {
      const twinkle = 0.42 + 0.58 * Math.abs(Math.sin(t * star.speed + star.phase));
      context.beginPath();
      context.arc(star.x * width, star.y * height, star.r * dpr, 0, Math.PI * 2);
      context.fillStyle = `rgba(198, 212, 255, ${twinkle * 0.62})`;
      context.fill();
    }
    starFrames = requestAnimationFrame(frame);
  }

  resize();
  window.addEventListener("resize", resize);
  starFrames = requestAnimationFrame(frame);
}

/* ── go ───────────────────────────────────────────────────────────────────── */

if (document.readyState === "loading") {
  document.addEventListener("DOMContentLoaded", boot, { once: true });
} else {
  boot();
}
