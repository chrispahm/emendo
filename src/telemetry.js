// Error reporting from the webviews: everything leaves through Rust's
// `report_event` (the CSP allows no other way out); Rust validates what it
// gets and the consent filter and the rate limit apply there. A telemetry
// failure never reaches the user and never reports itself (that would
// recurse).
import { invoke, windowLabel } from "./bridge.js";
import { classOf, sanitizeError } from "./telemetry-core.js";

export { classOf, sanitizeError };

/// Reports one outcome event of an extended kind to Rust; the rejection is
/// swallowed, like every telemetry failure.
export function report(kind, data) {
  return invoke("report_event", { kind, data }).catch(() => {});
}

/// Reports one failure of a named site as a `webview-failure`: the site,
/// the class of the error (read locally, never sent) and the window.
export function reportFailure(kind, error) {
  return invoke("report_event", { kind: "webview-failure", data: { site: kind, class: classOf(error), window: windowLabel } }).catch(() => {});
}

/// Makes this window report its `error` and `unhandledrejection` events as
/// `webview-error`s: the window, the error's name and its frames — never
/// its message. Call it once per window.
export function installErrorReporting() {
  const send = (error) => void report("webview-error", { window: windowLabel, ...sanitizeError(error) });
  window.addEventListener("error", (event) => send(event.error));
  window.addEventListener("unhandledrejection", (event) => send(event.reason));
}
