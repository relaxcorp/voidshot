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

// 0. PrintScreen right after start-up, with another app in front (the hook's job).
await capture("PrintScreen", "PrintScreen right after start-up", /select a region/i);
await sleep(1000);
let k0 = await keydowns();
press("K");
await sleep(600);
check("hook hears keys while another app is in front", (await keydowns()) > k0, `keydowns ${k0}->${await keydowns()}`);

// 1. Shortcut recording in the settings window (in front now).
await invoke("open_settings");
const sp = await find((p) => p.url().includes("settings.html"));
if (!sp) throw new Error("settings page not found");
await sp.waitForSelector(".s-bind");
await sleep(800);
const sel = (mode) => `.s-modes li[data-mode="${mode}"] .s-bind`;
const label = (mode) => sp.$eval(sel(mode), (e) => `${e.textContent} [${e.className}]`);
const flash = () => sp.$eval("#saved", (e) => e.textContent);

async function record(mode, chord, name, expectLabel, expectSaved) {
  await invoke("open_settings"); // bring it to the front again
  await sleep(300);
  await sp.click(sel(mode));
  await sleep(400);
  const during = await label(mode);
  press(chord);
  await sleep(1200);
  const after = await label(mode);
  const saved = savedKeys();
  const savedVal = typeof saved === "object" ? saved[mode] : saved;
  check(name, after.startsWith(expectLabel + " ") && !after.includes("rec") && savedVal === expectSaved,
    `during=${during} after=${after} saved=${JSON.stringify(savedVal)} flash=${JSON.stringify(await flash())}`);
  if (after.includes("rec")) await sp.mouse.click(5, 5); // cancel a stuck recorder
}

await record("text", "F9", "F9 assigned to text mode", "F9", "F9");
await sp.screenshot({ path: `${OUT}/settings-after-f9.png` });
await record("text", "Esc", "Esc cancels and keeps F9", "F9", "F9");
await record("window", "Backspace", "Backspace turns window mode off", "Off", "");
await record("instant", "Ctrl+Alt+K", "Ctrl+Alt+K assigned to full screen", "Ctrl + Alt + K", "Ctrl+Alt+K");
await record("quick", "A", "Bare A refused", "Shift + PrtSc", "Shift+PrintScreen");
await record("quick", "Ctrl+Alt+K", "Ctrl+Alt+K refused (taken)", "Shift + PrtSc", "Shift+PrintScreen");
await record("edit", "Ctrl+Alt+PrintScreen", "Ctrl+Alt+PrintScreen assigned to editor", "Ctrl + Alt + PrtSc", "Ctrl+Alt+PrintScreen");
await record("quick", "~F8", "F8 without a scan code still recorded", "F8", "F8");
await sp.screenshot({ path: `${OUT}/settings-final.png` });

// 2. Mode keys pressed while the settings window is in front (the page's job).
async function fromSettings(chord, name, expect) {
  await invoke("open_settings");
  await sleep(400);
  await capture(chord, name, expect);
}
await fromSettings("F9", "F9 starts a text capture from the settings window", /text/i);
await fromSettings("Ctrl+Alt+PrintScreen", "Ctrl+Alt+PrintScreen starts the editor from the settings window", /select a region/i);
await fromSettings("~F8", "F8 without a scan code starts a quick capture", /copy a region/i);
await fromSettings("PrintScreen", "plain PrintScreen no longer bound", /^$/);
await fromSettings("Ctrl+Shift+PrintScreen", "old Ctrl+Shift+PrintScreen no longer captures", /^$/);

// 3. Settings hidden, another app in front again: the hook path with new keys.
await sp.evaluate(() => window.__TAURI_INTERNALS__.invoke("plugin:window|hide", { label: "settings" })).catch((e) => console.log("hide:", e));
await sleep(800);
await capture("F9", "F9 starts a text capture with another app in front", /text/i);

console.log("\n--- diagnostics ---\n" + (await diag()));
console.log(failed ? `\n${failed} FAILED` : "\nall passed");
await browser.close().catch(() => {});
process.exit(failed ? 1 : 0);
