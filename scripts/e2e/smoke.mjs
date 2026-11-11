// Portable smoke: launch -> add/connect fake cam -> video frames -> one PTZ command -> preset Reset real click.
// Platform differences live in config.mjs only. Exit: 0 PASS, 1 FAIL, 3 BLOCKED, 4 FALLBACK.
import fs from "node:fs";
import { cfg } from "./config.mjs";
import { WebDriver, waitFor } from "./webdriver.mjs";
import { clickReset, verdictOf, exitOf } from "./reset-click.mjs";

const results = [];
const log = (step, status, detail = "") => {
  results.push(status);
  console.log(`STEP ${step} ${status}${detail ? " " + detail : ""}`);
};
const INVOKE = `const [cmd,args,done]=arguments;window.__TAURI_INTERNALS__.invoke(cmd,args)
  .then(v=>done({ok:true,v}),e=>done({ok:false,e:typeof e==='string'?e:JSON.stringify(e)}));`;
const wd = new WebDriver(cfg.driverUrl);
const invoke = (cmd, args = {}) => wd.executeAsync(INVOKE, [cmd, args]);
const NAME = "E2E Fake Cam";
const EL = "element-6066-11e4-a52e-4f735466cecf";
const el = async (js, args = [], label = js) => {
  const v = await waitFor(() => wd.execute(js, args), cfg.timeouts.uiMs, 200, label);
  const eid = v && (v[EL] ?? v.ELEMENT);
  if (!eid) throw new Error(`not an element: ${label}`);
  return eid;
};

try {
  await wd.newSession({ alwaysMatch: { "tauri:options": { application: cfg.appBinary } } });
  await waitFor(() => wd.execute(`const r=document.querySelector('#root');
    return document.readyState==='complete'&&!!window.__TAURI_INTERNALS__&&!!r&&r.children.length>0;`),
    cfg.timeouts.launchMs, 250, "app shell rendered");
  // Optional narrow window (E2E_WINDOW_W, CSS px), e.g. to match a Windows laptop at 125-150% display scale.
  const winW = Number(process.env.E2E_WINDOW_W || 0);
  if (winW > 0) {
    await wd.request("POST", `/session/${wd.sessionId}/window/rect`, { width: winW, height: 720 });
    await waitFor(() => wd.execute("return innerWidth <= arguments[0];", [winW]), cfg.timeouts.uiMs, 200, `window width <= ${winW}`);
  }
  log("launch", "PASS", winW > 0 ? `window ${await wd.execute("return innerWidth+'x'+innerHeight;")}` : "");

  let uvcDev = { index: 0, name: "" };
  if (cfg.videoProtocol === "Uvc") {
    const l = await invoke("list_webcam_devices");
    const devs = l.ok ? l.v : [];
    const m = cfg.uvcMatch.toLowerCase();
    const pick = devs.find((d) => d.name.toLowerCase().includes(m)) || (m ? null : devs[0]);
    if (pick) uvcDev = pick;
    // Linux box: no UVC backend (nokhwa input-msmf is Windows-only); with an http:// video url the
    // e2e-mock-video build streams from the MJPEG source instead, so UVC discovery is not applicable there.
    // Reported as N/A (not counted); the video step still has to see live frames.
    const mockUrl = !cfg.isWin && /^http:\/\//i.test(cfg.fakeCameraUrl);
    if (!pick && mockUrl) console.log(`STEP discover N/A uvc enumeration unsupported on this platform; video via MJPEG url ${cfg.fakeCameraUrl}${l.ok ? "" : " (" + l.e + ")"}`);
    else log("discover", pick ? "PASS" : "BLOCKED", pick ? `uvc=${pick.index}:${pick.name}` : `no UVC match '${cfg.uvcMatch}' in ${JSON.stringify(devs.map((d) => d.name))}${l.ok ? "" : " " + l.e}`);
  }
  const added = await invoke("add_camera", { source: {
    id: "00000000-0000-0000-0000-000000000000", source_name: NAME,
    video: { protocol: cfg.videoProtocol, source_name: NAME, url: cfg.fakeCameraUrl },
    control: { protocol: "ViscaUdp", ip_address: cfg.viscaHost, port: cfg.viscaPort, serial_port: "",
      default_pan_tilt_speed: 0.5, default_zoom_speed: 0.5, uvc_device_name: "", uvc_device_index: 0 },
    uvc: { device_index: uvcDev.index, device_name: uvcDev.name, ...cfg.uvcSize },
    presets: [], preset_offset: [0, 0, 0], status: "Disconnected", is_active: false } });
  if (!added.ok) throw new Error(`add_camera: ${added.e}`);
  const id = added.v.id;
  for (const cmd of ["select_active_camera", "connect_camera"]) {
    const r = await invoke(cmd, { id });
    if (!r.ok) throw new Error(`${cmd}: ${r.e}`);
  }
  await waitFor(() => wd.execute(`return document.body.innerText.includes(arguments[0]);`, [NAME]),
    cfg.timeouts.uiMs, 250, "camera name visible in UI");
  log("add_connect", "PASS", `id=${id}`);

  // Frame callback parses the AFPk packed frame (src/lib/frame-packet.ts): counts frames, distinct payloads
  // (sampled checksum) and the mean luma of every 3rd frame (RGBA direct, JPEG via createImageBitmap).
  const v = await wd.executeAsync(`const [id,done]=arguments;const I=window.__TAURI_INTERNALS__;
    const S=window.__e2eV={frames:0,distinct:0,last:-1,fmt:null,w:0,h:0,luma:[],bytes:0,err:null};
    const lumaOf=(px,n)=>{let t=0,k=0;const st=Math.max(4,Math.floor(n/4/2000)*4);for(let i=0;i+2<n;i+=st){t+=(px[i]+px[i+1]+px[i+2])/3;k++;}return k?Math.round(t/k*10)/10:null;};
    const ch=I.transformCallback((a)=>{try{
      let raw=(a&&a.message!==undefined)?a.message:a; const b=raw instanceof ArrayBuffer?new Uint8Array(raw):ArrayBuffer.isView(raw)?new Uint8Array(raw.buffer,raw.byteOffset,raw.byteLength):Array.isArray(raw)?Uint8Array.from(raw):null;
      S.frames++; if(!b||b.length<28||b[0]!==0x41||b[3]!==0x6b){S.err='not AFPk: '+(typeof raw);return;}
      const dv=new DataView(b.buffer,b.byteOffset,b.byteLength); const idLen=dv.getUint32(24,true); const d=b.subarray(28+idLen);
      S.fmt=b[5]===1?'jpeg':'rgba'; S.w=dv.getUint16(8,true); S.h=dv.getUint16(10,true); S.bytes=d.length;
      let c=0; for(let i=0;i<d.length;i+=Math.max(1,Math.floor(d.length/4096)))c=(c*31+d[i])>>>0; if(c!==S.last){S.distinct++;S.last=c;}
      if(S.frames%3===0&&S.luma.length<10){ if(S.fmt==='rgba') S.luma.push(lumaOf(d,d.length));
        else createImageBitmap(new Blob([d.slice()],{type:'image/jpeg'})).then(bm=>{const cv=new OffscreenCanvas(64,36);const x=cv.getContext('2d');x.drawImage(bm,0,0,64,36);const g=x.getImageData(0,0,64,36).data;S.luma.push(lumaOf(g,g.length));}).catch(e=>{S.err='jpeg decode: '+e;}); }
    }catch(e){S.err=String(e);}});
    I.invoke('start_video',{cameraId:id,onFrame:'__CHANNEL__:'+ch})
     .then(()=>done({ok:true}),e=>done({ok:false,e:typeof e==='string'?e:JSON.stringify(e)}));`, [id]);
  if (!v.ok) {
    const blocked = /Unsupported video protocol|only supported on Windows|not yet implemented|backend|No .*device|not found/i.test(v.e);
    log("video", blocked ? "BLOCKED" : "FAIL", `start_video: ${v.e}`);
  } else {
    try {
      // Live = >=3 frames, >=3 distinct payloads, >=2 luma samples, luma not flat black.
      const st = await waitFor(async () => { const s = await wd.execute("return window.__e2eV;"); return s.frames >= 3 && s.distinct >= 3 && s.luma.length >= 2 && s; },
        cfg.timeouts.videoMs, 250, ">=3 distinct frames with luma");
      const lit = st.luma.filter((x) => x !== null);
      const d = `frames=${st.frames} distinct=${st.distinct} ${st.fmt} ${st.w}x${st.h} bytes=${st.bytes} luma=[${lit.join(",")}]${st.err ? " err=" + st.err : ""}`;
      log("video", Math.max(...lit) > 10 && !st.err ? "PASS" : "FAIL", d);
    } catch (e) { const s = await wd.execute("return window.__e2eV;").catch(() => null); log("video", "FAIL", `${e.message} state=${JSON.stringify(s)}`); }
  }

  // PTZ: a real pan drive (not a stop: bytes 7-8 != "03 03") must reach the mock while the axis is held,
  // then a stop must follow send_ptz_stop.
  const lines = () => (fs.existsSync(cfg.viscaLog) ? fs.readFileSync(cfg.viscaLog, "utf8").split("\n").filter(Boolean) : []);
  const hexOf = (l) => JSON.parse(l).hex;
  const isDrive = (h) => h.startsWith("81 01 06 01") && !h.endsWith("03 03 ff");
  const isStop = (h) => h.startsWith("81 01 06 01") && h.endsWith("03 03 ff");
  const before = lines().length;
  const p = await invoke("send_ptz_one_shot", { pan: 0.5, tilt: 0, zoom: 0, speed: 0.5 });
  if (!p.ok) throw new Error(`send_ptz_one_shot: ${p.e}`);
  let drive;
  try {
    drive = await waitFor(() => lines().slice(before).map(hexOf).find(isDrive), cfg.timeouts.ptzMs, 100, "pan drive packet at mock");
  } finally {
    const st = await invoke("send_ptz_stop");
    if (!st.ok) console.log(`send_ptz_stop error: ${st.e}`);
  }
  const afterDrive = lines().length;
  await waitFor(() => lines().slice(afterDrive - 1).map(hexOf).find(isStop), cfg.timeouts.ptzMs, 100, "stop packet after send_ptz_stop");
  const pkt = `drive=[${drive}] then stop`;
  log("ptz", "PASS", pkt);

  // Preset-header Reset by a real click (PR #19). Setup only: the offset is set by invoke (New Center needs a
  // tracked pose, which mock VISCA never reports). Pass = real click lands, UI shows Δ0.00 and the backend
  // offset is [0,0,0]. A covered button is a FAIL (or FALLBACK with E2E_RESET_DOM_FALLBACK=1), never a pass.
  const off = await invoke("apply_preset_offset", { cameraId: id, pan: 0.25, tilt: 0.1, zoom: 0 });
  if (!off.ok) throw new Error(`apply_preset_offset: ${off.e}`);
  const delta = () => wd.execute(`const s=document.querySelector('span[title^="Offset added on recall"]'); return s?s.textContent:null;`);
  await waitFor(async () => (await delta()) === "Δ0.25/0.10/0.00", cfg.timeouts.uiMs, 200, "offset Δ0.25/0.10/0.00 in preset header");
  const how = await clickReset(wd, el, log);
  if (how !== "failed") {
    const ui = await waitFor(async () => { const t = await delta(); return t === "Δ0.00/0.00/0.00" && t; }, cfg.timeouts.uiMs, 200, "offset cleared in UI");
    const c = await invoke("get_camera", { id });
    const be = c.ok ? c.v.preset_offset : c.e;
    log("reset_cleared", c.ok && JSON.stringify(be) === "[0,0,0]" ? "PASS" : "FAIL", `ui ${ui} backend ${JSON.stringify(be)} (${how} click)`);
  }
} catch (e) {
  log("error", "FAIL", e.message);
} finally {
  await wd.deleteSession();
}
const verdict = verdictOf(results);
console.log(`SMOKE RESULT: ${verdict}`);
process.exit(exitOf(verdict));
