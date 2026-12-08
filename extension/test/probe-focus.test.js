import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { runInNewContext } from "node:vm";

const probe = readFileSync(new URL("../src/probe.js", import.meta.url), "utf8");

function tab(firefox = false) {
  const events = new Map();
  const timers = new Map();
  const messages = [];
  let receive;
  let disconnect;
  let focused = true;
  let now = 0;
  let timerId = 0;
  let viewId = 0;
  const listen = (event, callback) => events.set(event, callback);
  const document = {
    hidden: false,
    hasFocus: () => focused,
    querySelector: () => null,
    querySelectorAll: () => [],
    createElement: () => ({ getContext: () => null }),
    addEventListener: listen,
  };
  const runtime = {
    sendMessage: async () => {},
    connect: () => ({
      onMessage: { addListener: (callback) => { receive = callback; } },
      onDisconnect: { addListener: (callback) => { disconnect = callback; } },
      postMessage: (message) => messages.push(message),
    }),
    onMessage: { addListener: () => {} },
  };
  runInNewContext(probe, {
    document,
    window: { addEventListener: listen, dispatchEvent: () => {} },
    Event,
    ...(firefox ? { browser: { runtime }, cloneInto: () => {} } : { chrome: { runtime } }),
    MutationObserver: class { disconnect() {} },
    console: { info: () => {} },
    performance: { now: () => now },
    crypto: { randomUUID: () => String(++viewId) },
    location: { pathname: "/document/d/demo/edit" },
    innerWidth: 100,
    innerHeight: 100,
    emendoDocsGeometry: {},
    emendoDocsDocument: {
      buildDocument: () => ({ text: "", runs: [] }),
      paragraphsFromLines: () => [],
    },
    emendoDocsApply: { selectionRange: () => null },
    setTimeout: (callback, delay) => {
      timers.set(++timerId, { callback, at: now + delay });
      return timerId;
    },
    clearTimeout: (id) => timers.delete(id),
    setInterval: () => {},
  });
  return {
    messages,
    disconnect: () => disconnect(),
    resend: (overlayFocusGrace) => receive({ type: "resend", overlayFocusGrace }),
    focus: (value) => {
      focused = value;
      events.get(value ? "focus" : "blur")();
    },
    hide: () => {
      document.hidden = true;
      events.get("visibilitychange")();
    },
    advance: (elapsed) => {
      now += elapsed;
      for (const [id, { callback, at }] of timers) {
        if (at <= now) {
          timers.delete(id);
          callback();
        }
      }
    },
  };
}

test("a host can keep the view across brief card activation", () => {
  const page = tab();
  page.resend(true);
  const view = page.messages.at(-1).view;
  page.focus(false);
  page.advance(100);
  page.focus(true);
  page.resend(true);
  assert.deepEqual(page.messages.map((message) => message.type), ["state", "state"]);
  assert.equal(page.messages.at(-1).view, view);

  page.focus(false);
  page.advance(250);
  assert.equal(page.messages.at(-1).type, "blur");
  page.focus(true);
  page.resend(true);
  assert.notEqual(page.messages.at(-1).view, view);
});

test("hiding a tab and blurring without host support still clear the view immediately", () => {
  const noGrace = tab();
  noGrace.resend(false);
  noGrace.focus(false);
  assert.equal(noGrace.messages.at(-1).type, "blur");

  const withGrace = tab();
  withGrace.resend(true);
  withGrace.focus(false);
  withGrace.hide();
  assert.equal(withGrace.messages.at(-1).type, "blur");
});

test("Firefox reconnects and publishes a fresh view when the event page closes its port", () => {
  const page = tab(true);
  page.resend(true);
  const view = page.messages.at(-1).view;
  page.disconnect();
  page.advance(1000);
  page.resend(false);
  assert.equal(page.messages.at(-1).type, "state");
  assert.notEqual(page.messages.at(-1).view, view);
});
