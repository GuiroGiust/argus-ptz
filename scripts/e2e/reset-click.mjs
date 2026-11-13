// Preset-header Reset ("Clear recall offset") clicked the way a user does: one real WebDriver click.
// A DOM .click() fallback exists only behind E2E_RESET_DOM_FALLBACK=1. When it is used the step is logged
// FALLBACK (never PASS), a loud warning is printed, and the run verdict becomes FALLBACK (exit 4), so a
// covered Reset button can never pass silently.
export const RESET_SEL = 'button[title^="Clear recall offset"]';
export const resetFallbackOn = process.env.E2E_RESET_DOM_FALLBACK === "1";

/** Returns "real" | "fallback" | "failed". `findEl(js, args, label)` resolves a WebElement id. */
export async function clickReset(wd, findEl, log) {
  // Geometry after scrolling it into view, the way the driver will: what sits at the button's center.
  const g = await wd.execute(`const b=document.querySelector(arguments[0]); if(!b) return null;
    b.scrollIntoView({block:"center", inline:"center"}); const r=b.getBoundingClientRect(), t=document.elementFromPoint(r.left+r.width/2, r.top+r.height/2);
    return {r:[r.left,r.top,r.width,r.height].map(Math.round), vw:innerWidth, hit: t===b||b.contains(t) ? "self" : (t ? t.outerHTML.slice(0,90) : null)};`, [RESET_SEL]);
  const geo = g ? `rect=${g.r.join(",")} vw=${g.vw} centerHit=${g.hit}` : "Reset not found";
  try {
    await wd.click(await findEl(`return document.querySelector('${RESET_SEL}:not([disabled])');`, [], "Reset offset (enabled)"));
    log("reset_click", "PASS", `real click; ${geo}`);
    return "real";
  } catch (e) {
    if (!/intercepted|not interactable/i.test(e.message)) throw e;
    // msedgedriver names the covering element; WebKitWebDriver only says "intercepted" (centerHit names it).
    const by = /Other element would receive the click: /.test(e.message) ? e.message.replace(/^.*Other element would receive the click: /s, "").slice(0, 90)
      : `(driver: ${e.message.replace(/^.*\/click: /s, "").trim().slice(0, 60)})`;
    if (!resetFallbackOn) {
      log("reset_click", "FAIL", `real click failed: intercepted by ${by}; ${geo}; DOM fallback off (E2E_RESET_DOM_FALLBACK=1 only to continue past it)`);
      return "failed";
    }
    console.log(`!!! WARNING reset_click: real click intercepted by ${by}. E2E_RESET_DOM_FALLBACK=1, so a DOM .click() is used.`
      + " This is NOT a pass: a user cannot click Reset here.");
    await wd.execute(`document.querySelector(arguments[0]+':not([disabled])').click();`, [RESET_SEL]);
    log("reset_click", "FALLBACK", `DOM click after the real click was intercepted by ${by}; ${geo}`);
    return "fallback";
  }
}

/** FAIL > BLOCKED > FALLBACK > PASS; exit 1 / 3 / 4 / 0. */
export const verdictOf = (results) =>
  results.includes("FAIL") ? "FAIL" : results.includes("BLOCKED") ? "BLOCKED" : results.includes("FALLBACK") ? "FALLBACK" : "PASS";
export const exitOf = (v) => ({ PASS: 0, FAIL: 1, BLOCKED: 3, FALLBACK: 4 })[v];
