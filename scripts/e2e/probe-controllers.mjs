// Read-only probe: the isolated app's own controller list (list_controllers), with count and vendor-profile flags. Run via run.ps1 -Script probe-controllers.mjs -Attach.
import { cfg } from "./config.mjs";
import { WebDriver, waitFor } from "./webdriver.mjs";
const wd = new WebDriver(cfg.driverUrl);
const INVOKE = `const [cmd,args,done]=arguments;window.__TAURI_INTERNALS__.invoke(cmd,args).then(r=>done({ok:r}),e=>done({err:String(e)}));`;
const invoke = (cmd, args = {}) => wd.executeAsync(INVOKE, [cmd, args]);
let code = 1;
try {
  await wd.newSession(cfg.sessionCaps);
  await waitFor(() => wd.execute("const r=document.querySelector('#root');return !!r&&r.children.length>0;"), 60000, 250, "root");
  for (const waitMs of [2000, 5000]) {
    await new Promise((r) => setTimeout(r, waitMs));
    const r = await invoke("list_controllers");
    if (r.err) { console.log(`CONTROLLERS ERROR ${r.err}`); continue; }
    const rows = r.ok.map((c) => ({ name: c.display_name, id: c.id, type: c.controller_type, buttons: c.button_count, axes: c.available_axes.length, vendor: c.has_vendor_profile }));
    console.log(`CONTROLLERS after ${waitMs}ms count=${rows.length} ${JSON.stringify(rows)}`);
    code = 0;
  }
} catch (e) { console.log("probe error: " + e.message); } finally { await wd.deleteSession(); }
process.exit(code);
