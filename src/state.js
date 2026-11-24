import { invoke } from "./bridge.js";
import { setLanguage } from "./i18n.js";

export const app = document.querySelector("#app");

export const state = {
  config: null,
  // What get_telemetry_info reports: this install's ID and the URL reports go to.
  telemetry: null,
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
  // Translation key and parameters of the save status, or null for none.
  saveStatus: null,
  // Fingerprints the checker currently uses (see refreshFingerprint).
  fingerprints: { prompt: "", languagetool: "" },
};

export async function loadLanguage() {
  const { setting, resolved, system } = await invoke("get_language");
  state.language = { setting, system };
  setLanguage(resolved);
}
