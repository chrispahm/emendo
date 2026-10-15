// Thin wrapper around the Tauri API. Outside Tauri (a plain browser tab on the
// Vite dev server) it switches to a mock so the UI can be iterated on visually:
//
//   http://127.0.0.1:1420/?window=overlay            badge with sample issues
//   http://127.0.0.1:1420/?window=overlay&dir=up      card opening upwards
//   http://127.0.0.1:1420/?window=overlay&issues=0    "looks good" state
//   …&long  "check whole document" button, …&progress  document progress,
//   …&checking  spinner, …&error=Text  error line, …&anchor=2  card at a word
//   http://127.0.0.1:1420/?window=main                settings window
import { invoke as tauriInvoke } from "@tauri-apps/api/core";
import { emit as tauriEmit, emitTo as tauriEmitTo, listen as tauriListen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";

export const isTauri = "__TAURI_INTERNALS__" in window;
const params = new URLSearchParams(location.search);

export const windowLabel = isTauri ? getCurrentWindow().label : params.get("window") || "main";

const mockListeners = new Map();

const SAMPLE_TEXT = "Ich habe das gestern gemacht weil ich zeit hatte. Das Ergebniss war gut.";
const MOCK_CATEGORIES = [
  { id: "correctness", name: "Correctness", color: "#e5484d", prompt: "Objective errors.", enabled: true },
  { id: "clarity", name: "Clarity", color: "#3e7bfa", prompt: "Hard-to-read text.", enabled: true },
  { id: "style", name: "Style & tone", color: "#8e4ec6", prompt: "Tone and consistency.", enabled: true },
];
// Checks no longer return messages; the overlay fetches them on demand.
const SAMPLE_ISSUES = [
  { start: 28, end: 33, replacement: ", weil", category: "correctness" },
  { start: 38, end: 42, replacement: "Zeit", category: "correctness", source: "languagetool", spelling: true },
  { start: 50, end: 72, replacement: "Das Ergebnis ist gut.", category: "clarity" },
];

function mockOverlayPayload() {
  const count = Number(params.get("issues") ?? SAMPLE_ISSUES.length);
  const issues = SAMPLE_ISSUES.slice(0, count).map((issue) => ({ ...issue, key: `0:${issue.start}:${issue.end}`, segmentStart: 0, segmentText: SAMPLE_TEXT }));
  const longDocument = params.has("long");
  return {
    issues,
    categories: MOCK_CATEGORIES,
    checking: params.has("checking"),
    progress: params.has("progress") ? { done: 12, total: 268 } : null,
    canCheckDocument: longDocument,
    error: params.get("error"),
    failedCount: params.get("error") ? 1 : 0,
    hasText: true,
    fieldBounds: { x: 0, y: 0, width: 0, height: 0 },
  };
}

const mockCommands = {
  get_config: () => ({ base_url: "http://localhost:8000/v1/", model: "", api_key: "", debounce_ms: 450, temperature: 0.1, categories: MOCK_CATEGORIES, excluded_apps: [{ bundle_id: "com.apple.Terminal", name: "Terminal" }, { bundle_id: "com.microsoft.VSCode", name: "Visual Studio Code" }], languagetool_enabled: false, languagetool_url: "", dictionary: ["Thünen"] }),
  add_to_dictionary: () => null,
  save_config: ({ config }) => config,
  get_accessibility_status: () => true,
  get_process_path: () => "(browser mock)",
  check_text: () => ({ issues: SAMPLE_ISSUES }),
  check_languagetool: () => ({ issues: [] }),
  verify_spelling: ({ words }) => words.map(() => ({ ok: false, replacement: "" })),
  languagetool_fingerprint: () => "",
  read_field_text: () => SAMPLE_TEXT,
  explain_issues: async ({ items }) => {
    await new Promise((resolve) => setTimeout(resolve, 600));
    return items.map((item) => `Mock explanation for “${item.original}”.`);
  },
  set_underlines: () => null,
  set_tray_status: () => null,
  apply_fix: () => null,
  show_overlay: () => null,
  hide_overlay: () => null,
  refresh_field: () => null,
  open_accessibility_settings: () => null,
  set_overlay_expanded: ({ expanded, cardHeight }) => {
    // Same geometry as overlay_frame() in lib.rs, for the fixed mock field.
    const style = getComputedStyle(document.documentElement);
    const css = (name) => parseFloat(style.getPropertyValue(name));
    const [pad, badge, inset, cardWidth] = [css("--pad"), css("--badge"), css("--card-inset"), css("--card-width")];
    const field = document.querySelector(".mock-field").getBoundingClientRect();
    const badgeX = field.right - 6 - badge;
    const badgeY = field.bottom - 6 - badge;
    const direction = params.get("dir") || "down";
    const height = Math.min(cardHeight, css("--card-max-height"));
    const frame = expanded
      ? {
          left: badgeX + badge + inset + pad - (cardWidth + 2 * pad),
          top: direction === "down" ? badgeY - inset - pad : badgeY + badge + inset + pad - (height + 2 * pad),
          width: cardWidth + 2 * pad,
          height: height + 2 * pad,
        }
      : { left: badgeX - pad, top: badgeY - pad, width: badge + 2 * pad, height: badge + 2 * pad };
    Object.assign(document.querySelector("#mock-window").style, Object.fromEntries(Object.entries(frame).map(([k, v]) => [k, `${v}px`])));
    return direction;
  },
};

export async function invoke(command, args = {}) {
  if (isTauri) return tauriInvoke(command, args);
  console.info("[mock] invoke", command, args);
  const handler = mockCommands[command];
  if (!handler) throw new Error(`No mock for ${command}`);
  return handler(args);
}

export async function listen(event, handler) {
  if (isTauri) return tauriListen(event, handler);
  mockListeners.set(event, handler);
  return () => mockListeners.delete(event);
}

export async function emit(event, payload) {
  if (isTauri) return tauriEmit(event, payload);
  console.info("[mock] emit", event, payload);
}

export async function emitTo(target, event, payload) {
  if (isTauri) return tauriEmitTo(target, event, payload);
  console.info("[mock] emitTo", target, event, payload);
}

/** Wraps the overlay in a fake desktop and feeds it sample data. */
export function mountOverlayMock() {
  if (isTauri) return;
  document.body.classList.add("mock");
  const app = document.querySelector("#app");
  const desktop = document.createElement("div");
  desktop.className = "mock-desktop";
  desktop.innerHTML = `
    <div class="mock-field">${SAMPLE_TEXT}</div>
    <div id="mock-window" class="mock-window"></div>
  `;
  document.body.prepend(desktop);
  desktop.querySelector("#mock-window").append(app);
  mockCommands.set_overlay_expanded({ expanded: false, cardHeight: 0 });
  mockListeners.get("overlay-state")?.({ payload: mockOverlayPayload() });
  // ?anchor=<n>: open the card of the n-th suggestion as if its underline was hovered.
  if (params.has("anchor")) {
    const issue = SAMPLE_ISSUES[Number(params.get("anchor") || 0)];
    mockListeners.get("underline-hover")?.({ payload: { key: `0:${issue.start}:${issue.end}`, rect: { x: 0, y: 0, width: 50, height: 16 } } });
  }
}
