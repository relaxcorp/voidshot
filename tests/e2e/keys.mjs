// End-to-end check of capture-mode shortcuts on a real Windows desktop: the
// app runs with WebView2 remote debugging on, pages are driven over CDP and
// keys go through the OS input queue, like a person typing.
import { chromium } from "playwright-core";
import { execFileSync } from "node:child_process";
import { readFileSync, mkdirSync } from "node:fs";

const OUT = "e2e-out";
// A hung step must fail the run, not sit until the job timeout.
setTimeout(() => { console.log("FAIL  whole run took over 4 minutes"); process.exit(2); }, 240000).unref();
mkdirSync(OUT, { recursive: true });
const SETTINGS = `${process.env.APPDATA}\\com.voidshot.desktop\\settings.json`;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const press = (...chords) =>
  execFileSync("powershell", ["-NoProfile", "-ExecutionPolicy", "Bypass", "-File", "tests/e2e/sendkeys.ps1", ...chords], { stdio: "inherit" });
const savedKeys = () => {
  try { return JSON.parse(readFileSync(SETTINGS, "utf8")).keys; } catch (e) { return `unreadable: ${e.message}`; }
};

let failed = 0;
const check = (name, ok, extra = "") => {
  console.log(`${ok ? "PASS" : "FAIL"}  ${name}${extra ? "  — " + extra : ""}`);
  if (!ok) failed++;
};

const browser = await chromium.connectOverCDP("http://127.0.0.1:9222");
const pages = () => browser.contexts().flatMap((c) => c.pages());
async function find(pred, ms = 15000) {
  const t0 = Date.now();
  while (Date.now() - t0 < ms) {
    const p = pages().find(pred);
    if (p) return p;
    await sleep(200);
  }
  return null;
}

const overlay = await find((p) => !/settings|pin/.test(p.url()));
console.log("pages:", pages().map((p) => p.url()).join(", "));
if (!overlay) throw new Error("overlay page not found");
const status = () => overlay.evaluate(() => document.getElementById("status")?.textContent ?? "");
const clearStatus = () => overlay.evaluate(() => { document.getElementById("status").textContent = ""; });
const cancelCapture = () => overlay.evaluate(() => window.__TAURI_INTERNALS__.invoke("cancel_capture")).catch(() => {});

// Baseline: does an OS-level PrintScreen reach the hook at all on this machine?
await clearStatus();
press("PrintScreen");
await sleep(2500);
const base = await status();
check("PrintScreen opens the overlay (hook alive)", base.length > 0, JSON.stringify(base));
await cancelCapture();
await sleep(800);

await overlay.evaluate(() => window.__TAURI_INTERNALS__.invoke("open_settings"));
console.log("settings window requested");
const sp = await find((p) => p.url().includes("settings.html"));
if (!sp) throw new Error("settings page not found");
sp.on("console", (m) => console.log("  [settings]", m.text()));
await sp.waitForSelector(".s-bind");
await sleep(800);
const sel = (mode) => `.s-modes li[data-mode="${mode}"] .s-bind`;
const label = (mode) => sp.$eval(sel(mode), (e) => `${e.textContent} [${e.className}]`);
const flash = () => sp.$eval("#saved", (e) => e.textContent);

async function record(mode, chord, name, expectLabel, expectSaved) {
  await sp.click(sel(mode));
  await sleep(500);
  const during = await label(mode);
  press(chord);
  await sleep(1500);
  const after = await label(mode);
  const saved = savedKeys();
  const savedVal = typeof saved === "object" ? saved[mode] : saved;
  check(name, after.startsWith(expectLabel + " ") && !after.includes("rec") && savedVal === expectSaved,
    `during=${during} after=${after} saved=${JSON.stringify(savedVal)} flash=${JSON.stringify(await flash())}`);
}

await record("text", "F9", "F9 assigned to text mode", "F9", "F9");
await sp.screenshot({ path: `${OUT}/settings-after-f9.png` });
await record("text", "Esc", "Esc cancels and keeps F9", "F9", "F9");
await record("window", "Backspace", "Backspace turns window mode off", "Off", "");
await record("instant", "Ctrl+Alt+K", "Ctrl+Alt+K assigned to full screen", "Ctrl + Alt + K", "Ctrl+Alt+K");
await record("quick", "A", "Bare A refused", "Shift + PrtSc", "Shift+PrintScreen");
await sp.screenshot({ path: `${OUT}/settings-final.png` });

// The new binding has to work as a capture key, and the old one must not.
await clearStatus();
press("F9");
await sleep(2500);
const viaF9 = await status();
check("F9 now starts a text capture", /text/i.test(viaF9), JSON.stringify(viaF9));
await cancelCapture();
await sleep(800);

await clearStatus();
press("Ctrl+Shift+PrintScreen");
await sleep(2500);
check("old Ctrl+Shift+PrintScreen no longer captures", (await status()) === "", JSON.stringify(await status()));
await cancelCapture();

await overlay.evaluate(() => window.__TAURI_INTERNALS__.invoke("copy_diagnostics")).catch((e) => console.log("diag:", e));
try {
  console.log("\n--- diagnostics ---\n" + execFileSync("powershell", ["-NoProfile", "-Command", "Get-Clipboard -Raw"], { encoding: "utf8" }));
} catch (e) { console.log("clipboard:", e.message); }

console.log(failed ? `\n${failed} FAILED` : "\nall passed");
await browser.close().catch(() => {});
process.exit(failed ? 1 : 0);
