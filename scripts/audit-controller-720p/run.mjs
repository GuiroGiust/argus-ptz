/**
 * Render controller settings and list controls that stay clipped.
 *
 *   npm install --prefix /tmp/audit-pw playwright@1.49.1
 *   node scripts/audit-controller-720p/run.mjs before
 *   node scripts/audit-controller-720p/run.mjs after
 *
 * Uses the system Chrome via Playwright's chrome channel.
 */
import { spawn } from "node:child_process";
import { mkdir, writeFile } from "node:fs/promises";
import { createRequire } from "node:module";
import path from "node:path";
import { fileURLToPath } from "node:url";

const require = createRequire("/tmp/audit-pw/package.json");
const { chromium } = require("playwright");

const here = path.dirname(fileURLToPath(import.meta.url));
const repo = path.resolve(here, "../..");
const phase = process.argv[2] === "after" ? "after" : "before";
const outRoot = path.join(repo, ".task", "CONTROLLER-720P", phase);

const ALL_SCREENS = [
  "remap-collapsed",
  "remap-open",
  "remap-load",
  "byte-map",
  "byte-map-popover",
  "wizard-idle-live",
  "wizard-idle",
  "wizard-axis",
  "wizard-axis-verify",
  "wizard-dpad",
  "wizard-dpad-verify",
  "wizard-button",
  "wizard-button-confirm",
  "wizard-review",
  "popover-low",
  "popover-corner",
];

const SCREENS = process.env.SCREENS
  ? ALL_SCREENS.filter((name) => process.env.SCREENS.split(",").includes(name))
  : ALL_SCREENS;

const ALL_VIEWPORTS = [
  { name: "1264x681", width: 1264, height: 681 },
  { name: "1280x720", width: 1280, height: 720 },
  { name: "1920x1080", width: 1920, height: 1080 },
];

const VIEWPORTS = process.env.VIEWPORTS
  ? ALL_VIEWPORTS.filter((viewport) => process.env.VIEWPORTS.split(",").includes(viewport.name))
  : ALL_VIEWPORTS;

function startVite() {
  const child = spawn(
    "npx",
    ["vite", "--config", "scripts/audit-controller-720p/vite.config.ts", "--host", "127.0.0.1", "--port", "1421"],
    { cwd: repo, stdio: ["ignore", "pipe", "pipe"] },
  );
  let log = "";
  child.stdout.on("data", (chunk) => {
    log += chunk.toString();
  });
  child.stderr.on("data", (chunk) => {
    log += chunk.toString();
  });
  const ready = new Promise((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error(`vite did not start\n${log}`)), 30000);
    const check = () => {
      if (log.includes("1421")) {
        clearTimeout(timer);
        resolve();
        return;
      }
      setTimeout(check, 100);
    };
    check();
  });
  return { child, ready };
}

async function clipReport(page) {
  return page.evaluate(() => {
    const tol = 2;
    function labelOf(el) {
      const text = (el.getAttribute("aria-label") || el.getAttribute("title") || el.textContent || "")
        .replace(/\s+/g, " ")
        .trim()
        .slice(0, 80);
      return `${el.tagName.toLowerCase()}${text ? ` "${text}"` : ""}`;
    }
    function fullyInView(el) {
      const r = el.getBoundingClientRect();
      if (r.width < 1 || r.height < 1) return true;
      const style = getComputedStyle(el);
      if (style.display === "none" || style.visibility === "hidden") return true;
      if (r.top < -tol || r.left < -tol || r.bottom > innerHeight + tol || r.right > innerWidth + tol) {
        return false;
      }
      let node = el.parentElement;
      while (node && node !== document.documentElement) {
        const cs = getComputedStyle(node);
        const clipsX = ["hidden", "clip", "auto", "scroll"].includes(cs.overflowX);
        const clipsY = ["hidden", "clip", "auto", "scroll"].includes(cs.overflowY);
        if (clipsX || clipsY) {
          const b = node.getBoundingClientRect();
          if (clipsX && (r.left < b.left - tol || r.right > b.right + tol)) return false;
          if (clipsY && (r.top < b.top - tol || r.bottom > b.bottom + tol)) return false;
        }
        node = node.parentElement;
      }
      return true;
    }

    const nodes = [...document.querySelectorAll("button, input, select, textarea, a, [data-handle]")];
    for (const td of document.querySelectorAll("td")) {
      const title = td.getAttribute("title") ?? "";
      if (title.startsWith("Byte ") || title.startsWith("Remove")) nodes.push(td);
    }
    const popover = document.querySelector(".fixed.z-\\[200\\]");
    if (popover) nodes.push(popover);

    const unreachable = [];
    for (const el of nodes) {
      if (fullyInView(el)) continue;
      const saved = [];
      for (const node of [document.scrollingElement, ...document.querySelectorAll("*")]) {
        if (node && (node.scrollTop || node.scrollLeft)) {
          saved.push({ node, top: node.scrollTop, left: node.scrollLeft });
        }
      }
      el.scrollIntoView({ block: "nearest", inline: "nearest" });
      const still = !fullyInView(el);
      for (const item of saved) {
        item.node.scrollTop = item.top;
        item.node.scrollLeft = item.left;
      }
      if (!still) continue;
      const r = el.getBoundingClientRect();
      unreachable.push({
        label: labelOf(el),
        top: Math.round(r.top),
        left: Math.round(r.left),
        bottom: Math.round(r.bottom),
        right: Math.round(r.right),
      });
    }
    return { viewport: { width: innerWidth, height: innerHeight }, unreachable };
  });
}

const vite = startVite();
await vite.ready;
const browser = await chromium.launch({
  channel: "chrome",
  headless: true,
  args: ["--no-sandbox", "--disable-dev-shm-usage"],
});

const report = [];
try {
  for (const viewport of VIEWPORTS) {
    const dir = path.join(outRoot, viewport.name);
    await mkdir(dir, { recursive: true });
    const context = await browser.newContext({
      viewport: { width: viewport.width, height: viewport.height },
      deviceScaleFactor: 1,
    });
    const page = await context.newPage();
    page.setDefaultTimeout(20000);
    for (const screen of SCREENS) {
      const errors = [];
      page.removeAllListeners("pageerror");
      page.on("pageerror", (err) => errors.push(String(err)));
      await page.goto(`http://127.0.0.1:1421/?screen=${screen}`, { waitUntil: "networkidle" });
      await page.waitForSelector("html[data-audit-ready='1']");
      await page.waitForTimeout(60);
      await page.screenshot({ path: path.join(dir, `${screen}.png`) });
      const clip = await clipReport(page);
      report.push({ screen, viewport: viewport.name, unreachable: clip.unreachable, errors });
      const flag = clip.unreachable.length ? `${clip.unreachable.length} unreachable` : "ok";
      console.log(`${viewport.name} ${screen}: ${flag}${errors.length ? ` ERROR ${errors[0]}` : ""}`);
    }
    await context.close();
  }
} finally {
  await browser.close();
  vite.child.kill("SIGTERM");
}

await writeFile(path.join(outRoot, "audit.json"), JSON.stringify(report, null, 2));
const bad = report.filter((row) => row.unreachable.length || row.errors.length);
console.log(`wrote ${outRoot} (${bad.length} screens with findings)`);
process.exit(bad.some((row) => row.errors.length) ? 1 : 0);
