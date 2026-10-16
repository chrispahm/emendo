import { getLanguage } from "./i18n.js";
import { readableOn, textOnAccent } from "./settings-model.js";

export function escapeHtml(value) {
  return String(value)
    .replaceAll("&", "&amp;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;")
    .replaceAll('"', "&quot;")
    .replaceAll("'", "&#039;");
}

export function diagnosticError(error) {
  return String(error).replace(/\s+/g, " ").slice(0, 180);
}

export function timestamp() {
  return new Date().toLocaleTimeString(getLanguage(), { hour: "2-digit", minute: "2-digit", second: "2-digit" });
}

export const ICONS = {
  // Settings sidebar (16px, stroke).
  general: `<svg viewBox="0 0 16 16" aria-hidden="true"><circle cx="8" cy="8" r="2.2" fill="none" stroke="currentColor" stroke-width="1.3"/><path d="M8 1.5v2M8 12.5v2M1.5 8h2M12.5 8h2M3.4 3.4l1.4 1.4M11.2 11.2l1.4 1.4M3.4 12.6l1.4-1.4M11.2 4.8l1.4-1.4" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linecap="round"/></svg>`,
  model: `<svg viewBox="0 0 16 16" aria-hidden="true"><rect x="2" y="2.5" width="12" height="4.5" rx="1.5" fill="none" stroke="currentColor" stroke-width="1.3"/><rect x="2" y="9" width="12" height="4.5" rx="1.5" fill="none" stroke="currentColor" stroke-width="1.3"/><circle cx="4.8" cy="4.75" r=".8" fill="currentColor"/><circle cx="4.8" cy="11.25" r=".8" fill="currentColor"/></svg>`,
  text: `<svg viewBox="0 0 16 16" aria-hidden="true"><path d="M1.8 12.5L5 3.5l3.2 9M2.9 9.5h4.2M10 8.2c.4-.7 1.1-1 1.9-1 1.2 0 1.9.7 1.9 1.8v3.5M13.8 10.3c-2.6-.2-4 .3-4 1.3 0 .6.5 1 1.3 1 1.4 0 2.7-.9 2.7-2.3" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round"/></svg>`,
  tag: `<svg viewBox="0 0 16 16" aria-hidden="true"><path d="M2 2.8v4.4l6.5 6.5a1 1 0 0 0 1.4 0l3.8-3.8a1 1 0 0 0 0-1.4L7.2 2H2.8a.8.8 0 0 0-.8.8z" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linejoin="round"/><circle cx="5" cy="5" r="1" fill="currentColor"/></svg>`,
  wand: `<svg viewBox="0 0 16 16" aria-hidden="true"><path d="M2.5 13.5l7.8-7.8M9.2 4.6l1.2-1.2 2.2 2.2-1.2 1.2" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round"/><path d="M5 1.5v2M4 2.5h2M13 9.5v2M12 10.5h2" fill="none" stroke="currentColor" stroke-width="1.2" stroke-linecap="round"/></svg>`,
  apps: `<svg viewBox="0 0 16 16" aria-hidden="true"><rect x="2" y="2" width="5" height="5" rx="1.3" fill="none" stroke="currentColor" stroke-width="1.3"/><rect x="9" y="2" width="5" height="5" rx="1.3" fill="none" stroke="currentColor" stroke-width="1.3"/><rect x="2" y="9" width="5" height="5" rx="1.3" fill="none" stroke="currentColor" stroke-width="1.3"/><rect x="9" y="9" width="5" height="5" rx="1.3" fill="none" stroke="currentColor" stroke-width="1.3"/></svg>`,
  pulse: `<svg viewBox="0 0 16 16" aria-hidden="true"><path d="M1.5 8.5h3l1.8-4.5 3.2 8 1.8-3.5h3.2" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round"/></svg>`,
  chevron: `<svg viewBox="0 0 16 16" aria-hidden="true"><path d="M6 3.5L10.5 8 6 12.5" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/></svg>`,
  // Cards.
  arrow: `<svg viewBox="0 0 16 16" aria-hidden="true"><path d="M2.5 8h10M9 4.5L12.5 8 9 11.5" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"/></svg>`,
  sparkle: `<svg viewBox="0 0 16 16" aria-hidden="true"><path d="M6 1.5l1.2 3.3L10.5 6 7.2 7.2 6 10.5 4.8 7.2 1.5 6l3.3-1.2zM12 9l.7 1.8 1.8.7-1.8.7L12 14l-.7-1.8-1.8-.7 1.8-.7z" fill="currentColor"/></svg>`,
  copy: `<svg viewBox="0 0 16 16" aria-hidden="true"><rect x="5" y="5" width="8.5" height="8.5" rx="2" fill="none" stroke="currentColor" stroke-width="1.4"/><path d="M3 10.5H2.8A1.3 1.3 0 0 1 1.5 9.2V2.8A1.3 1.3 0 0 1 2.8 1.5h6.4a1.3 1.3 0 0 1 1.3 1.3V3" fill="none" stroke="currentColor" stroke-width="1.4"/></svg>`,
  check: `<svg viewBox="0 0 16 16" aria-hidden="true"><path d="M3 8.5l3 3 7-7" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/></svg>`,
  again: `<svg viewBox="0 0 16 16" aria-hidden="true"><path d="M13 6.5A5.2 5.2 0 0 0 3.6 4.4M3 9.5a5.2 5.2 0 0 0 9.4 2.1" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round"/><path d="M3.2 1.8v2.9h2.9M12.8 14.2v-2.9H9.9" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"/></svg>`,
  options: `<svg viewBox="0 0 16 16" aria-hidden="true"><circle cx="3.5" cy="8" r="1.3" fill="currentColor"/><circle cx="8" cy="8" r="1.3" fill="currentColor"/><circle cx="12.5" cy="8" r="1.3" fill="currentColor"/></svg>`,
  back: `<svg viewBox="0 0 16 16" aria-hidden="true"><path d="M13 8H3.5M7.5 3.5L3 8l4.5 4.5" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"/></svg>`,
  send: `<svg viewBox="0 0 16 16" aria-hidden="true"><path d="M8 13V3.5M3.5 8L8 3.5 12.5 8" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/></svg>`,
};

const HEX_COLOR = /^#[0-9a-f]{6}$/i;

/**
 * Applies what get_appearance / appearance-changed report: the system accent
 * colour (with a readable text colour on it), or the stylesheet's fallback,
 * and whether the window sits on a native material.
 */
export function applyAppearance({ accent, nativeMaterial } = {}) {
  const root = document.documentElement;
  if (typeof accent === "string" && HEX_COLOR.test(accent)) {
    root.style.setProperty("--accent", accent);
    root.style.setProperty("--text-on-accent", textOnAccent(accent));
    // The accent as text (links, "Add …"), readable on light and dark surfaces.
    root.style.setProperty("--accent-text-light", readableOn(accent, "#ffffff"));
    root.style.setProperty("--accent-text-dark", readableOn(accent, "#2a2a2c"));
  } else {
    for (const name of ["--accent", "--text-on-accent", "--accent-text-light", "--accent-text-dark"]) root.style.removeProperty(name);
  }
  root.dataset.material = nativeMaterial ? "native" : "opaque";
}
