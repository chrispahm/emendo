import { invoke, listen, mountOverlayMock, windowLabel } from "./bridge.js";
import { initMain } from "./monitor.js";
import { initOverlay, renderOverlay, renderUnderlines } from "./overlay.js";
import { detectOs } from "./settings-model.js";
import { installErrorReporting } from "./telemetry.js";
import { applyAppearance } from "./ui.js";
import "./styles.css";
import "./devlog.js";

document.documentElement.dataset.os = detectOs(navigator.userAgent, new URLSearchParams(location.search).get("os"));
applyAppearance();
// Every window loads this file once: from now on its uncaught errors and
// unhandled rejections are reported to Rust (name and frames, never the
// message).
installErrorReporting();
// Every window follows the system accent colour; an older native side
// without the command keeps the stylesheet's fallback.
// The appearance differs per window (the settings may sit on a material
// the cards do not), so each window asks for its own.
const loadAppearance = () => invoke("get_appearance").then(applyAppearance, (error) => console.warn("[emendo] appearance unavailable", error));
void loadAppearance();
void listen("appearance-changed", loadAppearance);

if (windowLabel === "overlay") {
  renderOverlay();
  void initOverlay().then(mountOverlayMock);
} else if (windowLabel === "underlines") {
  renderUnderlines();
} else {
  void initMain();
}
