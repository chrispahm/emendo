// Pure logic of the settings and the appearance, kept free of the DOM so
// it can be tested with `npm test`.

/** The OS whose design tokens apply; `override` (from `?os=`) wins when valid. */
export function detectOs(userAgent, override) {
  if (override === "macos" || override === "windows") return override;
  return /Windows/.test(userAgent) ? "windows" : "macos";
}

const channel = (hex, offset) => {
  const value = parseInt(hex.slice(offset, offset + 2), 16) / 255;
  return value <= 0.04045 ? value / 12.92 : ((value + 0.055) / 1.055) ** 2.4;
};

/** WCAG relative luminance of a `#rrggbb` colour. */
function luminance(hex) {
  return 0.2126 * channel(hex, 1) + 0.7152 * channel(hex, 3) + 0.0722 * channel(hex, 5);
}

/**
 * Text colour on an accent-filled control: white, as the OS draws it, unless
 * the accent is too pale for white to reach 3:1 (yellow, light graphite).
 */
export function textOnAccent(hex) {
  const whiteContrast = 1.05 / (luminance(hex) + 0.05);
  return whiteContrast >= 3 ? "#ffffff" : "#000000";
}

const RANGES = {
  debounce_ms: { min: 200, max: 2000, integer: true },
  temperature: { min: 0, max: 1, integer: false },
};

/**
 * Checks one settings field before it is saved: `null` when the value is
 * fine, else the translation key (and parameters) of the error to show.
 */
export function validateField(name, value) {
  if (name === "base_url" || name === "languagetool_url") {
    if (name === "languagetool_url" && value.trim() === "") return null;
    try {
      const { protocol } = new URL(value.trim());
      return protocol === "http:" || protocol === "https:" ? null : { key: "validation.url" };
    } catch {
      return { key: "validation.url" };
    }
  }
  const range = RANGES[name];
  if (!range) return null;
  const number = value.trim() === "" ? NaN : Number(value);
  const valid = Number.isFinite(number) && number >= range.min && number <= range.max && (!range.integer || Number.isInteger(number));
  return valid ? null : { key: "validation.range", params: { min: range.min, max: range.max } };
}

/**
 * Serialises saves: one runs at a time, and a config pushed while one runs
 * replaces any that was still waiting. Every caller gets the result of the
 * save that carried its config or a later one.
 */
export function createSaveQueue(save) {
  let running = false;
  let waiting = null; // { config, callers: [{ resolve, reject }] }
  const run = async (config, callers) => {
    running = true;
    try {
      const result = await save(config);
      for (const caller of callers) caller.resolve(result);
    } catch (error) {
      for (const caller of callers) caller.reject(error);
    }
    running = false;
    if (waiting) {
      const next = waiting;
      waiting = null;
      void run(next.config, next.callers);
    }
  };
  return {
    push(config) {
      return new Promise((resolve, reject) => {
        if (!running) {
          void run(config, [{ resolve, reject }]);
        } else {
          waiting = { config, callers: [...(waiting?.callers || []), { resolve, reject }] };
        }
      });
    },
  };
}

/** Whether cached results are stale: the prompts or the LanguageTool setup changed. */
export function needsCacheReset(before, after) {
  return before.prompt !== after.prompt || before.languagetool !== after.languagetool;
}
