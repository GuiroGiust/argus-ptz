// UI-driven smoke (WIN-E2E-2): every step goes through real DOM clicks/typing/pointer drags via WebDriver.
// Steps: launch -> discover+add (Settings form) -> select/connect (Cameras tile) -> video (Live dot + canvas frames)
//        (PR8-LIT) preset_recall: save preset at pan A via grid, move to B, recall via tile, UVC readback back at A (tol 1).
//        -> ptz (joystick drag -> mock VISCA drive + stop) -> real_ptz (control=UVC on the real cam, small pan + return).
// Exit: 0 PASS, 1 FAIL, 3 BLOCKED. No __TAURI_INTERNALS__.invoke calls.
import fs from "node:fs";
import { cfg } from "./config.mjs";
import { WebDriver, waitFor } from "./webdriver.mjs";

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

async function joystick() {
  return wd.execute(`const s=document.querySelector('svg[aria-label^="Joystick control"]'); if(!s) return null; const r=s.getBoundingClientRect();
    const size=Number(s.getAttribute('height'))||r.height; return {x:Math.round(r.left+size/2), y:Math.round(r.top+r.height/2), size};`);
}
async function stickDown(dxFrac) {
  const j = await waitFor(joystick, cfg.timeouts.uiMs, 200, "joystick");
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
  const j = await waitFor(joystick, cfg.timeouts.uiMs, 200, "joystick");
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
  return { windowMs, moves: moves.length, label: label.replace("Joystick control, ", "") };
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
  return m && { cur: Number(m[1]), next: Number(m[2]), t: Date.parse(l.trim().split(/\s+/)[0]) }; })
  .filter(Boolean);
// Generic UVC axis readback ("UVC pan|tilt adjusted cur=X next=Y") and xy joystick tap (tilt = vertical drag).
const uvcAxis = (axis, from) => appLines().slice(from).map((l) => { const m = l.match(new RegExp(`UVC (?:${axis} adjusted|relative step prop=${axis === "pan" ? 0 : 1})\\b.*?cur\\W*?(-?\\d+).*?next\\W*?(-?\\d+)`));
  return m && { cur: Number(m[1]), next: Number(m[2]) }; }).filter(Boolean);
async function tap(fx, fy, ms) {
  const j = await waitFor(joystick, cfg.timeouts.uiMs, 200, "joystick");
  const dx = Math.round(j.size * fx), dy = Math.round(j.size * fy);
  await wd.actions([{ type: "pointer", id: "mouse", parameters: { pointerType: "mouse" }, actions: [
    { type: "pointerMove", origin: "viewport", x: j.x, y: j.y, duration: 0 }, { type: "pointerDown", button: 0 },
    { type: "pointerMove", origin: "viewport", x: j.x + dx, y: j.y + dy, duration: 100 }, { type: "pause", duration: 120 },
    { type: "pointerMove", origin: "viewport", x: j.x + dx + Math.sign(dx), y: j.y + dy + Math.sign(dy), duration: 0 }] }]);
  await sleep(ms); await stickUp(); await sleep(1500);
}
// Closed-loop return of one axis to target on the app's own readback (tapDir(+1) raises the value).
async function restoreAxis(axis, from, target, tapDir) {
  let ev = uvcAxis(axis, from), taps = 0;
  while (ev.length && target !== null && ev.at(-1).next !== target && taps < 15) {
    const cur = ev.at(-1).next, dist = Math.abs(cur - target);
    await tapDir(cur > target ? -1 : 1, dist > 2 ? Math.min(2000, 120 * dist) : 60); taps++;
    ev = uvcAxis(axis, from);
  }
  return { final: ev.length ? ev.at(-1).next : null, taps };
}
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
    const lr = await hold(0.25, holdMs); const b = await settled(); const evR = uvcPan(mark);
    const ll = await hold(-0.25, holdMs);
    // Closed-loop return on the app's own UVC pan readback (debug log cur/next), taps toward the start.
    let ev = uvcPan(mark), taps = 0;
    const startPos = ev.length ? ev[0].cur : null;
    const tol = ev.length ? Math.max(...ev.map((e) => Math.abs(e.next - e.cur))) : null;
    const afterRight = evR.length ? evR.at(-1).next : null;
    // Aim for the exact start (or E2E_REAL_PTZ_RETURN_TO, used only to restore a known pan); pass needs |final-target| <= tol.
    const target = process.env.E2E_REAL_PTZ_RETURN_TO ? Number(process.env.E2E_REAL_PTZ_RETURN_TO) : startPos;
    while (ev.length && ev.at(-1).next !== target && taps < 10) {
      await hold(ev.at(-1).next > target ? -0.25 : 0.25, 60); taps++; ev = uvcPan(mark);
    }
    const c = await settled();
    const moved = diff(a1, b), back = diff(a1, c);
    const err = await ptzError();
    const viscaDuring = lines().length - viscaBefore;
    const finalPos = ev.length ? ev.at(-1).next : null;
    const pose = ev.length ? `pan start=${startPos} target=${target} afterRight=${afterRight} final=${finalPos} tol=${tol} ticks=${ev.length} taps=${taps}` : "pan readback unavailable (no app log)";
    const detail = `probe="${probe}" right(${lr}) left(${ll}) hold=${holdMs}ms ${pose} imgDiff noise=${noise.toFixed(1)} moved=${moved.toFixed(1)} back=${back.toFixed(1)} mockPackets=${viscaDuring}${err ? " uiError=" + err : ""}`;
    fs.writeFileSync(`${process.env.E2E_LOGDIR || "."}/real-ptz.json`, JSON.stringify({ a1, a2, b, c, noise, moved, back, probe, ev }));
    if (err || viscaDuring) log("real_ptz", "FAIL", detail);
    else if (ev.length) {
      const didMove = afterRight !== null && afterRight !== startPos;
      const returned = Math.abs(finalPos - target) <= tol;
      log("real_ptz", didMove && returned ? "PASS" : "FAIL", `${detail} moved=${didMove} return=${returned ? "within " + tol + " (app UVC readback)" : "NOT returned"}`);
    } else if (moved <= Math.max(3 * noise, 2)) log("real_ptz", "FAIL", `no visible move; ${detail}`);
    else log("real_ptz", "PASS", `${detail} return=unverified (no pose readback)`);

    // ── JOY-THROTTLE quick drag on the real OBSBOT (UVC), then exact return ──
    try {
      const slowD = (evR.length ? evR : ev).map((e) => e.next - e.cur).filter((d) => d > 0);
      const mark2 = appLines().length;
      const q = await dragDown(0.25, 0);
      if (!(q.windowMs !== null && q.windowMs < 50)) throw new Error(`drag not inside one 50 ms window: ${JSON.stringify(q)}`);
      await sleep(Number(process.env.E2E_QUICK_HOLD_MS || 300));
      const tRel = Date.now(); await stickUp(); await sleep(1500);
      let evQ = uvcPan(mark2);
      const held = evQ.filter((e) => e.t <= tRel + 200), late = evQ.filter((e) => e.t > tRel + 200);
      const qStart = evQ.length ? evQ[0].cur : null, qPeak = held.length ? held.at(-1).next : null;
      const qD = held.map((e) => e.next - e.cur);
      // return to the quick drag's own start
      let qt = 0;
      while (evQ.length && evQ.at(-1).next !== qStart && qt < 10) { await hold(evQ.at(-1).next > qStart ? -0.25 : 0.25, 60); qt++; evQ = uvcPan(mark2); }
      const qFinal = evQ.length ? evQ.at(-1).next : null;
      const qd = `${q.label} window=${q.windowMs}ms moves=${q.moves} pan ${qStart}->${qPeak}->${qFinal} ticksHeld=${held.length} deltas=[${[...new Set(qD)]}] slowDeltas=[${[...new Set(slowD)]}] ticksAfterRelease=${late.length} returnTaps=${qt}`;
      if (!held.length) log("quick_drag_uvc", "FAIL", `no UVC move: final axes never sent; ${qd}`);
      else if (!qD.every((d) => d > 0) || (slowD.length && !qD.every((d) => slowD.includes(d)))) log("quick_drag_uvc", "FAIL", `delta != final-value delta; ${qd}`);
      else if (late.length) log("quick_drag_uvc", "FAIL", `moved after release; ${qd}`);
      else if (qFinal !== qStart) log("quick_drag_uvc", "FAIL", `not returned exactly; ${qd}`);
      else log("quick_drag_uvc", "PASS", qd);
    } catch (e) { log("quick_drag_uvc", "FAIL", e.message); }

    // ── PR8-LIT: preset recall via UI on the real OBSBOT (UVC). Path: preset-grid -> recall_preset ->
    // recall_preset_with_offset. Save at pan A, move to pan B, recall, app UVC readback must return to A (tol 1).
    // Recall is absolute (pan AND tilt), so tilt is read first and both axes are restored to start afterwards.
    try {
      const PN = "E2E Preset A";
      const mk = appLines().length;
      const evAll = () => uvcAxis("pan", 0), evT = (f) => uvcAxis("tilt", f);
      // read tilt start with one tilt tap, then put it back
      const tm = appLines().length; await tap(0, -0.25, 60);
      const tiltEv0 = evT(tm); const tilt0 = tiltEv0.length ? tiltEv0[0].cur : null;
      const tiltR = await restoreAxis("tilt", tm, tilt0, (s, ms) => tap(0, -0.25 * s, ms));
      const pan0 = startPos; // real_ptz start pan (app readback); restored at the end
      // A must be well away from the start/centre, so a recall to centre can't pass by coincidence.
      const ma = appLines().length; await hold(0.25, Number(process.env.E2E_PRESET_A_HOLD_MS || 1500));
      const evA = uvcAxis("pan", ma); const panA = evA.length ? evA.at(-1).next : null;
      if (panA !== null && pan0 !== null && Math.abs(panA - pan0) < 5) throw new Error(`pan A too close to start: start=${pan0} A=${panA}`);
      if (panA === null || tilt0 === null) { log("preset_recall", "BLOCKED", `no UVC readback: panA=${panA} tilt0=${tilt0}`); throw null; }
      // save at A through the preset grid add form
      await typeInto(`return document.querySelector('input[aria-label="New preset name"]');`, PN, "preset name input");
      await click(...byText("button", "+ Add"), "+ Add preset");
      await waitFor(() => wd.execute(`return !!document.querySelector('button[title="Recall ${PN}"]');`), cfg.timeouts.uiMs, 200, "preset tile (Go mode)");
      const saveErr = await ptzError();
      // move to B
      const mb = appLines().length; await hold(0.25, 400);
      const evB = uvcAxis("pan", mb); const panB = evB.length ? evB.at(-1).next : null;
      if (panB === null || Math.abs(panB - panA) <= 1) throw new Error(`move to B too small: A=${panA} B=${panB}`);
      // recall via UI tile
      const mr = appLines().length;
      await click(`return document.querySelector('button[title="Recall ${PN}"]:not([disabled])');`, [], "recall tile");
      await sleep(2500);
      const recallErr = await ptzError();
      // app readback after recall: one small tap; its first cur is the post-recall pan
      const mt = appLines().length; await hold(0.25, 60);
      const evR = uvcAxis("pan", mt); const panRecalled = evR.length ? evR[0].cur : null;
      const pl = appLines().slice(mk).filter((l) => /save_preset|preset recall|recall_preset|Preset \d+ not found|TransportError/i.test(l)).map((l) => l.trim().replace(/^\S+\s+/, "")).slice(0, 6);
      // restore pan to the real_ptz start, tilt to tilt0
      const panR = await restoreAxis("pan", mt, pan0, (s, ms) => hold(0.25 * s, ms));
      const tm2 = appLines().length; await tap(0, -0.25, 60);
      const tiltNow = evT(tm2).length ? evT(tm2)[0].cur : null;
      const tiltR2 = await restoreAxis("tilt", tm2, tilt0, (s, ms) => tap(0, -0.25 * s, ms));
      const d = `start=${pan0} A=${panA} B=${panB} recalled=${panRecalled} tol=1 | tilt start=${tilt0} afterRecall=${tiltNow} | restore pan->${panR.final} (${panR.taps} taps) tilt->${tiltR2.final} (${tiltR.taps}+${tiltR2.taps} taps)${saveErr ? " saveErr=" + saveErr : ""}${recallErr ? " recallErr=" + recallErr : ""} | app.log: ${pl.join(" || ")}`;
      fs.writeFileSync(`${process.env.E2E_LOGDIR || "."}/preset-recall.json`, JSON.stringify({ pan0, panA, panB, panRecalled, tilt0, tiltNow, panR, tiltR2, log: appLines().slice(mk).filter((l) => /preset|recall/i.test(l)) }));
      const ok = panRecalled !== null && Math.abs(panRecalled - panA) <= 1 && !recallErr;
      log("preset_recall", ok ? "PASS" : "FAIL", d);
      if (panR.final !== pan0 || tiltR2.final !== tilt0) log("restore_pose", "FAIL", `camera not restored: pan ${panR.final}/${pan0} tilt ${tiltR2.final}/${tilt0}`);
    } catch (e) { if (e) log("preset_recall", "FAIL", e.message); }
  } catch (e) { if (e) log("real_ptz", "FAIL", e.message); }
} catch (e) {
  log("error", "FAIL", e.message);
} finally {
  await wd.deleteSession();
}
const verdict = results.includes("FAIL") ? "FAIL" : results.includes("BLOCKED") ? "BLOCKED" : "PASS";
console.log(`SMOKE RESULT: ${verdict}`);
process.exitCode = verdict === "PASS" ? 0 : verdict === "FAIL" ? 1 : 3;
