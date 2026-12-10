# Kadrin — کادرین

**کادرین** یک ضبط‌کنندهٔ صفحهٔ سبک برای ویندوز است: صفحه را با یک هالهٔ نرم دور نشانگر
ضبط می‌کند و فایل را مستقیم روی دیسک خودت می‌گذارد. رابط کاربری کاملاً فارسی و
راست‌به‌چپ است و در یک پنجرهٔ WebView (Tauri v2) رسم می‌شود؛ موتور ضبط Rust است.

Kadrin is a lightweight Windows screen recorder: it captures a display with a soft
cursor halo and writes the file straight to your disk. The interface is a Persian,
right-to-left WebView page (Tauri v2) over a Rust recording engine.

![کادرین — پنجرهٔ اصلی](docs/studio-fa.png)

![کادرین — در حال ضبط](docs/live-fa.png)

## Features — قابلیت‌ها

- Pick any connected display, including monitors with negative desktop coordinates.
- Live recording clock and a low-bandwidth preview of the display while it records.
- Cursor halo that can be enabled or disabled before recording.
- The pointer and halo are drawn into the video frames, so they are visible in the final video.
- MP4 and MKV output at 30 FPS using Motion-JPEG; no FFmpeg installation is required.
- Automatic update check on launch using the latest GitHub release.
- Update dialog with **Update now**, **Later**, and **Ignore this version**.
- SHA-256 verification for downloaded updates when GitHub provides a digest.
- Native folder picker and one-click access to the output folder.
- **WebView interface** — frameless Tauri v2 window, Persian RTL, dawn-over-indigo palette, drifting light, glass sidebar and a live preview of the display while recording.
- **Live preview** of the chosen display during a take, with a running clock.
- **Library** of finished takes with size and date, and a one-click jump to the folder.
- **Persistent settings** — output folder, halo, container, frame rate, countdown and the last display you chose.
- **Keyboard-first** — `R` toggles recording, `Ctrl + ←/→/↑` move between panels.
- Video-only recording; audio capture is planned for a later release.

## Use — روش استفاده

1. Run `Kadrin.exe`.
2. Choose the display in the sidebar, and the folder from **تنظیمات** if the default does not suit you.
3. Leave **هالهٔ نشانگر** (the cursor halo) on if you want viewers to follow the pointer more easily.
4. Press **شروع ضبط**, or just `R`.
5. Press **پایان ضبط** when you are done; the file is finalized and listed in **کتابخانه**.

Files are saved as:

```text
Kadrin-YYYY-MM-DD_HH-MM-SS.mp4
Kadrin-YYYY-MM-DD_HH-MM-SS.mkv
```

While a file is being finalized, it uses a temporary `.mp4.partial` or `.mkv.partial` name. Kadrin only gives it the final extension after the container has been completed successfully.

## Updates — آپدیت خودکار

When a newer GitHub release is available, Kadrin shows a dialog on launch:

- **Update now** downloads `Kadrin.exe`, verifies its SHA-256 digest when available, replaces the running executable after exit, and restarts Kadrin.
- **Later** dismisses the dialog for the current session.
- **Ignore this version** saves the version in `%APPDATA%\Kadrin\update.json` and does not prompt for it again.

You can also use **Check for updates** in the main window. Update checks run in the background and never block launching or recording.

## Releases — انتشار نسخه

هر تغییری که روی `main` برود، به‌صورت خودکار بررسی می‌شود و اگر برنامه واقعاً عوض شده باشد،
یک ریلیز تازه ساخته می‌شود که آپدیتر داخل برنامه همان را می‌بیند. فایل اجرایی خروجی همیشه
نسخه‌ای را گزارش می‌کند که با آن منتشر شده، پس مقایسهٔ نسخه درست انجام می‌شود.

```text
push to main
   └─ Release workflow
        ├─ cargo fmt / clippy / test
        ├─ scripts/bump_version.py   ← نسخه را از CHANGELOG می‌خواند و بالا می‌برد
        ├─ cargo build --release + smoke test
        ├─ commit «release: vX.Y.Z»
        └─ GitHub Release + Kadrin.exe   ← اپ قدیمی همین را پیدا می‌کند
```

### چطور بگویید تغییر بعدی چه ریلیزی بسازد

فقط کافی است در `CHANGELOG.md` زیر `## Unreleased` بولت اضافه کنید:

````markdown
## Unreleased
<!-- release: minor -->

### Added

- Region capture with a drag-to-select overlay.
````

| نوشته | نتیجه |
| --- | --- |
| هر push روی `main` | ریلیز **patch** (پیش‌فرض) — هیچ تغییری بی‌ریلیز نمی‌ماند |
| `<!-- release: minor -->` | ریلیز **minor** (نسخهٔ ویژگی‌دار) |
| `<!-- release: major -->` | ریلیز **major** (تغییر ناسازگار) |
| بدون بولت زیر `Unreleased` | یادداشت خودکار «Maintenance release based on X.Y.Z» |

مارکر `<!-- release: ... -->` هنگام انتشار از فایل پاک می‌شود تا نسخهٔ بعدی اشتباه بالا نرود.

> **نکته:** فقط برای مستندات/CI که *نمی‌خواهید* نسخه بسازند، از اجرای دستی
> با `bump = none` استفاده کنید؛ push معمولی روی `main` همیشه ریلیز می‌سازد.

### محافظ نسخه

ورک‌فلو قبل از بالا بردن نسخه، تگ آخرین ریلیز را می‌خواند و به‌عنوان
`KADRIN_VERSION_FLOOR` به اسکریپت می‌دهد. اگر `Cargo.toml` در checkout از آخرین
ریلیز عقب‌تر باشد، نسخه‌ای ساخته می‌شود که **قطعاً** از آن بالاتر است؛ بنابراین
آپدیتر هرگز یک ریلیز را نادیده نمی‌گیرد.

### انتشار دستی

از تب **Actions → Release → Run workflow** می‌توانید:

- `bump = patch | minor | major` — حتی وقتی `Unreleased` خالی است یک نسخه بسازید.
- `force = true` — یک ریلیز maintenance (فقط برای آزمودن مسیر آپدیت).

### نکته‌های مهم

- ورک‌فلوی `ci.yml` فقط اعتبارسنجی می‌کند و چیزی منتشر نمی‌کند؛ انتشار تماماً در `release.yml` است.
- `ci.yml` فرمت‌بندی را **بررسی** می‌کند (کامیت رباتی ندارد)، پس اگر `cargo fmt --all` را اجرا نکنید، CI قرمز می‌شود.
- آپدیتر نام دارایی را سخت‌گیرانه چک نمی‌کند: هم `Kadrin.exe` و هم نام‌های نسخه‌دار مثل `Kadrin-0.4.0.exe` پذیرفته می‌شوند.
- اگر `main` محافظت‌شده (protected) باشد، ربات ریلیز نمی‌تواند کامیت نسخه را push کند؛
  در آن حالت GitHub App مربوطه یا توکن را در تنظیمات شاخه مجاز کنید.

## وضعیت فعلی — Current status

آخرین ریلیز: **v0.5.1** — آپدیتر اپ همین را به نصب‌های قدیمی‌تر پیشنهاد می‌دهد.

| نسخه | چه چیزی آورد |
| --- | --- |
| **0.5.1** | پیش‌فرض patch، محافظ نسخه (مبتنی بر آخرین تگ)، ترتیب درست تاریخچه |
| 0.5.0 | آزمون انتها-به-انتها؛ نسخه اشتباهاً minor شد و در 0.5.1 مرتّب شد |
| 0.4.1 | خروجی چندخطی یادداشت ریلیز، انتشار روی هر push |
| 0.4.0 | **استودیوی وب** با HTML/CSS/JS، فارسی و RTL |

### کاری که باید بعد از هر تغییر انجام دهی

1. در `CHANGELOG.md` زیر `## Unreleased` بولت اضافه کن (و اگر ویژگی بزرگی است،
   `<!-- release: minor -->`).
2. `cargo fmt --all` (یا از rustfmt روی wasm استفاده کن).
3. تغییر را به `main` ببر.

همین. ورک‌فلوی Release خودش تست می‌کند، نسخه را بالا می‌برد، فایل اجرایی را
می‌سازد و ریلیز را منتشر می‌کند — بدون هیچ کار دستی دیگر.

## Build from source — ساخت از سورس

Kadrin targets Windows, where it uses the WebView2 runtime that ships with Windows 10 and 11.

```powershell
cargo test --release
cargo build --release
target\release\Kadrin.exe --smoke-test

# interface tests (no Rust toolchain needed)
npm install --no-save jsdom
node --test tests/ui_harness.mjs
```

The executable is written to:

```text
target\release\Kadrin.exe
```

The GitHub Actions workflow runs formatting, Clippy, tests, a real executable smoke test, and a release build on `windows-latest` for changes to `main` and pull requests.

## Project layout — ساختار پروژه

The engine is Rust, the interface is one WebView page. They meet in `src/app.rs`,
which is the only place that knows both sides.

- `src/main.rs` — Tauri bootstrap: one frameless dark window, the command list, the smoke test entry point.
- `src/app.rs` — commands and events (`list_monitors`, `start`, `stop`, `check_updates`, …), session state, base64 preview frames.
- `src/capture.rs` — display enumeration and GDI capture; `src/halo.rs` holds the pure halo maths.
- `src/recorder.rs` — the frame pipeline: capture → halo → JPEG → container, plus the live preview stream.
- `src/sink.rs` — the writer seam (MP4/MKV) that lets the pipeline be tested without a screen.
- `src/session.rs` — file naming, `.partial` handling, clock and size helpers.
- `src/settings.rs` — `settings.json`, with repair for hand-edited values.
- `src/mp4.rs`, `src/mkv.rs` — streaming Motion-JPEG muxers.
- `src/update.rs` — GitHub release check, SHA-256 verified download, self-replacement.
- `frontend/` — `index.html`, `css/` (tokens, base, shell, panels, motion), `js/` (`bridge`, `app`, `format`), and the self-hosted Vazirmatn/Inter fonts.
- `tests/ui_harness.mjs` — drives the real interface scripts against a small DOM and a fake engine.
- `tauri.conf.json`, `capabilities/`, `icons/`, `build.rs` — the Tauri shell.
- `.github/workflows/ci.yml` — interface tests on Linux, build/Clippy/tests/smoke test on Windows.

## Roadmap — مسیر پیش‌رو

The WebView rebuild is in. Next up: region capture with a drag-to-select overlay, true 60 FPS pacing, microphone and system audio, and an adjustable JPEG quality. Every step that changes the app ships as an automatic release, so installed copies update themselves.
