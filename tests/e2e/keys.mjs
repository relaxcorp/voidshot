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

// 4. Editor options in the real overlay: no hints, compact bar, drawing outside.
const cur = await invoke("get_settings");
await invoke("set_settings", { new: { ...cur, hints: false, compact_toolbar: true, draw_outside: true } });
await clearStatus();
press("Ctrl+Alt+PrintScreen");
await sleep(2500);
check("hints off: no prompt on capture", (await status()) === "", JSON.stringify(await status()));
const vp = await overlay.evaluate(() => [innerWidth, innerHeight]);
await overlay.mouse.move(vp[0] * 0.35, vp[1] * 0.25);
await overlay.mouse.down();
await overlay.mouse.move(vp[0] * 0.65, vp[1] * 0.55, { steps: 8 });
await overlay.mouse.up();
await sleep(400);
check("hints off: no prompt after selecting", (await status()) === "", JSON.stringify(await status()));
const shown = () => overlay.$$eval("#toolbar button", (bs) => bs.filter((b) => b.offsetParent !== null).map((b) => b.dataset.cmd || b.dataset.tool).join(","));
check("compact bar: collapsed after capture", (await shown()) === "expand,ocr,pin,save,copy,cancel", await shown());
await overlay.screenshot({ path: `${OUT}/overlay-compact.png` });
await overlay.click('#toolbar [data-cmd="expand"]');
await sleep(300);
check("compact bar: arrow shows every tool", (await shown()).includes("pen"), await shown());
await overlay.click('#toolbar [data-tool="pen"]');
await overlay.mouse.move(vp[0] * 0.08, vp[1] * 0.8);
await overlay.mouse.down();
await overlay.mouse.move(vp[0] * 0.25, vp[1] * 0.85, { steps: 10 });
await overlay.mouse.up();
await sleep(300);
const px = await overlay.evaluate(([x, y]) => {
  const c = document.getElementById("stage");
  const r = c.getBoundingClientRect();
  const d = c.getContext("2d").getImageData(Math.round(x * c.width / r.width), Math.round(y * c.height / r.height), 1, 1).data;
  return [...d];
}, [vp[0] * 0.165, vp[1] * 0.825]);
check("drawing outside: pen stroke painted outside the selection", px[0] > 180 && px[1] < 120, JSON.stringify(px));
await overlay.screenshot({ path: `${OUT}/overlay-outside.png` });
await invoke("cancel_capture").catch(() => {});

// 5. Whole-screen selection with real OS mouse clicks: the bar sits inside the
// selection at the bottom, where the taskbar lives.
const mouse = (...a) => execFileSync("powershell", ["-NoProfile", "-ExecutionPolicy", "Bypass", "-File", "tests/e2e/mouse.ps1", ...a.map(String)], { stdio: "inherit" });
await clearStatus();
press("Ctrl+Alt+PrintScreen");
await sleep(2500);
mouse("click", Math.round(vp[0] / 2), Math.round(vp[1] / 3)); // click without drag = whole monitor
await sleep(500);
const barBox = await overlay.evaluate(() => document.getElementById("toolbar").getBoundingClientRect().toJSON());
console.log("    bar at", JSON.stringify(barBox));
const btn = await overlay.locator('#toolbar [data-cmd="expand"]').boundingBox();
await overlay.evaluate(() => {
  window.__ev = [];
  const name = (el) => (el?.id || el?.dataset?.cmd || el?.dataset?.tool || el?.tagName || "?");
  for (const t of ["pointerdown", "pointerup", "click", "dblclick", "lostpointercapture", "gotpointercapture"]) {
    window.addEventListener(t, (e) => window.__ev.push(`${t}@${Math.round(e.clientX)},${Math.round(e.clientY)} on ${name(e.target)} > ${name(e.target?.closest?.("button"))}`), true);
  }
});
const cx = Math.round(btn.x + btn.width / 2), cy = Math.round(btn.y + btn.height / 2);
console.log("    element at arrow:", await overlay.evaluate(([x, y]) => document.elementFromPoint(x, y)?.outerHTML.slice(0, 70), [cx, cy]));
mouse("click", cx, cy);
await sleep(500);
console.log("    events:", JSON.stringify(await overlay.evaluate(() => window.__ev)));
console.log("    toolbar class:", await overlay.$eval("#toolbar", (e) => e.className));
check("whole screen: OS click on the arrow expands the bar", (await shown()).includes("pen"), await shown());
await overlay.screenshot({ path: `${OUT}/overlay-fullscreen.png` });
// same arrow, but on a smaller region (the bar sits below it)
await overlay.evaluate(() => (window.__ev = []));
mouse("click", 20, 20); // with the select tool: start a fresh selection...
mouse("drag", Math.round(vp[0] * 0.3), Math.round(vp[1] * 0.2), Math.round(vp[0] * 0.6), Math.round(vp[1] * 0.5));
await sleep(500);
const btn2 = await overlay.locator('#toolbar [data-cmd="expand"]').boundingBox();
await overlay.evaluate(() => (window.__ev = []));
mouse("click", Math.round(btn2.x + btn2.width / 2), Math.round(btn2.y + btn2.height / 2));
await sleep(500);
console.log("    region events:", JSON.stringify(await overlay.evaluate(() => window.__ev)));
// The bar was expanded above; one click must fold it, not flip it twice.
check("region: one OS click on the arrow folds the bar back", (await shown()) === "expand,ocr,pin,save,copy,cancel", await shown());
check("one click = one click event handled", JSON.stringify(await overlay.evaluate(() => window.__ev.filter((e) => e.startsWith("click")).length)) === "1");
await invoke("cancel_capture").catch(() => {});

console.log("\n--- diagnostics ---\n" + (await diag()));
console.log(failed ? `\n${failed} FAILED` : "\nall passed");
await browser.close().catch(() => {});
process.exit(failed ? 1 : 0);
