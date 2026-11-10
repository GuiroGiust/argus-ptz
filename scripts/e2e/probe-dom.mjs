// Dev aid: launch the app and dump interactive elements (buttons/selects/inputs/labels). Usage: E2E_PROBE_NAV=Settings,Cameras node probe-dom.mjs
import { cfg } from "./config.mjs";
import { WebDriver, waitFor } from "./webdriver.mjs";
const wd = new WebDriver(cfg.driverUrl);
try {
  await wd.newSession({ alwaysMatch: { "tauri:options": { application: cfg.appBinary } } });
  await waitFor(() => wd.execute("const r=document.querySelector('#root');return !!r&&r.children.length>0;"), 60000, 250, "root");
  await new Promise((r) => setTimeout(r, 1500));
  const dump = () => wd.execute(`return [...document.querySelectorAll('button,select,input,svg[role],[aria-label],label,h1,h3')].map(e=>{
    const r=e.getBoundingClientRect(); return [e.tagName, e.getAttribute('aria-label')||'', e.getAttribute('title')||'', (e.innerText||e.value||'').slice(0,40).replace(/\\n/g,'|'), e.getAttribute('placeholder')||'', e.disabled?'disabled':'', Math.round(r.x)+','+Math.round(r.y)+' '+Math.round(r.width)+'x'+Math.round(r.height)].join(' ¦ ')});`);
  console.log("=== initial ===\n" + (await dump()).join("\n"));
  for (const nav of (process.env.E2E_PROBE_NAV || "Settings,Cameras").split(",")) {
    const ok = await wd.execute(`const b=[...document.querySelectorAll('button')].find(b=>b.innerText.trim()===arguments[0]); if(b){b.click();return true} return false;`, [nav]);
    await new Promise((r) => setTimeout(r, 1500));
    console.log(`=== nav ${nav} clicked=${ok} ===\n` + (await dump()).join("\n"));
  }
} catch (e) { console.log("probe error: " + e.message); } finally { await wd.deleteSession(); }
