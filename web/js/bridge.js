/* ══════════════════════════════════════════════════════════════════
   Kadrin Studio — bridge
   One contract between this UI and the recorder.

   Native shell (WebView2/WebView host) injects `window.kadrin` with:
     kadrin.listMonitors()        → Promise<[{left, top, width, height, label}]>
     kadrin.defaultFolder()       → Promise<string>
     kadrin.pickFolder()          → Promise<string | null>
     kadrin.revealFolder(path)    → Promise<void>
     kadrin.start(settings)       → Promise<void>   { monitor, dir, format, fps, halo }
     kadrin.stop()                → Promise<void>
     kadrin.on(event, handler)    → unsubscribe     events: "progress" | "finished" | "failed" | "update"
     kadrin.checkUpdates()        → Promise<{ tag, name, body, url } | null>
     kadrin.installUpdate()       → Promise<void>

   Without that object the same contract is served by a demo adapter,
   so the interface is fully explorable in a plain browser.
   ══════════════════════════════════════════════════════════════════ */
(() => {
  "use strict";

  const native = typeof window.kadrin === "object" && window.kadrin !== null;

  const DEMO_MONITORS = [
    { left: 0, top: 0, width: 1920, height: 1080, label: "Display 1" },
    { left: 1920, top: 0, width: 2560, height: 1440, label: "Display 2" },
    { left: -1440, top: 180, width: 1440, height: 900, label: "Display 3" },
  ];

  const handlers = new Map();
  const emit = (event, payload) => {
    for (const handler of handlers.get(event) || []) handler(payload);
  };

  /* ── Demo adapter ──────────────────────────────────────────────── */
  const demo = (() => {
    let timer = 0;
    let frames = 0;
    let startedAt = 0;

    const clear = () => {
      clearInterval(timer);
      timer = 0;
    };

    return {
      listMonitors: async () => DEMO_MONITORS,
      defaultFolder: async () => "Videos\\Kadrin",
      pickFolder: async () => ["Videos\\Kadrin", "Videos\\Kadrin\\Tutorials", "Desktop\\Captures", "Recordings\\2026"][
        (Math.random() * 4) | 0
      ],
      revealFolder: async () => {},
      start: async (settings) => {
        frames = 0;
        startedAt = performance.now();
        clear();
        timer = setInterval(() => {
          frames += Math.round((settings.fps || 30) / 10);
          emit("progress", { frames, elapsed: performance.now() - startedAt });
        }, 100);
      },
      stop: async () => {
        clear();
        const elapsed = performance.now() - startedAt;
        const seconds = elapsed / 1000;
        // mimic container finalization work
        await new Promise((resolve) => setTimeout(resolve, 900 + Math.min(900, seconds * 60)));
        const stamp = new Date();
        const pad = (n) => String(n).padStart(2, "0");
        const name =
          `Kadrin-${stamp.getFullYear()}-${pad(stamp.getMonth() + 1)}-${pad(stamp.getDate())}_` +
          `${pad(stamp.getHours())}-${pad(stamp.getMinutes())}-${pad(stamp.getSeconds())}`;
        emit("finished", {
          path: `Videos\\Kadrin\\${name}.${(window.__kadrinFormat || "mp4").toLowerCase()}`,
          name,
          duration: elapsed,
          frames,
        });
      },
      on: (event, handler) => {
        if (!handlers.has(event)) handlers.set(event, new Set());
        handlers.get(event).add(handler);
        return () => handlers.get(event).delete(handler);
      },
      checkUpdates: async () => ({
        tag: "v0.5.0",
        name: "Kadrin 0.5.0",
        url: "https://github.com/Manixpcshot/kadrin/releases",
        body: "• 60 FPS capture with adaptive pacing\n• Region selection and custom canvas\n• Redesigned control deck and scene thumbnails",
      }),
      installUpdate: async () => {},
    };
  })();

  const impl = native ? window.kadrin : demo;

  window.KadrinBridge = {
    isNative: native,
    listMonitors: () => impl.listMonitors(),
    defaultFolder: () => impl.defaultFolder(),
    pickFolder: () => impl.pickFolder(),
    revealFolder: (path) => impl.revealFolder(path),
    start: (settings) => {
      window.__kadrinFormat = settings.format;
      return impl.start(settings);
    },
    stop: () => impl.stop(),
    checkUpdates: () => impl.checkUpdates(),
    installUpdate: () => impl.installUpdate(),
    on(event, handler) {
      if (typeof impl.on === "function") return impl.on(event, handler);
      if (!handlers.has(event)) handlers.set(event, new Set());
      handlers.get(event).add(handler);
      return () => handlers.get(event).delete(handler);
    },
  };
})();
