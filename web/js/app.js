/* ══════════════════════════════════════════════════════════════════
   Kadrin Studio — interaction layer
   Pure DOM, no dependencies. Mirrors the Rust recorder state machine:
   idle → recording → finalizing → idle (+ last saved file).
   ══════════════════════════════════════════════════════════════════ */
(() => {
  "use strict";

  const $ = (sel, root = document) => root.querySelector(sel);
  const $$ = (sel, root = document) => [...root.querySelectorAll(sel)];

  const bridge = window.KadrinBridge;

  /* ── i18n: Persian-first, with the English source in the DOM ─── */
  const FA = (window.KADRIN_I18N && window.KADRIN_I18N.fa) || {};
  const t = (text) => (document.documentElement.dir === "rtl" ? FA[text] || text : text);

  /* ── State ──────────────────────────────────────────────────── */
  const state = {
    phase: "idle",         // idle | recording | finalizing
    startedAt: 0,
    stoppedAt: 0,
    elapsed: 0,            // ms accumulated when paused/stopped
    frames: 0,
    fps: 30,
    format: "MP4",
    display: 0,
    resolution: "1920 × 1080",
    halo: true,
    folder: "Videos\\Kadrin",
    rafId: 0,
  };

  /* ── Formatters ─────────────────────────────────────────────── */
  const pad = (n, w = 2) => String(Math.floor(n)).padStart(w, "0");

  function clock(ms) {
    const total = Math.max(0, ms) / 1000;
    const h = Math.floor(total / 3600);
    const m = Math.floor((total % 3600) / 60);
    const s = Math.floor(total % 60);
    return h > 0 ? `${pad(h)}:${pad(m)}:${pad(s)}` : `${pad(m)}:${pad(s)}`;
  }

  function timerText(ms) {
    const total = Math.max(0, ms) / 1000;
    const h = Math.floor(total / 3600);
    const m = Math.floor((total % 3600) / 60);
    const s = Math.floor(total % 60);
    const tenths = Math.floor((total * 10) % 10);
    const body = `${pad(m)}:${pad(s)}.${tenths}`;
    return h > 0 ? `${pad(h)}:${body}` : body;
  }

  /* ── Toast ──────────────────────────────────────────────────── */
  const toastHost = $("#toasts");
  function toast(message, tone = "ok", ttl = 2600) {
    const el = document.createElement("div");
    el.className = `toast${tone === "ok" ? "" : ` toast--${tone}`}`;
    el.innerHTML = `<span class="toast__dot"></span><span>${message}</span>`;
    toastHost.appendChild(el);
    setTimeout(() => {
      el.classList.add("is-out");
      el.addEventListener("animationend", () => el.remove(), { once: true });
    }, ttl);
  }

  /* ── Elements ───────────────────────────────────────────────── */
  const el = {
    canvas: $("#canvas"),
    screen: $("#canvasScreen"),
    canvasLive: $("#canvasLive"),
    canvasRes: $("#canvasRes"),
    canvasRecTime: $("#canvasRecTime"),
    canvasRec: $("#canvasRec"),
    timerPanel: $(".panel--timer"),
    timer: $("#timer"),
    frames: $("#frameCount"),
    quality: $("#recQuality"),
    recBtn: $("#recordBtn"),
    recLabel: $("#recordLabel"),
    hint: $("#recordHint"),
    titleState: $("#titleRecState"),
    titleLabel: $("#titleRecLabel"),
    formatBadge: $("#deckFormatBadge"),
    formatGroup: $("#formatGroup"),
    fpsGroup: $("#fpsGroup"),
    displaySelect: $("#displaySelect"),
    haloSwitch: $("#haloSwitch"),
    toggleHalo: $("#toggleHalo"),
    folderText: $("#folderText"),
    folderBtn: $("#folderPath"),
    pickFolder: $("#pickFolder"),
    openFolder: $("#openFolder"),
    recentName: $("#recentName"),
    recentDetail: $("#recentDetail"),
    scrim: $("#updateScrim"),
    mockTitle: $("#mockTitle"),
  };

  /* ── Render ─────────────────────────────────────────────────── */
  function renderTitleState() {
    const map = {
      idle:       ["ready", "Ready"],
      recording:  ["recording", "Recording"],
      finalizing: ["finalizing", "Finalizing"],
    };
    const [stateName, label] = map[state.phase];
    el.titleState.dataset.state = stateName;
    el.titleLabel.textContent = t(label);
  }

  function renderRecordButton() {
    el.recBtn.dataset.state = state.phase;
    el.recBtn.querySelector(".record-btn__kbd").style.display = state.phase === "recording" ? "none" : "";
    if (state.phase === "recording") {
      el.recLabel.textContent = t("Stop recording");
      el.hint.textContent = t("Halo is baked into every frame. Ctrl R to stop.");
    } else if (state.phase === "finalizing") {
      el.recLabel.textContent = t("Finalizing…");
      el.hint.textContent = t("Writing the file — Kadrin renames it when it is safe.");
    } else {
      el.recLabel.textContent = t("Start recording");
      el.hint.textContent = t("Screen capture includes the halo. Everything stays local.");
    }
    el.canvas.classList.toggle("is-recording", state.phase !== "idle");
    el.canvas.dataset.phase = state.phase;
    el.timerPanel.classList.toggle("is-recording", state.phase === "recording");
    el.canvasLive.innerHTML = `<i></i> ${t(state.phase === "recording" ? "Live" : "Preview")}`;
  }

  function renderStats() {
    el.timer.textContent = timerText(state.elapsed);
    el.frames.textContent = `${state.frames.toLocaleString("en-US")} ${t("frames")}`;
    el.canvasRecTime.textContent = clock(state.elapsed);
  }

  function renderHalo() {
    el.canvas.classList.toggle("no-halo", !state.halo);
    el.haloSwitch.classList.toggle("is-on", state.halo);
    el.haloSwitch.setAttribute("aria-checked", String(state.halo));
    el.toggleHalo.classList.toggle("is-active", state.halo);
  }

  function renderFormat() {
    el.formatBadge.textContent = state.format;
    $$(".segmented__item", el.formatGroup).forEach((btn) =>
      btn.classList.toggle("is-active", btn.dataset.format === state.format));
    $$(".segmented__item", el.fpsGroup).forEach((btn) =>
      btn.classList.toggle("is-active", Number(btn.dataset.fps) === state.fps));
    el.quality.textContent = `Motion-JPEG · ${state.fps} FPS`;
  }

  function renderResolution() {
    el.canvasRes.textContent = state.resolution;
    const [w, h] = state.resolution.split("×").map((n) => Number(n.trim()));
    el.screen.style.aspectRatio = `${w} / ${h}`;
  }

  function renderFolder() {
    el.folderText.textContent = state.folder;
  }

  /* ── Tick loop ──────────────────────────────────────────────── */
  function tick() {
    if (state.phase !== "recording") return;
    const now = performance.now();
    state.elapsed = now - state.startedAt;
    state.frames = Math.floor((state.elapsed / 1000) * state.fps);
    renderStats();
    state.rafId = requestAnimationFrame(tick);
  }

  /* ── Recorder transitions ───────────────────────────────────── */
  function startRecording() {
    state.phase = "recording";
    state.startedAt = performance.now() - state.elapsed;
    state.frames = 0;
    renderTitleState();
    renderRecordButton();
    renderStats();
    tick();
    bridge?.start({
      monitor: state.display,
      dir: state.folder,
      format: state.format,
      fps: state.fps,
      halo: state.halo,
    });
    toast(`Recording ${state.format} · ${state.resolution}`);
  }

  function stopRecording() {
    state.phase = "finalizing";
    cancelAnimationFrame(state.rafId);
    state.stoppedAt = performance.now();
    state.elapsed = state.stoppedAt - state.startedAt;
    renderTitleState();
    renderRecordButton();
    renderStats();

    const finish = () => {
      state.phase = "idle";
      const stamp = new Date();
      const filename = `Kadrin-${stamp.getFullYear()}-${pad(stamp.getMonth() + 1)}-${pad(stamp.getDate())}_` +
        `${pad(stamp.getHours())}-${pad(stamp.getMinutes())}-${pad(stamp.getSeconds())}.${state.format.toLowerCase()}`;
      el.recentName.textContent = filename;
      el.recentDetail.textContent = `${clock(state.elapsed)} · ${state.resolution} · ${state.format}`;
      renderTitleState();
      renderRecordButton();
      toast(`Saved ${filename}`, "ok", 3400);
      state.elapsed = 0;
      state.frames = 0;
      renderStats();
    };

    // the recorder owns completion: bridge emits "finished" → UI settles there.
    // the timeout is only a safety net if no event ever arrives.
    let settled = false;
    const settle = () => { if (!settled) { settled = true; finish(); } };
    const safety = setTimeout(settle, bridge ? 6000 : 1200);
    bridge?.on("finished", () => { clearTimeout(safety); settled = true; });
    bridge?.on("failed", () => { clearTimeout(safety); settled = true; });
    if (bridge) bridge.stop().catch(settle);
    else setTimeout(settle, 1200);
  }

  function toggleRecording() {
    if (state.phase === "idle") startRecording();
    else if (state.phase === "recording") stopRecording();
  }

  /* ── Recorder events (native or demo) ───────────────────────── */
  bridge?.on("progress", ({ frames, elapsed }) => {
    if (state.phase !== "recording") return;
    if (typeof elapsed === "number") state.elapsed = elapsed;
    state.frames = frames;
    renderStats();
  });
  bridge?.on("finished", (result) => {
    if (state.phase !== "finalizing") return;
    state.phase = "idle";
    if (result?.name) {
      // show the file name with its container extension, like the Rust app does
      const extension = (state.format || "MP4").toLowerCase();
      const displayName = result.path
        ? result.path.split(/[\\/]/).pop()
        : result.name.includes(".") ? result.name : `${result.name}.${extension}`;
      el.recentName.textContent = displayName;
      el.recentDetail.textContent = `${clock(result.duration || 0)} · ${state.resolution} · ${state.format}`;
    }
    renderTitleState();
    renderRecordButton();
    toast(`Saved ${result?.name || "recording"}`, "ok", 3400);
    state.elapsed = 0;
    state.frames = 0;
    renderStats();
  });
  bridge?.on("failed", (error) => {
    state.phase = "idle";
    renderTitleState();
    renderRecordButton();
    toast(String(error || "Recording failed"), "danger", 5000);
  });

  /* ── Wiring ─────────────────────────────────────────────────── */
  el.recBtn.addEventListener("click", toggleRecording);

  el.formatGroup.addEventListener("click", (event) => {
    const btn = event.target.closest("[data-format]");
    if (!btn) return;
    state.format = btn.dataset.format;
    renderFormat();
    toast(`Container set to ${state.format}`, "ok", 1600);
  });

  el.fpsGroup.addEventListener("click", (event) => {
    const btn = event.target.closest("[data-fps]");
    if (!btn || state.phase === "recording") return;
    state.fps = Number(btn.dataset.fps);
    renderFormat();
  });

  el.displaySelect.addEventListener("change", () => {
    const option = el.displaySelect.selectedOptions[0];
    state.display = Number(el.displaySelect.value);
    state.resolution = option.dataset.res || "1920 × 1080";
    renderResolution();
    const name = option.textContent.split("—")[0].trim();
    el.mockTitle.textContent = `${name.toLowerCase().replace(/\s+/g, ".")} — project`;
    toast(`Capturing ${option.textContent}`);
  });

  function setHalo(value) {
    state.halo = value;
    renderHalo();
  }
  el.haloSwitch.addEventListener("click", () => setHalo(!state.halo));
  el.toggleHalo.addEventListener("click", () => {
    setHalo(!state.halo);
    toast(t(state.halo ? "Cursor halo enabled" : "Cursor halo disabled"), state.halo ? "ok" : "warn");
  });

  // folder picking
  function changeFolder() {
    const folders = ["Videos\\Kadrin", "Videos\\Kadrin\\Tutorials", "Desktop\\Captures", "Recordings\\2026"];
    const next = folders[(folders.indexOf(state.folder) + 1) % folders.length];
    state.folder = next;
    renderFolder();
    toast(`Output folder: ${next}`);
  }
  el.folderBtn.addEventListener("click", () => toast(`Opening ${state.folder}…`));
  el.pickFolder.addEventListener("click", changeFolder);
  el.openFolder.addEventListener("click", () => toast(`Opening ${state.folder}…`));

  // scene cards
  $$(".scene-card").forEach((card) => {
    card.addEventListener("click", () => {
      $$(".scene-card").forEach((c) => c.classList.remove("is-active"));
      card.classList.add("is-active");
      const name = card.querySelector("strong").textContent;
      const meta = card.querySelector("small").textContent;
      el.mockTitle.textContent = `${name.toLowerCase()} — project`;
      toast(`Switched to ${name} · ${meta}`);
    });
  });

  // source tiles
  $$(".source-tile").forEach((tile) => {
    tile.addEventListener("click", () => {
      if (tile.querySelector(".soon")) {
        toast(t("Microphone and system audio land in the next release"), "warn");
        return;
      }
      $$(".source-tile").forEach((t) => t.classList.toggle("is-active", t === tile));
      const label = tile.querySelector(".source-tile__label").textContent.trim();
      toast(`${label} selected`);
    });
  });

  // keyboard
  document.addEventListener("keydown", (event) => {
    const typing = /input|select|textarea/i.test(document.activeElement?.tagName || "");
    if (typing) return;
    if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "r") {
      event.preventDefault();
      toggleRecording();
    }
    if (event.key === "Escape" && !el.scrim.hidden) closeUpdate();
  });

  /* ── Update dialog ──────────────────────────────────────────── */
  function openUpdate() {
    el.scrim.hidden = false;
  }
  function closeUpdate() {
    el.scrim.hidden = true;
  }
  $("#checkUpdates").addEventListener("click", () => {
    toast(t("Checking GitHub releases…"), "ok", 1400);
    setTimeout(() => openUpdate(), 700);
  });
  $$("[data-close-dialog]").forEach((btn) => btn.addEventListener("click", closeUpdate));
  el.scrim.addEventListener("click", (event) => {
    if (event.target === el.scrim) closeUpdate();
  });
  $("#updateNow").addEventListener("click", () => {
    closeUpdate();
    toast("Downloading Kadrin v0.4.0 · SHA-256 verified", "ok", 3000);
  });
  $("#openSettings").addEventListener("click", () => toast(t("Settings drawer · coming with the desktop shell")));

  /* ── Language switch ────────────────────────────────────────── */
  const langBtn = $("#langToggle");
  function setLanguage(dir) {
    const root = document.documentElement;
    root.dir = dir;
    root.lang = dir === "rtl" ? "fa" : "en";
    langBtn.textContent = dir === "rtl" ? "EN" : "FA";
    langBtn.dataset.tip = dir === "rtl" ? "Switch to English" : "تغییر به فارسی";
  }
  langBtn.addEventListener("click", () => {
    const next = document.documentElement.dir === "rtl" ? "ltr" : "rtl";
    // translations only ever map English → Persian, so reload cleanly on both switches
    try { localStorage.setItem("kadrin.lang", next); } catch {}
    location.reload();
  });

  /* ── i18n sweep ─────────────────────────────────────────────── */
  function translateStatic() {
    if (document.documentElement.dir !== "rtl") return;
    const walker = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
    const nodes = [];
    while (walker.nextNode()) nodes.push(walker.currentNode);
    for (const node of nodes) {
      const key = node.nodeValue.trim();
      if (!key || !FA[key]) continue;
      node.nodeValue = node.nodeValue.replace(key, FA[key]);
    }
    for (const option of $$("#displaySelect option")) {
      const key = option.textContent.trim();
      if (FA[key]) option.textContent = FA[key];
    }
    for (const element of $$("[data-tip]")) {
      const key = element.dataset.tip;
      if (FA[key]) element.dataset.tip = FA[key];
    }
  }

  /* ── Boot ───────────────────────────────────────────────────── */
  try {
    const saved = localStorage.getItem("kadrin.lang");
    if (saved) setLanguage(saved);
    else setLanguage(document.documentElement.dir === "rtl" ? "rtl" : "ltr");
  } catch {
    setLanguage(document.documentElement.dir === "rtl" ? "rtl" : "ltr");
  }
  translateStatic();
  renderTitleState();
  renderRecordButton();
  renderStats();
  renderHalo();
  renderFormat();
  renderResolution();
  renderFolder();
})();
