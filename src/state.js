import { invoke } from "./bridge.js";
import { setLanguage } from "./i18n.js";

export const app = document.querySelector("#app");

export const state = {
  config: null,
  accessibility: false,
  latestField: null,
  overlay: null,
  overlayVisible: false,
  publishTimer: null,
  lastPublished: "",
  lastUnderlines: "",
  lastHandle: "",
  paused: false,
  documentState: "",
  // The language setting ("" = the system's) and what the system gives.
  language: { setting: "", system: "en" },
  // Translation key and parameters of each status, so a language switch
  // can show them anew.
  diagnostics: {
    field: ["status.field.waiting"],
    check: ["status.check.not_started"],
    overlay: ["status.overlay.hidden"],
    event: ["status.event.none"],
  },
  saveStatus: ["save.idle"],
};

export async function loadLanguage() {
  const { setting, resolved, system } = await invoke("get_language");
  state.language = { setting, system };
  setLanguage(resolved);
}
