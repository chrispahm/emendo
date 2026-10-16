import { mountOverlayMock, windowLabel } from "./bridge.js";
import { initMain } from "./monitor.js";
import { initOverlay, renderOverlay, renderUnderlines } from "./overlay.js";
import "./styles.css";
import "./devlog.js";

if (windowLabel === "overlay") {
  renderOverlay();
  void initOverlay().then(mountOverlayMock);
} else if (windowLabel === "underlines") {
  renderUnderlines();
} else {
  void initMain();
}
