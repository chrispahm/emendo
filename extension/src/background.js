// The background script shows on the icon's badge how the text of the Google Docs
// document in a tab is read (src/probe.js), and passes a click on the icon to
// that tab, where it toggles the outlines of the text found.
const firefox = typeof globalThis.browser?.runtime.getBrowserInfo === "function";
const api = firefox ? browser : chrome;
const BADGE = {
  annotated: { text: "A", color: "#2e7d32", title: "modeAnnotated" },
  canvas: { text: "C", color: "#ef6c00", title: "modeCanvas" },
  none: { text: "–", color: "#9e9e9e", title: "modeNone" },
};

api.runtime.onMessage.addListener((message, sender) => {
  const badge = message?.type === "mode" && BADGE[message.mode];
  const tabId = sender.tab?.id;
  if (!badge || tabId === undefined) return;
  api.action.setBadgeText({ tabId, text: badge.text });
  api.action.setBadgeBackgroundColor({ tabId, color: badge.color });
  api.action.setTitle({
    tabId,
    title: `${api.i18n.getMessage("name")}\n${api.i18n.getMessage(badge.title)}\n${api.i18n.getMessage("clickForOutlines")}`,
  });
});

api.action.onClicked.addListener((tab) => {
  if (tab.id === undefined) return;
  // Fails in tabs without the probe (not a document): nothing to toggle there.
  api.tabs.sendMessage(tab.id, { type: "toggle-outlines" }).catch(() => {});
});

const tabs = new Map();
let native = null;
let overlayFocusGrace = false;
let nextRequest = 0;
let retryTimer;
let retryDelay = 1000;

function retryNative() {
  if (!tabs.size || retryTimer) return;
  retryTimer = setTimeout(() => {
    retryTimer = undefined;
    connectNative();
  }, retryDelay);
  retryDelay = Math.min(retryDelay * 2, 30_000);
}

function resend(tab) {
  try {
    tab.postMessage({ type: "resend", overlayFocusGrace });
  } catch {
    // A tab may have closed while the browser was delivering the request.
  }
}

function connectNative() {
  if (native || retryTimer || !tabs.size) return;
  let port;
  try {
    port = api.runtime.connectNative("org.emendo.docs");
  } catch {
    retryNative();
    return;
  }
  native = port;
  port.onMessage.addListener((message) => {
    if (native !== port) return;
    if (message?.type === "replace") {
      const entry = tabs.get(message.tab);
      if (entry?.doc === message.doc) {
        const request = ++nextRequest;
        const timer = setTimeout(() => entry.pending.delete(request), 4500);
        entry.pending.set(request, { id: message.id, native: port, timer });
        try {
          entry.port.postMessage({ ...message, request });
          return;
        } catch {
          takeRequest(entry, request);
        }
      }
      sendNative({ type: "replaced", id: message.id, tab: message.tab, ok: false, error: "changed" });
      return;
    }
    if (message?.type !== "resend") return;
    retryDelay = 1000;
    overlayFocusGrace = message.overlayFocusGrace === true;
    for (const { port: tab } of tabs.values()) {
      resend(tab);
    }
  });
  port.onDisconnect.addListener(() => {
    // A missing app is reported here too. The badge still works on its own.
    if (!firefox) void api.runtime.lastError;
    if (native !== port) return;
    native = null;
    overlayFocusGrace = false;
    for (const entry of tabs.values()) {
      for (const request of entry.pending.keys()) {
        takeRequest(entry, request);
        try {
          entry.port.postMessage({ type: "cancel-replace", request });
        } catch {
          // A closing tab cannot continue the edit.
        }
      }
    }
    retryNative();
  });
}

function sendNative(message) {
  try {
    native?.postMessage(message);
  } catch {
    // A disconnect can reach the tab before it reaches onDisconnect above.
  }
}

function takeRequest(entry, request) {
  const pending = entry.pending.get(request);
  if (pending) {
    clearTimeout(pending.timer);
    entry.pending.delete(request);
  }
  return pending;
}

function closeTab(entry, tab) {
  if (entry.doc) sendNative({ type: "blur", tab, doc: entry.doc });
  for (const request of entry.pending.keys()) {
    const pending = takeRequest(entry, request);
    if (pending.native === native) {
      sendNative({ type: "replaced", id: pending.id, tab, ok: false, error: "changed" });
    }
  }
}

// The native port keeps Firefox's event page alive. A content port alone can
// close on idle, then its reconnect wakes the page and opens a fresh native port.
api.runtime.onConnect.addListener((port) => {
  const tab = port.sender?.tab?.id;
  if (port.name !== "emendo-docs" || tab === undefined || port.sender.frameId !== 0) return;
  const previous = tabs.get(tab);
  if (previous) {
    closeTab(previous, tab);
    previous.port.disconnect();
  }
  const entry = { port, doc: null, pending: new Map() };
  tabs.set(tab, entry);
  connectNative();
  port.onMessage.addListener((message) => {
    if (tabs.get(tab) !== entry) return;
    if (message?.type === "state") entry.doc = message.doc;
    else if (message?.type === "blur" && entry.doc === message.doc) entry.doc = null;
    else if (message?.type === "replaced") {
      const { id, ok, error, request } = message;
      const pending = takeRequest(entry, request);
      if (pending?.native === native && pending.id === id) sendNative({ type: "replaced", id, tab, ok, error });
      return;
    }
    else return;
    sendNative({ ...message, tab });
  });
  // A tab can connect after the host's first resend, which set the option.
  if (overlayFocusGrace) resend(port);
  port.onDisconnect.addListener(() => {
    if (!firefox) void api.runtime.lastError;
    if (tabs.get(tab) !== entry) return;
    tabs.delete(tab);
    closeTab(entry, tab);
    if (tabs.size) return;
    clearTimeout(retryTimer);
    retryTimer = undefined;
    retryDelay = 1000;
    const port = native;
    native = null;
    overlayFocusGrace = false;
    port?.disconnect();
  });
});
