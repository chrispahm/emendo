// Global keyboard shortcuts: turning a key press in the settings into an
// accelerator the native side registers ("Control+Alt+KeyE", as the
// global-hotkey crate reads it), and showing one the way the OS writes it
// (⌃⌥E on macOS, Ctrl+Alt+Shift+E on Windows). Pure functions, tested with
// `npm test`.

const MODIFIER_CODES = new Set(["ControlLeft", "ControlRight", "AltLeft", "AltRight", "ShiftLeft", "ShiftRight", "MetaLeft", "MetaRight", "OSLeft", "OSRight", "CapsLock", "Fn"]);

// Keys other than letters, digits and F-keys that can carry a shortcut, with
// their label on a US keyboard (used when the pressed key does not say).
const NAMED_KEYS = {
  Space: "Space",
  Enter: "↩",
  ArrowUp: "↑",
  ArrowDown: "↓",
  ArrowLeft: "←",
  ArrowRight: "→",
  Home: "Home",
  End: "End",
  PageUp: "PageUp",
  PageDown: "PageDown",
  Minus: "-",
  Equal: "=",
  Comma: ",",
  Period: ".",
  Slash: "/",
  Semicolon: ";",
  Quote: "'",
  Backquote: "`",
  Backslash: "\\",
  BracketLeft: "[",
  BracketRight: "]",
};

const isFunctionKey = (code) => /^F([1-9]|1[0-9]|2[0-4])$/.test(code);

/** The label of a physical key code when the key press gives none. */
function codeLabel(code) {
  if (/^Key[A-Z]$/.test(code)) return code.slice(3);
  if (/^Digit[0-9]$/.test(code)) return code.slice(5);
  if (isFunctionKey(code)) return code;
  return NAMED_KEYS[code] ?? null;
}

/**
 * A key press while recording a shortcut. Returns
 * - `null` while only modifiers are down (keep listening),
 * - `{ error }` (translation key) for a combination that would get in the
 *   way of typing,
 * - `{ keys, key }` for a usable one: the accelerator and the main key's
 *   label as printed on the keyboard (from `event.key`, so a German
 *   keyboard's Z is "Z" although its code is KeyY).
 */
export function recordShortcut(event, os) {
  const { code } = event;
  if (MODIFIER_CODES.has(code)) return null;
  const fallback = codeLabel(code);
  if (!fallback) return { error: "shortcut.error.key" };
  const { ctrlKey: ctrl, altKey: alt, shiftKey: shift, metaKey: meta } = event;
  // F-keys type nothing, so they work alone; everything else needs a
  // modifier that does not just type another character.
  if (!isFunctionKey(code)) {
    if (os === "macos" && !ctrl && !meta) return { error: "shortcut.error.modifier.macos" };
    if (os !== "macos" && !ctrl && !alt && !meta) return { error: "shortcut.error.modifier.windows" };
    // AltGr arrives as Ctrl+Alt on Windows: €, @, { … would trigger it.
    if (os !== "macos" && ctrl && alt && !shift && !meta) return { error: "shortcut.error.altgr" };
  }
  const modifiers = [ctrl && "Control", alt && "Alt", shift && "Shift", meta && "Super"].filter(Boolean);
  // ⌥ (and Shift) change the character the key types: the code says more.
  const typed = event.key && [...event.key].length === 1 && !alt && /[\p{L}\p{N}\p{P}\p{S}]/u.test(event.key) ? event.key.toUpperCase() : null;
  const key = /^(Key|Digit)/.test(code) && typed ? typed : fallback;
  return { keys: [...modifiers, code].join("+"), key };
}

/** The modifiers held during a key press, as the shortcut shows them (while recording). */
export function heldModifiers(event, os, names) {
  return formatShortcut({ keys: [event.ctrlKey && "Control", event.altKey && "Alt", event.shiftKey && "Shift", event.metaKey && "Super"].filter(Boolean).join("+"), key: "" }, os, names);
}

/**
 * A shortcut as the OS writes it: "⌃⌥E" on macOS, "Strg+Alt+Umschalt+E"
 * on Windows (`names` gives the words: ctrl, alt, shift, win, space).
 * Empty for no shortcut.
 */
export function formatShortcut(shortcut, os, names = {}) {
  const tokens = (shortcut?.keys || "").split("+").filter(Boolean);
  if (!tokens.length) return "";
  const has = (name) => tokens.some((token) => token.toLowerCase() === name);
  const main = tokens.find((token) => !["control", "ctrl", "alt", "option", "shift", "super", "cmd", "command"].includes(token.toLowerCase()));
  let key = main ? shortcut.key || codeLabel(main) || main : "";
  if (main === "Space") key = names.space || "Space";
  if (os === "macos") {
    return [has("control") || has("ctrl") ? "⌃" : "", has("alt") || has("option") ? "⌥" : "", has("shift") ? "⇧" : "", has("super") || has("cmd") || has("command") ? "⌘" : "", key].join("");
  }
  return [
    (has("control") || has("ctrl")) && (names.ctrl || "Ctrl"),
    (has("alt") || has("option")) && (names.alt || "Alt"),
    has("shift") && (names.shift || "Shift"),
    (has("super") || has("cmd") || has("command")) && (names.win || "Win"),
    key,
  ].filter(Boolean).join("+");
}
