import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { runInNewContext } from "node:vm";

const pasteScript = readFileSync(new URL("../src/firefox-paste.js", import.meta.url), "utf8");

test("Firefox sends one plain-text paste from the focused Docs iframe's realm", () => {
  let listen;
  const pastes = [];
  let focused = true;
  const editable = { dispatchEvent: (event) => pastes.push(event) };
  // Gecko's constructor: the init's clipboardData is dropped, and the
  // non-standard dataType/data fill the event's own DataTransfer.
  class DataTransfer {
    types = [];
    setData(type, text) {
      this.types = [type];
      this.data = { type, text };
    }
  }
  let ignoreData = false;
  class ClipboardEvent {
    constructor(type, { dataType, data, clipboardData, ...options }) {
      Object.assign(this, { type, ...options, clipboardData: new DataTransfer() });
      if (dataType && !ignoreData) this.clipboardData.setData(dataType, data);
    }
  }
  const iframe = {
    matches: (selector) => selector === "iframe.docs-texteventtarget-iframe",
    contentDocument: { querySelector: () => editable },
    contentWindow: { DataTransfer, ClipboardEvent },
  };
  runInNewContext(pasteScript, { console: { info() {} }, document: {
    hasFocus: () => focused,
    addEventListener(type, handler, capture) {
      assert.equal(type, "emendo-docs-paste");
      assert.equal(capture, true);
      listen = handler;
    },
  } });

  listen({ target: {}, detail: "some text" });
  listen({ target: iframe, detail: { text: "some text" } });
  focused = false;
  listen({ target: iframe, detail: "some text" });
  assert.equal(pastes.length, 0);

  focused = true;
  listen({ target: iframe, detail: "new 😀 text\n" });
  assert.equal(pastes.length, 1);
  const [paste] = pastes;
  assert.ok(paste instanceof ClipboardEvent);
  assert.equal(paste.type, "paste");
  assert.equal(paste.bubbles, true);
  assert.equal(paste.cancelable, true);
  assert.ok(paste.clipboardData instanceof DataTransfer);
  assert.deepEqual(paste.clipboardData.data, { type: "text/plain", text: "new 😀 text\n" });

  // If the constructor fills nothing, the text goes into the event's own DataTransfer.
  ignoreData = true;
  listen({ target: iframe, detail: "other" });
  assert.equal(pastes.length, 2);
  assert.deepEqual(pastes[1].clipboardData.data, { type: "text/plain", text: "other" });
});
