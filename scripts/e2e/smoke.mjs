// Portable smoke: launch -> add/connect fake cam -> video frames -> one PTZ command.
// Platform differences live in config.mjs only. Exit: 0 PASS, 1 FAIL, 3 BLOCKED.
import fs from "node:fs";
import { cfg } from "./config.mjs";
import { WebDriver, waitFor } from "./webdriver.mjs";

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

try {
  await wd.newSession({ alwaysMatch: { "tauri:options": { application: cfg.appBinary } } });
  await waitFor(() => wd.execute(`const r=document.querySelector('#root');
    return document.readyState==='complete'&&!!window.__TAURI_INTERNALS__&&!!r&&r.children.length>0;`),
    cfg.timeouts.launchMs, 250, "app shell rendered");
  log("launch", "PASS");

  let uvcDev = { index: 0, name: "" };
  if (cfg.videoProtocol === "Uvc") {
    const l = await invoke("list_webcam_devices");
    const devs = l.ok ? l.v : [];
    const m = cfg.uvcMatch.toLowerCase();
    const pick = devs.find((d) => d.name.toLowerCase().includes(m)) || (m ? null : devs[0]);
    if (pick) uvcDev = pick;
    log("discover", pick ? "PASS" : "BLOCKED", pick ? `uvc=${pick.index}:${pick.name}` : `no UVC match '${cfg.uvcMatch}' in ${JSON.stringify(devs.map((d) => d.name))}${l.ok ? "" : " " + l.e}`);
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

  const v = await wd.executeAsync(`const [id,done]=arguments;const I=window.__TAURI_INTERNALS__;
    window.__e2eFrames=0;const ch=I.transformCallback(()=>{window.__e2eFrames++;});
    I.invoke('start_video',{cameraId:id,onFrame:'__CHANNEL__:'+ch})
     .then(()=>done({ok:true}),e=>done({ok:false,e:typeof e==='string'?e:JSON.stringify(e)}));`, [id]);
  if (!v.ok) {
    const blocked = /Unsupported video protocol|only supported on Windows|not yet implemented|backend|No .*device|not found/i.test(v.e);
    log("video", blocked ? "BLOCKED" : "FAIL", `start_video: ${v.e}`);
  } else {
    try {
      const n = await waitFor(async () => { const f = await wd.execute("return window.__e2eFrames;"); return f >= 3 && f; },
        cfg.timeouts.videoMs, 250, ">=3 frames");
      log("video", "PASS", `frames=${n}`);
    } catch (e) { log("video", "FAIL", e.message); }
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
} catch (e) {
  log("error", "FAIL", e.message);
} finally {
  await wd.deleteSession();
}
const verdict = results.includes("FAIL") ? "FAIL" : results.includes("BLOCKED") ? "BLOCKED" : "PASS";
console.log(`SMOKE RESULT: ${verdict}`);
process.exit(verdict === "PASS" ? 0 : verdict === "FAIL" ? 1 : 3);
