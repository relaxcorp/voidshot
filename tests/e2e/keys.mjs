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
  try { return JSON.parse(readFileSync(SETTINGS, "utf8")).keys; } catch (e) { return `unreadable: ${e.code}`; }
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
if (!overlay) throw new Error("overlay page not found");
const invoke = (cmd, args) => overlay.evaluate(([c, a]) => window.__TAURI_INTERNALS__.invoke(c, a), [cmd, args]);
const diag = () => invoke("copy_diagnostics").catch((e) => `diag failed: ${e}`);
const keydowns = async () => Number(/keydowns=(\d+)/.exec(await diag())?.[1] ?? -1);
const status = () => overlay.evaluate(() => document.getElementById("status")?.textContent ?? "");
const clearStatus = () => overlay.evaluate(() => { document.getElementById("status").textContent = ""; });

async function capture(chord, name, expect) {
  await clearStatus();
  const before = await keydowns();
  press(chord);
  await sleep(2500);
  const s = await status();
  const after = await keydowns();
  check(name, expect.test(s), `status=${JSON.stringify(s)} keydowns ${before}->${after}`);
  await invoke("cancel_capture").catch(() => {});
  await sleep(1000);
}

// 0. PrintScreen right after start-up, while the app is still settling. The
// first run of this test lost the keyboard hook exactly here.
await capture("PrintScreen", "PrintScreen right after start-up", /select a region/i);
await sleep(3500);

// 1. Does an unbound key still reach the hook?
let k0 = await keydowns();
press("K");
await sleep(600);
let k1 = await keydowns();
check("fresh hook sees an injected key", k1 > k0, `keydowns ${k0}->${k1}`);

async function heard(name) {
  const a = await keydowns();
  press("K");
  await sleep(600);
  const b = await keydowns();
  check(name, b > a, `keydowns ${a}->${b}`);
}

// 2. Shortcut recording.
await invoke("open_settings");
const sp = await find((p) => p.url().includes("settings.html"));
if (!sp) throw new Error("settings page not found");
await sp.waitForSelector(".s-bind");
await sleep(800);
await heard("hook hears keys with settings open");
await sp.click(".s-h");
await sleep(300);
await heard("hook hears keys after a click in settings");
const sel = (mode) => `.s-modes li[data-mode="${mode}"] .s-bind`;
const label = (mode) => sp.$eval(sel(mode), (e) => `${e.textContent} [${e.className}]`);
const flash = () => sp.$eval("#saved", (e) => e.textContent);

async function record(mode, chord, name, expectLabel, expectSaved) {
  await sp.click(sel(mode));
  await sleep(500);
  const during = await label(mode);
  const before = await keydowns();
  press(chord);
  await sleep(1500);
  const after = await label(mode);
  const saved = savedKeys();
  const savedVal = typeof saved === "object" ? saved[mode] : saved;
  check(name, after.startsWith(expectLabel + " ") && !after.includes("rec") && savedVal === expectSaved,
    `during=${during} after=${after} saved=${JSON.stringify(savedVal)} flash=${JSON.stringify(await flash())} keydowns ${before}->${await keydowns()}`);
  // A stuck recorder would swallow every later step; wait it out.
  if (after.includes("rec")) await sleep(15000);
}

await record("text", "F9", "F9 assigned to text mode", "F9", "F9");
await sp.screenshot({ path: `${OUT}/settings-after-f9.png` });
await record("text", "Esc", "Esc cancels and keeps F9", "F9", "F9");
await record("window", "Backspace", "Backspace turns window mode off", "Off", "");
await record("instant", "Ctrl+Alt+K", "Ctrl+Alt+K assigned to full screen", "Ctrl + Alt + K", "Ctrl+Alt+K");
await record("quick", "A", "Bare A refused", "Shift + PrtSc", "Shift+PrintScreen");
await sp.screenshot({ path: `${OUT}/settings-final.png` });

// 3. Captures, and whether the hook survives them.
await capture("PrintScreen", "PrintScreen opens the overlay", /select a region/i);
await capture("PrintScreen", "PrintScreen works a second time", /select a region/i);
await capture("F9", "F9 now starts a text capture", /text/i);
await capture("Ctrl+Shift+PrintScreen", "old Ctrl+Shift+PrintScreen no longer captures", /^$/);
k0 = await keydowns();
press("K");
await sleep(600);
k1 = await keydowns();
check("hook still sees keys after captures", k1 > k0, `keydowns ${k0}->${k1}`);

// 4. Recording again after captures.
await record("text", "Ctrl+Alt+K", "Ctrl+Alt+K refused (taken by full screen)", "F9", "F9");
await record("text", "Shift+F9", "Shift+F9 assigned after captures", "Shift + F9", "Shift+F9");

console.log("\n--- diagnostics ---\n" + (await diag()));
console.log(failed ? `\n${failed} FAILED` : "\nall passed");
await browser.close().catch(() => {});
process.exit(failed ? 1 : 0);
