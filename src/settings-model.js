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

/**
 * Servers the settings know, with the base URL to start from. `cloud`
 * providers get the user's texts, so the settings say so; `modelRequired`
 * ones list many models, so none is picked automatically (as in Rust's
 * `Provider::dialect`). `custom` keeps whatever URL is entered.
 */
export const PROVIDERS = [
  { id: "custom", url: null },
  { id: "ollama", name: "Ollama", url: "http://localhost:11434/v1/", modelRequired: true },
  { id: "llamacpp", name: "llama.cpp", url: "http://localhost:8080/v1/" },
  { id: "lmstudio", name: "LM Studio", url: "http://localhost:1234/v1/", modelRequired: true },
  { id: "openai", name: "OpenAI", url: "https://api.openai.com/v1/", modelRequired: true, cloud: true },
  { id: "anthropic", name: "Anthropic", url: "https://api.anthropic.com/v1/", modelRequired: true, cloud: true },
  { id: "gemini", name: "Google Gemini", url: "https://generativelanguage.googleapis.com/v1beta/openai/", modelRequired: true, cloud: true },
  { id: "mistral", name: "Mistral", url: "https://api.mistral.ai/v1/", modelRequired: true, cloud: true },
  { id: "openrouter", name: "OpenRouter", url: "https://openrouter.ai/api/v1/", modelRequired: true, cloud: true },
];

/** The provider with `id`; unknown ids (and none) are a custom server. */
export function providerFor(id) {
  return PROVIDERS.find((provider) => provider.id === id) || PROVIDERS[0];
}

/** The base URL after switching to provider `id`: its own, or for a custom server the one entered. */
export function baseUrlFor(id, current) {
  return providerFor(id).url ?? current;
}

const RANGES = {
  debounce_ms: { min: 200, max: 2000, integer: true },
  temperature: { min: 0, max: 1, integer: false },
  compose_context: { min: 0, max: 5_000_000, integer: true, optional: true },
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
  if (range.optional && value.trim() === "") return null;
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

/**
 * The telemetry URL to save: while the field is untouched the saved value is
 * kept (null: the preset's value applies at every start); once the user has
 * edited it, the edited value is saved — even an empty one.
 */
export function telemetryUrlToSave(edited, value, saved = null) {
  return edited ? value.trim() : saved;
}

/** Whether cached results are stale: the prompts or the LanguageTool setup changed. */
export function needsCacheReset(before, after) {
  return before.prompt !== after.prompt || before.languagetool !== after.languagetool;
}

/** The typed dictionary lines plus words that arrived (from a card) while the user typed. */
export function mergeWords(lines, added) {
  return [...lines, ...added.filter((word) => !lines.includes(word))];
}

export function slugify(name) {
  return name.toLowerCase().replace(/ß/g, "ss").normalize("NFKD").replace(/[̀-ͯ]/g, "").replace(/[^a-z0-9]+/g, "-").replace(/^-+|-+$/g, "") || "category";
}

/**
 * The categories or rewrite modes to save, from the rows as the form shows
 * them ({ id, name, prompt, … }; new rows have id ""). The native side
 * refuses rows without a name or prompt, so:
 * - a new row is left out until it is complete; once it is, it gets an id
 *   derived from its name that no other row (complete or not) has;
 * - an existing row that is being emptied keeps its saved version and is
 *   listed in `incomplete`, so the form can say why; `assigned` lists
 *   [row index, id] for the new rows that got an id;
 * - with `requireEnabled`, switching the last one off keeps the saved
 *   switches (`noneEnabled`), as the native side needs one switched on.
 */
export function listForSave(rows, saved, { reserved = [], requireEnabled = false } = {}) {
  const taken = new Set([...reserved, ...rows.map((row) => row.id).filter(Boolean)]);
  const incomplete = [];
  const items = [];
  const assigned = [];
  for (const [index, row] of rows.entries()) {
    const complete = row.name.trim() !== "" && row.prompt.trim() !== "";
    if (complete) {
      let id = row.id;
      if (!id) {
        const base = slugify(row.name.trim());
        id = base;
        for (let n = 2; taken.has(id); n++) id = `${base}-${n}`;
        taken.add(id);
        assigned.push([index, id]);
      }
      items.push({ ...row, id, name: row.name.trim(), prompt: row.prompt.trim() });
      continue;
    }
    const previous = row.id && saved.find((item) => item.id === row.id);
    if (previous) {
      items.push(previous);
      incomplete.push(row.id);
    }
  }
  const noneEnabled = requireEnabled && items.length > 0 && !items.some((item) => item.enabled);
  if (noneEnabled) {
    for (const item of items) item.enabled = saved.find((other) => other.id === item.id)?.enabled ?? item.enabled;
  }
  return { items, incomplete, noneEnabled, assigned };
}

const mix = (hex, target, amount) => "#" + [1, 3, 5].map((i) => Math.round(parseInt(hex.slice(i, i + 2), 16) * (1 - amount) + target * amount).toString(16).padStart(2, "0")).join("");

function contrast(a, b) {
  const [light, dark] = [luminance(a), luminance(b)].sort((x, y) => y - x);
  return (light + 0.05) / (dark + 0.05);
}

/**
 * The accent as text on `background`: unchanged when it reaches 4.5:1,
 * else darkened (light background) or lightened (dark one) until it does.
 */
export function readableOn(accent, background) {
  const target = luminance(background) > 0.5 ? 0 : 255;
  for (let amount = 0; amount <= 1; amount += 0.05) {
    const color = mix(accent, target, amount);
    if (contrast(color, background) >= 4.5) return color;
  }
  return target ? "#ffffff" : "#000000";
}

/**
 * The version as the settings show it: "0.2.1 (8e947d9)", with "dev" for a
 * dev build; empty while it is unknown.
 *
 * @param {{ version: string, commit: string, dev: boolean } | null | undefined} info `app_version`
 * @returns {string}
 */
export function versionLabel(info) {
  if (!info?.version) return "";
  const details = [info.commit, info.dev ? "dev" : ""].filter(Boolean);
  return details.length ? `${info.version} (${details.join(", ")})` : info.version;
}

const UPDATE_STATUSES = new Set(["none", "updating", "dev", "failed"]);

/**
 * What "Nach Updates suchen" says about `check_updates`' answer: the
 * translation key and its parameters. An unknown answer counts as failed.
 *
 * @param {{ status: string, version?: string | null } | null | undefined} result
 * @returns {{ key: string, params: Record<string, string> }}
 */
export function updateMessage(result) {
  const status = UPDATE_STATUSES.has(result?.status) ? result.status : "failed";
  return { key: `general.update.${status}`, params: status === "updating" ? { version: result.version ?? "" } : {} };
}
