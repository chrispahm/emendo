// Thin wrapper around the Tauri API. Outside Tauri (a plain browser tab on the
// Vite dev server) it switches to a mock so the UI can be iterated on visually:
//
//   http://127.0.0.1:1420/?window=overlay            card of the first underlined word
//   http://127.0.0.1:1420/?window=overlay&anchor=2    card of the third one
//   http://127.0.0.1:1420/?window=overlay&dir=up      card opening upwards
//   http://127.0.0.1:1420/?window=overlay&selection=1 rewrite card at a selection
//     (&tab=shorten opens another tab first, &checking=1 while the check runs)
//   http://127.0.0.1:1420/?window=main                settings window
//   http://127.0.0.1:1420/?window=main&lang=de        … in German
//   …&os=windows                                      Windows design tokens
//   …&accent=%23ffc600                                a system accent colour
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
const MOCK_MODES = [
  { id: "rephrase", name: "Rephrase", prompt: "Rephrase the text.", enabled: true },
  { id: "translate", name: "Translate", prompt: "Translate the text into {language}.", enabled: true },
  { id: "shorten", name: "Shorten", prompt: "Shorten the text.", enabled: true },
  { id: "friendly", name: "Friendly", prompt: "Make it friendlier.", enabled: true },
  { id: "formal", name: "Formal", prompt: "Make it more formal.", enabled: true },
];
const MOCK_REWRITES = {
  rephrase: "Ich habe es gestern erledigt, da ich Zeit hatte. Das Resultat war gut.",
  translate: "I did it yesterday because I had time. The result was good.",
  shorten: "Gestern erledigt, da ich Zeit hatte – mit gutem Ergebnis.",
  friendly: "Ich hab das gestern gemacht, weil ich gerade Zeit hatte – und das Ergebnis war richtig gut!",
  formal: "Ich habe dies gestern erledigt, da ich hierfür Zeit hatte. Das Ergebnis war zufriedenstellend.",
};
// Checks no longer return messages; the overlay fetches them on demand.
const SAMPLE_ISSUES = [
  { start: 28, end: 33, replacement: ", weil", category: "correctness" },
  { start: 38, end: 42, replacement: "Zeit", category: "correctness", source: "languagetool", spelling: true },
  { start: 50, end: 72, replacement: "Das Ergebnis ist gut.", category: "clarity" },
];

function mockOverlayPayload() {
  const issues = SAMPLE_ISSUES.map((issue) => ({ ...issue, key: `0:${issue.start}:${issue.end}`, segmentStart: 0, segmentText: SAMPLE_TEXT }));
  return {
    issues,
    categories: MOCK_CATEGORIES,
    checking: false,
    progress: null,
    canCheckDocument: false,
    error: null,
    failedCount: 0,
    hasText: true,
    fieldBounds: { x: 0, y: 0, width: 0, height: 0 },
    selection: { start: 0, end: SAMPLE_TEXT.length, text: SAMPLE_TEXT, coverage: params.get("checking") ? "checking" : "done" },
    rewrite: { modes: MOCK_MODES, defaultAction: params.get("tab") || "improve", translateLanguage: "" },
  };
}

const MOCK_SHORTCUT = params.get("os") === "windows" || /Windows/.test(navigator.userAgent) ? "Control+Alt+Shift+KeyE" : "Control+Alt+KeyE";
function mockBudget() {
  const reported = Number(params.get("window_tokens")) || null;
  const window = reported || 8192;
  const maxTokens = Math.min(4096, Math.max(256, Math.floor(window / 4)));
  return { chars: params.has("compose_chars") ? Number(params.get("compose_chars")) : (window - maxTokens - 600) * 3, maxTokens, reported, window, manual: params.has("compose_chars") };
}

const MOCK_COMPOSE_SHORTCUT = MOCK_SHORTCUT.replace("KeyE", "KeyW");
const mockShortcuts = [
  { action: "improve", shortcut: { keys: MOCK_SHORTCUT, key: "E" }, default: { keys: MOCK_SHORTCUT, key: "E" }, error: null },
  { action: "compose", shortcut: { keys: MOCK_COMPOSE_SHORTCUT, key: "W" }, default: { keys: MOCK_COMPOSE_SHORTCUT, key: "W" }, error: null },
];

// ?wrong=1 starts with marked suggestions (the settings list and its rule offer).
const MOCK_WRONG = params.get("wrong") === "1"
  ? [
      { sentence: "Hallo Vera,\nwir sehen uns morgen.", start: 12, end: 15, original: "wir", replacement: "Wir", reason: "already_correct", category: "correctness", source: "llm", rule: null, spelling: false, at: "2026-11-24T09:12:00Z" },
      ...["Das ist gut, und wir gehen.", "Er kam, und sie ging.", "Wir lachen, und ihr weint."].map((sentence, i) => ({ sentence, start: 0, end: 3, original: sentence.slice(0, 3), replacement: sentence.slice(0, 3), reason: null, category: "correctness", source: "lt", rule: "COMMA_RULE", spelling: false, at: `2026-11-2${i + 1}T10:00:00Z` })),
    ]
  : [];

const mockCommands = {
  get_config: () => ({ provider: params.get("provider") || "custom", base_url: "http://localhost:8000/v1/", model: "", api_key: "", debounce_ms: 450, temperature: 0.1, categories: MOCK_CATEGORIES, excluded_apps: [{ bundle_id: "com.apple.Terminal", name: "Terminal" }, { bundle_id: "com.microsoft.VSCode", name: "Visual Studio Code" }], languagetool_enabled: false, languagetool_url: "", dictionary: ["Thünen"], language: params.get("lang") || "", rewrite_modes: MOCK_MODES, default_action: "improve", translate_language: "", compose_context: null, start_at_login: true, telemetry_url: null, telemetry_errors: false, telemetry_extended: false, telemetry_asked: false, wrong_suggestions: MOCK_WRONG, disabled_rules: [], learn_from_wrong: null, text_languages: ["de", "en"] }),
  get_telemetry_info: () => ({ install_id: "3f2b9999-mock", url: params.get("consent") === "1" ? "https://key@host/glitchtip/1" : "" }),
  request_deletion: () => null,
  add_to_dictionary: () => null,
  mark_wrong: ({ entry }) => {
    console.info("[mock] mark_wrong", entry);
    return null;
  },
  unmark_wrong: (args) => {
    console.info("[mock] unmark_wrong", args);
    return null;
  },
  clear_wrong: () => {
    console.info("[mock] clear_wrong");
    return null;
  },
  set_rule_disabled: (args) => {
    console.info("[mock] set_rule_disabled", args);
    return null;
  },
  // ?lang=de shows the UI in German.
  get_language: () => ({ setting: params.get("lang") || "", resolved: params.get("lang") || "en", system: "en" }),
  set_language: ({ language }) => {
    mockListeners.get("language-changed")?.({ payload: language || "en" });
    return null;
  },
  save_config: ({ config }) => config,
  list_models: async ({ baseUrl }) => {
    await new Promise((resolve) => setTimeout(resolve, 300));
    if (baseUrl.includes("unreachable")) throw "Could not list the server's models: connection refused";
    return ["gemma3:12b", "llama3.1:8b", "qwen3:8b"];
  },
  get_accessibility_status: () => true,
  get_process_path: () => "(browser mock)",
  get_appearance: () => ({ accent: params.get("accent"), nativeMaterial: false }),
  check_text: () => ({ issues: SAMPLE_ISSUES }),
  check_languagetool: () => ({ issues: [] }),
  verify_findings: ({ findings }) => findings.map(() => ({ ok: false, replacement: "" })),
  languagetool_fingerprint: () => "",
  prompt_fingerprint: () => "",
  read_field_text: () => SAMPLE_TEXT,
  explain_issues: async ({ items }) => {
    await new Promise((resolve) => setTimeout(resolve, 600));
    return items.map((item) => `Mock explanation for “${item.original}”.`);
  },
  set_underlines: () => null,
  set_selection_handle: () => null,
  set_overlay_focus: () => null,
  copy_text: () => null,
  update_rewrite_settings: () => null,
  get_shortcuts: () => mockShortcuts,
  set_shortcut: ({ action, shortcut }) => {
    const info = mockShortcuts.find((item) => item.action === action);
    info.shortcut = shortcut || info.default;
    return mockShortcuts;
  },
  pause_shortcuts: () => null,
  cancel_check: () => null,
  // Streams the canned answer word by word, like the model would.
  rewrite_text: async ({ instruction, requestId }) => {
    const id = Object.keys(MOCK_REWRITES).find((key) => MOCK_MODES.find((mode) => mode.id === key && instruction.startsWith(mode.prompt.split("{")[0])));
    const answer = MOCK_REWRITES[id] || `${SAMPLE_TEXT.replace("Ergebniss", "Ergebnis")} (${instruction})`;
    await new Promise((resolve) => setTimeout(resolve, 500));
    const words = answer.split(/(?<= )/);
    for (let i = 1; i <= words.length; i++) {
      mockListeners.get("rewrite-partial")?.({ payload: { requestId, text: words.slice(0, i).join("") } });
      await new Promise((resolve) => setTimeout(resolve, 40));
    }
    return answer;
  },
  // ?window_tokens=32768 as if the server reported it; without, as if it reported none.
  get_compose_budget: () => mockBudget(),
  preview_compose_budget: async () => {
    await new Promise((resolve) => setTimeout(resolve, 300));
    return mockBudget();
  },
  // Streams a canned reply, like rewrite_text.
  compose_text: async ({ note, context, requestId }) => {
    const answer = `Danke für die Nachricht! Dienstag passt mir gut.\n\nKannst du mir vorab die Agenda schicken?\n\n(Notiz: ${note.trim()}; Kontext: ${context ? context.length : 0} Zeichen)`;
    await new Promise((resolve) => setTimeout(resolve, 800));
    const words = answer.split(/(?<= )/);
    for (let i = 1; i <= words.length; i++) {
      mockListeners.get("rewrite-partial")?.({ payload: { requestId, text: words.slice(0, i).join("") } });
      await new Promise((resolve) => setTimeout(resolve, 40));
    }
    return answer;
  },
  set_document_state: () => null,
  notify: () => null,
  report_event: () => null,
  apply_fix: () => null,
  apply_fixes: () => null,
  show_overlay: () => null,
  hide_overlay: () => null,
  refresh_field: () => null,
  open_accessibility_settings: () => null,
  open_project_page: () => null,
  app_version: () => ({ version: "0.2.8", commit: "mock", dev: true }),
  check_updates: () => ({ status: "dev" }),
  set_overlay_expanded: ({ expanded, cardHeight, cardWidth: width, anchor }) => {
    // Same geometry as anchored_frame() in lib.rs (gap 6), for the mock word.
    const style = getComputedStyle(document.documentElement);
    const css = (name) => parseFloat(style.getPropertyValue(name));
    const [pad, cardWidth] = [css("--pad"), width || css("--card-width")];
    const direction = params.get("dir") || "down";
    const height = Math.min(cardHeight, css("--card-max-height"));
    const mockWindow = document.querySelector("#mock-window");
    // Hidden, not removed from layout: like the native window, whose
    // content can still be measured while it is hidden.
    mockWindow.style.visibility = expanded && anchor ? "visible" : "hidden";
    if (!(expanded && anchor)) return "down";
    const frame = {
      left: anchor.x - pad,
      top: direction === "down" ? anchor.y + anchor.height + 6 - pad : anchor.y - 6 - height - pad,
      width: cardWidth + 2 * pad,
      height: height + 2 * pad,
    };
    Object.assign(mockWindow.style, Object.fromEntries(Object.entries(frame).map(([k, v]) => [k, `${v}px`])));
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

/**
 * Resolves once the native side has loaded the configuration and set the UI
 * language. A window can load before that (on Windows, while the other
 * windows are created) and would read the defaults and English otherwise.
 * It asks until then: an event sent from setup did not reach the webviews
 * on Windows.
 */
export async function whenReady() {
  if (!isTauri) return;
  while (!(await tauriInvoke("app_ready"))) await new Promise((resolve) => setTimeout(resolve, 50));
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
  // Open the card of the n-th suggestion (?anchor=<n>, default the first) as
  // if the cursor rested on its underline.
  const issue = SAMPLE_ISSUES[Number(params.get("anchor") || 0)];
  const field = desktop.querySelector(".mock-field").getBoundingClientRect();
  const y = params.get("dir") === "up" ? field.bottom - 30 : field.top + 14;
  if (params.get("selection")) {
    // As if the cursor rested on the handle of the selected sample text.
    mockListeners.get("underline-hover")?.({ payload: { key: "selection", rect: { x: field.left + 14, y: field.top + 12, width: 430, height: 42 } } });
    return;
  }
  mockListeners.get("underline-hover")?.({ payload: { key: `0:${issue.start}:${issue.end}`, rect: { x: field.left + 40, y, width: 50, height: 18 } } });
}
