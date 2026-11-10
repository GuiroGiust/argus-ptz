/** Minimal W3C WebDriver client built on the global fetch API. */

export class WebDriver {
  constructor(baseUrl) {
    this.baseUrl = String(baseUrl).replace(/\/+$/, "");
    this.sessionId = null;
  }

  async request(method, path, body) {
    const res = await fetch(this.baseUrl + path, {
      method,
      headers: body === undefined ? undefined : { "Content-Type": "application/json" },
      body: body === undefined ? undefined : JSON.stringify(body),
    });

    let json;
    try {
      json = await res.json();
    } catch {
      json = {};
    }

    const value = json && json.value ? json.value : {};
    if (!res.ok || value.error) {
      throw new Error(`${method} ${path}: ${value.error} ${value.message}`);
    }
    return json;
  }

  async newSession(capabilities) {
    const json = await this.request("POST", "/session", { capabilities });
    this.sessionId = json.value.sessionId;
    return json.value;
  }

  async execute(script, args = []) {
    const json = await this.request("POST", `/session/${this.sessionId}/execute/sync`, {
      script,
      args,
    });
    return json.value;
  }

  async executeAsync(script, args = []) {
    const json = await this.request("POST", `/session/${this.sessionId}/execute/async`, {
      script,
      args,
    });
    return json.value;
  }

  // ── element + input helpers (W3C) ──
  async find(using, value) {
    const json = await this.request("POST", `/session/${this.sessionId}/element`, { using, value });
    return Object.values(json.value)[0];
  }

  async findAll(using, value) {
    const json = await this.request("POST", `/session/${this.sessionId}/elements`, { using, value });
    return json.value.map((e) => Object.values(e)[0]);
  }

  async click(el) {
    await this.request("POST", `/session/${this.sessionId}/element/${el}/click`, {});
  }

  async clear(el) {
    await this.request("POST", `/session/${this.sessionId}/element/${el}/clear`, {});
  }

  async type(el, text) {
    await this.request("POST", `/session/${this.sessionId}/element/${el}/value`, { text: String(text) });
  }

  async actions(actions) {
    await this.request("POST", `/session/${this.sessionId}/actions`, { actions });
  }

  async releaseActions() {
    await this.request("DELETE", `/session/${this.sessionId}/actions`);
  }

  async deleteSession() {
    if (!this.sessionId) return;
    try {
      await this.request("DELETE", `/session/${this.sessionId}`);
    } catch {
      // ignore teardown errors
    }
    this.sessionId = null;
  }
}

export async function waitFor(fn, timeoutMs, intervalMs = 250, label = "condition") {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    const value = await fn();
    if (value) return value;
    await new Promise((resolve) => setTimeout(resolve, intervalMs));
  }
  throw new Error(`timeout: ${label}`);
}
