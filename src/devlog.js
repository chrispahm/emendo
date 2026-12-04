// Dev only: mirror the webviews' console to the Vite server, which appends it
// to src-tauri/target.nosync/dev-app/webview.log (see vite.config.js). Lets
// you (or an agent) follow what the overlay does without opening devtools.
if (import.meta.env.DEV) {
  const label = new URLSearchParams(location.search).get("window") || ("__TAURI_INTERNALS__" in window ? window.__TAURI_INTERNALS__.metadata?.currentWindow?.label : "browser");
  const send = (level, args) => {
    const message = args.map((arg) => (typeof arg === "string" ? arg : (() => { try { return JSON.stringify(arg); } catch { return String(arg); } })())).join(" ");
    fetch("/__dev/log", { method: "POST", body: JSON.stringify({ label, level, message }) }).catch(() => {});
  };
  for (const level of ["info", "warn", "error"]) {
    const original = console[level].bind(console);
    console[level] = (...args) => {
      original(...args);
      send(level, args);
    };
  }
  window.addEventListener("error", (event) => send("error", [event.message, `${event.filename}:${event.lineno}`]));
  window.addEventListener("unhandledrejection", (event) => send("error", ["unhandled rejection", String(event.reason)]));
  window.addEventListener("pointerdown", (event) => {
    const target = event.target.closest("button, [id], [class]");
    send("info", ["pointerdown", `${Math.round(event.clientX)},${Math.round(event.clientY)}`, target?.id || target?.className || target?.tagName]);
  }, true);
  // Element positions on demand: console.info is not enough when an agent
  // drives the app with synthetic clicks, so log the clickable layout.
  window.__devLayout = () => send("info", ["layout", [...document.querySelectorAll("button, [role=button]")].map((b) => {
    const r = b.getBoundingClientRect();
    return `${b.id || b.className}@${Math.round(r.x)},${Math.round(r.y)} ${Math.round(r.width)}x${Math.round(r.height)}`;
  })]);
  send("info", ["loaded", location.href]);
}
