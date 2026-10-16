import { invoke, listen, mountOverlayMock, windowLabel } from "./bridge.js";
import { initMain } from "./monitor.js";
import { initOverlay, renderOverlay, renderUnderlines } from "./overlay.js";
import { detectOs } from "./settings-model.js";
import { applyAppearance } from "./ui.js";
import "./styles.css";
import "./devlog.js";

document.documentElement.dataset.os = detectOs(navigator.userAgent, new URLSearchParams(location.search).get("os"));
applyAppearance();
// Every window follows the system accent colour; an older native side
// without the command keeps the stylesheet's fallback.
invoke("get_appearance").then(applyAppearance, (error) => console.warn("[emendo] appearance unavailable", error));
void listen("appearance-changed", ({ payload }) => applyAppearance(payload));

if (windowLabel === "overlay") {
  renderOverlay();
  void initOverlay().then(mountOverlayMock);
} else if (windowLabel === "underlines") {
  renderUnderlines();
} else {
  void initMain();
}
