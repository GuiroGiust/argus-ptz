// UI-driven smoke (WIN-E2E-2): every step goes through real DOM clicks/typing/pointer drags via WebDriver.
// Steps: launch -> discover+add (Settings form) -> select/connect (Cameras tile) -> video (Live dot + canvas frames)
//        (PR8-LIT) preset_recall: save preset at pan A via grid, move to B, recall via tile, UVC readback back at A (tol 1).
//        -> ptz (joystick drag -> mock VISCA drive + stop) -> real_ptz (control=UVC on the real cam, small pan + return).
// Exit: 0 PASS, 1 FAIL, 3 BLOCKED. No __TAURI_INTERNALS__.invoke calls.
import fs from "node:fs";
import path from "node:path";
import { execFileSync } from "node:child_process";
import { fileURLToPath } from "node:url";
import { cfg } from "./config.mjs";
import { WebDriver, waitFor } from "./webdriver.mjs";

const here = path.dirname(fileURLToPath(import.meta.url));
const results = [];
const log = (step, status, detail = "") => { results.push(status); console.log(`STEP ${step} ${status}${detail ? " " + detail : ""}`); };
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const wd = new WebDriver(cfg.driverUrl);
const NAME = "E2E Fake Cam";
const EL = "element-6066-11e4-a52e-4f735466cecf";

// Locate with JS (returns a WebElement), interact with real WebDriver commands.
async function el(js, args = [], label = js, timeout = cfg.timeouts.uiMs) {
  const v = await waitFor(() => wd.execute(js, args), timeout, 200, label);
  const id = v && (v[EL] ?? v.ELEMENT);
  if (!id) throw new Error(`not an element: ${label} -> ${JSON.stringify(v).slice(0, 80)}`);
  return id;
}
const click = async (js, args, label) => wd.click(await el(js, args, label));
const byText = (tag, text) => [`return [...document.querySelectorAll(arguments[0])].find(e=>e.innerText.trim()===arguments[1]&&!e.disabled)||null;`, [tag, text]];
const section = (h3) => `const h=[...document.querySelectorAll('h3')].find(e=>e.innerText.trim()==='${h3}'); const s=h&&h.parentElement;`;

async function nav(label) {
  const has = await wd.execute(byText("button", label)[0], byText("button", label)[1]);
  if (!has) {
    // Sidebar collapsed: its toggle is the last button in the left icon column.
    await click(`const b=[...document.querySelectorAll('button')].filter(b=>{const r=b.getBoundingClientRect();return r.x<60&&r.width>0}).sort((a,b)=>a.getBoundingClientRect().y-b.getBoundingClientRect().y);return b.length?b[b.length-1]:null;`, [], "sidebar toggle");
  }
  await click(...byText("button", label), `nav ${label}`);
  await sleep(500);
}
async function pickOption(selectJs, matchJs, label) {
  // matchJs: body of (o)=>bool
  await click(`${selectJs} if(!sel) return null; return [...sel.options].find(o=>!o.disabled&&(${matchJs}))||null;`, [], label);
}
async function typeInto(js, text, label) { const e = await el(js, [], label); await wd.clear(e); await wd.type(e, text); }

const tileJs = `return document.querySelector('button[aria-label="Select ${NAME}"]');`;
async function canvasSample() {
  return wd.execute(`const b=document.querySelector('button[aria-label="Select ${NAME}"]'); const c=b&&b.parentElement.querySelector('canvas');
    if(!c||!c.width) return null; const t=document.createElement('canvas'); t.width=32; t.height=18; const x=t.getContext('2d'); x.drawImage(c,0,0,32,18);
    const d=x.getImageData(0,0,32,18).data; const g=[]; for(let i=0;i<d.length;i+=4) g.push((d[i]+d[i+1]+d[i+2])/3|0); return g;`);
}
const diff = (a, b) => a.reduce((s, v, i) => s + Math.abs(v - b[i]), 0) / a.length;
async function settled(n = 3) { const s = []; for (let i = 0; i < n; i++) { s.push(await canvasSample()); await sleep(150); } return s[0].map((_, i) => s.reduce((t, x) => t + x[i], 0) / n); }

// Stick centre, returned only when a press there would start stick mode: the hit element is inside the
// joystick svg, not in a [data-zone] (zoom rail), and the joystick isn't disabled. Otherwise null, so
// waitFor() keeps polling; the last hit-test is kept in aimDiag for failure reports.
let aimDiag = "";
const aimTarget = () => waitFor(joystick, cfg.timeouts.uiMs, 200, "joystick press target").catch((e) => { throw new Error(`${e.message}; aim(${aimDiag})`); });
// Focus guard (Windows attach runs, E2E_APP_PID from run.ps1): a press only counts if the webview has OS
// focus. run2 of round 4 lost a drag with focus=false while another app was in front. If not focused, bring
// the app window to the front once and re-verify; still unfocused -> "UI focus lost" with evidence. No retries.
function focusProbe(activate) {
  try {
    const out = execFileSync("powershell", ["-NoProfile", "-ExecutionPolicy", "Bypass", "-File", path.join(here, "focus.ps1"), "-AppPid", process.env.E2E_APP_PID, ...(activate ? ["-Activate"] : [])],
      { encoding: "utf8", timeout: 20000, windowsHide: true });
    return JSON.parse(out.trim().split(/\r?\n/).at(-1));
  } catch (e) { return { error: String(e.message || e).split("\n")[0] }; }
}
async function ensureFocus() {
  if (!process.env.E2E_APP_PID) return;
  if (await wd.execute("return document.hasFocus();")) return;
  const before = focusProbe(false), after = focusProbe(true);
  await sleep(200);
  if (await wd.execute("return document.hasFocus();")) { focusRestores.push(before); return; }
  const ev = (f) => (f.error ? `error=${f.error}` : `fg=${f.fgProc}#${f.fgPid} "${f.fgTitle}" appFg=${f.appFg} lastInput=${f.idleMs}ms ago`);
  throw new Error(`UI focus lost: document.hasFocus()=false; before(${ev(before)}) after bring-to-front(${ev(after)})`);
}
const focusRestores = [];
const aim = async () => { const j = await aimTarget(); await ensureFocus(); return j; };
async function joystick() {
  const j = await wd.execute(`const s=document.querySelector('svg[aria-label^="Joystick control"]'); if(!s) return {miss:'no joystick svg'};
    const r=s.getBoundingClientRect(); const size=Number(s.getAttribute('height'))||r.height;
    const x=Math.round(r.left+size/2), y=Math.round(r.top+r.height/2); const e=document.elementFromPoint(x,y);
    const z=e&&e.closest('[data-zone]'); const t=(s.querySelector('title')||{}).textContent||'';
    const info='rect='+[r.left,r.top,r.width,r.height].map(Math.round)+' hit='+(e?e.tagName+(z?'[zone='+z.getAttribute('data-zone')+']':''):'none')+' inSvg='+!!(e&&s.contains(e))+' title='+JSON.stringify(t)+' focus='+document.hasFocus()+' vis='+document.visibilityState;
    if(!e||!s.contains(e)||z||/disabled/i.test(t)) return {miss:info};
    return {x,y,size,info};`);
  aimDiag = j.info || j.miss;
  return j.miss ? null : j;
}
async function stickDown(dxFrac) {
  const j = await aim();
  const dx = Math.round(j.size * dxFrac);
  await wd.actions([{ type: "pointer", id: "mouse", parameters: { pointerType: "mouse" }, actions: [
    { type: "pointerMove", origin: "viewport", x: j.x, y: j.y, duration: 0 }, { type: "pointerDown", button: 0 },
    { type: "pointerMove", origin: "viewport", x: j.x + dx, y: j.y, duration: 100 },
    // UI throttles axis IPC to 1 per 50 ms with no trailing send, so a drag that stops inside the window is
    // never sent (argus-ui finding). Hold, then a 1 px nudge like real hand jitter, past the window.
    { type: "pause", duration: 120 },
    { type: "pointerMove", origin: "viewport", x: j.x + dx + Math.sign(dx), y: j.y, duration: 0 }] }]);
  return wd.execute(`return document.querySelector('svg[aria-label^="Joystick control"]').getAttribute('aria-label');`);
}
// JOY-THROTTLE: quick drag = pointerdown + one move to the final value with no further events, so the whole
// drag lands inside one 50 ms axis-IPC window (the bug path; no 1 px nudge). Slow drag = 600 ms move, no nudge.
async function dragProbe() {
  await wd.execute(`window.__e2ePtr=[]; if(!window.__e2ePtrHook){window.__e2ePtrHook=1; for(const ty of ['pointerdown','pointermove','pointerup'])
    document.addEventListener(ty,(e)=>{ if(e.target&&e.target.closest&&e.target.closest('svg[aria-label^="Joystick control"]')) (window.__e2ePtr||[]).push({ty,t:performance.now()}); },true);} return true;`);
}
async function dragDown(dxFrac, moveMs) {
  const j = await aim();
  await dragProbe();
  await wd.actions([{ type: "pointer", id: "mouse", parameters: { pointerType: "mouse" }, actions: [
    { type: "pointerMove", origin: "viewport", x: j.x, y: j.y, duration: 0 }, { type: "pointerDown", button: 0 },
    // WebView2 doesn't interpolate a timed pointerMove, so a slow drag is explicit steps spread over moveMs.
    ...(moveMs > 0
      ? Array.from({ length: 10 }, (_, i) => [{ type: "pause", duration: Math.round(moveMs / 10) },
          { type: "pointerMove", origin: "viewport", x: j.x + Math.round((j.size * dxFrac * (i + 1)) / 10), y: j.y, duration: 0 }]).flat()
      : [{ type: "pointerMove", origin: "viewport", x: j.x + Math.round(j.size * dxFrac), y: j.y, duration: 0 }])] }]);
  const ev = await wd.execute("return window.__e2ePtr;");
  const down = ev.find((e) => e.ty === "pointerdown"), moves = ev.filter((e) => e.ty === "pointermove");
  const windowMs = down && moves.length ? Math.round(moves.at(-1).t - down.t) : null;
  const label = await wd.execute(`return document.querySelector('svg[aria-label^="Joystick control"]').getAttribute('aria-label');`);
  const lab = label.replace("Joystick control, ", "");
  // Exact "pan 0.00, tilt 0.00" after a drag = stick values never computed (press not taken as stick mode).
  const diag = /pan 0\.00, tilt 0\.00/.test(lab) ? `UI did not register drag; aim(${aimDiag}) after(${(await joystick(), aimDiag)})` : "";
  return { windowMs, moves: moves.length, label: lab, diag };
}
const dirOf = (h) => h.split(" ")[6]; // VISCA pan direction byte: 01 left, 02 right, 03 stop
async function mockDragStep(name, moveMs, needWindowLt50) {
  try {
    const before = lines().length;
    const q = await dragDown(0.25, moveMs);
    if (needWindowLt50 && !(q.windowMs !== null && q.windowMs < 50)) throw new Error(`drag not inside one 50 ms window: ${JSON.stringify(q)}`);
    if (!needWindowLt50 && !(q.windowMs >= moveMs * 0.8 && q.moves >= 10)) throw new Error(`slow drag not slow: ${JSON.stringify(q)}`);
    let drive = null;
    try { drive = await waitFor(() => lines().slice(before).map(hexOf).find((h) => isDrive(h) && dirOf(h) === "02"), 1500, 50, "right drive packet (final value) at mock"); }
    catch (e) { throw new Error(`${e.message}; drag=${JSON.stringify(q)} packets=${[...new Set(lines().slice(before).map(hexOf))].join(" / ")}`); }
    finally { await sleep(150); await stickUp(); }
    const tRel = Date.now();
    await waitFor(() => lines().slice(before).map((l) => JSON.parse(l)).find((x) => x.t >= tRel && isStop(x.hex)), cfg.timeouts.ptzMs, 50, "stop after release");
    await sleep(700);
    const late = lines().slice(before).map((l) => JSON.parse(l)).filter((x) => x.t > tRel + 150 && isDrive(x.hex));
    if (late.length) throw new Error(`drive after release: ${late.length} packets, first [${late[0].hex}]`);
    log(name, "PASS", `${q.label} window=${q.windowMs}ms moves=${q.moves} -> drive=[${drive}]; stop after release, 0 drives after release`);
  } catch (e) { log(name, "FAIL", e.message); try { await stickUp(); } catch {} }
}
const stickUp = () => wd.actions([{ type: "pointer", id: "mouse", parameters: { pointerType: "mouse" }, actions: [{ type: "pointerUp", button: 0 }] }]);
const ptzError = () => wd.execute(`const p=[...document.querySelectorAll('p.text-red-400')].map(e=>e.innerText.trim()).filter(Boolean);return p.join(' | ');`);
const lines = () => (fs.existsSync(cfg.viscaLog) ? fs.readFileSync(cfg.viscaLog, "utf8").split("\n").filter(Boolean) : []);
const hexOf = (l) => JSON.parse(l).hex;
const isDrive = (h) => h.startsWith("81 01 06 01") && !h.endsWith("03 03 ff");
const isStop = (h) => h.startsWith("81 01 06 01") && h.endsWith("03 03 ff");
// App stdout (attach mode) carries uvc_control debug lines: "UVC pan adjusted cur=X next=Y".
// UVC-NEG (b5439e1) logs "UVC relative step prop=0|1 cur=X last=Some(L) next=Y" (prop 0 pan, 1 tilt); both formats parse.
// Lazy \W*? so "next=-1" parses as -1 (greedy \W+ ate the minus sign and read it as +1).
const appLines = () => (process.env.E2E_APP_LOG && fs.existsSync(process.env.E2E_APP_LOG)
  ? fs.readFileSync(process.env.E2E_APP_LOG, "utf8").replace(/\x1b\[[0-9;]*m/g, "").split("\n") : []);
const uvcPan = (from) => appLines().slice(from).map((l) => { const m = l.match(/UVC (?:pan adjusted|relative step prop=0)\b.*?cur\W*?(-?\d+).*?next\W*?(-?\d+)/) || l.match(/cur\W*?(-?\d+).*?next\W*?(-?\d+).*UVC pan adjusted/);
  const lm = m && l.match(/last=Some\(\(?(-?\d+)/);
  return m && { cur: Number(m[1]), next: Number(m[2]), last: lm ? Number(lm[1]) : null, t: Date.parse(l.trim().split(/\s+/)[0]) }; })
  .filter(Boolean);
// Generic UVC axis readback ("UVC pan|tilt adjusted cur=X next=Y") and xy joystick tap (tilt = vertical drag).
const uvcAxis = (axis, from) => appLines().slice(from).map((l) => { const m = l.match(new RegExp(`UVC (?:${axis} adjusted|relative step prop=${axis === "pan" ? 0 : 1})\\b.*?cur\\W*?(-?\\d+).*?next\\W*?(-?\\d+)`));
  return m && { cur: Number(m[1]), next: Number(m[2]) }; }).filter(Boolean);
async function tap(fx, fy, ms) {
  const j = await aim();
  const dx = Math.round(j.size * fx), dy = Math.round(j.size * fy);
  await wd.actions([{ type: "pointer", id: "mouse", parameters: { pointerType: "mouse" }, actions: [
    { type: "pointerMove", origin: "viewport", x: j.x, y: j.y, duration: 0 }, { type: "pointerDown", button: 0 },
    { type: "pointerMove", origin: "viewport", x: j.x + dx, y: j.y + dy, duration: 100 }, { type: "pause", duration: 120 },
    { type: "pointerMove", origin: "viewport", x: j.x + dx + Math.sign(dx), y: j.y + dy + Math.sign(dy), duration: 0 }] }]);
  await sleep(ms); await stickUp(); await sleep(1500);
}
// Content shift between two 32x18 grey samples: s such that B[y][x+s] ~ A[y][x] (axis "x") or B[y+s][x] ~ A[y][x]
// (axis "y"), s in -8..8 (-5..5 for y), mean abs error over the overlap. conclusive = best error < 0.8 x zero-shift error.
function shift(A, B, axis) {
  const W = 32, H = 18, R = axis === "x" ? 8 : 5; let best = { s: 0, e: Infinity }, e0 = 0;
  for (let k = -R; k <= R; k++) {
    let t = 0, n = 0;
    for (let y = 0; y < H; y++) for (let x = 0; x < W; x++) {
      const xx = axis === "x" ? x + k : x, yy = axis === "y" ? y + k : y;
      if (xx < 0 || xx >= W || yy < 0 || yy >= H) continue; t += Math.abs(A[y * W + x] - B[yy * W + xx]); n++;
    }
    const e = t / n; if (k === 0) e0 = e; if (e < best.e) best = { s: k, e };
  }
  return { s: best.s, err: +best.e.toFixed(1), err0: +e0.toFixed(1), conclusive: best.s !== 0 && best.e < 0.8 * e0 };
}
// ── PTZ-LAT: continuous drive for the latency measure (opt-in: E2E_LAT_DRIVE_S seconds, 0/unset = skip).
// Symmetric cycles (pan right/left, tilt up/down, zoom in/out on the zoom rail, a stop after each) so the
// camera ends near where it started. Reports the argus_ptz_lat lines logged inside the drive window.
const LAT_S = Number(process.env.E2E_LAT_DRIVE_S || 0);
async function holdAt(x, y, dx, dy, ms) {
  await wd.actions([{ type: "pointer", id: "mouse", parameters: { pointerType: "mouse" }, actions: [
    { type: "pointerMove", origin: "viewport", x, y, duration: 0 }, { type: "pointerDown", button: 0 },
    { type: "pointerMove", origin: "viewport", x: x + dx, y: y + dy, duration: 60 },
    { type: "pointerMove", origin: "viewport", x: x + dx + Math.sign(dx), y: y + dy + Math.sign(dy), duration: 0 }] }]);
  await sleep(ms); await stickUp(); await sleep(250);
}
async function zoomRail() {
  return wd.execute(`const z=document.querySelector('svg[aria-label^="Joystick control"] [data-zone="zoom"]'); if(!z) return null;
    const r=z.getBoundingClientRect(); return {x:Math.round(r.left+r.width/2), y:Math.round(r.top+r.height/2), h:r.height};`);
}
async function latDrive(name) {
  const mk = appLines().length, t0 = new Date().toISOString(), end = Date.now() + LAT_S * 1000;
  let cycles = 0, zoomOk = true;
  while (Date.now() < end) {
    const j = await aim(), d = Math.round(j.size * 0.25);
    await holdAt(j.x, j.y, d, 0, 1200); await holdAt(j.x, j.y, -d, 0, 1200);
    await holdAt(j.x, j.y, 0, -d, 600); await holdAt(j.x, j.y, 0, d, 600);
    const z = await zoomRail();
    if (z) { await ensureFocus(); const dz = Math.round(z.h * 0.25); await holdAt(z.x, z.y, 0, -dz, 400); await holdAt(z.x, z.y, 0, dz, 400); } else zoomOk = false;
    cycles++;
  }
  const t1 = new Date().toISOString();
  const lat = appLines().slice(mk).map((l) => l.replace(/\x1b\[[0-9;]*m/g, "")).filter((l) => /argus_ptz_lat/.test(l));
  const last = (st) => (lat.filter((l) => l.includes(`stage="${st}"`) || l.includes(`stage=${st}`)).at(-1) || "none").replace(/^.*argus_ptz_lat\S*:\s*/, "");
  const nD = lat.filter((l) => /stage="?dispatch/.test(l)).length, nA = lat.filter((l) => /stage="?visca_ack/.test(l)).length;
  fs.writeFileSync(`${process.env.E2E_LOGDIR || "."}/${name}.txt`, [`window ${t0} .. ${t1} cycles=${cycles}`, ...lat].join("\n") + "\n");
  log(name, nD ? "PASS" : "FAIL", `${t0}..${t1} ${LAT_S}s cycles=${cycles}${zoomOk ? "" : " (no zoom rail)"} dispatchLines=${nD} ackLines=${nA} | last dispatch: ${last("dispatch")} | last visca_ack: ${last("visca_ack")}`);
}
// ── Device readback (read-only): scripts/e2e/uvc-read.ps1 -> {"pan","tilt","zoom"} raw units, Windows only.
// Used for every real-camera position decision and pass check, so a commanded value running ahead of
// the camera (358ce31: up to ~5 steps) can't cause overshoot or a false return.
let rbErr = "";
function rbNow() {
  try {
    const out = execFileSync("powershell", ["-NoProfile", "-ExecutionPolicy", "Bypass", "-File", path.join(here, "uvc-read.ps1"), "-Match", cfg.uvcMatch || "OBSBOT"],
      { encoding: "utf8", timeout: 20000, windowsHide: true });
    const j = JSON.parse(out.trim().split(/\r?\n/).at(-1)); rbErr = ""; return j;
  } catch (e) { rbErr = String(e.message || e).split("\n")[0]; return null; }
}
// Settled readback: two equal reads >=400 ms apart (camera stopped), up to ~6 s.
async function rbSettled(axis) {
  let prev = null;
  for (let i = 0; i < 8; i++) {
    const r = rbNow(); if (!r) return null;
    if (prev && prev[axis] === r[axis]) return r[axis];
    prev = r; await sleep(400);
  }
  return prev ? prev[axis] : null;
}
// Short move: down, one move, 80 ms (past the 50 ms throttle window so the value is sent), up -> ~1-2 ticks.
async function nudgeXY(fx, fy) {
  const j = await aim();
  await wd.actions([{ type: "pointer", id: "mouse", parameters: { pointerType: "mouse" }, actions: [
    { type: "pointerMove", origin: "viewport", x: j.x, y: j.y, duration: 0 }, { type: "pointerDown", button: 0 },
    { type: "pointerMove", origin: "viewport", x: j.x + Math.round(j.size * fx), y: j.y + Math.round(j.size * fy), duration: 0 },
    { type: "pause", duration: 80 }, { type: "pointerUp", button: 0 }] }]);
  await sleep(300);
}
const nudge = (fx) => nudgeXY(fx, 0);
// Closed-loop return of one axis to target, deciding every step from the settled device readback.
// moveDir(s, big): s=+1 raises the value; big=true for a short hold (several ticks) when far away.
let tiltSign = 1;
async function returnTo(axis, target, moveDir, learnTilt = false) {
  let r = await rbSettled(axis), taps = 0, learned = !learnTilt;
  while (r !== null && target !== null && r !== target && taps < 20) {
    const want = r > target ? -1 : 1, big = Math.abs(r - target) >= 8;
    await moveDir(want, big); taps++;
    const n = await rbSettled(axis);
    if (!learned && n !== null && n !== r) { learned = true; if (Math.sign(n - r) !== want) tiltSign = -tiltSign; }
    r = n;
  }
  return { final: r, taps };
}
const stepOf = (e) => e.next - (e.last ?? e.cur);
const maxLead = (ev) => (ev.length ? Math.max(...ev.map((e) => Math.abs(e.next - e.cur))) : null);
const statusOk = () => wd.execute(`return [...document.querySelectorAll('span')].some(s=>/· (Connected|Streaming)/.test(s.innerText));`);

try {
  await wd.newSession(cfg.sessionCaps);
  await waitFor(() => wd.execute(`const r=document.querySelector('#root');return document.readyState==='complete'&&!!r&&r.children.length>0&&!!document.querySelector('button[aria-label=close]');`),
    cfg.timeouts.launchMs, 250, "app shell rendered");
  log("launch", "PASS");

  // ── discover + add via Settings form ──
  await nav("Settings");
  await click(...byText("button", "+ New"), "+ New");
  await typeInto(`return document.querySelector('input[placeholder="My Camera"]');`, NAME, "name input");
  await pickOption(`${section("Video Connection")} const sel=s&&s.querySelectorAll('select')[0];`, `o.value==='Uvc'`, "video protocol UVC");
  const m = cfg.uvcMatch.toLowerCase();
  let devName = null;
  try {
    const opt = await el(`${section("Video Connection")} const sel=s&&s.querySelectorAll('select')[1]; if(!sel) return null; return [...sel.options].find(o=>o.value!==''&&o.text.toLowerCase().includes(arguments[0]))||null;`, [m], "webcam option");
    devName = await wd.execute(`return arguments[0].text;`, [{ [EL]: opt, ELEMENT: opt }]);
    await wd.click(opt);
    log("discover", "PASS", `ui webcam option "${devName}"`);
  } catch (e) {
    const opts = await wd.execute(`${section("Video Connection")} const sel=s&&s.querySelectorAll('select')[1]; return sel?[...sel.options].map(o=>o.text):[];`);
    log("discover", "BLOCKED", `no webcam option matching '${cfg.uvcMatch}' in ${JSON.stringify(opts)}`);
  }
  await pickOption(`${section("Control Connection")} const sel=s&&s.querySelector('select');`, `o.value==='ViscaUdp'`, "control VISCA UDP");
  await typeInto(`${section("Control Connection")} return s&&s.querySelector('input[placeholder="192.168.1.100"]');`, cfg.viscaHost, "ip");
  await typeInto(`${section("Control Connection")} return s&&s.querySelector('input[type=number]');`, cfg.viscaPort, "port");
  await click(...byText("button", "Add Camera"), "Add Camera");
  await waitFor(() => wd.execute(`return [...document.querySelectorAll('select option')].some(o=>o.text.startsWith(arguments[0]+' (ViscaUdp)'))&&[...document.querySelectorAll('button')].some(b=>b.innerText.trim()==='Save Changes');`, [NAME]),
    cfg.timeouts.uiMs, 200, "camera saved (selector option + Save Changes)");

  // ── select/connect via Cameras tile ──
  await nav("Cameras");
  await click(tileJs, [], "camera tile");
  await waitFor(statusOk, cfg.timeouts.uiMs, 200, "PTZ header Connected/Streaming");
  log("add_connect", "PASS", "settings form -> Add Camera; tile click -> Connected");

  // ── video ──
  try {
    await waitFor(() => wd.execute(`const b=document.querySelector('button[aria-label="Select ${NAME}"]');return !!(b&&b.parentElement.querySelector('span[title=Live]'));`), cfg.timeouts.videoMs, 200, "Live dot");
    // Distinct frames the feed canvas actually draws: new ImageBitmaps (JPEG path) or a changed raw-pixel
    // checksum (RGBA putImageData path, sampled across the full frame). Plus canvas not black.
    // (A 32x18 downscaled checksum flaked in a bright static scene; createImageBitmap alone misses raw frames.)
    await wd.execute(`if(window.__e2eFrames===undefined){window.__e2eFrames=0;const P=CanvasRenderingContext2D.prototype;const seen=new WeakSet();let last=null;
      const oD=P.drawImage;P.drawImage=function(src,...r){if(src instanceof ImageBitmap&&!seen.has(src)){seen.add(src);window.__e2eFrames++;}return oD.call(this,src,...r);};
      const oP=P.putImageData;P.putImageData=function(img,...r){const d=img.data;let h=0;const st=Math.max(4,((d.length/16384)|0)*4);for(let i=0;i<d.length;i+=st){h=(h*31+d[i]+d[i+1]*7+d[i+2]*13)|0;}if(h!==last){last=h;window.__e2eFrames++;}return oP.call(this,img,...r);};}return true;`);
    const d0 = await wd.execute("return window.__e2eFrames;");
    const decoded = await waitFor(async () => { const n = (await wd.execute("return window.__e2eFrames;")) - d0; return n >= 3 && n; }, cfg.timeouts.videoMs, 150, ">=3 distinct frames drawn by the UI");
    const lit = await waitFor(async () => { const s = await canvasSample(); return s && s.some((v) => v > 8) && s; }, cfg.timeouts.videoMs, 150, "canvas not black");
    const mean = (lit.reduce((a, v) => a + v, 0) / lit.length).toFixed(1);
    log("video", "PASS", `Live dot + ${decoded} distinct frames drawn by UI + canvas luma max=${Math.max(...lit)} mean=${mean}`);
  } catch (e) {
    const err = await wd.execute(`const b=document.querySelector('button[aria-label="Select ${NAME}"]');const p=b&&b.parentElement.querySelector('p.text-red-400');return p?p.parentElement.innerText:'';`);
    const s = await canvasSample().catch(() => null);
    const luma = s && s.length ? `luma(32x18 sample, 0-255) max=${Math.max(...s)} mean=${(s.reduce((a, v) => a + v, 0) / s.length).toFixed(1)}` : "luma n/a (no canvas)";
    log("video", "FAIL", `${e.message} ${luma} ${err}`);
  }

  // ── ptz via joystick -> mock VISCA ──
  {
    const before = lines().length;
    const label = await stickDown(0.25);
    let drive;
    try { drive = await waitFor(() => lines().slice(before).map(hexOf).find(isDrive), cfg.timeouts.ptzMs, 100, "pan drive packet at mock"); }
    catch (e) { throw new Error(`${e.message}; joystick=${JSON.stringify(await joystick())} label=(${label}) last=${lines().slice(-2).map(hexOf).join(" / ")}`); }
    finally { await stickUp(); }
    const afterDrive = lines().length;
    await waitFor(() => lines().slice(afterDrive - 1).map(hexOf).find(isStop), cfg.timeouts.ptzMs, 100, "stop packet after release");
    log("ptz", "PASS", `joystick drag (${label}) -> drive=[${drive}] then stop`);
  }

  // ── JOY-THROTTLE: quick drag (bug path) + slow drag regression, mock VISCA ──
  await mockDragStep("quick_drag_mock", 0, true);
  await mockDragStep("slow_drag_mock", 600, false);
  if (LAT_S > 0) { try { await latDrive("lat_drive_mock"); } catch (e) { log("lat_drive_mock", "FAIL", e.message); } }

  // ── real PTZ: switch control to UVC on the same real cam, small pan right then back ──
  try {
    await nav("Settings");
    await pickOption(`const sel=document.querySelector('select');`, `o.text.startsWith(${JSON.stringify(NAME)})`, "select camera in Settings");
    await pickOption(`${section("Control Connection")} const sel=s&&s.querySelector('select');`, `o.value==='Uvc'`, "control UVC");
    await click(...byText("button", "Test Connection"), "Test Connection");
    const probe = await waitFor(() => wd.execute(`const t=document.body.innerText.match(/(OK — UVC PTZ[^\\n]*|Failed:[^\\n]*)/);return t&&t[0];`), 20000, 200, "control test result");
    if (!/^OK — UVC PTZ/.test(probe) || !/pan/.test(probe)) { log("real_ptz", "BLOCKED", `UVC control test: ${probe}`); throw null; }
    await click(...byText("button", "Save Changes"), "Save Changes");
    await waitFor(() => wd.execute(`return [...document.querySelectorAll('select option')].some(o=>o.text===arguments[0]+' (Uvc)');`, [NAME]), cfg.timeouts.uiMs, 200, "saved control=Uvc");
    await nav("Cameras");
    await click(tileJs, [], "camera tile");
    await waitFor(statusOk, cfg.timeouts.uiMs, 200, "Connected after UVC switch");
    await waitFor(() => wd.execute(`const b=document.querySelector('button[aria-label="Select ${NAME}"]');return !!(b&&b.parentElement.querySelector('span[title=Live]'));`), cfg.timeouts.videoMs, 200, "Live dot after UVC switch");
    await sleep(1500);
    const viscaBefore = lines().length;
    const a1 = await settled(); await sleep(300); const a2 = await settled();
    const noise = diff(a1, a2);
    const holdMs = Number(process.env.E2E_REAL_PTZ_HOLD_MS || 400);
    const mark = appLines().length;
    const hold = async (frac, ms) => { const l = await stickDown(frac); await sleep(ms); await stickUp(); await sleep(1500); return l; };
    // Readback = the device's own position (read-only probe, uvc-read.ps1), taken after the camera settles.
    // Never the app's commanded `next`: since 358ce31 commands run up to ~5 steps ahead of the camera.
    const startPos = await rbSettled("pan");
    if (startPos === null) { log("real_ptz", "BLOCKED", `no device readback (uvc-read.ps1): ${rbErr}`); throw null; }
    const lr = await hold(0.25, holdMs); const b = await settled(); const evR = uvcPan(mark);
    const afterRight = await rbSettled("pan");
    // Value direction of +stick (c0ab0a4 inverts UVC pan to match OSC): learned from the right hold.
    const panSign = afterRight !== null && afterRight !== startPos ? Math.sign(afterRight - startPos) : 1;
    const ll = await hold(-0.25, holdMs); const bl = await settled();
    const target = process.env.E2E_REAL_PTZ_RETURN_TO ? Number(process.env.E2E_REAL_PTZ_RETURN_TO) : startPos;
    const ret = await returnTo("pan", target, (s, big) => (big ? hold(0.25 * s * panSign, 0) : nudge(0.25 * s * panSign, 0)));
    const ev = uvcPan(mark);
    const c = await settled();
    const moved = diff(a1, b), back = diff(a1, c);
    const err = await ptzError();
    const viscaDuring = lines().length - viscaBefore;
    const finalPos = ret.final;
    // Pass: real readback within 1 of the target (fixed; no longer derived from the max tick, which a
    // commanded lead of up to 5 would have widened to 5).
    const TOL = 1;
    const pose = `pan start=${startPos} target=${target} afterRight=${afterRight} final=${finalPos} tol=${TOL} (device readback) ticks=${ev.length} returnSteps=${ret.taps} maxLead=${maxLead(ev)}`;
    const detail = `probe="${probe}" right(${lr}) left(${ll}) hold=${holdMs}ms ${pose} imgDiff noise=${noise.toFixed(1)} moved=${moved.toFixed(1)} back=${back.toFixed(1)} mockPackets=${viscaDuring}${err ? " uiError=" + err : ""}`;
    fs.writeFileSync(`${process.env.E2E_LOGDIR || "."}/real-ptz.json`, JSON.stringify({ a1, a2, b, bl, c, noise, moved, back, probe, ev, startPos, afterRight, ret }));
    const didMove = afterRight !== null && afterRight !== startPos;
    const returned = finalPos !== null && Math.abs(finalPos - target) <= TOL;
    if (err || viscaDuring) log("real_ptz", "FAIL", detail);
    else log("real_ptz", didMove && returned ? "PASS" : "FAIL", `${detail} moved=${didMove} return=${returned ? "within " + TOL : "NOT returned"}`);

    // ── Direction (camera view): joystick right must turn the view right = scene content shifts LEFT (s<0);
    // left -> content RIGHT (s>0); up -> content DOWN (s>0, y grows downwards); down -> content UP.
    try {
      const fmt = (r) => `${r.s >= 0 ? "+" : ""}${r.s}px(err ${r.err}/${r.err0})`;
      const R = shift(a1, b, "x"), L = shift(b, bl, "x");
      const t0 = await rbSettled("tilt"); const f0 = await settled();
      await tap(0, -0.25, 400); const fU = await settled(); const tU = await rbSettled("tilt");
      await tap(0, 0.25, 400); const fD = await settled(); const tD = await rbSettled("tilt");
      const U = shift(f0, fU, "y"), D = shift(fU, fD, "y");
      const tr = await returnTo("tilt", t0, (sg, big) => (big ? tap(0, -0.25 * sg * tiltSign, 0) : nudgeXY(0, -0.25 * sg * tiltSign)), true);
      const checks = [["right", R, -1], ["left", L, 1], ["up", U, 1], ["down", D, -1]];
      const bad = checks.filter(([, r, w]) => r.conclusive && Math.sign(r.s) !== w).map(([n]) => n);
      const inc = checks.filter(([, r]) => !r.conclusive).map(([n]) => n);
      const dd = `content shift right=${fmt(R)} left=${fmt(L)} up=${fmt(U)} down=${fmt(D)} | pan ${startPos}->${afterRight} (stick right) | tilt ${t0}->${tU} (up)->${tD} (down) restored->${tr.final} (${tr.taps} steps)`;
      fs.writeFileSync(`${process.env.E2E_LOGDIR || "."}/direction.json`, JSON.stringify({ a1, b, bl, f0, fU, fD, R, L, U, D, t0, tU, tD, tr }));
      log("direction", bad.length ? "FAIL" : inc.length ? "INCONCLUSIVE" : "PASS", `${bad.length ? "inverted: " + bad.join(",") + "; " : ""}${inc.length ? "inconclusive: " + inc.join(",") + "; " : ""}${dd}`);
      if (tr.final !== t0) log("restore_pose", "FAIL", `tilt not restored after direction step: ${tr.final}/${t0} (device readback)`);
    } catch (e) { log("direction", "FAIL", e.message); }

    // ── JOY-THROTTLE quick drag on the real OBSBOT (UVC), then exact return ──
    try {
      // Per-tick commanded step = next - last (fall back to next - cur on builds without last=).
      const slowD = evR.map(stepOf).filter((d) => d !== 0);
      const qStart = await rbSettled("pan");
      const mark2 = appLines().length;
      const q = await dragDown(0.25, 0);
      if (!(q.windowMs !== null && q.windowMs < 50)) throw new Error(`drag not inside one 50 ms window: ${JSON.stringify(q)}`);
      await sleep(Number(process.env.E2E_QUICK_HOLD_MS || 300));
      const tRel = Date.now(); await stickUp(); await sleep(1500);
      const evQ = uvcPan(mark2);
      const held = evQ.filter((e) => e.t <= tRel + 200), late = evQ.filter((e) => e.t > tRel + 200);
      const qPeak = await rbSettled("pan");
      const qD = held.map(stepOf);
      const qr = await returnTo("pan", qStart, (s, big) => (big ? hold(0.25 * s * panSign, 0) : nudge(0.25 * s * panSign, 0)));
      const qFinal = qr.final;
      const dirOk = (d) => Math.sign(d) === Math.sign(slowD[0] || panSign);
      const qd = `${q.label} window=${q.windowMs}ms moves=${q.moves} pan ${qStart}->${qPeak}->${qFinal} (device readback) ticksHeld=${held.length} steps=[${[...new Set(qD)]}] slowSteps=[${[...new Set(slowD)]}] ticksAfterRelease=${late.length} returnSteps=${qr.taps}${q.diag ? " diag=" + q.diag : ""}`;
      if (!held.length) log("quick_drag_uvc", "FAIL", `no UVC move: ${q.diag ? "UI did not register drag (harness/UI, before transport)" : "final axes never sent"}; ${qd}`);
      else if (!qD.every(dirOk) || (slowD.length && !qD.every((d) => slowD.includes(d)))) log("quick_drag_uvc", "FAIL", `step != final-value step; ${qd}`);
      else if (late.length) log("quick_drag_uvc", "FAIL", `moved after release; ${qd}`);
      else if (qFinal !== qStart) log("quick_drag_uvc", "FAIL", `not returned exactly; ${qd}`);
      else log("quick_drag_uvc", "PASS", qd);
    } catch (e) { log("quick_drag_uvc", "FAIL", e.message); }

    // ── PR8-LIT: preset recall via UI on the real OBSBOT (UVC). Path: preset-grid -> recall_preset ->
    // recall_preset_with_offset. Save at pan A, move to pan B, recall, device readback must return to A (tol 1).
    // Recall is absolute (pan AND tilt), so both axes are read first (no move needed) and restored afterwards.
    try {
      const PN = "E2E Preset A";
      const mk = appLines().length;
      const pan0 = startPos; // real_ptz start pan; restored at the end
      const tilt0 = await rbSettled("tilt");
      // A must be well away from the start/centre, so a recall to centre can't pass by coincidence.
      await hold(0.25, Number(process.env.E2E_PRESET_A_HOLD_MS || 1500));
      const panA = await rbSettled("pan");
      if (panA === null || tilt0 === null) { log("preset_recall", "BLOCKED", `no device readback: panA=${panA} tilt0=${tilt0} ${rbErr}`); throw null; }
      if (pan0 !== null && Math.abs(panA - pan0) < 5) throw new Error(`pan A too close to start: start=${pan0} A=${panA}`);
      await typeInto(`return document.querySelector('input[aria-label="New preset name"]');`, PN, "preset name input");
      await click(...byText("button", "+ Add"), "+ Add preset");
      await waitFor(() => wd.execute(`return !!document.querySelector('button[title="Recall ${PN}"]');`), cfg.timeouts.uiMs, 200, "preset tile (Go mode)");
      const saveErr = await ptzError();
      await hold(0.25, 400);
      const panB = await rbSettled("pan");
      if (panB === null || Math.abs(panB - panA) <= 1) throw new Error(`move to B too small: A=${panA} B=${panB}`);
      await click(`return document.querySelector('button[title="Recall ${PN}"]:not([disabled])');`, [], "recall tile");
      await sleep(2500);
      const recallErr = await ptzError();
      const panRecalled = await rbSettled("pan"), tiltRecalled = await rbSettled("tilt");
      const pl = appLines().slice(mk).filter((l) => /save_preset|preset recall|recall_preset|pose readback|Preset \d+ not found|TransportError/i.test(l)).map((l) => l.trim().replace(/^\S+\s+/, "")).slice(0, 6);
      const panR = await returnTo("pan", pan0, (s, big) => (big ? hold(0.25 * s * panSign, 0) : nudge(0.25 * s * panSign, 0)));
      // tilt +stick direction is learned by returnTo on its first move (tiltSign); only moves if recall changed tilt.
      const tiltR2 = await returnTo("tilt", tilt0, (s, big) => (big ? tap(0, -0.25 * s * tiltSign, 0) : nudgeXY(0, -0.25 * s * tiltSign)), true);
      const d = `start=${pan0} A=${panA} B=${panB} recalled=${panRecalled} tol=1 (device readback) | tilt start=${tilt0} afterRecall=${tiltRecalled} | restore pan->${panR.final} (${panR.taps} steps) tilt->${tiltR2.final} (${tiltR2.taps} steps)${saveErr ? " saveErr=" + saveErr : ""}${recallErr ? " recallErr=" + recallErr : ""} | app.log: ${pl.join(" || ")}`;
      fs.writeFileSync(`${process.env.E2E_LOGDIR || "."}/preset-recall.json`, JSON.stringify({ pan0, panA, panB, panRecalled, tilt0, tiltRecalled, panR, tiltR2, log: appLines().slice(mk).filter((l) => /preset|recall|readback/i.test(l)) }));
      const ok = panRecalled !== null && Math.abs(panRecalled - panA) <= 1 && !recallErr;
      log("preset_recall", ok ? "PASS" : "FAIL", d);
      if (panR.final !== pan0 || tiltR2.final !== tilt0) log("restore_pose", "FAIL", `camera not restored: pan ${panR.final}/${pan0} tilt ${tiltR2.final}/${tilt0} (device readback)`);
    } catch (e) { if (e) log("preset_recall", "FAIL", e.message); }

    if (LAT_S > 0) {
      try {
        const p0 = await rbSettled("pan"), t0 = await rbSettled("tilt"), z0 = rbNow()?.zoom ?? null;
        await latDrive("lat_drive_uvc");
        const pr = await returnTo("pan", p0, (s, big) => (big ? hold(0.25 * s * panSign, 0) : nudge(0.25 * s * panSign, 0)));
        const tr = await returnTo("tilt", t0, (s, big) => (big ? tap(0, -0.25 * s * tiltSign, 0) : nudgeXY(0, -0.25 * s * tiltSign)), true);
        const z1 = rbNow()?.zoom ?? null;
        log("lat_restore", pr.final === p0 && tr.final === t0 ? "PASS" : "FAIL", `pan ${p0}->${pr.final} (${pr.taps} steps) tilt ${t0}->${tr.final} (${tr.taps} steps) zoom ${z0}->${z1} (device readback; zoom restored outside the app if changed)`);
      } catch (e) { log("lat_drive_uvc", "FAIL", e.message); }
    }

    // ── B-032: New Center (preset offset) on the real OBSBOT (UVC), UI only, device readback, tol 1 as preset_recall.
    // (b) presets saved BEFORE New Center: after New Center each recall lands at saved + offset (same shift for all).
    // (a) presets saved AFTER New Center (one near a pan limit): each recall lands where it was saved.
    // Offset is read from the preset header (Δpan/tilt/zoom, app units); expected device shift: pan -Δp*130
    // (app pan sign is inverted vs raw UVC since c0ab0a4/e6b87bd), tilt +Δt*90. UVC path only: obsbot_osc.rs
    // hardware-slot recall is not exercised here.
    try {
      const TOL = 1, ncLog = appLines().length;
      const pan0 = startPos, tilt0 = await rbSettled("tilt");
      const moveTo = async (target) => { const r = await rbSettled("pan"); const d = target - r;
        if (Math.abs(d) > 3) await hold(0.25 * Math.sign(d) * panSign, Math.min(4000, Math.max(0, 50 * (Math.abs(d) - 4)))); return rbSettled("pan"); };
      const delta = () => wd.execute(`const s=[...document.querySelectorAll('span[title^="Offset added on recall"]')][0]; return s?s.textContent:null;`);
      const save = async (name) => {
        const p = await rbSettled("pan"), t = await rbSettled("tilt");
        await typeInto(`return document.querySelector('input[aria-label="New preset name"]');`, name, "preset name input");
        await click(...byText("button", "+ Add"), "+ Add preset");
        await waitFor(() => wd.execute(`return !!document.querySelector('button[title="Recall ${name}"]');`), cfg.timeouts.uiMs, 200, `tile ${name}`);
        return { name, p, t, err: await ptzError() };
      };
      const recall = async (s) => {
        await click(`return document.querySelector('button[title="Recall ${s.name}"]:not([disabled])');`, [], `recall ${s.name}`);
        await sleep(2500); const err = await ptzError();
        return { ...s, rp: await rbSettled("pan"), rt: await rbSettled("tilt"), rerr: err };
      };
      const d0 = await delta();
      if (!/^Δ0\.00\/0\.00\/0\.00$/.test(d0 || "")) throw new Error(`offset not zero before test: ${d0}`);
      // (b) saved before New Center: here (start), ~-30, plus E2E Preset A from preset_recall (offset 0 then).
      const B = [await save("E2E NC-B1")]; await moveTo(-30); B.push(await save("E2E NC-B2"));
      // New Center at ~-45
      const ncP = await moveTo(-45), ncT = await rbSettled("tilt");
      await click(`return document.querySelector('button[title^="Store current pose as recall offset"]:not([disabled])');`, [], "New Center");
      const dz = await waitFor(async () => { const t = await delta(); return t && !/^Δ0\.00\/0\.00\//.test(t) && t; }, cfg.timeouts.uiMs, 200, "offset shown after New Center");
      // Full-precision offset from app.log (INFO "preset offset set from current pose (New Center)"); the Δ header
      // only shows 2 decimals (up to ±0.65 raw pan error). Falls back to Δ if the line is missing.
      const ncLine = await waitFor(() => appLines().slice(ncLog).find((l) => /New Center/.test(l)) || null, 5000, 200, "New Center log line").catch(() => null);
      const num = (k) => { const m = ncLine && ncLine.match(new RegExp(`\\b${k}=(-?[\\d.]+(?:e-?\\d+)?)`)); return m ? Number(m[1]) : null; };
      const dv = dz.slice(1).split("/").map(Number);
      const [op, ot, oz] = [num("pan") ?? dv[0], num("tilt") ?? dv[1], num("zoom") ?? dv[2]];
      const ncErr = await ptzError();
      const shP = Math.round(-op * 130), shT = Math.round(ot * 90);
      // New Center takes the app's tracked pose (last save/recall), not a fresh device read: report both.
      const ncTracked = Math.round(-op * 130);
      // (a) saved after New Center: at the New Center pose, near the pan limit (~-115), and on the other side (~+20)
      const A = [await save("E2E NC-A1")]; await moveTo(-115); A.push(await save("E2E NC-A2")); await moveTo(20); A.push(await save("E2E NC-A3"));
      await moveTo(-5);
      const rA = []; for (const s of A) rA.push(await recall(s));
      const rB = []; for (const s of B) rB.push(await recall(s));
      const okA = rA.every((r) => r.rp !== null && Math.abs(r.rp - r.p) <= TOL && Math.abs(r.rt - r.t) <= TOL && !r.rerr);
      const okB = rB.every((r) => r.rp !== null && Math.abs(r.rp - (r.p + shP)) <= TOL && Math.abs(r.rt - (r.t + shT)) <= TOL && !r.rerr);
      const fa = (r) => `${r.name.slice(7)} saved ${r.p}/${r.t} recalled ${r.rp}/${r.rt}${r.rerr ? " err=" + r.rerr : ""}`;
      const fb = (r) => `${r.name.slice(7)} saved ${r.p}/${r.t} expect ${r.p + shP}/${r.t + shT} recalled ${r.rp}/${r.rt} shift ${r.rp - r.p}/${r.rt - r.t}${r.rerr ? " err=" + r.rerr : ""}`;
      // clear the offset again (Reset), then restore start pose
      fs.writeFileSync(`${process.env.E2E_LOGDIR || "."}/new-center.json`, JSON.stringify({ ncP, ncT, dz, op, ot, oz, shP, shT, rA, rB }));
      // Reset: real click first; if the header overflows and another control covers it, report that and use a DOM click.
      let resetNote = "";
      try { await click(`return document.querySelector('button[title^="Clear recall offset"]:not([disabled])');`, [], "Reset offset"); }
      catch (e) { if (!/intercepted/.test(e.message)) throw e; resetNote = ` (Reset covered: ${e.message.replace(/^.*Other element would receive the click: /, "").slice(0, 80)}; DOM click used)`;
        await wd.execute(`document.querySelector('button[title^="Clear recall offset"]:not([disabled])').click();`); }
      const dr = await waitFor(async () => { const t = await delta(); return /^Δ0\.00\/0\.00\/0\.00$/.test(t || "") && t; }, cfg.timeouts.uiMs, 200, "offset cleared");
      await moveTo(pan0);
      const pr = await returnTo("pan", pan0, (s, big) => (big ? hold(0.25 * s * panSign, 0) : nudge(0.25 * s * panSign, 0)));
      const tr = await returnTo("tilt", tilt0, (s, big) => (big ? tap(0, -0.25 * s * tiltSign, 0) : nudgeXY(0, -0.25 * s * tiltSign)), true);
      const ncl = appLines().slice(ncLog).filter((l) => /New Center|preset offset/i.test(l)).map((l) => l.replace(/\x1b\[[0-9;]*m/g, "").trim().replace(/^\S+\s+/, "")).slice(0, 2);
      fs.writeFileSync(`${process.env.E2E_LOGDIR || "."}/new-center.json`, JSON.stringify({ ncP, ncT, dz, shP, shT, rA, rB, pr, tr, log: appLines().slice(ncLog).filter((l) => /preset|offset|recall|readback/i.test(l)) }));
      const head = `NewCenter device pan/tilt ${ncP}/${ncT}, tracked pan ${ncTracked}, offset ${dz} (log ${op}/${ot}/${oz}) -> expected shift pan ${shP} tilt ${shT} (raw); tol ${TOL} device readback${ncErr ? " ncErr=" + ncErr : ""}`;
      log("new_center_a", okA ? "PASS" : "FAIL", `${head} | ${rA.map(fa).join(" ; ")}`);
      log("new_center_b", okB ? "PASS" : "FAIL", `${rB.map(fb).join(" ; ")} | reset ${dr}${resetNote} | app.log: ${ncl.join(" || ")}`);
      if (pr.final !== pan0 || tr.final !== tilt0) log("restore_pose", "FAIL", `after new_center: pan ${pr.final}/${pan0} tilt ${tr.final}/${tilt0} (device readback)`);
    } catch (e) { log("new_center", "FAIL", e.message); }
  } catch (e) { if (e) log("real_ptz", "FAIL", e.message); }
} catch (e) {
  log("error", "FAIL", e.message);
} finally {
  await wd.deleteSession();
}
const verdict = results.includes("FAIL") ? "FAIL" : results.includes("BLOCKED") ? "BLOCKED" : "PASS";
if (process.env.E2E_APP_PID) console.log(`NOTE focus_guard bring-to-front=${focusRestores.length}${focusRestores.length ? " first=" + JSON.stringify(focusRestores[0]) : ""}`);
console.log(`SMOKE RESULT: ${verdict}`);
process.exitCode = verdict === "PASS" ? 0 : verdict === "FAIL" ? 1 : 3;
