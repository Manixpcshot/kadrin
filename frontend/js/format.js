/**
 * Persian-first formatting helpers.
 *
 * Every number the user can see goes through here: the app is Persian by
 * default, so digits, clocks and file sizes must all read natively while file
 * paths and code stay LTR.
 */

const FA_DIGITS = ["۰", "۱", "۲", "۳", "۴", "۵", "۶", "۷", "۸", "۹"];

/** Latin digits → Persian digits, with an optional Persian decimal mark. */
export function toPersian(value, { decimal = "٫", group = "٬" } = {}) {
  return String(value ?? "")
    .replace(/\d/g, (digit) => FA_DIGITS[Number(digit)])
    .replace(/\./g, decimal)
    .replace(/,/g, group);
}

/** `42` → `42s`, `3_723` → `1:02:03`, Persian digits. */
export function clock(totalSeconds) {
  const seconds = Math.max(0, Math.floor(Number(totalSeconds) || 0));
  const hours = Math.floor(seconds / 3600);
  const minutes = Math.floor((seconds % 3600) / 60);
  const rest = seconds % 60;
  const pad = (value) => String(value).padStart(2, "0");
  const raw =
    hours > 0 ? `${hours}:${pad(minutes)}:${pad(rest)}` : `${pad(minutes)}:${pad(rest)}`;
  return toPersian(raw).replace(":", ":");
}

/** Bytes → a short, Persian-sized label such as `۴۲ مگابایت`. */
export function fileSize(bytes) {
  const size = Number(bytes) || 0;
  if (size < 1024) return `${toPersian(Math.round(size))} بایت`;
  const units = [
    { limit: 1024 ** 2, divisor: 1024, name: "کیلوبایت" },
    { limit: 1024 ** 3, divisor: 1024 ** 2, name: "مگابایت" },
    { limit: 1024 ** 4, divisor: 1024 ** 3, name: "گیگابایت" },
  ];
  const unit = units.find((candidate) => size < candidate.limit) ?? units[units.length - 1];
  const value = size / unit.divisor;
  const rounded = value >= 100 ? Math.round(value) : Math.round(value * 10) / 10;
  return `${toPersian(String(rounded))} ${unit.name}`;
}

/** A release note body → clean plain-text bullets, no markdown noise. */
export function notesToLines(body) {
  const lines = [];
  for (const raw of String(body ?? "").split(/\r?\n/)) {
    const line = raw.trim();
    // Markdown noise: headings, rules and the release separator a changelog
    // entry carries. Checked before bullets are stripped, or `--` turns into `-`.
    if (!line || line.startsWith("#") || /^[-*_=\s]{2,}$/.test(line)) continue;
    const text = line.replace(/^[-*]\s*/, "").trim();
    if (text) lines.push(text);
    if (lines.length === 3) break;
  }
  return lines;
}

/** `Kadrin-2026-12-09_14-03-22.mp4` → `۹ دسامبر، ۱۴:۰۳` */
export function clipDate(name) {
  const match = String(name).match(/(\d{4})-(\d{2})-(\d{2})_(\d{2})-(\d{2})-(\d{2})/);
  if (!match) return "";
  const [, , month, day, hour, minute] = match;
  const months = [
    "ژانویه", "فوریه", "مارس", "آوریل", "مه", "ژوئن",
    "ژوئیه", "اوت", "سپتامبر", "اکتبر", "نوامبر", "دسامبر",
  ];
  const monthName = months[Number(month) - 1] ?? "";
  return `${toPersian(String(Number(day)))} ${monthName}، ${toPersian(hour)}:${toPersian(minute)}`;
}

/** Clamp a number into a range, used by the settings repair path. */
export function clamp(value, min, max) {
  return Math.min(max, Math.max(min, Number(value) || min));
}
