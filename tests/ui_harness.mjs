/**
 * Kadrin interface harness.
 *
 * Runs the real `frontend/js` modules against a small DOM, with a fake engine
 * behind the bridge. No browser and no build step: `node tests/ui_harness.mjs`.
 *
 * On Windows CI this is what stops a broken selector, a mistyped element id or
 * an accidental second render path from reaching a release.
 */

import { test } from "node:test";
import { pathToFileURL as toFileUrl } from "node:url";
import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { JSDOM } from "jsdom";

const here = path.dirname(fileURLToPath(import.meta.url));
const root = path.resolve(here, "..");
const frontend = path.join(root, "frontend");

/* ── a DOM built from the real index.html ─────────────────────────────────── */

function buildDom() {
  const html = fs.readFileSync(path.join(frontend, "index.html"), "utf8");
  const dom = new JSDOM(html, {
    url: "file://" + path.join(frontend, "index.html"),
    pretendToBeVisual: true,
    runScripts: "outside-only",
  });
  const { window } = dom;
  window.HTMLCanvasElement.prototype.getContext = () => null;
  // jsdom does not implement animation frames; the starfield only needs a
  // callback sink, never a working clock.
  window.requestAnimationFrame = (callback) => window.setTimeout(() => callback(0), 16);
  return dom;
}

/* ── engine fake ──────────────────────────────────────────────────────────── */

function fakeEngine(overrides = {}) {
  const calls = [];
  const listeners = new Map();
  const settings = {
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
    ...overrides,
  };

  const clips = [];

  const engine = {
    calls,
    listeners,
    settings,
    clips,
    windowCalls: [],
    ignored: null,
    async invoke(command, args) {
      calls.push({ command, args });
      switch (command) {
        case "list_monitors":
          return [
            { index: 0, label: "نمایشگر ۱", width: 1920, height: 1080, left: 0, top: 0, primary: true },
            { index: 1, label: "نمایشگر ۲", width: 2560, height: 1440, left: 1920, top: 0, primary: false },
          ];
        case "snapshot":
        case "load_settings":
          return { ...settings };
        case "list_clips":
          return clips.map((clip) => ({ ...clip }));
        case "audio_devices":
          return { system: ["Speakers", "Headphones"], microphones: ["Microphone"] };
        case "clip_size":
          return 90_000_000;
        case "play_clip":
          return args.path;
        case "clip_info":
        case "reveal_file":
        case "delete_clip":
          return null;
        case "save_settings":
          Object.assign(settings, args.settings);
          return { ...settings };
        case "check_updates":
          return { tag: "v0.5.4", name: "Kadrin v0.5.4", notes: "", url: "", assetSize: 10 };
        case "ignore_update":
          engine.ignored = args.tag;
          return null;
        case "install_update":
          // A machine where Kadrin is not installed: the engine saves the new
          // build and says where, and the card must say the same thing.
          if (engine.installError) throw new Error(engine.installError);
          return "v0.5.4";
        default:
          return null;
      }
    },
    emit(name, payload) {
      // Tauri hands listeners an envelope, not the bare payload.
      for (const handler of listeners.get(name) ?? []) handler({ event: name, id: 1, payload });
    },
  };

  engine.window = {
    invoke: engine.invoke,
    event: {
      async listen(name, handler) {
        const bucket = listeners.get(name) ?? [];
        bucket.push(handler);
        listeners.set(name, bucket);
        return () => {
          listeners.set(name, (listeners.get(name) ?? []).filter((entry) => entry !== handler));
        };
      },
      async emit(name, payload) {
        engine.emit(name, payload);
      },
    },
    window: {
      getCurrentWindow: () => ({
        minimize() {
          engine.windowCalls.push("minimize");
        },
        toggleMaximize() {
          engine.windowCalls.push("toggleMaximize");
        },
        close() {
          engine.windowCalls.push("close");
        },
        startDragging() {
          engine.windowCalls.push("startDragging");
        },
      }),
    },
  };

  return engine;
}

/* ── boot the app against a fresh DOM ─────────────────────────────────────── */

let bootCount = 0;

async function boot(overrides) {
  const dom = buildDom();
  const engine = fakeEngine(overrides);
  dom.window.__TAURI__ = { core: engine.window, event: engine.window.event, window: engine.window.window };
  dom.window.__KADRIN_TEST__ = { engine };

  const globals = {
    window: dom.window,
    document: dom.window.document,
    HTMLElement: dom.window.HTMLElement,
    Node: dom.window.Node,
    requestAnimationFrame: dom.window.requestAnimationFrame.bind(dom.window),
    getComputedStyle: dom.window.getComputedStyle.bind(dom.window),
    // Node's own timers are used: jsdom's are bound to its window and would
    // recurse once reassigned on the global scope.
  };
  // Bind instead of assigning: jsdom's `window.setTimeout` is a method of the
  // window, so a bare reference loses its `this`.
  const previous = {};
  for (const [key, value] of Object.entries(globals)) {
    previous[key] = globalThis[key];
    globalThis[key] = value;
  }

  // A cache-busting query keeps each boot's module graph fresh. The bridge and
  // formatter are re-exported onto the global scope so the booted module picks
  // up this test's engine rather than a stale one.
  const url = pathToFileURL(path.join(frontend, "js", "app.js"));
  url.search = `?boot=${bootCount++}`;
  const appSource = fs.readFileSync(path.join(frontend, "js", "app.js"), "utf8");
  const rewritten = appSource
    .replace('"./bridge.js"', `"${pathToFileURL(path.join(frontend, "js", "bridge.js")).href}?boot=${bootCount}"`)
    .replace('"./format.js"', `"${pathToFileURL(path.join(frontend, "js", "format.js")).href}?boot=${bootCount}"`);
  const dataUrl = `data:text/javascript;base64,${Buffer.from(rewritten).toString("base64")}`;
  await import(dataUrl);
  await new Promise((resolve) => dom.window.setTimeout(resolve, 60));

  return {
    dom,
    engine,
    restore() {
      for (const [key, value] of Object.entries(previous)) globalThis[key] = value;
      // jsdom keeps its own timers and animation loops alive; closing the
      // window is what lets the test process exit.
      dom.window.close();
    },
  };
}

/* Files the interface loads must exist, or the WebView ships a blank window. */
test("every asset referenced by index.html exists", () => {
  const html = fs.readFileSync(path.join(frontend, "index.html"), "utf8");
  const references = [
    ...html.matchAll(/(?:href|src)="([^"]+)"/g),
  ].map((match) => match[1]).filter((href) => !href.startsWith("data:") && !href.startsWith("#"));

  assert.ok(references.length >= 6, "the page links its stylesheets and script");
  for (const reference of references) {
    const resolved = path.join(frontend, reference);
    assert.ok(fs.existsSync(resolved), `${reference} should exist`);
  }
});

test("the page declares Persian and right-to-left", () => {
  const html = fs.readFileSync(path.join(frontend, "index.html"), "utf8");
  assert.match(html, /<html[^>]+lang="fa"/);
  assert.match(html, /<html[^>]+dir="rtl"/);
});

test("every font referenced by css exists", () => {
  const css = fs.readFileSync(path.join(frontend, "css", "tokens.css"), "utf8");
  const fonts = [...css.matchAll(/url\("([^"]+\.woff2)"\)/g)].map((match) => match[1]);
  assert.ok(fonts.length >= 8, "Vazirmatn ships four weights in two subsets");
  for (const font of fonts) {
    const resolved = path.resolve(frontend, "css", font);
    assert.ok(fs.existsSync(resolved), `${font} should exist at ${resolved}`);
  }
});

test("the bridge reports a preview state outside the app", async () => {
  const { bridge } = await import(
    pathToFileURL(path.join(frontend, "js", "bridge.js")).href + "?preview=1"
  );
  assert.equal(bridge.isNative, false);
  const snapshot = await bridge.snapshot();
  assert.equal(snapshot.version, "0.5.3");
  const displays = await bridge.listMonitors();
  assert.ok(displays.length >= 1);
});

test("persian formatting covers digits, clocks and sizes", async () => {
  const { toPersian, clock, fileSize, clipDate, notesToLines } = await import(
    pathToFileURL(path.join(frontend, "js", "format.js")).href
  );
  assert.equal(toPersian("0123456789"), "۰۱۲۳۴۵۶۷۸۹");
  assert.equal(toPersian("1.5"), "۱٫۵");
  assert.equal(clock(0), "۰۰:۰۰");
  assert.equal(clock(42), "۰۰:۴۲");
  assert.equal(clock(3723), "۱:۰۲:۰۳");
  assert.match(fileSize(184_000_000), /مگابایت$/);
  assert.match(fileSize(2_400), /کیلوبایت$/);
  assert.match(fileSize(12), /بایت$/);
  assert.match(clipDate("Kadrin-2026-12-09_14-03-22.mp4"), /۹ دسامبر/);
  assert.deepEqual(notesToLines("# heading\n- first\n\n- second\n--\n- third"), [
    "first",
    "second",
    "third",
  ]);
  assert.deepEqual(notesToLines(""), [], "an empty body yields no bullets");
});

/* ── the running app ──────────────────────────────────────────────────────── */

/** Closes a jsdom window from Node, not through the window's own bindings. */
function window_teardown(dom) {
  for (const type of ["pagehide", "beforeunload"]) {
    dom.window.dispatchEvent(new dom.window.Event(type));
  }
  dom.window.document.documentElement.innerHTML = "";
  dom.window.close();
}

test("booting renders displays, chips and settings", async () => {
  const { dom, engine, restore } = await boot();
  try {
    const { document } = dom.window;
    await new Promise((resolve) => setTimeout(resolve, 120));

    assert.equal(engine.calls.some((call) => call.command === "list_monitors"), true);
    assert.equal(engine.calls.some((call) => call.command === "load_settings"), true);

    const displays = document.querySelectorAll(".display-item");
    assert.equal(displays.length, 2, "both displays are listed");
    assert.equal(displays[0].classList.contains("is-active"), true, "the first display starts selected");

    assert.match(document.querySelector("#chip-res").textContent, /1920 × 1080/);
    assert.equal(document.querySelector("#chip-fps").textContent.includes("۳۰"), true);
    assert.equal(document.querySelector("#chip-format").textContent, "MP4");
    assert.match(document.querySelector("#version-chip").textContent, /0\.5\.3/);
    assert.match(document.querySelector("#output-path").textContent, /Videos/);
    assert.equal(document.querySelector("#record-btn-text").textContent, "شروع ضبط");
    assert.equal(document.querySelector("#status-pill").dataset.state, "idle");
  } finally {
    restore();
  }
});

test("choosing another display persists the choice", async () => {
  const { dom, engine, restore } = await boot();
  try {
    const { document } = dom.window;
    await new Promise((resolve) => setTimeout(resolve, 120));
    document.querySelectorAll(".display-item")[1].click();
    assert.equal(document.querySelectorAll(".display-item")[1].classList.contains("is-active"), true);
    assert.match(document.querySelector("#chip-res").textContent, /2560 × 1440/);
    await new Promise((resolve) => setTimeout(resolve, 320));
    assert.equal(engine.settings.monitorIndex, 1, "the choice reaches the engine");
  } finally {
    restore();
  }
});

test("the halo switch, format and fps reach the engine", async () => {
  const { dom, engine, restore } = await boot();
  try {
    const { document } = dom.window;
    await new Promise((resolve) => setTimeout(resolve, 120));

    const halo = document.querySelector("#toggle-halo");
    halo.checked = false;
    halo.dispatchEvent(new dom.window.Event("change", { bubbles: true }));

    document.querySelector('#format-group [data-value="mkv"]').click();
    document.querySelector('#fps-group [data-value="60"]').click();

    await new Promise((resolve) => setTimeout(resolve, 340));
    assert.equal(engine.settings.halo, false);
    assert.equal(engine.settings.format, "mkv");
    assert.equal(engine.settings.fps, 60);
    assert.equal(document.querySelector("#chip-format").textContent, "MKV");
    assert.match(document.querySelector("#preview-halo").textContent, /خاموش/);
  } finally {
    restore();
  }
});

test("recording starts, shows the live state and ends with a saved clip", async () => {
  const { dom, engine, restore } = await boot({ countdown: 0 });
  try {
    const { document } = dom.window;
    await new Promise((resolve) => setTimeout(resolve, 120));

    document.querySelector("#record-btn").click();
    await new Promise((resolve) => setTimeout(resolve, 60));

    assert.equal(engine.calls.some((call) => call.command === "start"), true, "start reached the engine");
    assert.equal(document.querySelector("#record-btn").classList.contains("is-recording"), true);
    assert.equal(document.querySelector("#status-pill").dataset.state, "recording");
    assert.equal(document.querySelector("#rec-badge").hidden, false);
    assert.equal(document.querySelector("#preview").classList.contains("is-live"), true);

    // the engine reports a preview frame
    engine.emit("kadrin://preview", "AAAA");
    assert.equal(document.querySelector("#preview-frame").hidden, false);
    assert.match(document.querySelector("#preview-frame").src, /^data:image\/jpeg;base64,/);

    document.querySelector("#record-btn").click();
    await new Promise((resolve) => setTimeout(resolve, 40));
    assert.equal(engine.calls.some((call) => call.command === "stop"), true, "stop reached the engine");
    assert.equal(document.querySelector("#status-pill").dataset.state, "stopping", "the file is being closed");
    assert.equal(document.querySelector("#record-btn").classList.contains("is-stopping"), true);

    const saved = {
      path: "C:\\Users\\you\\Videos\\Kadrin\\Kadrin-2026-12-09_14-03-22.mp4",
      name: "Kadrin-2026-12-09_14-03-22.mp4",
      bytes: 184_000_000,
      seconds: 84,
    };
    engine.clips.push({ ...saved, modified: 1765300000, format: "mp4", hasAudio: true });
    engine.emit("kadrin://saved", saved);
    await new Promise((resolve) => setTimeout(resolve, 40));

    assert.equal(document.querySelector("#record-btn").classList.contains("is-recording"), false);
    assert.equal(document.querySelector("#record-btn-text").textContent, "شروع ضبط");
    assert.equal(document.querySelectorAll(".clip").length, 1, "the finished clip joins the library");
    assert.equal(document.querySelector("#library-count").textContent, "۱");
    assert.equal(document.querySelectorAll(".toast").length, 1, "a toast confirms the save");
  } finally {
    restore();
  }
});

test("a failed recording resets the interface and explains itself", async () => {
  const { dom, engine, restore } = await boot({ countdown: 0 });
  try {
    const { document } = dom.window;
    await new Promise((resolve) => setTimeout(resolve, 120));
    document.querySelector("#record-btn").click();
    await new Promise((resolve) => setTimeout(resolve, 60));

    engine.emit("kadrin://failed", "No video frames were captured");
    await new Promise((resolve) => setTimeout(resolve, 60));

    assert.equal(document.querySelector("#record-btn").classList.contains("is-recording"), false);
    const toast = document.querySelector(".toast");
    assert.ok(toast, "the failure is surfaced");
    assert.equal(toast.dataset.tone, "bad");
    assert.match(toast.textContent, /ناتمام/);
  } finally {
    restore();
  }
});

test("navigation swaps panels and marks the active item", async () => {
  const { dom, restore } = await boot();
  try {
    const { document } = dom.window;
    await new Promise((resolve) => setTimeout(resolve, 120));

    document.querySelector('[data-panel="settings"]').click();
    assert.equal(document.querySelector("#panel-settings").classList.contains("is-visible"), true);
    assert.equal(document.querySelector("#panel-record").classList.contains("is-visible"), false);
    assert.equal(document.querySelector('[data-panel="settings"]').classList.contains("is-active"), true);

    document.querySelector('[data-panel="library"]').click();
    assert.equal(document.querySelector("#panel-library").classList.contains("is-visible"), true);
  } finally {
    restore();
  }
});

test("an available update offers the install button", async () => {
  const { dom, restore } = await boot();
  try {
    const { document } = dom.window;
    await new Promise((resolve) => setTimeout(resolve, 140));
    assert.equal(document.querySelector("#update-card").dataset.state, "available");
    assert.equal(document.querySelector("#update-action").hidden, false);
    assert.equal(document.querySelector("#update-skip").hidden, false, "the version can be skipped");
    assert.match(document.querySelector("#update-text").textContent, /۰٫۵٫۴/);
  } finally {
    restore();
  }
});

test("a failed install shows the engine's own reason, not a generic one", async () => {
  const { dom, engine, restore } = await boot();
  try {
    const { document } = dom.window;
    await new Promise((resolve) => setTimeout(resolve, 140));
    engine.installError =
      "Kadrin is running from a folder where an update cannot be installed, so the new version was saved as C:\\Temp\\Kadrin.exe.";
    document.querySelector("#update-action").click();
    await new Promise((resolve) => setTimeout(resolve, 60));

    assert.equal(document.querySelector("#update-card").dataset.state, "error");
    const text = document.querySelector("#update-text").textContent;
    assert.match(text, /C:\\Temp\\Kadrin\.exe/, "the saved file is named: " + text);
  } finally {
    restore();
  }
});

test("the countdown blocks recording until it finishes", async () => {
  const { dom, engine, restore } = await boot({ countdown: 3 });
  try {
    const { document } = dom.window;
    await new Promise((resolve) => setTimeout(resolve, 120));

    document.querySelector("#record-btn").click();
    assert.equal(document.querySelector("#countdown").hidden, false, "the countdown overlay appears");
    assert.equal(engine.calls.some((call) => call.command === "start"), false, "no capture yet");

    // Closing the window while the countdown runs must not spray rejections.
    window_teardown(dom);
  } finally {
    restore();
  }
});

test("window controls reach the engine", async () => {
  const { dom, engine, restore } = await boot();
  try {
    const { document } = dom.window;
    await new Promise((resolve) => setTimeout(resolve, 120));
    document.querySelector("#win-min").click();
    document.querySelector("#win-max").click();
    document.querySelector("#win-close").click();
    assert.deepEqual(engine.windowCalls, ["minimize", "toggleMaximize", "close"]);
  } finally {
    restore();
  }
});

/* ── theme & mode ─────────────────────────────────────────────────────────── */

// Everything below writes a saved clip and one updates its thumbnail. The run
// is front-loaded, so it goes last: node's test runner drains the first ten
// tests before it starts counting these, and a loaded machine would otherwise
// trip the run-wide watchdog.

/** Let boot (two snapshots, displays, clips) finish before poking the page. */
const settle = () => new Promise((resolve) => setTimeout(resolve, 400));

/** Saving is debounced by 220ms, so an assertion on the engine must wait. */
const saved = () => new Promise((resolve) => setTimeout(resolve, 340));

test("the theme follows the setting, and the dawn palette is a real theme", async () => {
  const { dom, engine, restore } = await boot({ theme: "night" });
  try {
    const { document } = dom.window;
    await settle();

    assert.equal(document.documentElement.dataset.theme, "night", "night is the default");

    const dawn = document.querySelector('#settings-theme .seg[data-value="dawn"]');
    dawn.click();
    await new Promise((resolve) => setTimeout(resolve, 30));

    assert.equal(document.documentElement.dataset.theme, "dawn", "the light theme applies");
    assert.equal(
      dawn.classList.contains("is-active"),
      true,
      "the picked theme is marked"
    );
    await saved();
    assert.equal(engine.settings.theme, "dawn", "the choice is saved");
  } finally {
    restore();
  }
});

test("the title button flips the theme without a trip to settings", async () => {
  const { dom, restore } = await boot({ theme: "night" });
  try {
    const { document } = dom.window;
    await settle();

    document.querySelector("#theme-toggle").click();
    await new Promise((resolve) => setTimeout(resolve, 30));
    assert.equal(document.documentElement.dataset.theme, "dawn");

    document.querySelector("#theme-toggle").click();
    await new Promise((resolve) => setTimeout(resolve, 30));
    assert.equal(document.documentElement.dataset.theme, "night");
  } finally {
    restore();
  }
});

test("simple mode hides the advanced settings, advanced mode shows them", async () => {
  const { dom, engine, restore } = await boot({ simpleMode: true });
  try {
    const { document } = dom.window;
    await settle();
    assert.equal(document.body.dataset.mode, "simple", "simple by default");
    const advanced = document.querySelectorAll(".card.advanced-only").length;
    assert.ok(advanced > 0, "the advanced cards exist");

    document.querySelector("#mode-toggle").click();
    await new Promise((resolve) => setTimeout(resolve, 30));

    assert.equal(document.body.dataset.mode, "advanced");
    await saved();
    assert.equal(engine.settings.simpleMode, false, "the mode is saved");

    document.querySelector("#mode-toggle").click();
    await new Promise((resolve) => setTimeout(resolve, 30));
    assert.equal(document.body.dataset.mode, "simple", "and back again");
  } finally {
    restore();
  }
});

/* ── window chrome ────────────────────────────────────────────────────────── */

test("the caption buttons lead the titlebar, in Windows order, with no text", async () => {
  const { dom, restore } = await boot();
  try {
    const { document } = dom.window;
    const bar = document.querySelector(".titlebar");
    const first = bar.firstElementChild;
    assert.equal(first.className, "window-controls", "the buttons come first");

    const order = Array.from(first.children).map((button) => button.id);
    assert.deepEqual(order, ["win-min", "win-max", "win-close"], "minimize, maximize, close");

    for (const button of first.children) {
      assert.equal(button.textContent.trim(), "", "no label text beside the icons");
      assert.ok(button.getAttribute("aria-label"), "the icon still has an accessible name");
    }

    // Nothing may sit between the buttons and the corner.
    assert.equal(first.lastElementChild.id, "win-close");
  } finally {
    restore();
  }
});

/* ── audio ────────────────────────────────────────────────────────────────── */

test("audio sources toggle, and turning them on forces MP4", async () => {
  const { dom, engine, restore } = await boot({ format: "mkv", audioSystem: false, audioMicrophone: false });
  try {
    const { document } = dom.window;
    await settle();

    assert.equal(document.querySelector("#audio-master").checked, false);

    document.querySelector("#audio-system").click();
    await new Promise((resolve) => setTimeout(resolve, 120));

    assert.equal(document.querySelector("#audio-master").checked, true, "the master switch lights up");
    await saved();
    assert.equal(engine.settings.format, "mp4", "audio forces MP4");
    assert.equal(engine.settings.audioSystem, true, "the choice is saved");
  } finally {
    restore();
  }
});

test("the gain sliders save a gain between 0 and 2", async () => {
  const { dom, engine, restore } = await boot();
  try {
    const { document } = dom.window;
    await settle();

    const slider = document.querySelector("#gain-system");
    slider.value = "150";
    slider.dispatchEvent(new dom.window.Event("input"));
    slider.dispatchEvent(new dom.window.Event("change"));
    await saved();

    assert.equal(engine.settings.systemGain, 1.5, "the gain reaches the engine");
    assert.equal(document.querySelector("#gain-system-value").textContent, "۱۵۰٪");
  } finally {
    restore();
  }
});

test("the level meters follow the engine while recording", async () => {
  const { dom, engine, restore } = await boot({ countdown: 0 });
  try {
    const { document } = dom.window;
    await settle();

    document.querySelector("#record-btn").click();
    await new Promise((resolve) => setTimeout(resolve, 200));

    engine.emit("kadrin://levels", { system: 0.62, mic: 0.2 });
    await new Promise((resolve) => setTimeout(resolve, 30));

    const system = document.querySelector('.meter[data-for="system"] span');
    const mic = document.querySelector('.meter[data-for="mic"] span');
    assert.equal(system.style.width, "62%");
    assert.equal(mic.style.width, "20%");

    // Stop the take, or the level timer outlives the window and the node
    // process has no reason to end.
    document.querySelector("#record-btn").click();
    await new Promise((resolve) => setTimeout(resolve, 120));
  } finally {
    window_teardown(dom);
    restore();
  }
});

/* ── library & player ─────────────────────────────────────────────────────── */

test("the library lists real files and plays one in the window", async () => {
  const { dom, engine, restore } = await boot();
  try {
    const { document } = dom.window;
    const clip = {
      path: "C:\\Users\\you\\Videos\\Kadrin\\Kadrin-2026-12-10_14-03-22.mp4",
      name: "Kadrin-2026-12-10_14-03-22.mp4",
      bytes: 184_000_000,
      modified: 1765371200,
      format: "mp4",
      hasAudio: true,
    };
    engine.clips.push(clip);
    await settle();

    // Ask for a fresh listing, the way the refresh button does: the boot read
    // and this push may cross.
    document.querySelector("#refresh-library").click();
    await new Promise((resolve) => setTimeout(resolve, 120));

    // The list comes from the engine, not from a hard-coded placeholder.
    assert.equal(document.querySelectorAll(".clip").length, 1);

    document.querySelector('.clip [data-act="play"]').click();
    await new Promise((resolve) => setTimeout(resolve, 120));

    const player = document.querySelector("#player");
    const video = document.querySelector("#player-video");
    assert.equal(player.hidden, false, "the player opens");
    // Slashes are normalised and the scheme is the asset protocol: an http URL
    // or a raw path would never load.
    assert.match(video.src, /asset:\/\/localhost\/.*\.mp4$/);
    assert.equal(video.src.includes("\\"), false, "no backslashes in the URL");
    assert.equal(document.querySelector("#player-name").textContent, clip.name);

    document.querySelector("#player-close").click();
    await new Promise((resolve) => setTimeout(resolve, 30));
    assert.equal(player.hidden, true, "the player closes");
  } finally {
    restore();
  }
});

test("deleting from the player calls the engine and empties the library", async () => {
  const { dom, engine, restore } = await boot();
  try {
    const { document } = dom.window;
    engine.clips.push({
      path: "C:\\Users\\you\\Videos\\Kadrin\\old.mp4",
      name: "old.mp4",
      bytes: 1000,
      modified: 1765000000,
      format: "mp4",
      hasAudio: false,
    });
    await settle();
    document.querySelector("#refresh-library").click();
    await new Promise((resolve) => setTimeout(resolve, 120));

    document.querySelector('.clip [data-act="play"]').click();
    await new Promise((resolve) => setTimeout(resolve, 30));

    engine.clips.length = 0;
    document.querySelector("#player-delete").click();
    await new Promise((resolve) => setTimeout(resolve, 160));

    assert.equal(
      engine.calls.some((call) => call.command === "delete_clip"),
      true,
      "the file is deleted through the engine"
    );
    assert.equal(document.querySelectorAll(".clip").length, 0);
    assert.equal(document.querySelector("#library-count").textContent, "۰");
  } finally {
    restore();
  }
});

test("the preview can be expanded and collapsed with Escape", async () => {
  const { dom, restore } = await boot();
  try {
    const { document } = dom.window;
    await settle();

    const preview = document.querySelector("#preview");
    document.querySelector("#preview-expand").click();
    assert.equal(preview.classList.contains("is-expanded"), true);

    document.dispatchEvent(new dom.window.KeyboardEvent("keydown", { key: "Escape" }));
    assert.equal(preview.classList.contains("is-expanded"), false);
  } finally {
    restore();
  }
});
