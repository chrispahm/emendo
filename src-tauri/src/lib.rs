use std::{fs, path::PathBuf, sync::Mutex};

use reqwest::Client;
use serde::{Deserialize, Serialize};
use tauri::{
    menu::{Menu, MenuItem, PredefinedMenuItem},
    tray::TrayIconBuilder,
    window::{Effect, EffectState, EffectsBuilder},
    AppHandle, Emitter, Manager, State, WindowEvent, Wry,
};

/// `eprintln!` with the local time in front, so the dev log shows when
/// things happened (e.g. how long before a hang a panic occurred), with the
/// same line kept in the rotating log file and the in-memory ring.
macro_rules! log {
    ($($arg:tt)*) => {{
        let line = format!("{} {}", $crate::timestamp(), format_args!($($arg)*));
        eprintln!("{line}");
        $crate::telemetry::logfile::write_line(&line)
    }};
}

pub mod docs_bridge;
mod i18n;
mod languages;
mod platform;
mod telemetry;
use i18n::{t, tf};
use platform::Rect;

/// Broken-down local time for seconds since the epoch.
fn local_tm(seconds: u64) -> Option<libc::tm> {
    let time = seconds as libc::time_t;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    #[cfg(windows)]
    let ok = unsafe { libc::localtime_s(&mut tm, &time) } == 0;
    #[cfg(not(windows))]
    let ok = !unsafe { libc::localtime_r(&time, &mut tm) }.is_null();
    ok.then_some(tm)
}

/// The window's native handle (`NSWindow` on macOS, `HWND` on Windows), the
/// one the `platform` functions take.
fn native_window<R: tauri::Runtime>(window: &tauri::WebviewWindow<R>) -> tauri::Result<*mut std::ffi::c_void> {
    #[cfg(target_os = "macos")]
    return window.ns_window();
    #[cfg(windows)]
    return window.hwnd().map(|hwnd| hwnd.0 as *mut std::ffi::c_void);
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        let _ = window;
        Err(tauri::Error::WindowNotFound)
    }
}

/// The seconds since the epoch, for the exit marker.
fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or_default()
}

/// Local time as `2026-10-13 09:29:01.123`.
fn timestamp() -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    let Some(tm) = local_tm(now.as_secs()) else {
        return format!("{}.{:03}", now.as_secs(), now.subsec_millis());
    };
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:03}",
        tm.tm_year + 1900,
        tm.tm_mon + 1,
        tm.tm_mday,
        tm.tm_hour,
        tm.tm_min,
        tm.tm_sec,
        now.subsec_millis()
    )
}

/// The local date and time for the model, e.g. `Wednesday, 11 November 2026, 09:15`.
fn now_for_model() -> Option<String> {
    let seconds = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok()?.as_secs();
    let tm = local_tm(seconds)?;
    const DAYS: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
    const MONTHS: [&str; 12] = [
        "January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December",
    ];
    Some(format!(
        "{}, {} {} {}, {:02}:{:02}",
        DAYS.get(tm.tm_wday as usize)?,
        tm.tm_mday,
        MONTHS.get(tm.tm_mon as usize)?,
        tm.tm_year + 1900,
        tm.tm_hour,
        tm.tm_min
    ))
}

/// `message` with today's date and the time in front. Without it models judge
/// tenses by their own idea of the present: in November 2026 a deadline "zum
/// 31. Dezember 2025 endete" was "corrected" to "endet", as if in the future.
fn dated(message: String, now: Option<&str>) -> String {
    match now {
        Some(now) => format!("Today is {now} (for dates and tenses; not part of the text).\n\n{message}"),
        None => message,
    }
}

/// Panics go to the log in one timestamped line (with a backtrace when
/// RUST_BACKTRACE is set) instead of the default untimed message. Only the
/// thread and the file:line of the panic are logged — never the payload,
/// which may carry text of any kind.
fn log_panics() {
    std::panic::set_hook(Box::new(|info| {
        let thread = std::thread::current();
        let name = thread.name().unwrap_or("unnamed");
        let location = info
            .location()
            .map(|location| format!("{}:{}", location.file(), location.line()))
            .unwrap_or_else(|| "unknown".into());
        log!("[emendo] panic thread={name} location={location}");
        let backtrace = std::backtrace::Backtrace::capture();
        if backtrace.status() == std::backtrace::BacktraceStatus::Captured {
            eprintln!("{backtrace}");
        }
    }));
}

/// Servers on this Mac until the settings or a preset name others: the
/// language model (OpenAI-compatible) and LanguageTool (the README's
/// docker command).
const DEFAULT_BASE_URL: &str = "http://localhost:8000/v1/";
const DEFAULT_LANGUAGETOOL_URL: &str = "http://localhost:8010";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    /// Which kind of server `base_url` points to; picks the request details
    /// it understands (see `Provider::dialect`).
    #[serde(default)]
    pub provider: Provider,
    pub base_url: String,
    pub model: String,
    #[serde(default)]
    pub api_key: String,
    #[serde(default = "default_debounce")]
    pub debounce_ms: u64,
    #[serde(default = "default_temperature")]
    pub temperature: f32,
    /// What the model checks for. Each category's `prompt` is sent to the
    /// model; its colour marks the suggestion in the UI.
    #[serde(default = "default_categories")]
    pub categories: Vec<Category>,
    /// Apps Emendo stays off in (their text is never read).
    #[serde(default = "default_excluded_apps")]
    pub excluded_apps: Vec<ExcludedApp>,
    /// Optional LanguageTool server (e.g. `http://host:8010`). It runs next to
    /// the model: its rule-based findings arrive within ~100 ms, the model's
    /// after a few seconds.
    #[serde(default)]
    pub languagetool_enabled: bool,
    #[serde(default)]
    pub languagetool_url: String,
    /// Words LanguageTool's spell checker does not know but the user does
    /// (names, terms): its spelling findings for them are not shown.
    #[serde(default)]
    pub dictionary: Vec<String>,
    /// UI language ("en", "de", …); empty follows the system's languages.
    #[serde(default)]
    pub language: String,
    /// The languages the user writes in (EU codes such as "de", "fr"):
    /// LanguageTool checks a text in one of them, and only findings in them
    /// are shown (see `languagetool_language`). The model checks any text.
    #[serde(default = "default_text_languages")]
    pub text_languages: Vec<String>,
    /// What the rewrite card at a selection offers next to *Improve*.
    #[serde(default = "default_rewrite_modes")]
    pub rewrite_modes: Vec<RewriteMode>,
    /// The tab the rewrite card opens with: "improve" or a mode id.
    #[serde(default = "default_action")]
    pub default_action: String,
    /// Most characters of the field's text *Compose* sends along; `None`
    /// follows the model's context window (see `compose_budget`), 0 sends none.
    #[serde(default)]
    pub compose_context: Option<u32>,
    /// Target language last chosen for modes with `{language}` (e.g.
    /// "en-US"); empty picks one from the selected text.
    #[serde(default)]
    pub translate_language: String,
    /// Start Emendo when the user logs in (on by default: it lives in the
    /// tray and is of no use when it is not running).
    #[serde(default = "default_true")]
    pub start_at_login: bool,
    /// Global keyboard shortcuts. Changed only through `set_shortcut`, which
    /// registers them first: `save_config` keeps the saved ones.
    #[serde(default)]
    pub shortcuts: Shortcuts,
    /// The GlitchTip DSN for opt-in telemetry; `None` sends nothing,
    /// whatever the switches say. `None` (never saved) means the preset's
    /// value applies; a saved value — even an empty one — wins.
    #[serde(default)]
    pub telemetry_url: Option<String>,
    /// Send error reports (error class, status, durations — no text).
    #[serde(default)]
    pub telemetry_errors: bool,
    /// Send the extended suggestion feedback (applied/ignored/edited) too;
    /// independent of the error reports.
    #[serde(default)]
    pub telemetry_extended: bool,
    /// The user has answered the one-time question, so it is not shown again.
    #[serde(default)]
    pub telemetry_asked: bool,
    /// Suggestions the user marked as wrong ("Ist falsch" on the card),
    /// oldest first. Personal, like the dictionary; changed only through
    /// `mark_wrong`, `unmark_wrong` and `clear_wrong` (the form does not
    /// send it).
    #[serde(default)]
    pub wrong_suggestions: Vec<WrongSuggestion>,
    /// LanguageTool rules the user turned off in the settings. Personal;
    /// changed only through `set_rule_disabled`.
    #[serde(default)]
    pub disabled_rules: Vec<String>,
    /// Show the model the recent `wrong_suggestions` as counter-examples.
    /// `None` (never set): the preset's value applies, else the build's
    /// default (see `effective_learn_from_wrong`). Not sent by the form.
    #[serde(default)]
    pub learn_from_wrong: Option<bool>,
}

/// A suggestion the user marked as wrong: the sentence it was made in, the
/// span (offsets in `sentence`) and what the user said about it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WrongSuggestion {
    pub sentence: String,
    pub start: usize,
    pub end: usize,
    pub original: String,
    pub replacement: String,
    /// One of `WRONG_REASONS`, or none.
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default)]
    pub category: Option<String>,
    /// "llm", "lt" or "rule" (a local rule, src/quotes.js).
    #[serde(default)]
    pub source: String,
    /// The LanguageTool rule.
    #[serde(default)]
    pub rule: Option<String>,
    #[serde(default)]
    pub spelling: bool,
    /// When it was marked (ISO time, from the card).
    #[serde(default)]
    pub at: String,
}

/// The reasons the card offers.
const WRONG_REASONS: [&str; 3] = ["already_correct", "makes_it_wrong", "style"];

/// At most this many marked suggestions are kept; the oldest go first.
const WRONG_LIMIT: usize = 200;

/// Whether counter-examples go with the checks: the saved value when there
/// is one, else the preset's — so a preset reaches existing installs once
/// the eval passes — else on in development builds only.
fn effective_learn_from_wrong(saved: &AppConfig, preset: Option<&AppConfig>) -> bool {
    saved
        .learn_from_wrong
        .or_else(|| preset.and_then(|preset| preset.learn_from_wrong))
        .unwrap_or(cfg!(debug_assertions))
}

/// The preset, parsed once.
fn preset_config() -> Option<&'static AppConfig> {
    static PRESET_CONFIG: std::sync::OnceLock<Option<AppConfig>> = std::sync::OnceLock::new();
    PRESET_CONFIG.get_or_init(|| parse_preset(PRESET)).as_ref()
}

/// Stores `entry` as the newest marked suggestion: the same case (sentence,
/// span, replacement) is replaced, an unknown reason dropped, and the list
/// kept to `WRONG_LIMIT`.
fn upsert_wrong(list: &mut Vec<WrongSuggestion>, mut entry: WrongSuggestion) {
    if entry.reason.as_deref().is_some_and(|reason| !WRONG_REASONS.contains(&reason)) {
        entry.reason = None;
    }
    list.retain(|other| !same_wrong_case(other, &entry.sentence, entry.start, entry.end, &entry.replacement));
    list.push(entry);
    if list.len() > WRONG_LIMIT {
        let excess = list.len() - WRONG_LIMIT;
        list.drain(..excess);
    }
}

fn same_wrong_case(entry: &WrongSuggestion, sentence: &str, start: usize, end: usize, replacement: &str) -> bool {
    entry.sentence == sentence && entry.start == start && entry.end == end && entry.replacement == replacement
}

/// The settings form does not send what is changed elsewhere: the shortcuts
/// (`set_shortcut`), the marked suggestions and the turned-off rules (their
/// own commands). Keeps the current ones, so a mark made on a card while
/// the settings were open is not lost on save.
fn keep_personal_lists(form: &mut AppConfig, current: &AppConfig) {
    form.shortcuts = current.shortcuts.clone();
    form.wrong_suggestions = current.wrong_suggestions.clone();
    form.disabled_rules = current.disabled_rules.clone();
    form.learn_from_wrong = current.learn_from_wrong;
}

/// The kind of server the language model runs on. All of them answer
/// OpenAI-style chat completions; they differ in the optional request fields
/// they accept. Unknown values (a newer version's) read as `Custom`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Provider {
    Ollama,
    Llamacpp,
    Lmstudio,
    Openai,
    Anthropic,
    Gemini,
    Mistral,
    Openrouter,
    /// vLLM, SGLang or any other OpenAI-compatible server. Last, as serde
    /// wants for the variant that takes unknown values.
    #[default]
    #[serde(other)]
    Custom,
}

/// What a provider's chat-completions endpoint understands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Dialect {
    /// Send `chat_template_kwargs.enable_thinking = false` (vLLM, SGLang and
    /// llama.cpp read it; OpenAI rejects unknown fields).
    thinking_kwargs: bool,
    /// Send the token limit as `max_completion_tokens` (OpenAI's reasoning
    /// models refuse `max_tokens`).
    max_completion_tokens: bool,
    /// Ask reasoning models to think little (`reasoning_effort`); models
    /// that do not reason reject it and are then asked without.
    low_reasoning: bool,
    /// The server lists many models: the first one is no sensible default.
    model_required: bool,
    /// Also authenticate with `x-api-key` (Anthropic's model list wants it).
    anthropic_headers: bool,
}

impl Provider {
    fn dialect(self) -> Dialect {
        let base = Dialect {
            thinking_kwargs: false,
            max_completion_tokens: false,
            low_reasoning: false,
            model_required: true,
            anthropic_headers: false,
        };
        match self {
            Provider::Custom | Provider::Llamacpp => Dialect { thinking_kwargs: true, model_required: false, ..base },
            Provider::Openai => Dialect { max_completion_tokens: true, low_reasoning: true, ..base },
            Provider::Anthropic => Dialect { anthropic_headers: true, ..base },
            Provider::Ollama | Provider::Lmstudio | Provider::Gemini | Provider::Mistral | Provider::Openrouter => base,
        }
    }
}

/// A global keyboard shortcut. `keys` is an accelerator as global-hotkey
/// reads it ("Control+Alt+KeyE", physical keys); empty turns it off. `key`
/// is how its main key is labelled on the user's keyboard ("Z" for KeyY on a
/// German one), for showing it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct ShortcutSetting {
    #[serde(default)]
    pub keys: String,
    #[serde(default)]
    pub key: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Shortcuts {
    /// Applies every suggestion in the selection (or the caret's paragraph),
    /// like the rewrite card's *Improve*, without opening it.
    #[serde(default = "default_improve_shortcut")]
    pub improve: ShortcutSetting,
    /// Opens the rewrite card at the selection on *Compose*: the selection
    /// is a note of what to write, the rest of the field its context.
    #[serde(default = "default_compose_shortcut")]
    pub compose: ShortcutSetting,
}

impl Default for Shortcuts {
    fn default() -> Self {
        Self { improve: default_improve_shortcut(), compose: default_compose_shortcut() }
    }
}

/// ⌃⌥E on macOS (⌥ alone types characters there: ⌥E is €). On Windows
/// Ctrl+Alt is AltGr (Ctrl+Alt+E is € on a German keyboard), hence the Shift.
fn default_improve_shortcut() -> ShortcutSetting {
    let keys = if cfg!(target_os = "macos") { "Control+Alt+KeyE" } else { "Control+Alt+Shift+KeyE" };
    ShortcutSetting { keys: keys.into(), key: "E".into() }
}

/// ⌃⌥W on macOS ("write"), Ctrl+Alt+Shift+W on Windows (see above).
fn default_compose_shortcut() -> ShortcutSetting {
    let keys = if cfg!(target_os = "macos") { "Control+Alt+KeyW" } else { "Control+Alt+Shift+KeyW" };
    ShortcutSetting { keys: keys.into(), key: "W".into() }
}

/// The shortcut actions, as `set_shortcut` and the `shortcut` event name them.
const SHORTCUT_ACTIONS: [&str; 2] = ["improve", "compose"];

impl Shortcuts {
    fn get(&self, action: &str) -> Option<&ShortcutSetting> {
        match action {
            "improve" => Some(&self.improve),
            "compose" => Some(&self.compose),
            _ => None,
        }
    }

    fn get_mut(&mut self, action: &str) -> Option<&mut ShortcutSetting> {
        match action {
            "improve" => Some(&mut self.improve),
            "compose" => Some(&mut self.compose),
            _ => None,
        }
    }
}

/// A way to rewrite the selected text, e.g. "shorten". `prompt` tells the
/// model what to do; `{language}` in it is replaced by the target language
/// the user picks in the card.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RewriteMode {
    pub id: String,
    pub name: String,
    pub prompt: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

/// The built-in tab that applies the existing suggestions (no model call).
const IMPROVE: &str = "improve";

fn default_action() -> String {
    IMPROVE.into()
}

/// The modes a new configuration starts with, in the UI language.
fn default_rewrite_modes() -> Vec<RewriteMode> {
    ["rephrase", "translate", "shorten", "friendly", "formal"]
        .into_iter()
        .map(|id| RewriteMode {
            id: id.into(),
            name: t(&format!("rewrite.{id}.name")),
            prompt: t(&format!("rewrite.{id}.prompt")),
            enabled: true,
        })
        .collect()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ExcludedApp {
    pub bundle_id: String,
    pub name: String,
}

/// Terminals, code editors and password managers: their text is code,
/// commands or secrets, not prose.
fn default_excluded_apps() -> Vec<ExcludedApp> {
    [
        ("com.apple.Terminal", "Terminal"),
        ("com.googlecode.iterm2", "iTerm"),
        ("com.microsoft.VSCode", "Visual Studio Code"),
        ("com.apple.dt.Xcode", "Xcode"),
        ("com.apple.keychainaccess", "Keychain Access"),
        ("com.apple.Passwords", "Passwords"),
        ("com.1password.1password", "1Password"),
    ]
    .into_iter()
    .map(|(bundle_id, name)| ExcludedApp {
        bundle_id: bundle_id.into(),
        name: name.into(),
    })
    .collect()
}

fn apply_excluded_apps(config: &AppConfig) {
    platform::set_excluded_apps(config.excluded_apps.iter().map(|app| app.bundle_id.clone()).collect());
}

/// Names the built-in rewrite modes and categories in `language` where the
/// user has not renamed them. A settings file keeps the names it was
/// created with — in English when that was before the UI had German, or by
/// an English system — and the rest of the UI follows the UI language.
/// Prompts stay: they are the model's, not the user's to read.
fn localize_names(config: &mut AppConfig, language: &str) {
    let modes = config.rewrite_modes.iter_mut().map(|mode| (format!("rewrite.{}.name", mode.id), &mut mode.name));
    let categories = config.categories.iter_mut().map(|category| (format!("category.{}.name", category.id), &mut category.name));
    for (key, name) in modes.chain(categories) {
        if i18n::is_translation(&key, name) {
            *name = i18n::t_in(language, &key);
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Category {
    /// Stable identifier the model answers with (lowercase, no spaces).
    pub id: String,
    pub name: String,
    /// CSS colour, e.g. "#e5484d".
    pub color: String,
    /// Instructions for the model: what belongs to this category.
    pub prompt: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

fn default_true() -> bool {
    true
}

/// The categories a new configuration starts with, named and described in
/// the UI language (they are the user's to edit from then on).
fn default_categories() -> Vec<Category> {
    let category = |id: &str, color: &str| Category {
        id: id.into(),
        name: t(&format!("category.{id}.name")),
        color: color.into(),
        prompt: t(&format!("category.{id}.prompt")),
        enabled: true,
    };
    vec![
        category("correctness", "#e5484d"),
        category("clarity", "#3e7bfa"),
        category("style", "#8e4ec6"),
    ]
}

/// The system prompt, built from the enabled categories.
fn system_prompt(categories: &[Category]) -> String {
    let mut prompt = String::from(
        "You are a precise writing assistant. Check the user's text and report problems in these categories:\n",
    );
    for category in categories.iter().filter(|c| c.enabled) {
        prompt.push_str(&format!("- \"{}\": {}\n", category.id, category.prompt.trim()));
    }
    prompt.push_str(
        "Only report problems that belong to one of these categories; leave everything else unchanged. \
The text may be in any language: judge it by the rules of its own language and write replacements in that language; never translate. \
Return compact single-line JSON only, with no markdown or explanation, in this exact shape: \
{\"issues\":[{\"original\":\"exact text from the input\",\"replacement\":\"corrected text\",\"category\":\"<category id>\"}]}. \
Rules: `original` must be copied character for character from the input and contain at least one complete word; \
include neighbouring words when needed to make it unique. `replacement` is the full corrected version of `original`. \
For a missing punctuation mark, include the word before it, e.g. original \"gemacht weil\", replacement \"gemacht, weil\". \
`category` must be one of the category ids above. Do not report offsets. \
Use an empty issues array when there are no problems. \
The message may first list problems a spell checker already reported; do not report those again. \
The message may also list suggestions the user marked as wrong earlier: do not make suggestions of the same kind. \
It may also give the document around the text, with the text to check marked ⟦like this⟧: use the document to judge \
the text (the form of address and names used there, lists and sentences that go on across lines), but report nothing outside the marks. \
Check only the text after \"Text:\"; where it does not fit its context (e.g. \"du\" where the context says \"Sie\"), that is a problem of the text. \
The message starts with today's date. Your knowledge ends earlier: judge whether a date is in the past or the future \
only against today's date, never against what you know, and do not report a tense that fits it (a deadline before today \
\"endete\", one after today \"endet\"). \
Letter conventions are not errors: in German, the text after a salutation ending in a comma (\"Hallo Vera,\") goes on in lower case, \
list items may start in lower case and end with a comma, and closings such as \"Viele Grüße\" take no punctuation. \
Do not assume a sentence break the text does not mark: a word needs a capital as a sentence start only at the start of the text \
or after a full stop, question mark or exclamation mark. A greeting or thanks run into the sentence without punctuation \
(\"moin alles klar bei dir?\") lacks a comma after it (\"moin, alles klar\"), not a capital on the next word.",
    );
    prompt
}

/// Maps the model's category to a configured, enabled one (models sometimes
/// answer with a near miss such as "grammar"); unknown ones fall back to the
/// first enabled category.
fn normalize_category(category: Option<&str>, categories: &[Category]) -> Option<String> {
    let enabled: Vec<&Category> = categories.iter().filter(|c| c.enabled).collect();
    let wanted = category.unwrap_or_default().trim().to_lowercase();
    enabled
        .iter()
        .find(|c| c.id == wanted || c.name.to_lowercase() == wanted)
        .or_else(|| enabled.first())
        .map(|c| c.id.clone())
}

fn default_text_languages() -> Vec<String> {
    languages::DEFAULT.iter().map(|code| code.to_string()).collect()
}

fn default_debounce() -> u64 {
    450
}
fn default_temperature() -> f32 {
    0.1
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            provider: Provider::Custom,
            base_url: DEFAULT_BASE_URL.to_string(),
            // Empty: use the first model the server lists (see resolve_model).
            model: String::new(),
            api_key: String::new(),
            debounce_ms: default_debounce(),
            temperature: default_temperature(),
            categories: default_categories(),
            excluded_apps: default_excluded_apps(),
            languagetool_enabled: true,
            languagetool_url: DEFAULT_LANGUAGETOOL_URL.to_string(),
            dictionary: Vec::new(),
            language: String::new(),
            text_languages: default_text_languages(),
            rewrite_modes: default_rewrite_modes(),
            default_action: default_action(),
            translate_language: String::new(),
            start_at_login: true,
            shortcuts: Shortcuts::default(),
            telemetry_url: None,
            telemetry_errors: false,
            telemetry_extended: false,
            telemetry_asked: false,
            wrong_suggestions: Vec::new(),
            disabled_rules: Vec::new(),
            learn_from_wrong: None,
            compose_context: None,
        }
    }
}

struct AppState {
    config: Mutex<AppConfig>,
    client: Client,
    overlay: Mutex<OverlayLayout>,
    underlines: Mutex<Underlines>,
    /// Running checks that can be cancelled, by request id.
    requests: Mutex<std::collections::HashMap<u64, futures_util::future::AbortHandle>>,
    /// Optional request fields a server rejected: (base URL, model, field).
    unsupported_params: Mutex<std::collections::HashSet<(String, String, &'static str)>>,
    /// Model found on the server when none is configured: (base URL, model).
    detected_model: Mutex<Option<(String, String)>>,
    /// Context windows the servers reported, by (base URL, model), with when
    /// they were asked (a local server may be restarted with another one).
    context_windows: Mutex<std::collections::HashMap<(String, String), (std::time::Instant, Option<u32>)>>,
    /// What the language model's and LanguageTool's servers last answered.
    health: Mutex<Health>,
    /// Why a shortcut could not be registered, by action (another app has it).
    shortcut_errors: Mutex<std::collections::HashMap<String, String>>,
}

/// What Emendo last heard from a server.
#[derive(Debug, Clone, PartialEq, Default)]
enum Reach {
    #[default]
    Unknown,
    Ok,
    /// No connection: refused, timed out, name not found…
    Unreachable(String),
    /// The server answered, with an error.
    Failed(String),
}

#[derive(Debug, Clone)]
struct ServerHealth {
    reach: Reach,
    /// When the server was last heard from (or tried).
    checked: std::time::Instant,
    /// A probe is running.
    probing: bool,
}

impl Default for ServerHealth {
    fn default() -> Self {
        Self {
            reach: Reach::Unknown,
            checked: std::time::Instant::now(),
            probing: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Server {
    Model,
    LanguageTool,
}

#[derive(Debug, Default)]
struct Health {
    model: ServerHealth,
    languagetool: ServerHealth,
}

impl Health {
    fn of(&mut self, server: Server) -> &mut ServerHealth {
        match server {
            Server::Model => &mut self.model,
            Server::LanguageTool => &mut self.languagetool,
        }
    }
}

/// Records the outcome of a request to `server`.
fn note_reach(state: &AppState, server: Server, reach: Reach) {
    if let Ok(mut health) = state.health.lock() {
        let entry = health.of(server);
        entry.reach = reach;
        entry.checked = std::time::Instant::now();
    }
}

/// What the overlay window is anchored to and how it is currently shown.
#[derive(Debug, Clone, Copy, Default)]
struct OverlayLayout {
    visible: bool,
    field: Rect,
    expanded: bool,
    card_height: f64,
    /// Current native window frame, used for hover hit-testing.
    window: Rect,
    /// The underlined word (or the selection) whose card is open; the card
    /// opens next to it.
    anchor: Option<Rect>,
    /// Width of the open card; 0 means the word card's `CARD_WIDTH`.
    card_width: f64,
}

/// A suggestion to underline: UTF-16 span in the focused field.
#[derive(Debug, Clone, Deserialize)]
struct UnderlineSpan {
    key: String,
    start: usize,
    end: usize,
    /// The text expected at `start..end`; marks are only drawn where it is.
    text: String,
    color: String,
}

/// The user's selection, which gets a handle that opens the rewrite card.
#[derive(Debug, Clone, Deserialize)]
struct SelectionSpan {
    start: usize,
    end: usize,
    /// The selected text; the handle is only drawn where it still is.
    text: String,
    /// The start of the paragraph the selection starts in, when that is
    /// before the selection: the handle goes left of the paragraph.
    #[serde(default)]
    lead: Option<SelectionLead>,
}

/// The first characters of a paragraph, located like a span.
#[derive(Debug, Clone, Deserialize)]
struct SelectionLead {
    start: usize,
    text: String,
}

/// Key of the selection handle among the hover targets.
const SELECTION_KEY: &str = "selection";

/// One underline (one line of a span), or the selection handle, relative to
/// the underline window.
#[derive(Debug, Clone, PartialEq, Serialize)]
struct UnderlineMark {
    key: String,
    color: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    handle: bool,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

#[derive(Debug, Default)]
struct Underlines {
    spans: Vec<UnderlineSpan>,
    /// The app whose field the spans belong to: right after a switch they
    /// must not be laid out over another app's text.
    spans_pid: Option<i32>,
    /// Span of one drawn mark, watched to notice scrolling quickly.
    probe: Option<(usize, usize)>,
    /// Screen rectangles of the current marks, for hover hit-testing.
    hits: Vec<(String, Rect)>,
    selection: Option<SelectionSpan>,
    /// Screen rectangles of the drawn selection handle and of the selection.
    handle: Option<(Rect, Rect)>,
    window: Option<Rect>,
    sent: Vec<UnderlineMark>,
    /// Layouts in a row that found no rectangle for any span while marks
    /// were drawn (`keep_marks_without_rects`).
    empty_layouts: u32,
    /// The `generation` the marks in `sent` were laid out for.
    sent_generation: u64,
    /// Counts changes of `spans`, `selection` and clearing: a layout made for
    /// an older state is dropped (laying out can take seconds in a slow app,
    /// and a late one drew the marks without the selection handle).
    generation: u64,
}

/// Held while marks are recorded as sent and sent, so the window gets them
/// in the order they were recorded. Never taken around window calls that
/// wait for the main thread.
static SENDING_MARKS: Mutex<()> = Mutex::new(());

/// Room around the field so underlines below the last line stay visible.
const UNDERLINE_MARGIN: f64 = 4.0;
/// The selection handle: a pill left of the paragraph the selection starts
/// in, spanning the selection's lines on screen and overlapping the text a
/// little (as Grammarly's does). Room for it is kept left of the field.
const HANDLE_WIDTH: f64 = 14.0;
const HANDLE_OVERLAP: f64 = 4.0;
const HANDLE_MIN_HEIGHT: f64 = 22.0;

/// The handle for a selection whose lines are `lines` (screen rectangles,
/// clipped to what is visible): from the top of the first to the bottom of
/// the last, at `left` (the paragraph's left edge) or the left edge of the
/// line that starts furthest left, whichever is further left.
fn handle_rect(lines: &[Rect], left: Option<f64>) -> Option<Rect> {
    let span = lines.iter().copied().reduce(|a, b| a.union(&b))?;
    let height = span.height.max(HANDLE_MIN_HEIGHT);
    let x = left.map_or(span.x, |left| left.min(span.x));
    Some(Rect {
        x: x - HANDLE_WIDTH + HANDLE_OVERLAP,
        y: span.y + (span.height - height) / 2.0,
        width: HANDLE_WIDTH,
        height,
    })
}

// Overlay geometry in logical points. Keep in sync with the CSS variables in
// src/styles.css (--pad, --card-width, --card-max-height).
/// Transparent margin around the card so a CSS shadow is not clipped; none
/// on the native material, where the window is the card and casts its own.
const WINDOW_PAD: f64 = if NATIVE_MATERIAL { 0.0 } else { 10.0 };
const CARD_WIDTH: f64 = 320.0;
const CARD_MAX_HEIGHT: f64 = 440.0;
const SCREEN_MARGIN: f64 = 4.0;

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
enum Direction {
    Down,
    Up,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
struct OverlayFrame {
    window: Rect,
    direction: Direction,
}

fn clamp(value: f64, min: f64, max: f64) -> f64 {
    value.min(max).max(min)
}

/// Window frame for the overlay: only the card of an underlined word is ever
/// shown, so without an open card there is no window at all (and nothing that
/// could block clicks on the app underneath).
fn overlay_frame(layout: &OverlayLayout, screen: &Rect) -> Option<OverlayFrame> {
    let anchor = layout.anchor.filter(|_| layout.expanded)?;
    let card_height = clamp(layout.card_height, 0.0, CARD_MAX_HEIGHT).min(screen.height - 2.0 * SCREEN_MARGIN);
    let card_width = if layout.card_width > 0.0 { layout.card_width } else { CARD_WIDTH };
    let card_width = card_width.min(screen.width - 2.0 * SCREEN_MARGIN);
    Some(anchored_frame(&anchor, card_width, card_height, screen))
}

/// Gap between an underlined word and its card.
const ANCHOR_GAP: f64 = 6.0;

/// Card for one underlined word (or the selection): left-aligned with it,
/// below it, or above when there is no room below.
fn anchored_frame(anchor: &Rect, card_width: f64, card_height: f64, screen: &Rect) -> OverlayFrame {
    let width = card_width + 2.0 * WINDOW_PAD;
    let height = card_height + 2.0 * WINDOW_PAD;
    let x = clamp(
        anchor.x - WINDOW_PAD,
        screen.x + SCREEN_MARGIN - WINDOW_PAD,
        screen.right() - SCREEN_MARGIN + WINDOW_PAD - width,
    );
    let below = anchor.bottom() + ANCHOR_GAP;
    let (card_top, direction) = if below + card_height <= screen.bottom() - SCREEN_MARGIN {
        (below, Direction::Down)
    } else {
        ((anchor.y - ANCHOR_GAP - card_height).max(screen.y + SCREEN_MARGIN), Direction::Up)
    };
    OverlayFrame {
        window: Rect {
            x,
            y: card_top - WINDOW_PAD,
            width,
            height,
        },
        direction,
    }
}

/// `frame` as the window calls take it: in physical pixels where the platform
/// says how many there are per unit (`platform::pixels_per_unit`).
fn native_frame(frame: &Rect, pixels: Option<f64>) -> (tauri::Position, tauri::Size) {
    let Some(pixels) = pixels else {
        return (
            tauri::LogicalPosition::new(frame.x, frame.y).into(),
            tauri::LogicalSize::new(frame.width, frame.height).into(),
        );
    };
    let scaled = |value: f64| (value * pixels).round();
    (
        tauri::PhysicalPosition::new(scaled(frame.x) as i32, scaled(frame.y) as i32).into(),
        tauri::PhysicalSize::new(scaled(frame.width) as u32, scaled(frame.height) as u32).into(),
    )
}

/// Moves `window` to `frame`.
fn place_window(window: &tauri::WebviewWindow, frame: &Rect) -> tauri::Result<()> {
    let pixels = platform::pixels_per_unit();
    let (position, size) = native_frame(frame, pixels);
    if pixels.is_some() {
        // To its monitor first: Windows resizes a window that comes to a
        // monitor with another scaling, which would undo the size.
        window.set_position(position)?;
    }
    window.set_size(size)?;
    window.set_position(position)
}

/// Moves `window` to `frame` and shows it.
fn show_window_at(window: &tauri::WebviewWindow, frame: &Rect) -> tauri::Result<()> {
    place_window(window, frame)?;
    // A hidden window may hear of its monitor's scaling only when it is
    // shown, and is resized then.
    let rescaled = platform::pixels_per_unit().is_some_and(|pixels| window.scale_factor().is_ok_and(|scale| scale != pixels));
    window.show()?;
    if rescaled {
        place_window(window, frame)?;
    }
    Ok(())
}

/// Shows the card where `layout` says, or hides the overlay window when no
/// card is open.
fn apply_overlay_layout(app: &AppHandle, layout: &mut OverlayLayout) -> Result<Direction, String> {
    let window = app
        .get_webview_window("overlay")
        .ok_or("Overlay window not found")?;
    let frame = layout
        .visible
        .then(|| overlay_frame(layout, &platform::display_bounds(&layout.field)))
        .flatten();
    let Some(frame) = frame else {
        layout.window = Rect::default();
        set_overlay_keyable(app, false);
        window.hide().map_err(|e| e.to_string())?;
        return Ok(Direction::Down);
    };
    layout.window = frame.window;
    show_window_at(&window, &frame.window).map_err(|e| e.to_string())?;
    Ok(frame.direction)
}

/// Tells the overlay whether the cursor is over its visible content (the
/// card). Polled because the inactive overlay webview gets no hover events.
fn contains(rect: &Rect, x: f64, y: f64, inset: f64) -> bool {
    x >= rect.x + inset && x <= rect.right() - inset && y >= rect.y + inset && y <= rect.bottom() - inset
}

#[derive(Debug, Clone, PartialEq, Serialize)]
struct UnderlineHover {
    key: String,
    rect: Rect,
    /// The rewrite card's tab to open on (the compose shortcut), if not the default.
    #[serde(skip_serializing_if = "Option::is_none")]
    tab: Option<String>,
}

/// How long the cursor rests on an underline before its card opens.
const HOVER_DWELL: std::time::Duration = std::time::Duration::from_millis(250);

fn start_hover_tracker(app: AppHandle) {
    std::thread::spawn(move || {
        let mut inside = false;
        let mut hovered: Option<UnderlineHover> = None;
        let mut hovered_since = std::time::Instant::now();
        // The hovered word the overlay was told about.
        let mut reported: Option<UnderlineHover> = None;
        loop {
            std::thread::sleep(std::time::Duration::from_millis(40));
            let state = app.state::<AppState>();
            let (window, anchor) = {
                let Ok(layout) = state.overlay.lock() else { continue };
                (
                    (layout.visible && layout.expanded).then_some(layout.window),
                    layout.anchor,
                )
            };
            let (hits, handle) = state
                .underlines
                .lock()
                .map(|underlines| (underlines.hits.clone(), underlines.handle))
                .unwrap_or_default();
            let cursor = platform::cursor_position();
            let over_card = matches!((window, cursor), (Some(w), Some((x, y))) if contains(&w, x, y, WINDOW_PAD));
            // An anchored card stays open while the cursor is on its word,
            // or on the selection handle that opened it (left of its anchor).
            let over_anchor = matches!((anchor, cursor), (Some(a), Some((x, y))) if contains(&a, x, y, -3.0));
            let over_handle = matches!((handle, cursor), (Some((h, _)), Some((x, y))) if contains(&h, x, y, -3.0));
            let now_inside = over_card || over_anchor || (anchor.is_some() && over_handle);
            if now_inside != inside {
                inside = now_inside;
                let _ = app.emit_to("overlay", "overlay-pointer", inside);
            }
            // Underlines are hit-tested a little generously: they are thin.
            let now_hovered = match (over_card, cursor) {
                // The selection handle opens the rewrite card, anchored to
                // the whole selection.
                (false, Some((x, y))) if handle.is_some_and(|(rect, _)| contains(&rect, x, y, -3.0)) => {
                    handle.map(|(_, selection)| UnderlineHover {
                        key: SELECTION_KEY.into(),
                        rect: selection,
                        tab: None,
                    })
                }
                // Overlapping suggestions (a word inside a rewritten sentence):
                // the smallest mark under the cursor is the most specific.
                (false, Some((x, y))) => hits
                    .iter()
                    .filter(|(_, rect)| contains(rect, x, y, -2.0))
                    .min_by(|(_, a), (_, b)| (a.width * a.height).total_cmp(&(b.width * b.height)))
                    .map(|(key, _)| UnderlineHover {
                        key: key.clone(),
                        // Anchor the card to all lines of the suggestion, so it
                        // never covers the rest of a multi-line span.
                        rect: hits
                            .iter()
                            .filter(|(other, _)| other == key)
                            .map(|(_, rect)| *rect)
                            .reduce(|a, b| a.union(&b))
                            .unwrap_or_default(),
                        tab: None,
                    }),
                _ => None,
            };
            if now_hovered != hovered {
                hovered = now_hovered;
                hovered_since = std::time::Instant::now();
                let _ = app.emit_to("underlines", "underline-highlight", hovered.as_ref().map(|h| &h.key));
                if hovered.is_none() && reported.take().is_some() {
                    let _ = app.emit_to("overlay", "underline-hover", None::<UnderlineHover>);
                }
            }
            // A click on the selection handle opens its card at once.
            let clicked = platform::take_handle_click() && hovered.as_ref().is_some_and(|h| h.key == SELECTION_KEY);
            // The card opens once the cursor rests on the word. Timed here,
            // not in the overlay: its window is hidden until the card opens,
            // and WebKit throttles timers in hidden pages.
            if hovered.is_some() && hovered != reported && (clicked || hovered_since.elapsed() >= HOVER_DWELL) {
                reported = hovered.clone();
                let _ = app.emit_to("overlay", "underline-hover", &reported);
            }
        }
    });
}

/// Whether the app of the underlined field is in front (Emendo itself counts,
/// a click on the card may activate it).
fn field_app_in_front() -> bool {
    let front = platform::frontmost_pid();
    platform::target_pid().is_some_and(|pid| front == Some(pid) || front == Some(std::process::id() as i32))
}

/// Removes the marks and hides the underline window.
fn clear_underlines(app: &AppHandle) {
    let state = app.state::<AppState>();
    let window = app.get_webview_window("underlines");
    let was_shown = {
        let _sending = SENDING_MARKS.lock();
        let was_shown = state.underlines.lock().is_ok_and(|mut underlines| {
            underlines.generation += 1;
            underlines.hits.clear();
            underlines.handle = None;
            platform::set_click_target(None);
            underlines.sent.clear();
            underlines.window.take().is_some()
        });
        if let (true, Some(window)) = (was_shown, &window) {
            // Clear the drawing too: the window is reused for the next field,
            // and stale marks would reappear there at the old offsets.
            let _ = window.emit("underline-marks", Vec::<UnderlineMark>::new());
        }
        was_shown
    };
    // Outside SENDING_MARKS: hiding waits for the main thread.
    if let (true, Some(window)) = (was_shown, window) {
        let _ = window.hide();
    }
}

/// Another app came to the front: hide the marks at once, on the main
/// thread, rather than on the next tick of the tracker, so they never linger
/// over the next app's windows.
fn on_app_activated(app: &AppHandle, pid: i32) {
    if pid != std::process::id() as i32 && platform::target_pid() != Some(pid) {
        clear_underlines(app);
    }
}

/// Why the marks were last hidden ("" while they are shown): the log gets a
/// line when this changes, not on every tick.
static UNDERLINES_HIDDEN: Mutex<&'static str> = Mutex::new("");

/// Logs why the marks are hidden (or shown again), once per change.
fn note_underlines_hidden(reason: &'static str) {
    let Ok(mut last) = UNDERLINES_HIDDEN.lock() else {
        return;
    };
    if *last == reason {
        return;
    }
    *last = reason;
    if reason.is_empty() {
        log!("[emendo] underlines-shown");
    } else {
        log!(
            "[emendo] underlines-hidden reason={reason} front_pid={:?} target_pid={:?}",
            platform::frontmost_pid(),
            platform::target_pid()
        );
    }
}

/// Recomputes the underline marks for the focused field and moves the
/// click-through underline window over it. Runs on a timer, because text can
/// scroll inside a field without any other change we would notice.
fn refresh_underlines(app: &AppHandle) {
    let state = app.state::<AppState>();
    let field = state
        .overlay
        .lock()
        .ok()
        .and_then(|layout| layout.visible.then_some(layout.field));
    let (spans, selection, generation) = state
        .underlines
        .lock()
        .ok()
        .filter(|underlines| underlines.spans_pid == platform::target_pid())
        .map(|underlines| (underlines.spans.clone(), underlines.selection.clone(), underlines.generation))
        .unwrap_or_default();
    let nothing = spans.is_empty() && selection.is_none();
    let in_front = field_app_in_front();
    let (Some(field), false, true) = (field, nothing, in_front) else {
        note_underlines_hidden(if field.is_none() {
            "no-field"
        } else if nothing {
            "no-spans"
        } else {
            "app-not-in-front"
        });
        clear_underlines(app);
        return;
    };
    note_underlines_hidden("");
    let Some(window) = app.get_webview_window("underlines") else {
        return;
    };
    // The selection first: where laying out runs out of time (a slow app),
    // the handle is drawn before the underlines.
    let mut ranges: Vec<(usize, usize, &str)> = Vec::new();
    if let Some(selection) = &selection {
        ranges.push((selection.start, selection.end, selection.text.as_str()));
    }
    ranges.extend(spans.iter().map(|span| (span.start, span.end, span.text.as_str())));
    let mut rects = platform::span_rects(&ranges, &field);
    let selection_lines = match selection {
        Some(_) if !rects.is_empty() => rects.remove(0),
        _ => Vec::new(),
    };
    let paragraph_left = selection.as_ref().and_then(|selection| selection.lead.as_ref()).and_then(|lead| {
        // Measured outside the visible part too: the paragraph may start
        // above it (scrolled) or left of it (a one-line field scrolled
        // sideways), where the field's edge stands in for it.
        let wide = Rect {
            x: field.x - 1e5,
            y: field.y - 1e5,
            width: field.width + 1e5,
            height: field.height + 2e5,
        };
        let lines = platform::span_rects(&[(lead.start, lead.start + lead.text.encode_utf16().count(), lead.text.as_str())], &wide);
        let left = lines.first()?.iter().map(|line| line.x).reduce(f64::min)?;
        Some(left.max(field.x))
    });
    // Room for the selection handle left of the field.
    let frame = Rect {
        x: field.x - UNDERLINE_MARGIN - HANDLE_WIDTH,
        y: field.y - UNDERLINE_MARGIN,
        width: field.width + 2.0 * UNDERLINE_MARGIN + HANDLE_WIDTH,
        height: field.height + 2.0 * UNDERLINE_MARGIN,
    };
    let mut hits = Vec::new();
    let mut marks = Vec::new();
    let mut probe = None;
    for (span, lines) in spans.iter().zip(rects) {
        if probe.is_none() && !lines.is_empty() {
            probe = Some((span.start, span.end));
        }
        for rect in lines {
            hits.push((span.key.clone(), rect));
            marks.push(UnderlineMark {
                key: span.key.clone(),
                color: span.color.clone(),
                handle: false,
                x: (rect.x - frame.x).round(),
                y: (rect.y - frame.y).round(),
                width: rect.width.round(),
                height: rect.height.round(),
            });
        }
    }
    let handle = handle_rect(&selection_lines, paragraph_left).zip(selection_lines.iter().copied().reduce(|a, b| a.union(&b)));
    if let (Some((rect, _)), Some(selection)) = (handle, &selection) {
        probe = probe.or(Some((selection.start, selection.end)));
        marks.push(UnderlineMark {
            key: SELECTION_KEY.into(),
            color: String::new(),
            handle: true,
            x: (rect.x - frame.x).round(),
            y: (rect.y - frame.y).round(),
            width: rect.width.round(),
            height: rect.height.round(),
        });
    }
    // Window calls hop to the main thread, which may itself be waiting for a
    // lock in a command: they run without holding one. A layout made for
    // spans, a selection or a field that changed meanwhile is dropped.
    let (move_to, show) = {
        let Ok(mut underlines) = state.underlines.lock() else {
            return;
        };
        if underlines.generation != generation {
            return;
        }
        let move_to = (underlines.window != Some(frame)).then_some(frame);
        let show = underlines.window.is_none();
        underlines.window = Some(frame);
        (move_to, show)
    };
    // Shown for the first time, it is always moved too.
    if let Some(frame) = move_to {
        let _ = if show { show_window_at(&window, &frame) } else { place_window(&window, &frame) };
    }
    // Recorded and sent in one go: a layout that finished later but was
    // recorded earlier must not overwrite the marks of a newer one.
    let send = {
        let _sending = SENDING_MARKS.lock();
        let Ok(mut underlines) = state.underlines.lock() else {
            return;
        };
        if underlines.generation != generation {
            return;
        }
        // Only marks of these very spans are kept, never those of older ones.
        let drawn = !underlines.sent.is_empty() && underlines.sent_generation == generation;
        if keep_marks_without_rects(spans.len(), !marks.is_empty(), drawn, underlines.empty_layouts) {
            underlines.empty_layouts += 1;
            log!("[emendo] underline-marks kept: no rectangles for {} spans", spans.len());
            return;
        }
        underlines.empty_layouts = 0;
        underlines.hits = hits;
        underlines.handle = handle;
        platform::set_click_target(handle.map(|(rect, _)| rect));
        underlines.probe = probe;
        let send = (underlines.sent != marks).then(|| marks.clone());
        underlines.sent = marks;
        underlines.sent_generation = generation;
        drop(underlines);
        if let Some(marks) = &send {
            let _ = window.emit("underline-marks", marks);
        }
        send
    };
    if let Some(marks) = send {
        // Where the marks are drawn (window coordinates, the first few) and
        // whether the window is on screen: a mark of height 0 or outside the
        // frame, or a hidden window, is what "no underlines" looks like.
        let rects: Vec<String> = marks
            .iter()
            .take(8)
            .map(|mark| format!("{},{} {}x{}", mark.x, mark.y, mark.width, mark.height))
            .collect();
        log!(
            "[emendo] underline-marks spans={} marks={} frame=({},{} {}x{}) window_visible={} rects=[{}]",
            spans.len(),
            marks.len(),
            frame.x,
            frame.y,
            frame.width,
            frame.height,
            window.is_visible().unwrap_or(false),
            rects.join("; ")
        );
    }
}

/// Whether a layout that found no rectangle for any of its spans keeps the
/// marks already drawn. Word answers now and then with no rectangles at all
/// while it is busy (and a question that timed out gives none either): the
/// marks blinked out for half a second every few seconds (2026-12-09). Text
/// that really left the screen is confirmed by the next layout, a fraction of
/// a second later.
fn keep_marks_without_rects(spans: usize, measured: bool, drawn: bool, empty_layouts: u32) -> bool {
    spans > 0 && !measured && drawn && empty_layouts == 0
}

/// Whether the probe rectangle shows the text moving. A probe that got no
/// rectangle (the app did not answer in time, or had none for a moment) says
/// nothing about motion: counted as motion, it hid the marks every few
/// seconds in a busy Word document, which took three still rounds to show
/// them again (2026-12-09). The rectangle seen last stays the reference.
fn probe_moved(last: Option<[i64; 4]>, now: Option<[i64; 4]>) -> (bool, Option<[i64; 4]>) {
    match now {
        None => (false, last),
        Some(_) => (last.is_some() && now != last, now),
    }
}

/// Keeps the underlines on their words. Like Grammarly, marks disappear the
/// moment the text moves (scrolling, window drag, app switch) and come back
/// once it has been still for a moment, instead of trailing behind. Motion is
/// detected cheaply every 50 ms via one probe rectangle; the full layout is
/// recomputed only when things are still.
fn start_underline_tracker(app: AppHandle) {
    std::thread::spawn(move || {
        const TICK: std::time::Duration = std::time::Duration::from_millis(50);
        const STILL_TICKS: u32 = 3;
        const REFRESH_EVERY: u64 = 4;
        // Each round's questions to the app cost the app's own time (Outlook
        // answers every one slowly, and more slowly the more it is asked):
        // after a round that took long, the next one waits a multiple of it.
        const SHARE: u32 = 4;
        const LONGEST_PAUSE: std::time::Duration = std::time::Duration::from_secs(2);
        let (mut tick, mut still, mut hidden) = (0u64, 0u32, false);
        let mut last_probe: Option<[i64; 4]> = None;
        let mut last_front = None;
        let own_pid = std::process::id() as i32;
        let (mut last_span, mut had_marks) = (None, false);
        let mut round = std::time::Instant::now();
        loop {
            // The previous round's cost (the body below, without the pause).
            let cost = round.elapsed();
            std::thread::sleep(TICK.max(cost * SHARE).min(LONGEST_PAUSE));
            round = std::time::Instant::now();
            tick += 1;
            let state = app.state::<AppState>();
            let (probe, has_marks, frame) = state
                .underlines
                .lock()
                .map(|u| (u.probe, !u.sent.is_empty(), u.window))
                .unwrap_or((None, false, None));
            // Emendo itself in front is no switch: on Windows the card takes
            // the foreground while its instruction field is used (macOS
            // keeps the app in front), which closed the card it was for.
            let front = platform::frontmost_pid().filter(|pid| *pid != own_pid).or(last_front);
            let rounded = probe
                .and_then(|(start, end)| platform::probe_rect(start, end))
                .map(|r| [r.x, r.y, r.width, r.height].map(|v| v.round() as i64));
            // Word keeps reporting the old positions while it scrolls, so
            // scroll input over the field counts as motion by itself. Not
            // over the open card: a click on it that moves the pointer a
            // little is a drag, and closing the card then swallowed the click.
            let card = state
                .overlay
                .lock()
                .ok()
                .and_then(|layout| (layout.visible && layout.expanded).then_some(layout.window));
            let scrolling = frame
                .and_then(|frame| platform::millis_since_scroll_in(&frame, card.as_ref()))
                .is_some_and(|age| age < 120);
            // Marks that were just drawn (a new field, or back from another
            // app) sit where the text is now: watch from here on instead of
            // taking the new probe for motion, which made them blink out
            // right after appearing.
            let fresh = has_marks && (!had_marks || probe != last_span);
            // A new span is a new reference, not motion.
            let reference = if probe == last_span { last_probe } else { None };
            let (probe_moved, seen) = probe_moved(reference, rounded);
            let moved = !fresh && (probe_moved || front != last_front || scrolling);
            if moved && has_marks && !hidden {
                log!(
                    "[emendo] underlines-moving probe={probe_moved} front={} scrolling={scrolling} rect={:?}->{:?}",
                    front != last_front,
                    reference,
                    rounded
                );
            }
            last_probe = seen;
            last_front = front;
            (last_span, had_marks) = (probe, has_marks);
            if hidden && !has_marks {
                // Cleared meanwhile (app switch): the next marks are fresh
                // and must not wait for the motion to settle.
                hidden = false;
                if let Some(window) = app.get_webview_window("underlines") {
                    let _ = window.emit("underline-visibility", true);
                }
            }
            if moved && has_marks {
                if !hidden {
                    hidden = true;
                    // The handle is not where it was drawn any more.
                    platform::set_click_target(None);
                    if let Some(window) = app.get_webview_window("underlines") {
                        let _ = window.emit("underline-visibility", false);
                    }
                    let _ = app.emit_to("overlay", "underlines-moving", ());
                }
                still = 0;
                continue;
            }
            still += 1;
            if hidden {
                if still >= STILL_TICKS {
                    refresh_underlines(&app);
                    hidden = false;
                    if let Some(window) = app.get_webview_window("underlines") {
                        let _ = window.emit("underline-visibility", true);
                    }
                }
                continue;
            }
            if tick % REFRESH_EVERY == 0 {
                refresh_underlines(&app);
            }
        }
    });
}

/// The suggestions to underline (only those near the caret for long texts).
#[tauri::command]
fn set_underlines(app: AppHandle, state: State<'_, AppState>, spans: Vec<UnderlineSpan>) -> Result<(), String> {
    log!(
        "[emendo] set-underlines count={} keys={:?}",
        spans.len(),
        spans.iter().map(|s| s.key.as_str()).take(5).collect::<Vec<_>>()
    );
    {
        let mut underlines = state.underlines.lock().map_err(|_| "underline mutex poisoned")?;
        underlines.spans = spans;
        underlines.spans_pid = platform::target_pid();
        underlines.generation += 1;
    }
    refresh_underlines(&app);
    Ok(())
}

/// The user's selection (None when nothing is selected): it gets a handle
/// that opens the rewrite card.
#[tauri::command]
fn set_selection_handle(app: AppHandle, state: State<'_, AppState>, selection: Option<SelectionSpan>) -> Result<(), String> {
    log!("[emendo] set-selection {:?}", selection.as_ref().map(|s| (s.start, s.end)));
    {
        let mut underlines = state.underlines.lock().map_err(|_| "underline mutex poisoned")?;
        underlines.selection = selection;
        underlines.spans_pid = platform::target_pid();
        underlines.generation += 1;
    }
    refresh_underlines(&app);
    Ok(())
}

/// Lets the overlay take keyboard input (the rewrite card's instruction
/// field) or gives it back to the user's app.
fn set_overlay_keyable(app: &AppHandle, keyable: bool) {
    let Some(window) = app.get_webview_window("overlay") else {
        return;
    };
    // Look the native handle up on the main thread, not here: off the main
    // thread `native_window` waits for the main thread to answer, and callers
    // such as `follow_field` hold the overlay mutex that a command on the main
    // thread (`show_overlay`) may be waiting for: a deadlock.
    let _ = app.run_on_main_thread(move || {
        if let Ok(native) = native_window(&window) {
            platform::set_overlay_keyable(native, keyable);
        }
    });
}

#[tauri::command]
fn set_overlay_focus(app: AppHandle, focus: bool) {
    set_overlay_keyable(&app, focus);
}

#[tauri::command]
fn copy_text(text: String) -> Result<(), String> {
    platform::copy_text(&text)
}

/// Called from the field monitor when the focused field moved or resized
/// without a text change (scrolling, window drag, window resize).
fn follow_field(app: &AppHandle, field: Rect) {
    let state = app.state::<AppState>();
    let Ok(mut layout) = state.overlay.lock() else {
        return;
    };
    if !layout.visible {
        return;
    }
    layout.field = field;
    match apply_overlay_layout(app, &mut layout) {
        Ok(direction) => {
            let _ = app.emit_to("overlay", "overlay-direction", direction);
        }
        Err(error) => {
            log!("[emendo] overlay-follow-failed error={}", telemetry::scrub::short_error(&error));
            telemetry::error("overlay", telemetry::class::OTHER, &[]);
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Issue {
    /// UTF-16 offsets into the checked text. Computed by `resolve_issues`
    /// from `original`; offsets reported by the model are ignored because LLMs
    /// cannot count characters reliably.
    #[serde(default)]
    pub start: usize,
    #[serde(default)]
    pub end: usize,
    /// Exact text span (with a little context) the suggestion replaces.
    #[serde(default)]
    pub original: String,
    #[serde(default)]
    pub message: String,
    #[serde(default)]
    pub replacement: Option<String>,
    /// LanguageTool's further suggestions after `replacement`, in its order:
    /// it ranks them without the context, so the verdict picks among them
    /// ("willt": "will", then "willst").
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub alternatives: Vec<String>,
    #[serde(default)]
    pub category: Option<String>,
    /// "languagetool" for LanguageTool findings; absent for the model's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// A word LanguageTool's spell checker does not know: hidden when it is
    /// in the dictionary, which it can be added to.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub spelling: bool,
    /// The LanguageTool rule that reported it, for the log.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rule: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Analysis {
    /// Models sometimes answer `{}` when there is nothing to report.
    #[serde(default)]
    pub issues: Vec<Issue>,
}

#[derive(Debug, Deserialize)]
struct ChatCompletionResponse {
    choices: Vec<ChatChoice>,
}

#[derive(Debug, Deserialize)]
struct ChatChoice {
    message: ChatMessage,
    #[serde(default)]
    finish_reason: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ChatMessage {
    #[serde(default)]
    content: Option<String>,
}


fn chat_completions_endpoint(base_url: &str) -> String {
    format!("{}/chat/completions", base_url.trim_end_matches('/'))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct OverlayPayload {
    field_bounds: Rect,
    /// Everything else (issues, progress, …) is passed through to the overlay.
    #[serde(flatten)]
    state: serde_json::Map<String, serde_json::Value>,
}

fn config_path(app: &AppHandle) -> Result<PathBuf, String> {
    let dir = app.path().app_config_dir().map_err(|e| e.to_string())?;
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir.join("settings.json"))
}

/// Settings built into the app (src-tauri/preset/settings.json, see build.rs);
/// empty when the build had none.
const PRESET: &str = include_str!(concat!(env!("OUT_DIR"), "/preset.json"));

/// The preset as a configuration, without the personal settings (dictionary,
/// UI and translation language). None when there is no valid preset.
fn parse_preset(json: &str) -> Option<AppConfig> {
    if json.trim().is_empty() {
        return None;
    }
    match serde_json::from_str::<AppConfig>(json) {
        Ok(config) => Some(AppConfig {
            dictionary: Vec::new(),
            wrong_suggestions: Vec::new(),
            disabled_rules: Vec::new(),
            language: String::new(),
            translate_language: String::new(),
            // The preset is organisation-managed: it may supply the telemetry
            // URL, but turning the sending on is the user's decision alone.
            telemetry_errors: false,
            telemetry_extended: false,
            telemetry_asked: false,
            ..config
        }),
        Err(error) => {
            log!("[emendo] preset-invalid error={}", telemetry::scrub::short_error(&error));
            None
        }
    }
}

/// The telemetry URL to send to: the saved one when there is one (`Some`),
/// else the preset's, else empty. Trimmed; with it empty nothing is sent,
/// whatever the switches say.
fn effective_telemetry_url(saved: &AppConfig, preset: Option<&AppConfig>) -> String {
    match &saved.telemetry_url {
        Some(url) => url.trim().to_string(),
        None => preset
            .and_then(|preset| preset.telemetry_url.as_deref())
            .map(str::trim)
            .unwrap_or_default()
            .to_string(),
    }
}

/// The saved settings; without them the preset, else the built-in defaults.
fn load_config(app: &AppHandle) -> AppConfig {
    let saved = config_path(app)
        .ok()
        .and_then(|path| fs::read_to_string(path).ok());
    initial_config(saved.as_deref(), parse_preset(PRESET))
}

/// The configuration the app starts with: the saved settings when there is a
/// readable, valid one; otherwise the preset — with the telemetry URL unset,
/// so the first save does not pin the preset's URL (the effective URL still
/// comes from the preset through `effective_telemetry_url`). A preset-free
/// fallback is the built-in defaults.
fn initial_config(saved_json: Option<&str>, preset: Option<AppConfig>) -> AppConfig {
    if let Some(config) = saved_json.and_then(|json| serde_json::from_str(json).ok()) {
        return config;
    }
    match preset {
        Some(mut config) => {
            config.telemetry_url = None;
            config
        }
        None => AppConfig::default(),
    }
}

#[tauri::command]
fn get_config(state: State<'_, AppState>) -> AppConfig {
    state.config.lock().expect("config mutex poisoned").clone()
}

fn write_config(app: &AppHandle, config: &AppConfig) -> Result<(), String> {
    let json = serde_json::to_string_pretty(config).map_err(|e| e.to_string())?;
    fs::write(config_path(app)?, json).map_err(|e| e.to_string())
}

#[tauri::command]
fn save_config(
    app: AppHandle,
    state: State<'_, AppState>,
    mut config: AppConfig,
) -> Result<AppConfig, String> {
    if config.base_url.trim().is_empty() {
        return Err(t("error.base_url_required"));
    }
    let mut ids = std::collections::HashSet::new();
    for category in &config.categories {
        let valid_id = !category.id.is_empty()
            && category.id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
        if !valid_id || !ids.insert(category.id.as_str()) {
            return Err(tf("error.category_id", &[("id", &format!("{:?}", category.id))]));
        }
        if category.name.trim().is_empty() || category.prompt.trim().is_empty() {
            return Err(tf("error.category_incomplete", &[("id", &format!("{:?}", category.id))]));
        }
    }
    if !config.categories.iter().any(|c| c.enabled) {
        return Err(t("error.no_category"));
    }
    if config.languagetool_enabled && config.languagetool_url.trim().is_empty() {
        return Err(t("error.languagetool_url"));
    }
    if !config.language.is_empty() && i18n::supported(&config.language).is_none() {
        return Err(tf("error.unknown_language", &[("language", &config.language)]));
    }
    config.text_languages = text_languages_of(&config.text_languages);
    let mut mode_ids = std::collections::HashSet::from([IMPROVE]);
    for mode in &config.rewrite_modes {
        let valid_id = !mode.id.is_empty()
            && mode.id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
        if !valid_id || !mode_ids.insert(mode.id.as_str()) {
            return Err(tf("error.rewrite_id", &[("id", &format!("{:?}", mode.id))]));
        }
        if mode.name.trim().is_empty() || mode.prompt.trim().is_empty() {
            return Err(tf("error.rewrite_incomplete", &[("id", &format!("{:?}", mode.id))]));
        }
    }
    config.default_action = valid_default_action(&config.default_action, &config.rewrite_modes);
    config.dictionary = normalize_dictionary(std::mem::take(&mut config.dictionary));
    let language = i18n::resolve(&config.language);
    localize_names(&mut config, language);
    // Shortcuts, marked suggestions and turned-off rules are changed by
    // their own commands; the form does not send them.
    keep_personal_lists(&mut config, &*state.config.lock().map_err(|_| "config mutex poisoned")?);
    write_config(&app, &config)?;
    let previous = std::mem::replace(&mut *state.config.lock().map_err(|_| "config mutex poisoned")?, config.clone());
    apply_excluded_apps(&config);
    if previous.language != config.language {
        apply_language(&app, &config.language);
    }
    if previous.start_at_login != config.start_at_login {
        apply_start_at_login(config.start_at_login);
    }
    // Other servers, perhaps: the menu-bar status asks them anew.
    if let Ok(mut health) = state.health.lock() {
        *health = Health::default();
    }
    // Telemetry: re-bind the client when the URL or a switch changed, and
    // refresh the tags. Telemetry must never keep the save from succeeding.
    let preset = parse_preset(PRESET);
    let previous_consent = telemetry_consent(&previous, preset.as_ref());
    let new_consent = telemetry_consent(&config, preset.as_ref());
    if previous_consent.url != new_consent.url
        || previous_consent.errors != new_consent.errors
        || previous_consent.extended != new_consent.extended
    {
        telemetry::configure(new_consent, &telemetry_install_id(&app), env!("CARGO_PKG_VERSION"));
    }
    telemetry::set_tag("languagetool", &languagetool_fingerprint_of(&config));
    telemetry::set_tag("model", &config.model);
    telemetry::set_tag("prompt", &prompt_fingerprint_of(&config));
    // The disabled tray item mirrors the extended switch.
    sync_telemetry_tray_item(&app);
    Ok(config)
}

/// The consent the telemetry client is bound to: the effective URL (the saved
/// one when there is one, else the preset's, else empty) and the user's
/// switches. The preset may supply the URL, never the switches.
fn telemetry_consent(config: &AppConfig, preset: Option<&AppConfig>) -> telemetry::filter::Consent {
    telemetry::filter::Consent {
        url: effective_telemetry_url(config, preset),
        errors: config.telemetry_errors,
        extended: config.telemetry_extended,
    }
}

/// The install's ID, read from the config directory — empty when the
/// directory is unavailable, because a telemetry failure never reaches the
/// user.
fn telemetry_install_id(app: &AppHandle) -> String {
    match app.path().app_config_dir() {
        Ok(dir) => telemetry::identity::install_id(&dir),
        Err(error) => {
            log!("[emendo] install-id-unavailable error={}", telemetry::scrub::short_error(&error));
            String::new()
        }
    }
}

/// What the settings page shows about telemetry: this install's ID (a UUID
/// v4 kept in the config directory) and the URL reports are sent to. A
/// telemetry failure never reaches the user: without a resolvable config
/// directory the install ID is empty and the failure only in the log.
#[derive(Debug, Clone, Serialize)]
pub struct TelemetryInfo {
    pub install_id: String,
    pub url: String,
}

#[tauri::command]
fn get_telemetry_info(app: AppHandle, state: State<'_, AppState>) -> TelemetryInfo {
    let saved = state.config.lock().expect("config mutex poisoned");
    TelemetryInfo {
        install_id: match app.path().app_config_dir() {
            Ok(dir) => telemetry::identity::install_id(&dir),
            Err(error) => {
                log!("[emendo] install-id-unavailable error={}", telemetry::scrub::short_error(&error));
                String::new()
            }
        },
        url: effective_telemetry_url(&saved, parse_preset(PRESET).as_ref()),
    }
}

/// Sends the erasure request: install ID only, no switch of its own. An error
/// when it was not sent (the URL is empty or the event could not go out).
#[tauri::command]
fn request_deletion() -> Result<(), String> {
    if telemetry::deletion_request() {
        Ok(())
    } else {
        Err(t("telemetry.deletion.failed"))
    }
}

/// Registers Emendo to start at login, or removes it. Also run at every start,
/// so the entry follows the app when it moves or is updated. Not for dev
/// builds, whose binary would then start at every login.
fn apply_start_at_login(enabled: bool) {
    if cfg!(debug_assertions) {
        log!("[emendo] start-at-login={enabled} skipped (dev build)");
        return;
    }
    match platform::set_start_at_login(enabled) {
        Ok(()) => log!("[emendo] start-at-login={enabled}"),
        Err(error) => log!("[emendo] start-at-login={enabled} failed error={}", telemetry::scrub::short_error(&error)),
    }
}

/// Looks for a newer release at start, see `update_now`.
fn check_for_update(app: AppHandle) {
    if cfg!(debug_assertions) {
        return;
    }
    tauri::async_runtime::spawn(async move {
        update_now(&app).await;
    });
}

/// What a look for a newer release found (`check_updates`): "none" (this
/// is the newest), "updating" (it is being installed, Emendo starts again),
/// "failed", or "dev" (a dev build, which does not update).
#[derive(Serialize)]
struct UpdateCheck {
    status: &'static str,
    /// The newer version, for "updating".
    version: Option<String>,
}

/// Looks for a newer release (the `latest.json` of the newest GitHub
/// release, `plugins.updater` in tauri.conf.json) and installs it right
/// away: the installer runs passively and Emendo starts again. Updates are
/// signed with the project's update key; one that does not verify is
/// refused.
async fn update_now(app: &AppHandle) -> UpdateCheck {
    use tauri_plugin_updater::UpdaterExt;
    let checked = match app.updater() {
        Ok(updater) => updater.check().await,
        Err(error) => Err(error),
    };
    let update = match checked {
        Ok(Some(update)) => update,
        Ok(None) => {
            log!("[emendo] update none version={}", app.package_info().version);
            return UpdateCheck { status: "none", version: None };
        }
        Err(error) => {
            // The error is not logged: it can carry text from the server.
            log!("[emendo] update check failed class={}", telemetry::class::of_message(&error));
            telemetry::error("update", telemetry::class::of_message(&error), &[]);
            return UpdateCheck { status: "failed", version: None };
        }
    };
    log!("[emendo] update from={} to={}", update.current_version, update.version);
    platform::notify("Emendo", &tf("notify.updating", &[("version", &update.version)]));
    let version = update.version.clone();
    let app = app.clone();
    // Installed in the background: the caller hears "updating" at once.
    tauri::async_runtime::spawn(async move {
        // The update restarts the app: the marker must not report it as an
        // unexpected exit.
        if let Ok(dir) = app.path().app_data_dir() {
            telemetry::marker::clean_exit(&dir);
        }
        match update.download_and_install(|_, _| {}, || {}).await {
            // Windows: the installer has already ended this process.
            Ok(()) => app.restart(),
            Err(error) => {
                log!("[emendo] update failed class={}", telemetry::class::of_message(&error));
                telemetry::error("update", telemetry::class::of_message(&error), &[])
            }
        }
    });
    UpdateCheck { status: "updating", version: Some(version) }
}

/// "Nach Updates suchen" in the settings. Dev builds do not update.
#[tauri::command]
async fn check_updates(app: AppHandle) -> UpdateCheck {
    if cfg!(debug_assertions) {
        return UpdateCheck { status: "dev", version: None };
    }
    update_now(&app).await
}

/// The version and the commit the app was built from, for the settings.
#[derive(Serialize)]
struct AppVersion {
    version: String,
    commit: &'static str,
    dev: bool,
}

#[tauri::command]
fn app_version(app: AppHandle) -> AppVersion {
    AppVersion {
        version: app.package_info().version.to_string(),
        commit: env!("EMENDO_COMMIT"),
        dev: cfg!(debug_assertions),
    }
}

/// The default action if it still names Improve or an enabled mode, else Improve.
fn valid_default_action(action: &str, modes: &[RewriteMode]) -> String {
    if modes.iter().any(|mode| mode.enabled && mode.id == action) {
        action.into()
    } else {
        IMPROVE.into()
    }
}

/// Remembers a choice made in the rewrite card: its default tab, or the
/// target language of a translation. The main window hears of it through
/// `config-changed`.
#[tauri::command]
fn update_rewrite_settings(
    default_action: Option<String>,
    translate_language: Option<String>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<(), String> {
    let config = {
        let mut config = state.config.lock().map_err(|_| "config mutex poisoned")?;
        if let Some(action) = default_action {
            config.default_action = valid_default_action(&action, &config.rewrite_modes);
        }
        if let Some(language) = translate_language {
            config.translate_language = language;
        }
        config.clone()
    };
    write_config(&app, &config)?;
    let _ = app.emit_to("main", "config-changed", &config);
    Ok(())
}

/// Dictionary words as entered, one each: trimmed, without blanks and
/// duplicates, in their first order.
fn normalize_dictionary(words: Vec<String>) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    words
        .into_iter()
        .map(|word| word.trim().to_string())
        .filter(|word| !word.is_empty() && seen.insert(word.clone()))
        .collect()
}

/// Adds a word to the dictionary from a suggestion card; the main window
/// hears of it through `config-changed`.
#[tauri::command]
fn add_to_dictionary(word: String, app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    let config = {
        let mut config = state.config.lock().map_err(|_| "config mutex poisoned")?;
        let mut words = config.dictionary.clone();
        words.push(word);
        config.dictionary = normalize_dictionary(words);
        config.clone()
    };
    write_config(&app, &config)?;
    let _ = app.emit_to("main", "config-changed", &config);
    Ok(())
}

/// Changes the configuration with `change`, saves it and tells the main
/// window (like `add_to_dictionary`).
fn update_config(app: &AppHandle, state: &State<'_, AppState>, change: impl FnOnce(&mut AppConfig)) -> Result<(), String> {
    let config = {
        let mut config = state.config.lock().map_err(|_| "config mutex poisoned")?;
        change(&mut config);
        config.clone()
    };
    write_config(app, &config)?;
    let _ = app.emit_to("main", "config-changed", &config);
    Ok(())
}

/// A card marked a suggestion as wrong, or gave the reason for it later.
#[tauri::command]
fn mark_wrong(entry: WrongSuggestion, app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    update_config(&app, &state, |config| upsert_wrong(&mut config.wrong_suggestions, entry))
}

/// "Rückgängig" on the card, or a row removed in the settings.
#[tauri::command]
fn unmark_wrong(sentence: String, start: usize, end: usize, replacement: String, app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    update_config(&app, &state, |config| {
        config.wrong_suggestions.retain(|entry| !same_wrong_case(entry, &sentence, start, end, &replacement));
    })
}

/// "Alle löschen" in the settings.
#[tauri::command]
fn clear_wrong(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    update_config(&app, &state, |config| config.wrong_suggestions.clear())
}

/// Turns a LanguageTool rule off (or on again) for this person.
#[tauri::command]
fn set_rule_disabled(rule: String, disabled: bool, app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    let rule = rule.trim().to_string();
    if rule.is_empty() {
        return Err("empty rule".into());
    }
    update_config(&app, &state, |config| {
        config.disabled_rules.retain(|other| *other != rule);
        if disabled {
            config.disabled_rules.push(rule);
        }
    })
}

#[derive(Debug, Serialize)]
struct LanguageInfo {
    /// The setting: a language code, or empty to follow the system.
    setting: String,
    /// The language the UI uses.
    resolved: &'static str,
    /// The language the system's preferences give.
    system: &'static str,
}

/// Set once setup has loaded the configuration and set the UI language.
/// Tauri creates the windows of tauri.conf.json before setup runs, and on
/// Windows creating a webview pumps messages: a window that loaded first
/// could read the default configuration and English. The windows ask
/// (`app_ready`) until this is set before reading either.
static APP_READY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[tauri::command]
fn app_ready() -> bool {
    APP_READY.load(std::sync::atomic::Ordering::SeqCst)
}

#[tauri::command]
fn get_language(state: State<'_, AppState>) -> Result<LanguageInfo, String> {
    let setting = state.config.lock().map_err(|_| "config mutex poisoned")?.language.clone();
    Ok(LanguageInfo {
        setting,
        resolved: i18n::language(),
        system: i18n::resolve(""),
    })
}

/// Switches the UI language right away (empty: follow the system).
#[tauri::command]
fn set_language(language: String, app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    if !language.is_empty() && i18n::supported(&language).is_none() {
        return Err(tf("error.unknown_language", &[("language", &language)]));
    }
    let config = {
        let mut config = state.config.lock().map_err(|_| "config mutex poisoned")?;
        config.language = language.clone();
        localize_names(&mut config, i18n::resolve(&language));
        config.clone()
    };
    write_config(&app, &config)?;
    apply_language(&app, &language);
    Ok(())
}

/// The settings window's title, which Windows shows in its title bar and in
/// Alt+Tab (macOS hides it).
fn title_settings_window(app: &AppHandle) {
    if let Some(main) = app.get_webview_window("main") {
        let _ = main.set_title(&t("window.settings"));
    }
}

/// Puts the menu bar into the language for `setting` and tells the windows,
/// which translate themselves (`language-changed`).
fn apply_language(app: &AppHandle, setting: &str) {
    i18n::set_language(i18n::resolve(setting));
    title_settings_window(app);
    if let Some(tray) = app.try_state::<Tray>() {
        let paused = tray.paused.lock().is_ok_and(|paused| *paused);
        let _ = tray.check_document.set_text(t("tray.check_document"));
        let _ = tray.pause.set_text(t(if paused { "tray.resume" } else { "tray.pause" }));
        let _ = tray.settings.set_text(t("tray.settings"));
        let _ = tray.quit.set_text(t("tray.quit"));
        sync_telemetry_tray_item(app);
        let status = tray.app.lock().ok().and_then(|current| current.clone());
        update_app_items(app, status);
    }
    let _ = app.emit("language-changed", i18n::language());
}

#[tauri::command]
fn get_accessibility_status() -> bool {
    platform::accessibility_status()
}

#[tauri::command]
fn get_process_path() -> String {
    std::env::current_exe()
        .map(|path| path.display().to_string())
        .unwrap_or_else(|_| "unknown".into())
}

/// Whether the cards and the settings sidebar sit on a native material
/// (`set_effects`) with the window's own shadow. `false` falls back to opaque
/// cards with a CSS shadow inside a transparent margin (`WINDOW_PAD`). The
/// materials used here (popover, sidebar) are macOS ones; Windows keeps the
/// opaque cards: its backdrops show on active windows, and a card never is.
const NATIVE_MATERIAL: bool = cfg!(target_os = "macos");

/// Whether the settings sidebar sits on a native material: macOS's sidebar
/// material, or Mica on Windows (as in Windows' own Settings).
const SETTINGS_MATERIAL: bool = cfg!(any(target_os = "macos", windows));

/// What the webviews need to look like the system: its accent colour and
/// whether the windows have a native material behind them.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Appearance {
    accent: Option<String>,
    native_material: bool,
}

/// `#rrggbb` from sRGB components between 0 and 1.
fn hex_color(r: f64, g: f64, b: f64) -> String {
    let byte = |c: f64| (c.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("#{:02x}{:02x}{:02x}", byte(r), byte(g), byte(b))
}

/// The appearance of the webview window `label` (the settings are "main").
fn appearance(label: &str) -> Appearance {
    Appearance {
        accent: platform::accent_color().map(|(r, g, b)| hex_color(r, g, b)),
        native_material: if label == "main" { SETTINGS_MATERIAL } else { NATIVE_MATERIAL },
    }
}

/// Runs on the main thread (a synchronous command), as AppKit colours must.
#[tauri::command]
fn get_appearance(window: tauri::WebviewWindow) -> Appearance {
    appearance(window.label())
}

#[tauri::command]
fn open_accessibility_settings() -> Result<(), String> {
    platform::open_accessibility_settings()
}

/// The project's page on GitHub, which "About Emendo" links to.
const PROJECT_URL: &str = "https://github.com/chrispahm/emendo";

/// The address of one of the project's pages: "home", "issues", "license"
/// or "releases". Only these: the settings cannot open any other address.
fn project_page_url(page: &str) -> Option<String> {
    match page {
        "home" => Some(PROJECT_URL.to_string()),
        "issues" => Some(format!("{PROJECT_URL}/issues")),
        "license" => Some(format!("{PROJECT_URL}/blob/main/LICENSE")),
        "releases" => Some(format!("{PROJECT_URL}/releases")),
        _ => None,
    }
}

/// Opens one of the project's pages (see `project_page_url`) in the browser.
#[tauri::command]
fn open_project_page(page: String) -> Result<(), String> {
    let url = project_page_url(&page).ok_or_else(|| format!("Unknown page: {page}"))?;
    #[cfg(target_os = "macos")]
    let opened = std::process::Command::new("open").arg(&url).spawn();
    #[cfg(target_os = "windows")]
    let opened = {
        use std::os::windows::process::CommandExt;
        // CREATE_NO_WINDOW: no console flashes up.
        std::process::Command::new("rundll32").args(["url.dll,FileProtocolHandler", &url]).creation_flags(0x0800_0000).spawn()
    };
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let opened = std::process::Command::new("xdg-open").arg(&url).spawn();
    opened.map(|_| ()).map_err(|error| error.to_string())
}

#[derive(Debug, Deserialize)]
struct ModelList {
    data: Vec<ModelEntry>,
}

#[derive(Debug, Deserialize)]
struct ModelEntry {
    id: String,
}

fn models_endpoint(base_url: &str) -> String {
    format!("{}/models", base_url.trim_end_matches('/'))
}

/// Adds the API key, if any, to a request to the language model's server.
fn authorize(builder: reqwest::RequestBuilder, provider: Provider, api_key: &str) -> reqwest::RequestBuilder {
    let key = api_key.trim();
    if key.is_empty() {
        return builder;
    }
    let builder = builder.bearer_auth(key);
    if provider.dialect().anthropic_headers {
        builder.header("x-api-key", key).header("anthropic-version", "2023-06-01")
    } else {
        builder
    }
}

/// Models that cannot write text (embeddings, speech, images…), which the
/// big providers list next to the chat models.
fn is_chat_model(id: &str) -> bool {
    let id = id.to_ascii_lowercase();
    !["embed", "tts", "whisper", "dall-e", "moderation", "transcribe", "realtime", "audio", "image", "rerank"]
        .iter()
        .any(|word| id.contains(word))
}

/// The chat models a server lists under `/models`.
async fn fetch_models(client: &Client, provider: Provider, base_url: &str, api_key: &str) -> Result<Vec<String>, String> {
    let request = authorize(client.get(models_endpoint(base_url)), provider, api_key);
    let response = request
        .send()
        .await
        .map_err(|e| format!("Could not list the server's models: {e}"))?;
    let status = response.status();
    if !status.is_success() {
        let body = response.text().await.unwrap_or_default();
        return Err(format!("Could not list the server's models: {status} {body}"));
    }
    let models: ModelList = response
        .json()
        .await
        .map_err(|e| format!("Invalid model list from the server: {e}"))?;
    Ok(models.data.into_iter().map(|model| model.id).filter(|id| is_chat_model(id)).collect())
}

/// The models the settings offer for a server not saved yet.
#[tauri::command]
async fn list_models(
    state: State<'_, AppState>,
    provider: Provider,
    base_url: String,
    api_key: String,
) -> Result<Vec<String>, String> {
    let mut models = fetch_models(&state.client, provider, &base_url, &api_key).await?;
    models.sort();
    models.dedup();
    Ok(models)
}

/// The configured model, or — when none is set — the first model the server
/// lists under `/models` (most on-premise servers serve exactly one). Servers
/// that list many need a model in the settings.
async fn resolve_model(state: &AppState, config: &AppConfig) -> Result<String, String> {
    if !config.model.trim().is_empty() {
        return Ok(config.model.trim().to_string());
    }
    if config.provider.dialect().model_required {
        return Err(t("error.model_required"));
    }
    if let Some((base_url, model)) = state.detected_model.lock().map_err(|_| "model mutex poisoned")?.clone() {
        if base_url == config.base_url {
            return Ok(model);
        }
    }
    let model = fetch_models(&state.client, config.provider, &config.base_url, &config.api_key)
        .await?
        .into_iter()
        .next()
        .ok_or("The server lists no models; set a model ID in the settings")?;
    *state.detected_model.lock().map_err(|_| "model mutex poisoned")? =
        Some((config.base_url.clone(), model.clone()));
    Ok(model)
}

// ---------- Context window (for Compose) ----------

/// Fields of a `/models` entry that give the context window in tokens, by
/// server: vLLM and SGLang (`max_model_len`), OpenRouter and Together
/// (`context_length`), Groq (`context_window`), Mistral and LM Studio
/// (`max_context_length`), Anthropic (`max_input_tokens`), Gemini
/// (`input_token_limit`). OpenAI and Ollama list none.
const CONTEXT_FIELDS: [&str; 7] =
    ["max_model_len", "context_length", "context_window", "max_context_length", "max_input_tokens", "input_token_limit", "inputTokenLimit"];

/// A positive token count in `value`, as a number or a numeric string.
fn token_count(value: Option<&serde_json::Value>) -> Option<u32> {
    let value = value?;
    let count = value.as_u64().or_else(|| value.as_str().and_then(|s| s.trim().parse().ok()))?;
    u32::try_from(count).ok().filter(|count| *count > 0)
}

/// The context window a `/models` answer gives for `model` (or, with no
/// model, for the first entry).
fn listed_context_window(list: &serde_json::Value, model: &str) -> Option<u32> {
    let entries = list.get("data").and_then(|data| data.as_array())?;
    let entry = if model.is_empty() {
        entries.first()?
    } else {
        // Gemini lists "models/gemini-…", the request names "gemini-…".
        entries.iter().find(|entry| {
            let id = entry.get("id").and_then(|id| id.as_str()).unwrap_or_default();
            id == model || id.strip_prefix("models/") == Some(model)
        })?
    };
    CONTEXT_FIELDS
        .iter()
        .find_map(|field| token_count(entry.get(field)))
        .or_else(|| token_count(entry.pointer("/top_provider/context_length")))
}

/// The server's address without the OpenAI path (`/v1`, `/api/v1`), for
/// the servers' own endpoints next to it.
fn server_root(base_url: &str) -> String {
    let base = base_url.trim().trim_end_matches('/');
    base.strip_suffix("/v1").unwrap_or(base).to_string()
}

/// Ollama's own size of a loaded model's context (`/api/ps`), which its
/// OpenAI endpoint truncates the input to without a word.
fn ollama_context_window(ps: &serde_json::Value, model: &str) -> Option<u32> {
    let models = ps.get("models").and_then(|models| models.as_array())?;
    let named = |entry: &&serde_json::Value| {
        let name = entry.get("name").or_else(|| entry.get("model")).and_then(|name| name.as_str()).unwrap_or_default();
        model.is_empty() || name == model || name.strip_suffix(":latest") == Some(model)
    };
    token_count(models.iter().find(named)?.get("context_length"))
}

/// GET `url` as JSON, with a short timeout: the context window is a hint.
async fn get_json(client: &Client, provider: Provider, url: String, api_key: &str) -> Option<serde_json::Value> {
    let request = authorize(client.get(url).timeout(std::time::Duration::from_secs(5)), provider, api_key);
    let response = request.send().await.ok()?;
    if !response.status().is_success() {
        return None;
    }
    response.json().await.ok()
}

/// The context window (tokens) the server reports for `model`: in its
/// `/models` list, or where the server keeps it — llama.cpp's `/props`
/// (the size it runs with), Ollama's `/api/ps` (of a loaded model), LM
/// Studio's `/api/v0/models`. `None` when it reports none.
async fn detect_context_window(client: &Client, provider: Provider, base_url: &str, api_key: &str, model: &str) -> Option<u32> {
    let listed = get_json(client, provider, models_endpoint(base_url), api_key).await;
    if let Some(tokens) = listed.as_ref().and_then(|list| listed_context_window(list, model)) {
        return Some(tokens);
    }
    let root = server_root(base_url);
    match provider {
        Provider::Llamacpp | Provider::Custom => {
            let props = get_json(client, provider, format!("{root}/props"), api_key).await?;
            token_count(props.pointer("/default_generation_settings/n_ctx")).or_else(|| token_count(props.get("n_ctx")))
        }
        Provider::Ollama => {
            let ps = get_json(client, provider, format!("{root}/api/ps"), api_key).await?;
            ollama_context_window(&ps, model)
        }
        Provider::Lmstudio => {
            let list = get_json(client, provider, format!("{root}/api/v0/models"), api_key).await?;
            let entry = list.get("data")?.as_array()?.iter().find(|entry| entry.get("id").and_then(|id| id.as_str()) == Some(model))?;
            token_count(entry.get("loaded_context_length")).or_else(|| token_count(entry.get("max_context_length")))
        }
        _ => None,
    }
}

/// How long a reported context window is trusted before it is asked again.
const CONTEXT_WINDOW_TTL: std::time::Duration = std::time::Duration::from_secs(600);

/// The configured (or detected) model's context window, asked once per
/// model and server and remembered for a while.
async fn context_window(state: &AppState, config: &AppConfig) -> Option<u32> {
    let model = resolve_model(state, config).await.ok()?;
    let key = (config.base_url.clone(), model.clone());
    if let Some((asked, tokens)) = state.context_windows.lock().ok()?.get(&key) {
        if asked.elapsed() < CONTEXT_WINDOW_TTL {
            return *tokens;
        }
    }
    let tokens = detect_context_window(&state.client, config.provider, &config.base_url, &config.api_key, &model).await;
    log!("[emendo] context-window model={model} tokens={tokens:?}");
    state.context_windows.lock().ok()?.insert(key, (std::time::Instant::now(), tokens));
    tokens
}

/// The context window assumed when the server reports none: cloud models
/// have 128k tokens or more; a local server is often started with 8k.
fn assumed_context_window(provider: Provider) -> u32 {
    match provider {
        Provider::Openai | Provider::Anthropic | Provider::Gemini | Provider::Mistral | Provider::Openrouter => 128_000,
        _ => 8_192,
    }
}

/// Characters per token for the budget: German prose has ~3.5–4, quoted
/// mail with names, numbers and ">" less. Low, so the context fits.
const CHARS_PER_TOKEN: u32 = 3;
/// Most characters sent along even with a huge window (the field's text
/// is rarely longer; a longer one costs time).
const COMPOSE_CONTEXT_MAX: u32 = 1_000_000;

/// How much of the field *Compose* may send, and what that rests on.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
struct ComposeBudget {
    /// Most characters of context.
    chars: u32,
    /// Most tokens of the answer.
    max_tokens: u32,
    /// The context window the server reported, if it did.
    reported: Option<u32>,
    /// The context window the budget rests on (reported or assumed).
    window: u32,
    /// The user set the characters in the settings.
    manual: bool,
}

/// The budget for a note of `note_chars` with a model of `window` tokens:
/// the answer gets a quarter of the window (at most 4096 tokens), the
/// instructions and the note theirs, the context the rest.
fn compose_budget(window: u32, reported: Option<u32>, manual: Option<u32>, note_chars: u32) -> ComposeBudget {
    let max_tokens = (window / 4).clamp(256, 4096);
    let overhead = 600 + note_chars / CHARS_PER_TOKEN;
    let context = window.saturating_sub(max_tokens + overhead).saturating_mul(CHARS_PER_TOKEN).min(COMPOSE_CONTEXT_MAX);
    ComposeBudget { chars: manual.unwrap_or(context), max_tokens, reported, window, manual: manual.is_some() }
}

async fn compose_budget_for(state: &AppState, config: &AppConfig, note_chars: u32) -> ComposeBudget {
    let reported = context_window(state, config).await;
    let window = reported.unwrap_or_else(|| assumed_context_window(config.provider));
    compose_budget(window, reported, config.compose_context, note_chars)
}

/// The budget of Compose with the saved settings, for a note of `note_chars`.
#[tauri::command]
async fn get_compose_budget(state: State<'_, AppState>, note_chars: u32) -> Result<ComposeBudget, String> {
    let config = state.config.lock().map_err(|_| "config mutex poisoned")?.clone();
    Ok(compose_budget_for(&state, &config, note_chars).await)
}

/// The automatic budget for a server and model in the settings form (not
/// saved yet): asked anew, so a changed server setting shows.
#[tauri::command]
async fn preview_compose_budget(
    state: State<'_, AppState>,
    provider: Provider,
    base_url: String,
    api_key: String,
    model: String,
) -> Result<ComposeBudget, String> {
    let mut model = model.trim().to_string();
    if model.is_empty() && !provider.dialect().model_required {
        model = fetch_models(&state.client, provider, &base_url, &api_key).await.ok().and_then(|models| models.into_iter().next()).unwrap_or_default();
    }
    let reported = detect_context_window(&state.client, provider, &base_url, &api_key, &model).await;
    if !model.is_empty() {
        if let Ok(mut windows) = state.context_windows.lock() {
            windows.insert((base_url.clone(), model), (std::time::Instant::now(), reported));
        }
    }
    let window = reported.unwrap_or_else(|| assumed_context_window(provider));
    Ok(compose_budget(window, reported, None, 0))
}

/// JSON schema for the issue list. Constraining the output (vLLM / SGLang
/// "guided decoding") keeps answers compact and always parseable; explanations
/// are not part of it — they are fetched on demand (`explain_issues`), which
/// made checks about three times faster.
fn issues_schema(categories: &[Category]) -> serde_json::Value {
    let ids: Vec<&str> = categories.iter().filter(|c| c.enabled).map(|c| c.id.as_str()).collect();
    serde_json::json!({
        "type": "object",
        "properties": {
            "issues": {
                "type": "array",
                "items": {
                    "type": "object",
                    "properties": {
                        "original": { "type": "string" },
                        "replacement": { "type": "string" },
                        "category": { "type": "string", "enum": ids }
                    },
                    "required": ["original", "replacement", "category"],
                    "additionalProperties": false
                }
            }
        },
        "required": ["issues"],
        "additionalProperties": false
    })
}

/// Called with the answer generated so far while it streams in.
type OnPartial<'a> = &'a (dyn Fn(&str) + Send + Sync);

#[derive(Debug, Deserialize)]
struct StreamChunk {
    #[serde(default)]
    choices: Vec<StreamChoice>,
}

#[derive(Debug, Deserialize)]
struct StreamChoice {
    #[serde(default)]
    delta: StreamDelta,
    #[serde(default)]
    finish_reason: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct StreamDelta {
    #[serde(default)]
    content: Option<String>,
}

/// Reads a server-sent-events completion, calling `on_partial` with the
/// content so far after each network chunk that added to it.
async fn read_stream(
    mut response: reqwest::Response,
    on_partial: OnPartial<'_>,
) -> Result<(String, Option<String>), String> {
    let mut pending: Vec<u8> = Vec::new();
    let mut content = String::new();
    let mut finish_reason = None;
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|e| format!("Could not read backend response: {e}"))?
    {
        pending.extend_from_slice(&chunk);
        let mut grew = false;
        // A newline byte never occurs inside a UTF-8 sequence.
        while let Some(end) = pending.iter().position(|&byte| byte == b'\n') {
            let line: Vec<u8> = pending.drain(..=end).collect();
            let line = String::from_utf8_lossy(&line);
            let Some(data) = line.trim().strip_prefix("data:").map(str::trim) else {
                continue;
            };
            let Ok(event) = serde_json::from_str::<StreamChunk>(data) else {
                continue; // "[DONE]" and keep-alives
            };
            for choice in event.choices.into_iter().take(1) {
                if let Some(text) = choice.delta.content {
                    grew |= !text.is_empty();
                    content.push_str(&text);
                }
                if choice.finish_reason.is_some() {
                    finish_reason = choice.finish_reason;
                }
            }
        }
        if grew {
            on_partial(&content);
        }
    }
    Ok((content, finish_reason))
}

/// Requests that never reached the language model's server.
fn is_connection_error(error: &str) -> bool {
    ["Backend request failed", "Could not read backend response", "Could not list the server's models"]
        .iter()
        .any(|prefix| error.starts_with(prefix))
}

/// One chat completion that should answer with JSON matching `schema`
/// (see `chat_json_once`); the outcome feeds the menu-bar status.
async fn chat_json(
    state: &AppState,
    config: &AppConfig,
    system: &str,
    user: &str,
    schema: serde_json::Value,
    max_tokens: u32,
    on_partial: Option<OnPartial<'_>>,
) -> Result<String, String> {
    let result = chat_json_once(state, config, system, user, schema, max_tokens, on_partial).await;
    let reach = match &result {
        Err(error) if is_connection_error(error) => Reach::Unreachable(error.clone()),
        // Running out of tokens is about this text, not the server.
        Err(error) if !error.contains("token budget") => Reach::Failed(error.clone()),
        _ => Reach::Ok,
    };
    note_reach(state, Server::Model, reach);
    result
}

/// Request fields a server may not know. One it rejects is remembered (per
/// base URL and model) and left out from then on.
const OPTIONAL_PARAMS: [&str; 4] = ["response_format", "chat_template_kwargs", "temperature", "reasoning_effort"];

/// Which optional field a 400/422 answer complains about: the `param` of an
/// OpenAI-style error, else the first sent field its text names. Without a
/// name the JSON schema is the usual suspect (vLLM builds without guided
/// decoding answer so).
fn rejected_param(body: &str, sent: &[&'static str]) -> Option<&'static str> {
    let named = serde_json::from_str::<serde_json::Value>(body)
        .ok()
        .and_then(|value| value["error"]["param"].as_str().map(str::to_string));
    if let Some(param) = named.and_then(|name| sent.iter().copied().find(|sent| *sent == name)) {
        return Some(param);
    }
    let mentions = |param: &str| match param {
        "response_format" => ["response_format", "json_schema", "guided"].iter().any(|word| body.contains(word)),
        other => body.contains(other),
    };
    sent.iter()
        .copied()
        .find(|param| mentions(param))
        .or_else(|| sent.contains(&"response_format").then_some("response_format"))
}

/// One chat completion that should answer with JSON matching `schema`.
/// Optional fields a server rejects are remembered and the request is sent
/// again without them. With `on_partial` the answer is streamed and reported
/// as it grows.
async fn chat_json_once(
    state: &AppState,
    config: &AppConfig,
    system: &str,
    user: &str,
    schema: serde_json::Value,
    max_tokens: u32,
    on_partial: Option<OnPartial<'_>>,
) -> Result<String, String> {
    let endpoint = chat_completions_endpoint(&config.base_url);
    let model = resolve_model(state, config).await?;
    let dialect = config.provider.dialect();
    let unsupported: Vec<&'static str> = {
        let known = state.unsupported_params.lock().map_err(|_| "params mutex poisoned")?;
        OPTIONAL_PARAMS
            .into_iter()
            .filter(|param| known.contains(&(config.base_url.clone(), model.clone(), *param)))
            .collect()
    };
    let wanted = |param: &str| !unsupported.contains(&param);
    let mut request = serde_json::json!({
        "model": model,
        "messages": [
            { "role": "system", "content": system },
            { "role": "user", "content": user },
        ],
    });
    let token_field = if dialect.max_completion_tokens { "max_completion_tokens" } else { "max_tokens" };
    request[token_field] = serde_json::json!(max_tokens);
    let mut sent: Vec<&'static str> = Vec::new();
    if wanted("temperature") {
        request["temperature"] = serde_json::json!(config.temperature);
        sent.push("temperature");
    }
    // Turns off the "thinking" phase of reasoning models (Qwen3 etc.;
    // understood by vLLM, SGLang and llama.cpp). With thinking on, longer
    // texts used the whole token budget and the answers were ~5x slower.
    if dialect.thinking_kwargs && wanted("chat_template_kwargs") {
        request["chat_template_kwargs"] = serde_json::json!({ "enable_thinking": false });
        sent.push("chat_template_kwargs");
    }
    if dialect.low_reasoning && wanted("reasoning_effort") {
        request["reasoning_effort"] = serde_json::json!("low");
        sent.push("reasoning_effort");
    }
    // The eval (src/eval.rs) can add or replace request fields, e.g.
    // EMENDO_EVAL_EXTRA_BODY='{"reasoning_effort":"none"}'.
    #[cfg(test)]
    if let Some(serde_json::Value::Object(extra)) = std::env::var("EMENDO_EVAL_EXTRA_BODY").ok().and_then(|v| serde_json::from_str(&v).ok()) {
        for (key, value) in extra {
            request[key] = value;
        }
    }
    // A null schema asks for plain text (rewrites), not JSON.
    let use_schema = !schema.is_null() && wanted("response_format");
    if use_schema {
        request["response_format"] = serde_json::json!({
            "type": "json_schema",
            "json_schema": { "name": "answer", "schema": schema, "strict": true },
        });
        sent.push("response_format");
    }
    if on_partial.is_some() {
        request["stream"] = serde_json::json!(true);
    }
    let builder = authorize(state.client.post(&endpoint).json(&request), config.provider, &config.api_key);
    let response = builder
        .send()
        .await
        .map_err(|e| format!("Backend request failed: {e}"))?;
    let status = response.status();
    let streamed = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.starts_with("text/event-stream"));
    if let (true, Some(on_partial)) = (status.is_success() && streamed, on_partial) {
        let (content, finish_reason) = read_stream(response, on_partial).await?;
        log!("[emendo] backend-response status={} bytes={} schema={} stream=true", status, content.len(), use_schema);
        let content = content.trim().to_string();
        if content.is_empty() && finish_reason.as_deref() == Some("length") {
            return Err("The model used its whole token budget without answering (is a thinking/reasoning mode enabled?)".into());
        }
        return Ok(content);
    }
    let body = response
        .text()
        .await
        .map_err(|e| format!("Could not read backend response: {e}"))?;
    log!("[emendo] backend-response status={} bytes={} schema={}", status, body.len(), use_schema);
    if status.as_u16() == 400 || status.as_u16() == 422 {
        if let Some(param) = rejected_param(&body, &sent) {
            log!("[emendo] server rejected {param}; retrying without it");
            state
                .unsupported_params
                .lock()
                .map_err(|_| "params mutex poisoned")?
                .insert((config.base_url.clone(), model.clone(), param));
            return Box::pin(chat_json_once(state, config, system, user, schema, max_tokens, on_partial)).await;
        }
    }
    if !status.is_success() {
        return Err(format!("Backend returned {status}: {body}"));
    }
    let completion: ChatCompletionResponse = serde_json::from_str(&body)
        .map_err(|e| format!("Invalid chat completion response: {e}"))?;
    let choice = completion
        .choices
        .first()
        .ok_or("Backend returned no choices")?;
    let content = choice.message.content.as_deref().unwrap_or_default().trim().to_string();
    if content.is_empty() && choice.finish_reason.as_deref() == Some("length") {
        return Err("The model used its whole token budget without answering (is a thinking/reasoning mode enabled?)".into());
    }
    Ok(content)
}

/// The HTTP status of a model-call failure, parsed out of the error string
/// ("Backend returned {status}: …"). Only the caller's explicit status wins
/// over this: callers that know the status pass it explicitly.
fn backend_status(err: &str) -> Option<u16> {
    let rest = err.strip_prefix("Backend returned ")?;
    let digits: String = rest.chars().take_while(|&c| c.is_ascii_digit()).collect();
    digits.parse().ok()
}

/// Reports one failure of a model call: `kind` comes from the caller, the
/// class from the explicit status (or the status parsed out of the error
/// string), the fields from what the caller knows. The error string itself is
/// never sent: it can carry remote/user-derived text.
fn report_failure(kind: &str, status: Option<u16>, err: &str, ms: u64) {
    let status = status.or_else(|| backend_status(err));
    let class = match status {
        Some(code) => telemetry::class::of_status(code),
        None => telemetry::class::of_message(&err).to_string(),
    };
    let mut fields: Vec<(&str, serde_json::Value)> = vec![("ms", serde_json::json!(ms))];
    if let Some(code) = status {
        fields.push(("status", serde_json::json!(code)));
    }
    telemetry::error(kind, &class, &fields);
}

/// Reports a model-request failure (the kind every model call reports under).
fn report_backend_failure(status: Option<u16>, err: &str, ms: u64) {
    report_failure("model-request", status, err, ms);
}

/// A report from a webview (`report_event`): its own uncaught errors and
/// failures, and the extended outcome events. Rust never trusts the webview:
/// every value is validated before anything is sent; the consent filter and
/// the rate limit are applied by the client's gate like for every other
/// event.
#[tauri::command]
fn report_event(kind: String, data: serde_json::Value) {
    match kind.as_str() {
        "webview-error" | "webview-failure" => report_webview_failure(&kind, &data),
        "suggestion-outcome" | "rewrite-outcome" | "verify-verdict" => {
            if data.is_object() {
                telemetry::extended(&kind, data);
            } else {
                log!("[emendo] report-event-dropped kind={kind} reason=non-object");
            }
        }
        telemetry::client::USER_REPORT_KIND => match report_fields(&data) {
            Some(fields) => telemetry::client::user_report(&kind, fields),
            None => log!("[emendo] report-event-dropped kind={kind} reason=non-object"),
        },
        _ => {
            // The kind is named in the log line only when it is a word of its
            // own; the data is never logged.
            if is_report_word(&kind) {
                log!("[emendo] report-event-unknown kind={kind}");
            } else {
                log!("[emendo] report-event-unknown kind=invalid");
            }
        }
    }
}

/// The example a user sends on purpose skips the extended switch, so it
/// carries only what the card's preview showed: these keys, each a string
/// or null (anything else becomes null), the paragraph cut to 2000 chars.
fn report_fields(data: &serde_json::Value) -> Option<serde_json::Value> {
    const KEYS: [&str; 7] = ["segment", "original", "replacement", "reason", "category", "source", "rule"];
    let object = data.as_object()?;
    let mut fields = serde_json::Map::new();
    for key in KEYS {
        let value = match object.get(key).and_then(|value| value.as_str()) {
            Some(text) if key == "segment" => serde_json::Value::String(text.chars().take(2_000).collect()),
            Some(text) => serde_json::Value::String(text.to_string()),
            None => serde_json::Value::Null,
        };
        fields.insert(key.to_string(), value);
    }
    Some(serde_json::Value::Object(fields))
}

/// What a webview may send as a value of its own: a word of
/// `^[A-Za-z0-9_.-]{1,60}$`.
fn is_report_word(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 60
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'-'))
}

/// The webview error and failure reports: keep `site`, `class`, `window`
/// and `name` (words) and `frames` (positions, at most 20 of at most 200
/// characters, home-scrubbed); drop every other value — above all a
/// `message`, which can carry typed text. The event's class is `class` when
/// it is a word, else `name`, else "other".
fn report_webview_failure(kind: &str, data: &serde_json::Value) {
    let Some(object) = data.as_object() else {
        log!("[emendo] report-event-dropped kind={kind} reason=non-object");
        return;
    };
    let word = |key: &str| -> Option<String> {
        object.get(key).and_then(|value| value.as_str()).filter(|value| is_report_word(value)).map(str::to_string)
    };
    let class = word("class").or_else(|| word("name")).unwrap_or_else(|| telemetry::class::OTHER.to_string());
    let mut fields: Vec<(&str, serde_json::Value)> = Vec::new();
    for key in ["site", "class", "window", "name"] {
        if let Some(value) = word(key) {
            fields.push((key, serde_json::json!(value)));
        }
    }
    if let Some(frames) = object.get("frames").and_then(|value| value.as_array()) {
        let frames: Vec<String> = frames
            .iter()
            .filter_map(|frame| frame.as_str())
            .take(20)
            .map(|frame| telemetry::scrub::home(&frame.chars().take(200).collect::<String>()))
            .collect();
        if !frames.is_empty() {
            fields.push(("frames", serde_json::json!(frames)));
        }
    }
    telemetry::error(kind, &class, &fields);
}

/// A problem LanguageTool already reported for the text being checked.
#[derive(Debug, Deserialize)]
struct KnownIssue {
    original: String,
    replacement: String,
}

/// At most this many counter-examples go with a check.
const COUNTER_EXAMPLES: usize = 10;

/// The marked suggestions to show the model as counter-examples: none with
/// `learn_from_wrong` off, else the newest first, one per `original ->
/// replacement` pair, at most `COUNTER_EXAMPLES`.
fn counter_examples(config: &AppConfig) -> Vec<WrongSuggestion> {
    let enabled = match config.learn_from_wrong {
        Some(value) => value,
        None => effective_learn_from_wrong(config, preset_config()),
    };
    if !enabled {
        return Vec::new();
    }
    let mut by_time: Vec<&WrongSuggestion> = config.wrong_suggestions.iter().collect();
    // Stable: equal times keep the list order (oldest first), so newest is last.
    by_time.sort_by(|a, b| a.at.cmp(&b.at));
    let mut seen = std::collections::HashSet::new();
    by_time
        .into_iter()
        .rev()
        .filter(|case| seen.insert((case.original.clone(), case.replacement.clone())))
        .take(COUNTER_EXAMPLES)
        .cloned()
        .collect()
}

/// The counter-examples as the first part of a message to the model; empty
/// without any.
fn counter_example_block(cases: &[WrongSuggestion]) -> String {
    if cases.is_empty() {
        return String::new();
    }
    let mut block = String::from("The user marked these earlier suggestions as wrong. Do not make suggestions of the same kind:\n");
    for (index, case) in cases.iter().enumerate() {
        let sentence: String = if case.sentence.chars().count() > 200 {
            format!("{}…", case.sentence.chars().take(200).collect::<String>())
        } else {
            case.sentence.clone()
        };
        let reason = match case.reason.as_deref() {
            Some("already_correct") => " (the text was already correct)",
            Some("makes_it_wrong") => " (the correction made it wrong)",
            Some("style") => " (does not fit the user's style)",
            _ => "",
        };
        block.push_str(&format!(
            "{}. In {}: {} -> {}{reason}\n",
            index + 1,
            serde_json::to_string(&sentence).unwrap_or_default(),
            serde_json::to_string(&case.original).unwrap_or_default(),
            serde_json::to_string(&case.replacement).unwrap_or_default(),
        ));
    }
    block.push('\n');
    block
}

/// The user message: problems already reported, the document around the text
/// (the separators next to it kept) with the text marked in it, then the
/// text. Listing the problems keeps the model from repeating LanguageTool's
/// findings, which made its answers about half as long (and as slow). The
/// context lets it judge a list item or a "du" by the rest of the document:
/// checked on their own, list items were taken for broken sentences and
/// capitalized, and a "Sie" in a mail that says "du" went unnoticed.
fn check_message(text: &str, known: &[KnownIssue], wrong: &[WrongSuggestion], before: &str, after: &str) -> String {
    if known.is_empty() && wrong.is_empty() && before.trim().is_empty() && after.trim().is_empty() {
        return text.to_string();
    }
    let mut message = counter_example_block(wrong);
    if !known.is_empty() {
        message.push_str("Already reported by a spell checker (do not report these again):\n");
        for issue in known {
            message.push_str(&format!(
                "- {} -> {}\n",
                serde_json::to_string(&issue.original).unwrap_or_default(),
                serde_json::to_string(&issue.replacement).unwrap_or_default()
            ));
        }
        message.push('\n');
    }
    if !before.trim().is_empty() || !after.trim().is_empty() {
        // The text in its place, not a placeholder: with "[TEXT]" on a line
        // of its own the model took "danke" after "Hi Jonas," for a sentence
        // start and "Mit freundlichen Grüßen" for one missing its comma.
        message.push_str(&format!(
            "Document (for context; check only the part marked with ⟦ ⟧):\n<<<\n{}⟦{text}⟧{}\n>>>\n\n",
            before.trim_start(),
            after.trim_end()
        ));
    }
    message.push_str("Text:\n");
    message.push_str(text);
    message
}

/// The issue objects already complete in a JSON answer that is still being
/// generated: `{"issues":[{…},{…},{"orig` gives the first two.
fn complete_issues(partial: &str) -> Vec<Issue> {
    let Some(array) = partial.find('[') else {
        return Vec::new();
    };
    let mut issues = Vec::new();
    let (mut depth, mut in_string, mut escaped, mut start) = (0usize, false, false, None);
    for (offset, ch) in partial[array + 1..].char_indices() {
        let index = array + 1 + offset;
        if in_string {
            match ch {
                _ if escaped => escaped = false,
                '\\' => escaped = true,
                '"' => in_string = false,
                _ => {}
            }
            continue;
        }
        match ch {
            '"' => in_string = true,
            '{' => {
                if depth == 0 {
                    start = Some(index);
                }
                depth += 1;
            }
            '}' => {
                depth = depth.saturating_sub(1);
                if let (0, Some(from)) = (depth, start) {
                    start = None;
                    let object = &partial[from..=index];
                    let parsed = serde_json::from_str::<Issue>(object)
                        .or_else(|_| serde_json::from_str::<Issue>(&escape_control_characters(object)));
                    if let Ok(issue) = parsed {
                        issues.push(issue);
                    }
                }
            }
            ']' if depth == 0 => break,
            _ => {}
        }
    }
    issues
}

/// Suggestions of a check that is still running, for the main window.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct PartialCheck {
    request_id: u64,
    issues: Vec<Issue>,
}

/// Checks `text`. `request_id` lets the frontend cancel the request with
/// `cancel_check` once the text it was about is gone (the user kept typing);
/// dropping the HTTP request also makes the server stop generating. With a
/// request id the answer is streamed: each suggestion is sent to the main
/// window as `check-partial` as soon as the model has written it.
#[tauri::command]
async fn check_text(
    text: String,
    request_id: Option<u64>,
    known: Option<Vec<KnownIssue>>,
    before: Option<String>,
    after: Option<String>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<Analysis, String> {
    if text.trim().is_empty() {
        return Ok(Analysis { issues: Vec::new() });
    }
    let config = state
        .config
        .lock()
        .map_err(|_| "config mutex poisoned")?
        .clone();
    log!(
        "[emendo] check-text chars={} context={}+{} request={:?}",
        text.chars().count(),
        before.as_deref().map_or(0, |b| b.chars().count()),
        after.as_deref().map_or(0, |a| a.chars().count()),
        request_id
    );
    let (abort, registration) = futures_util::future::AbortHandle::new_pair();
    if let Some(id) = request_id {
        state.requests.lock().map_err(|_| "request mutex poisoned")?.insert(id, abort);
    }
    let system = system_prompt(&config.categories);
    let message = dated(
        check_message(
            &text,
            known.as_deref().unwrap_or_default(),
            &counter_examples(&config),
            before.as_deref().unwrap_or_default(),
            after.as_deref().unwrap_or_default(),
        ),
        now_for_model().as_deref(),
    );
    let reported = std::sync::atomic::AtomicUsize::new(0);
    let on_partial = |content: &str| {
        let Some(request_id) = request_id else {
            return;
        };
        let issues = complete_issues(content);
        if issues.len() <= reported.swap(issues.len(), std::sync::atomic::Ordering::Relaxed) {
            return;
        }
        let mut issues = resolve_issues(&text, issues);
        for issue in &mut issues {
            issue.category = normalize_category(issue.category.as_deref(), &config.categories);
        }
        log!("[emendo] check-partial request={request_id} issues={}", issues.len());
        let _ = app.emit_to("main", "check-partial", PartialCheck { request_id, issues });
    };
    let started = std::time::Instant::now();
    let request = chat_json(
        &state,
        &config,
        &system,
        &message,
        issues_schema(&config.categories),
        // Room for many issues in a long chunk; a cut-off answer is invalid JSON.
        (256 + text.chars().count() as u32).min(4096),
        Some(&on_partial),
    );
    let result = futures_util::future::Abortable::new(request, registration).await;
    if let Some(id) = request_id {
        if let Ok(mut requests) = state.requests.lock() {
            requests.remove(&id);
        }
    }
    let ms = started.elapsed().as_millis() as u64;
    let content = match result {
        Ok(Ok(content)) => content,
        Ok(Err(error)) => {
            report_backend_failure(None, &error, ms);
            return Err(error);
        }
        Err(_) => {
            log!("[emendo] check-cancelled request={:?}", request_id);
            return Err("cancelled".into());
        }
    };
    let mut analysis = match parse_analysis(&content) {
        Ok(analysis) => analysis,
        Err(error) => {
            telemetry::error("model-request", telemetry::class::SCHEMA, &[("ms", serde_json::json!(ms))]);
            return Err(error);
        }
    };
    let reported = analysis.issues.len();
    analysis.issues = resolve_issues(&text, analysis.issues);
    for issue in &mut analysis.issues {
        issue.category = normalize_category(issue.category.as_deref(), &config.categories);
    }
    if analysis.issues.len() != reported {
        let dropped = reported - analysis.issues.len();
        log!(
            "[emendo] dropped-issues count={} (original not found or no-op)",
            dropped
        );
        telemetry::warning("dropped-issues", "not-found", &[("count", serde_json::json!(dropped))]);
    }
    log!("[emendo] analysis-complete issues={}", analysis.issues.len());
    Ok(analysis)
}

/// System prompt of a rewrite; the mode's instruction comes with the text.
const REWRITE_SYSTEM: &str = "You are a careful editor. Rewrite the user's text as the instruction says. \
Answer with the rewritten text only: no quotation marks around it, no preamble, no explanation, no markdown. \
Keep the paragraph breaks, names, numbers, links and the meaning. \
Answer in the language of the text, not in the language of the instruction: the instruction is often written \
in the user's interface language, and that alone is no request to translate. Only an instruction that names \
a target language asks for a translation.";

/// The message of a rewrite. Its paragraph breaks are \n: Word and Outlook
/// end paragraphs with a lone \r, which models do not read as a break, so
/// they answered with one paragraph. The card writes the field's own breaks
/// back (`matchLineBreaks` in rewrite.js).
///
/// When the text's language is clear, the message names it: Gemma
/// answered an English text in German when the instruction was German (the
/// built-in modes are, in a German interface), in 8 of 9 rephrasings on
/// 2026-12-09 and in every replay; the system prompt's rule alone did not
/// hold for short texts, the named language did in 60 of 60 (translations
/// included).
fn rewrite_message(text: &str, instruction: &str, codes: &[String]) -> String {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let hint = text_language(&text, codes)
        .map(|language| format!("\nThe text is in {language}. Unless the instruction asks for a translation, write the result in {language}."))
        .unwrap_or_default();
    format!("Instruction: {}{hint}\n\nText:\n{}", instruction.trim(), text)
}

/// The English name of the text's language among the user's (`codes`),
/// when its short function words and letters say so clearly (at least two
/// hints, three times as many as for any other of them); else `None`.
fn text_language(text: &str, codes: &[String]) -> Option<&'static str> {
    let candidates = languages::of(&text_languages_of(codes));
    languages::detect(text, &candidates, languages::Margin::Clear).map(|language| language.name)
}

/// The rewrite without what models add despite being told not to: a code
/// fence around it, or quotation marks around the whole answer that the
/// input did not have.
fn clean_rewrite(answer: &str, input: &str) -> String {
    let mut text = answer.trim();
    if let Some(inner) = text.strip_prefix("```") {
        // Drop the fence line (with its language tag) and the closing fence.
        let inner = inner.split_once('\n').map_or("", |(_, rest)| rest);
        text = inner.trim_end().strip_suffix("```").unwrap_or(inner).trim();
    }
    let input = input.trim();
    for (open, close) in [('"', '"'), ('„', '“'), ('“', '”'), ('«', '»'), ('»', '«')] {
        let quoted = text.len() > 1 && text.starts_with(open) && text.ends_with(close);
        if quoted && !(input.starts_with(open) && input.ends_with(close)) {
            text = text[open.len_utf8()..text.len() - close.len_utf8()].trim();
            break;
        }
    }
    text.to_string()
}

/// A rewrite that is still being generated, for the overlay.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct PartialRewrite {
    request_id: u64,
    text: String,
}

/// Rewrites the selected `text` as `instruction` says (a mode's prompt, or
/// what the user typed). The answer is streamed to the overlay as
/// `rewrite-partial`; `cancel_check` with the request id stops it. `fresh`
/// (the card's "try again") samples more freely, so the answer differs.
#[tauri::command]
async fn rewrite_text(
    text: String,
    instruction: String,
    request_id: u64,
    fresh: Option<bool>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<String, String> {
    if text.trim().is_empty() {
        return Ok(text);
    }
    log!("[emendo] rewrite chars={} request={request_id}", text.chars().count());
    // The user's languages and the UI's: the ones a text to rewrite is in.
    let mut codes = state.config.lock().map_err(|_| "config mutex poisoned")?.text_languages.clone();
    codes.push(i18n::language().to_string());
    let message = rewrite_message(&text, &instruction, &codes);
    // A translation can be longer than the text; tokens are fewer than chars.
    let max_tokens = (256 + 2 * text.chars().count() as u32).min(8192);
    stream_rewrite(&app, &state, request_id, fresh, REWRITE_SYSTEM, message, &text, max_tokens, "rewrite").await
}

/// System prompt of *Compose*: the selection is a note of what to write, the
/// field's text around it the context.
const COMPOSE_SYSTEM: &str = "You are a writing assistant inside the user's text field: an email, a chat message or a document. \
The user wrote a note into the text and selected it: an instruction or a rough draft of what should stand there \
(for example \"reply briefly: Tuesday works, ask for the agenda\" or a few bullet points). \
Write the text that replaces the note, ready to send or keep. \
Use the rest of the field as context: in an email the message being replied to (often quoted below), who wrote it, \
names, dates and what was asked. Take facts only from the note and the context; do not invent commitments, numbers or dates. \
Fit the text into its place: no greeting or sign-off that the text around the note already has, no subject line, \
do not repeat the quoted message. Match the register of the conversation (formal or informal address). \
Write in the language of the conversation around the note; with no context, in the note's language; \
if the note names a language, in that one. \
Answer with the new text only: no preamble, no explanation, no quotation marks around it, no markdown.";

/// Where the note stands in the context given to the model.
const COMPOSE_MARKER: &str = "[[NOTE]]";

/// The message of a compose request: the note, then the field's text with
/// the note's place marked (the overlay puts `COMPOSE_MARKER` there).
fn compose_message(note: &str, context: Option<&str>) -> String {
    let lines = |text: &str| text.replace("\r\n", "\n").replace('\r', "\n");
    let note = lines(note.trim());
    match context.map(str::trim).filter(|context| !context.is_empty() && context.trim() != COMPOSE_MARKER) {
        Some(context) => format!(
            "Note (what to write):\n{note}\n\nText of the field, the note's place marked as {COMPOSE_MARKER}:\n{}",
            lines(context)
        ),
        None => format!("Note (what to write):\n{note}\n\nThe field holds no other text."),
    }
}

/// *Compose*: writes the text a `note` (the selection) asks for, with
/// `context` (the field's text, the note's place marked) to go by. Streamed
/// and cancelled like `rewrite_text`.
#[tauri::command]
async fn compose_text(
    note: String,
    context: Option<String>,
    request_id: u64,
    fresh: Option<bool>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<String, String> {
    if note.trim().is_empty() {
        return Ok(note);
    }
    let message = compose_message(&note, context.as_deref());
    let config = state.config.lock().map_err(|_| "config mutex poisoned")?.clone();
    let budget = compose_budget_for(&state, &config, note.chars().count() as u32).await;
    log!(
        "[emendo] compose chars={} context={} budget={} window={} reported={} manual={} request={request_id}",
        note.chars().count(),
        context.as_deref().map_or(0, |context| context.chars().count()),
        budget.chars,
        budget.window,
        budget.reported.is_some(),
        budget.manual
    );
    stream_rewrite(&app, &state, request_id, fresh, COMPOSE_SYSTEM, message, &note, budget.max_tokens, "compose").await
}

/// Asks the model for a rewrite or a composed text and streams it to the
/// overlay (`rewrite-partial`). `input` is what quotation marks the model
/// adds are judged against (see `clean_rewrite`).
#[allow(clippy::too_many_arguments)]
async fn stream_rewrite(
    app: &AppHandle,
    state: &State<'_, AppState>,
    request_id: u64,
    fresh: Option<bool>,
    system: &str,
    message: String,
    input: &str,
    max_tokens: u32,
    label: &str,
) -> Result<String, String> {
    let mut config = state.config.lock().map_err(|_| "config mutex poisoned")?.clone();
    if fresh.unwrap_or(false) {
        config.temperature = config.temperature.max(0.7);
    }
    let (abort, registration) = futures_util::future::AbortHandle::new_pair();
    state.requests.lock().map_err(|_| "request mutex poisoned")?.insert(request_id, abort);
    let on_partial = |content: &str| {
        let partial = PartialRewrite { request_id, text: clean_rewrite(content, input) };
        let _ = app.emit_to("overlay", "rewrite-partial", partial);
    };
    let message = dated(message, now_for_model().as_deref());
    let started = std::time::Instant::now();
    let request = chat_json(state, &config, system, &message, serde_json::Value::Null, max_tokens, Some(&on_partial));
    let result = futures_util::future::Abortable::new(request, registration).await;
    if let Ok(mut requests) = state.requests.lock() {
        requests.remove(&request_id);
    }
    let ms = started.elapsed().as_millis() as u64;
    match result {
        Ok(Ok(content)) => Ok(clean_rewrite(&content, input)),
        Ok(Err(error)) => {
            report_failure(&format!("{label}-request"), None, &error, ms);
            Err(error)
        }
        Err(_) => {
            log!("[emendo] {label}-cancelled request={request_id}");
            Err("cancelled".into())
        }
    }
}

/// LanguageTool's check endpoint for a configured server URL, which may be
/// given with or without the `/v2` API path.
fn languagetool_endpoint(base_url: &str) -> String {
    let base = base_url.trim().trim_end_matches('/');
    let base = base.strip_suffix("/check").unwrap_or(base);
    if base.ends_with("/v2") {
        format!("{base}/check")
    } else {
        format!("{base}/v2/check")
    }
}

/// The user's languages (`text_languages`), known codes only, in the order
/// of `languages::EU`; the default ones when none is left.
fn text_languages_of(codes: &[String]) -> Vec<String> {
    let known: Vec<String> = languages::of(codes).iter().map(|language| language.code.to_string()).collect();
    if known.is_empty() {
        default_text_languages()
    } else {
        known
    }
}

/// What LanguageTool is asked to check a text as.
#[derive(Debug, PartialEq, Eq)]
enum LanguageToolLanguage {
    /// The text is in this language (LanguageTool's code, e.g. "de-DE").
    Named(&'static str),
    /// No clear hint: LanguageTool detects it, preferring the user's languages.
    Auto,
    /// The text is in one of the user's languages that LanguageTool does
    /// not check (e.g. Finnish): no request.
    Unchecked,
}

/// The language a LanguageTool check names: the one of the user's languages
/// the text's words and letters point to (see `languages::detect`), or
/// `Auto` when they give no hint or tie. LanguageTool's own detection took
/// German lists of names and codes for Dutch or Catalan ("Schutzhütten" →
/// "Schuilhutten"), and on its own takes "Hi Vera," for Catalan.
fn languagetool_language(text: &str, codes: &[String]) -> LanguageToolLanguage {
    let candidates = languages::of(&text_languages_of(codes));
    match languages::detect(text, &candidates, languages::Margin::Plurality) {
        Some(language) => language.languagetool.map_or(LanguageToolLanguage::Unchecked, LanguageToolLanguage::Named),
        None => LanguageToolLanguage::Auto,
    }
}

/// Whether a LanguageTool language code ("de-DE", "fr") is one of the
/// user's languages; findings in any other language are not shown.
fn expected_language(code: &str, codes: &[String]) -> bool {
    languages::by_code(code).is_some_and(|language| text_languages_of(codes).iter().any(|own| own == language.code))
}

#[derive(Debug, Deserialize)]
struct LanguageToolResponse {
    #[serde(default)]
    matches: Vec<LanguageToolMatch>,
    /// The language the text was checked in (named or detected).
    #[serde(default)]
    language: Option<LanguageToolDetected>,
}

#[derive(Debug, Deserialize)]
struct LanguageToolDetected {
    #[serde(default)]
    code: String,
}

#[derive(Debug, Deserialize)]
struct LanguageToolMatch {
    #[serde(default)]
    message: String,
    /// UTF-16 offsets (Java string indices), like the Accessibility API.
    offset: usize,
    length: usize,
    #[serde(default)]
    replacements: Vec<LanguageToolReplacement>,
    rule: LanguageToolRule,
}

#[derive(Debug, Deserialize)]
struct LanguageToolReplacement {
    value: String,
}

#[derive(Debug, Deserialize)]
struct LanguageToolRule {
    #[serde(default)]
    id: String,
    #[serde(default, rename = "issueType")]
    issue_type: String,
}

/// How many of LanguageTool's further suggestions the model sees when it
/// judges a finding.
const LANGUAGETOOL_ALTERNATIVES: usize = 4;

/// LanguageTool marks suggestions in its messages as
/// `<suggestion>…</suggestion>`; shown as quotes instead.
fn languagetool_message(message: &str) -> String {
    message.replace("<suggestion>", "“").replace("</suggestion>", "”")
}

/// Turns LanguageTool's matches into issues of the configured categories:
/// style findings go to "style", everything else (spelling, grammar,
/// punctuation, typography) to "correctness". Matches whose category is not
/// enabled, or that offer no replacement, are left out, and all of them when
/// LanguageTool checked the text in none of the user's languages (`codes`).
fn languagetool_issues(text: &str, response: LanguageToolResponse, categories: &[Category], codes: &[String]) -> Vec<Issue> {
    // Detected as another language: its findings would "correct" the text
    // into that language.
    if let Some(code) = response.language.as_ref().map(|language| language.code.as_str()) {
        if !code.is_empty() && !expected_language(code, codes) {
            log!("[emendo] languagetool-language-dropped code={code} matches={}", response.matches.len());
            return Vec::new();
        }
    }
    let enabled = |id: &str| categories.iter().any(|c| c.enabled && c.id == id);
    let units: Vec<u16> = text.encode_utf16().collect();
    let mut issues: Vec<Issue> = response
        .matches
        .into_iter()
        .filter_map(|m| {
            let end = m.offset.checked_add(m.length)?;
            // A span cut through a surrogate pair is not valid text.
            let original = String::from_utf16(units.get(m.offset..end)?).ok()?;
            let mut suggestions = m.replacements.into_iter().map(|r| r.value);
            let replacement = suggestions.next()?;
            let mut alternatives: Vec<String> = Vec::new();
            for value in suggestions {
                if alternatives.len() == LANGUAGETOOL_ALTERNATIVES {
                    break;
                }
                if value != original && value != replacement && !alternatives.contains(&value) {
                    alternatives.push(value);
                }
            }
            let category = match m.rule.issue_type.as_str() {
                "style" | "register" => "style",
                _ => "correctness",
            };
            if original == replacement || !enabled(category) {
                return None;
            }
            Some(Issue {
                start: m.offset,
                end,
                original,
                message: languagetool_message(&m.message),
                replacement: Some(replacement),
                alternatives,
                category: Some(category.into()),
                source: Some("languagetool".into()),
                spelling: m.rule.issue_type == "misspelling",
                rule: Some(m.rule.id),
            })
        })
        .collect();
    issues.sort_by_key(|issue| issue.start);
    // Overlapping matches cannot both be applied; keep the first.
    let mut last_end = 0;
    issues.retain(|issue| {
        let keep = issue.start >= last_end;
        if keep {
            last_end = issue.end;
        }
        keep
    });
    issues
}

/// Checks `text` with the configured LanguageTool server. Fast (rule-based),
/// so it runs alongside the model's check and is not cancellable.
#[tauri::command]
async fn check_languagetool(text: String, state: State<'_, AppState>) -> Result<Analysis, String> {
    let config = state.config.lock().map_err(|_| "config mutex poisoned")?.clone();
    if !config.languagetool_enabled || config.languagetool_url.trim().is_empty() {
        return Err("LanguageTool is turned off".into());
    }
    if text.trim().is_empty() {
        return Ok(Analysis { issues: Vec::new() });
    }
    let result = languagetool_request(&state, &config, &text).await;
    let reach = match &result {
        Ok(_) => Reach::Ok,
        Err(error) if error.starts_with("LanguageTool request failed") || error.starts_with("Could not read LanguageTool") => {
            Reach::Unreachable(error.clone())
        }
        Err(error) => Reach::Failed(error.clone()),
    };
    note_reach(&state, Server::LanguageTool, reach);
    result
}

/// Languages LanguageTool has variants of; for the others it refuses a
/// preferred variant.
const LANGUAGETOOL_VARIANT_LANGUAGES: &[&str] = &["de", "en", "pt"];

/// The form a LanguageTool check sends: the text, its language (see
/// `languagetool_language`) and the rules the user turned off. `None` when
/// LanguageTool cannot check the text: it is in one of the user's languages
/// LanguageTool does not know, or none of them is one it knows.
fn languagetool_form(config: &AppConfig, text: &str) -> Option<Vec<(&'static str, String)>> {
    let own: Vec<&languages::Language> =
        languages::of(&text_languages_of(&config.text_languages)).into_iter().filter(|language| language.languagetool.is_some()).collect();
    if own.is_empty() {
        return None;
    }
    let mut form = vec![("text", text.to_string())];
    match languagetool_language(text, &config.text_languages) {
        LanguageToolLanguage::Unchecked => return None,
        LanguageToolLanguage::Named(code) => form.push(("language", code.to_string())),
        // Only with "auto": LanguageTool refuses preferred variants when
        // the language is named. Short paragraphs ("Hi Vera,") are too
        // little to detect a language from; preferring the user's settles
        // such cases, while longer text in another language is still
        // recognised as such (and dropped, see `languagetool_issues`).
        LanguageToolLanguage::Auto => {
            form.push(("language", "auto".to_string()));
            let variants: Vec<&str> = own
                .iter()
                .filter(|language| LANGUAGETOOL_VARIANT_LANGUAGES.contains(&language.code))
                .filter_map(|language| language.languagetool)
                .collect();
            if !variants.is_empty() {
                form.push(("preferredVariants", variants.join(",")));
            }
            form.push(("preferredLanguages", own.iter().map(|language| language.code).collect::<Vec<_>>().join(",")));
        }
    }
    if !config.disabled_rules.is_empty() {
        form.push(("disabledRules", config.disabled_rules.join(",")));
    }
    Some(form)
}

async fn languagetool_request(state: &AppState, config: &AppConfig, text: &str) -> Result<Analysis, String> {
    let Some(form) = languagetool_form(config, text) else {
        log!("[emendo] languagetool-skipped chars={} reason=language", text.chars().count());
        return Ok(Analysis { issues: Vec::new() });
    };
    let started = std::time::Instant::now();
    let response = state
        .client
        .post(languagetool_endpoint(&config.languagetool_url))
        .timeout(std::time::Duration::from_secs(20))
        .form(&form)
        .send()
        .await;
    let response = match response {
        Ok(response) => response,
        Err(e) => {
            telemetry::error("languagetool-request", telemetry::class::of_reqwest(&e), &[("ms", serde_json::json!(started.elapsed().as_millis() as u64))]);
            return Err(format!("LanguageTool request failed: {e}"));
        }
    };
    let status = response.status();
    let body = match response.text().await {
        Ok(body) => body,
        Err(e) => {
            telemetry::error("languagetool-request", telemetry::class::of_reqwest(&e), &[("ms", serde_json::json!(started.elapsed().as_millis() as u64))]);
            return Err(format!("Could not read LanguageTool response: {e}"));
        }
    };
    if !status.is_success() {
        telemetry::error(
            "languagetool-request",
            telemetry::class::of_status(status.as_u16()).as_str(),
            &[("ms", serde_json::json!(started.elapsed().as_millis() as u64)), ("status", serde_json::json!(status.as_u16()))],
        );
        return Err(format!("LanguageTool returned {status}: {}", body.chars().take(200).collect::<String>()));
    }
    let parsed: LanguageToolResponse = match serde_json::from_str(&body) {
        Ok(parsed) => parsed,
        Err(e) => {
            telemetry::error("languagetool-request", telemetry::class::JSON, &[("ms", serde_json::json!(started.elapsed().as_millis() as u64))]);
            return Err(format!("Invalid LanguageTool response: {e}"));
        }
    };
    let issues = languagetool_issues(text, parsed, &config.categories, &config.text_languages);
    log!(
        "[emendo] languagetool chars={} issues={} ms={} rules={}",
        text.chars().count(),
        issues.len(),
        started.elapsed().as_millis(),
        issues.iter().filter_map(|issue| issue.rule.as_deref()).collect::<Vec<_>>().join(",")
    );
    Ok(Analysis { issues })
}

/// Identifies the LanguageTool configuration, so its cached results are only
/// reused for the same server and categories. Empty when it is turned off.
fn languagetool_fingerprint_of(config: &AppConfig) -> String {
    if !config.languagetool_enabled || config.languagetool_url.trim().is_empty() {
        return String::new();
    }
    let enabled: Vec<&str> = config.categories.iter().filter(|c| c.enabled).map(|c| c.id.as_str()).collect();
    // The rules the user turned off change the findings too.
    let mut disabled = config.disabled_rules.clone();
    disabled.sort();
    // "lang": the language is named (languagetool_language), not detected:
    // findings cached before are not reused. Another choice of languages
    // names other ones.
    let source = format!(
        "{}\n{}\n{}\nlang:{}",
        languagetool_endpoint(&config.languagetool_url),
        enabled.join(","),
        disabled.join(","),
        text_languages_of(&config.text_languages).join(",")
    );
    format!("{:016x}", fnv1a(&source))
}

#[tauri::command]
fn languagetool_fingerprint(state: State<'_, AppState>) -> Result<String, String> {
    let config = state.config.lock().map_err(|_| "config mutex poisoned")?.clone();
    Ok(languagetool_fingerprint_of(&config))
}

/// Bump when the request format changes in a way that changes results.
const PROMPT_VERSION: &str = "5";

/// FNV-1a: a stable hash (unlike std's DefaultHasher) for persisted keys.
fn fnv1a(text: &str) -> u64 {
    text.bytes().fold(0xcbf29ce484222325, |hash, byte| {
        (hash ^ byte as u64).wrapping_mul(0x100000001b3)
    })
}

/// Identifies everything that shapes a result — server, model, prompts — so
/// cached results are only reused for the same configuration. The prompt
/// text itself never leaves the machine; only this fingerprint does.
fn prompt_fingerprint_of(config: &AppConfig) -> String {
    // With LanguageTool on, the model is told not to repeat its findings, so
    // its results are incomplete without them.
    let languagetool = config.languagetool_enabled && !config.languagetool_url.trim().is_empty();
    let source = format!(
        "{PROMPT_VERSION}\n{}\n{}\n{}\n{languagetool}",
        config.base_url.trim_end_matches('/'),
        config.model,
        system_prompt(&config.categories)
    );
    format!("{:016x}", fnv1a(&source))
}

#[tauri::command]
fn prompt_fingerprint(state: State<'_, AppState>) -> Result<String, String> {
    let config = state.config.lock().map_err(|_| "config mutex poisoned")?.clone();
    Ok(prompt_fingerprint_of(&config))
}

fn result_cache_path(app: &AppHandle) -> Result<PathBuf, String> {
    let dir = app.path().app_cache_dir().map_err(|e| e.to_string())?;
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir.join("results.json"))
}

/// Results of earlier sessions, so reopening a document costs no requests.
/// Keys are hashes; the values hold the suggested snippets, not whole texts.
#[tauri::command]
fn load_result_cache(app: AppHandle) -> Result<String, String> {
    match fs::read_to_string(result_cache_path(&app)?) {
        Ok(json) => Ok(json),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok("[]".into()),
        Err(error) => Err(error.to_string()),
    }
}

#[tauri::command]
fn save_result_cache(app: AppHandle, data: String) -> Result<(), String> {
    fs::write(result_cache_path(&app)?, data).map_err(|e| e.to_string())
}

#[tauri::command]
fn cancel_check(state: State<'_, AppState>, request_id: u64) {
    if let Some(abort) = state.requests.lock().ok().and_then(|mut r| r.remove(&request_id)) {
        abort.abort();
    }
}

#[derive(Debug, Deserialize)]
struct ExplainItem {
    /// The sentence or paragraph the suggestion is in.
    context: String,
    original: String,
    replacement: String,
}

#[derive(Debug, Deserialize)]
struct Explanations {
    #[serde(default)]
    explanations: Vec<String>,
}

/// Short explanations for suggestions, fetched only when a card shows them.
#[tauri::command]
async fn explain_issues(items: Vec<ExplainItem>, state: State<'_, AppState>) -> Result<Vec<String>, String> {
    if items.is_empty() {
        return Ok(Vec::new());
    }
    let config = state.config.lock().map_err(|_| "config mutex poisoned")?.clone();
    let mut user = String::new();
    for (index, item) in items.iter().enumerate() {
        let context: String = item.context.chars().take(600).collect();
        user.push_str(&format!(
            "{}. Text: {}\n   Change: {:?} -> {:?}\n",
            index + 1,
            context,
            item.original,
            item.replacement
        ));
    }
    let system = "You explain writing corrections. For each numbered change, write one short sentence \
(at most 15 words) saying why the change improves the text. Write in the language of the text. \
Return compact JSON: {\"explanations\":[\"...\"]} with exactly one entry per change, in order.";
    let schema = serde_json::json!({
        "type": "object",
        "properties": {
            "explanations": {
                "type": "array",
                "items": { "type": "string" },
                "minItems": items.len(),
                "maxItems": items.len()
            }
        },
        "required": ["explanations"],
        "additionalProperties": false
    });
    let started = std::time::Instant::now();
    let content = match chat_json(&state, &config, system, &user, schema, 60 + 50 * items.len() as u32, None).await {
        Ok(content) => content,
        Err(error) => {
            report_backend_failure(None, &error, started.elapsed().as_millis() as u64);
            return Err(error);
        }
    };
    let cleaned = content.trim().trim_start_matches("```json").trim_start_matches("```").trim_end_matches("```").trim();
    let mut explanations = match serde_json::from_str::<Explanations>(cleaned)
        .or_else(|_| serde_json::from_str::<Explanations>(&escape_control_characters(cleaned)))
    {
        Ok(explanations) => explanations.explanations,
        Err(e) => {
            telemetry::error("model-request", telemetry::class::SCHEMA, &[("ms", serde_json::json!(started.elapsed().as_millis() as u64))]);
            return Err(format!("Invalid explanations: {e}"));
        }
    };
    explanations.resize(items.len(), String::new());
    Ok(explanations)
}

/// A LanguageTool finding for the model to judge.
#[derive(Debug, Deserialize)]
struct Finding {
    original: String,
    replacement: String,
    /// LanguageTool's further suggestions, in its order.
    #[serde(default)]
    alternatives: Vec<String>,
    /// LanguageTool's explanation.
    #[serde(default)]
    message: String,
    /// LanguageTool's rule ID, for the log.
    #[serde(default)]
    rule: String,
    /// A word the spell checker does not know.
    #[serde(default)]
    spelling: bool,
}

/// The model's verdict on a finding.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Verdict {
    /// The text is right as written (a name, a salutation, a rule that
    /// misfired…): the finding is dropped.
    ok: bool,
    /// For a real error, the correction that fits the context.
    #[serde(default)]
    replacement: String,
}

#[derive(Debug, Deserialize)]
struct Verdicts {
    #[serde(default)]
    findings: Vec<Verdict>,
}

const VERIFY_PROMPT: &str = "A rule-based checker (LanguageTool) flagged passages of the user's text. For each \
numbered finding, decide from the context whether it is a real error. Such checkers often misfire: on names of \
people, places, organisations and products, technical terms, abbreviations, code and deliberately used foreign \
words; on salutations, sign-offs, addresses, lists and headings; on text in another language than the rule's; and \
with rules that ignore the context or only state a preference. An agreement finding on \"der\", \"die\" or \"das\" \
followed by a noun is a false alarm when the word is a pronoun: when \"er\", \"sie\" or \"es\" can stand in its \
place without changing the sentence (\"ob die Zeit hat\" -> \"ob sie Zeit hat\"; \"weil das Spaß macht\" -> \"weil \
es Spaß macht\"), answer ok. Only when no pronoun fits is it an article to correct. A finding is real only if a \
careful editor would change the text; an unknown word is wrong only if it misspells an existing word or name, or is the wrong \
language's spelling (e.g. English \"Author\" in a German sentence). Return compact JSON: \
{\"findings\":[{\"ok\":true,\"replacement\":\"\"}]} with exactly one entry per finding, in order. `ok` is true \
when the text is right as written. For a real error, `replacement` replaces the flagged passage: the checker's \
suggestion if it fits the context, otherwise a better one; for a passage that is right it is empty. \
Findings of the same kind as suggestions the user marked as wrong are not real errors.";

/// The text, then the numbered findings with the checker's suggestions and explanations.
fn verify_message(text: &str, findings: &[Finding], wrong: &[WrongSuggestion]) -> String {
    let mut message = counter_example_block(wrong);
    message.push_str(&format!("Text:\n{}\n\nFindings:\n", text.chars().take(2_000).collect::<String>()));
    for (index, finding) in findings.iter().enumerate() {
        let reason = if finding.spelling { "unknown word" } else { finding.message.as_str() };
        let suggestions = std::iter::once(&finding.replacement)
            .chain(&finding.alternatives)
            .map(|value| serde_json::to_string(value).unwrap_or_default())
            .collect::<Vec<_>>()
            .join(" or ");
        message.push_str(&format!(
            "{}. {} -> {} ({})\n",
            index + 1,
            serde_json::to_string(&finding.original).unwrap_or_default(),
            suggestions,
            reason.trim()
        ));
    }
    message
}

/// Asks the model which of LanguageTool's findings are real errors in
/// context, so false alarms (names, salutations, rules that misfire) are not
/// shown. One short answer per segment, much faster than a check.
#[tauri::command]
async fn verify_findings(
    text: String,
    findings: Vec<Finding>,
    state: State<'_, AppState>,
) -> Result<Vec<Verdict>, String> {
    if findings.is_empty() {
        return Ok(Vec::new());
    }
    let config = state.config.lock().map_err(|_| "config mutex poisoned")?.clone();
    let schema = serde_json::json!({
        "type": "object",
        "properties": {
            "findings": {
                "type": "array",
                "items": {
                    "type": "object",
                    "properties": {
                        "ok": { "type": "boolean" },
                        "replacement": { "type": "string" }
                    },
                    "required": ["ok", "replacement"],
                    "additionalProperties": false
                },
                "minItems": findings.len(),
                "maxItems": findings.len()
            }
        },
        "required": ["findings"],
        "additionalProperties": false
    });
    let started = std::time::Instant::now();
    let message = dated(verify_message(&text, &findings, &counter_examples(&config)), now_for_model().as_deref());
    let max_tokens = 40 + 40 * findings.len() as u32;
    let content = match chat_json(&state, &config, VERIFY_PROMPT, &message, schema, max_tokens, None).await {
        Ok(content) => content,
        Err(error) => {
            report_failure("verify-request", None, &error, started.elapsed().as_millis() as u64);
            return Err(error);
        }
    };
    let ms = started.elapsed().as_millis() as u64;
    let cleaned = content.trim().trim_start_matches("```json").trim_start_matches("```").trim_end_matches("```").trim();
    let verdicts = match serde_json::from_str::<Verdicts>(cleaned) {
        Ok(verdicts) => verdicts.findings,
        Err(e) => {
            telemetry::error("verify-request", telemetry::class::SCHEMA, &[("ms", serde_json::json!(ms))]);
            return Err(format!("Invalid verdicts: {e}"));
        }
    };
    if verdicts.len() != findings.len() {
        telemetry::error("verify-request", telemetry::class::SCHEMA, &[("ms", serde_json::json!(ms))]);
        return Err(format!("Expected {} verdicts, got {}", findings.len(), verdicts.len()));
    }
    let rules = |ok: bool| {
        findings
            .iter()
            .zip(&verdicts)
            .filter(|(_, verdict)| verdict.ok == ok)
            .map(|(finding, _)| finding.rule.as_str())
            .collect::<Vec<_>>()
            .join(",")
    };
    log!(
        "[emendo] verify-findings findings={} ok={} ms={} rejected={} kept={}",
        findings.len(),
        verdicts.iter().filter(|v| v.ok).count(),
        started.elapsed().as_millis(),
        rules(true),
        rules(false)
    );
    Ok(verdicts)
}

/// Whether replacing `text[start..end]` only adds what is already right next
/// to it, e.g. "das" -> "das." where a period follows (the model missed it, and
/// applying would double it).
fn repeats_neighbour(text: &str, start: usize, end: usize, original: &str, replacement: &str) -> bool {
    let appended = replacement.strip_prefix(original).filter(|added| !added.is_empty());
    let prepended = replacement.strip_suffix(original).filter(|added| !added.is_empty());
    appended.is_some_and(|added| text[end..].starts_with(added))
        || prepended.is_some_and(|added| text[..start].ends_with(added))
}

/// Locates each issue's `original` text in `text` and sets UTF-16 offsets.
/// Issues whose original cannot be found, that change nothing (also in
/// context, see `repeats_neighbour`), or that overlap an earlier issue are
/// dropped rather than applied at a wrong position.
/// Repeated originals are matched to successive occurrences.
fn resolve_issues(text: &str, issues: Vec<Issue>) -> Vec<Issue> {
    let mut taken: Vec<(usize, usize)> = Vec::new();
    let mut resolved = Vec::new();
    for mut issue in issues {
        if issue.original.is_empty() || issue.replacement.as_deref() == Some(issue.original.as_str()) {
            continue;
        }
        let replacement = issue.replacement.as_deref().unwrap_or_default();
        let span = text
            .match_indices(issue.original.as_str())
            .map(|(byte, matched)| (byte, byte + matched.len()))
            .filter(|&(start, end)| !repeats_neighbour(text, start, end, &issue.original, replacement))
            .find(|&(start, end)| taken.iter().all(|&(s, e)| end <= s || start >= e));
        let Some((byte_start, byte_end)) = span else {
            continue;
        };
        taken.push((byte_start, byte_end));
        // UTF-16, the unit of the Accessibility API and of JavaScript strings.
        issue.start = text[..byte_start].encode_utf16().count();
        issue.end = issue.start + text[byte_start..byte_end].encode_utf16().count();
        resolved.push(issue);
    }
    resolved.sort_by_key(|issue| issue.start);
    resolved
}

/// Escapes control characters inside JSON string literals (outside them they
/// are whitespace and stay as they are).
fn escape_control_characters(json: &str) -> String {
    let mut out = String::with_capacity(json.len());
    let (mut in_string, mut escaped) = (false, false);
    for ch in json.chars() {
        match ch {
            _ if escaped => {
                escaped = false;
                out.push(ch);
            }
            '\\' if in_string => {
                escaped = true;
                out.push(ch);
            }
            '"' => {
                in_string = !in_string;
                out.push(ch);
            }
            '\n' if in_string => out.push_str("\\n"),
            '\r' if in_string => out.push_str("\\r"),
            '\t' if in_string => out.push_str("\\t"),
            c if in_string && (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            _ => out.push(ch),
        }
    }
    out
}

fn parse_analysis(content: &str) -> Result<Analysis, String> {
    let trimmed = content.trim();
    let without_fence = trimmed
        .strip_prefix("```json")
        .or_else(|| trimmed.strip_prefix("```"))
        .unwrap_or(trimmed);
    let cleaned = without_fence
        .strip_suffix("```")
        .unwrap_or(without_fence)
        .trim();
    // Accept a bare issue list as well as the requested {"issues": [...]}.
    let parse = |json: &str| {
        if json.starts_with('[') {
            serde_json::from_str::<Vec<Issue>>(json).map(|issues| Analysis { issues })
        } else {
            serde_json::from_str::<Analysis>(json)
        }
    };
    // Some models put raw line breaks or tabs inside JSON strings.
    let parsed = parse(cleaned).or_else(|error| parse(&escape_control_characters(cleaned)).map_err(|_| error));
    parsed.map_err(|e| {
        let start: String = cleaned.chars().take(60).collect();
        format!("Backend returned invalid issue JSON: {e} (answer starts with {start:?})")
    })
}

/// Applies one suggestion (or a rewrite) off the main thread when the
/// adapter may have to wait for Google Docs or Outlook.
#[cfg(any(target_os = "macos", windows))]
#[tauri::command]
async fn apply_fix(
    segment_start: usize,
    segment_text: String,
    start: usize,
    end: usize,
    replacement: String,
    whole: Option<bool>,
    docs_view: Option<String>,
) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || apply_fix_now(segment_start, segment_text, start, end, replacement, whole, docs_view.as_deref()))
        .await
        .map_err(|e| e.to_string())?
}

#[cfg(not(any(target_os = "macos", windows)))]
#[tauri::command]
fn apply_fix(
    segment_start: usize,
    segment_text: String,
    start: usize,
    end: usize,
    replacement: String,
    whole: Option<bool>,
) -> Result<(), String> {
    apply_fix_now(segment_start, segment_text, start, end, replacement, whole, None)
}

fn apply_fix_now(
    segment_start: usize,
    segment_text: String,
    start: usize,
    end: usize,
    replacement: String,
    whole: Option<bool>,
    docs_view: Option<&str>,
) -> Result<(), String> {
    let started = std::time::Instant::now();
    // `whole`: a rewrite, which replaces the selection in one step.
    #[cfg(any(target_os = "macos", windows))]
    let result = if docs_view.is_some() {
        platform::replace_range_for_view(segment_start, &segment_text, start, end, &replacement, whole.unwrap_or(false), docs_view)
    } else {
        platform::replace_range(segment_start, &segment_text, start, end, &replacement, whole.unwrap_or(false))
    };
    #[cfg(not(any(target_os = "macos", windows)))]
    let result = {
        let _ = docs_view;
        platform::replace_range(segment_start, &segment_text, start, end, &replacement, whole.unwrap_or(false))
    };
    log!(
        "[emendo] apply-fix ok={} after {:?}{}",
        result.is_ok(),
        started.elapsed(),
        result.as_ref().err().map(|e| format!(" error={}", telemetry::scrub::short_error(e))).unwrap_or_default()
    );
    if result.is_err() {
        telemetry::error("apply-fix", telemetry::class::OTHER, &[("ms", serde_json::json!(started.elapsed().as_millis() as u64))]);
    }
    result
}

/// The suggestions of a selection (`steps` of `fixPlan` in rewrite.js), in
/// one call: Word and Outlook on Windows write them at once, as one undo
/// step; elsewhere they are applied one by one, as `apply_fix` does.
#[cfg(any(target_os = "macos", windows))]
#[tauri::command]
async fn apply_fixes(steps: Vec<platform::Fix>, docs_view: Option<String>) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || apply_fixes_now(steps, docs_view.as_deref())).await.map_err(|e| e.to_string())?
}

#[cfg(not(any(target_os = "macos", windows)))]
#[tauri::command]
fn apply_fixes(steps: Vec<platform::Fix>) -> Result<(), String> {
    apply_fixes_now(steps, None)
}

fn apply_fixes_now(steps: Vec<platform::Fix>, docs_view: Option<&str>) -> Result<(), String> {
    let started = std::time::Instant::now();
    #[cfg(any(target_os = "macos", windows))]
    let result = if docs_view.is_some() {
        platform::replace_fixes_for_view(&steps, docs_view)
    } else {
        platform::replace_fixes(&steps)
    };
    #[cfg(not(any(target_os = "macos", windows)))]
    let result = {
        let _ = docs_view;
        platform::replace_fixes(&steps)
    };
    log!(
        "[emendo] apply-fixes count={} ok={} after {:?}{}",
        steps.len(),
        result.is_ok(),
        started.elapsed(),
        result.as_ref().err().map(|e| format!(" error={}", telemetry::scrub::short_error(e))).unwrap_or_default()
    );
    if result.is_err() {
        telemetry::error("apply-fix", telemetry::class::OTHER, &[("ms", serde_json::json!(started.elapsed().as_millis() as u64))]);
    }
    result
}

/// The full text of the focused field, for checking a whole long document.
#[tauri::command]
async fn read_field_text() -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(platform::read_target_text)
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
fn show_overlay(
    app: AppHandle,
    state: State<'_, AppState>,
    payload: OverlayPayload,
) -> Result<(), String> {
    let window = app
        .get_webview_window("overlay")
        .ok_or("Overlay window not found")?;
    {
        let mut layout = state.overlay.lock().map_err(|_| "overlay mutex poisoned")?;
        // Keep an open card open when a re-check result arrives; the UI
        // re-measures and resizes it right after rendering.
        layout.expanded = layout.visible && layout.expanded;
        layout.visible = true;
        layout.field = payload.field_bounds;
        apply_overlay_layout(&app, &mut layout)?;
    }
    log!(
        "[emendo] show-overlay issues={} field=({},{} {}x{})",
        payload
            .state
            .get("issues")
            .and_then(|issues| issues.as_array())
            .map_or(0, Vec::len),
        payload.field_bounds.x,
        payload.field_bounds.y,
        payload.field_bounds.width,
        payload.field_bounds.height
    );
    window
        .emit("overlay-state", payload)
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// Opens the card of an underlined word next to it, resizes it, or closes it.
/// Returns which way the card opened so the UI can mirror its layout.
#[tauri::command]
fn set_overlay_expanded(
    app: AppHandle,
    state: State<'_, AppState>,
    expanded: bool,
    card_height: f64,
    card_width: Option<f64>,
    anchor: Option<Rect>,
) -> Result<Direction, String> {
    let mut layout = state.overlay.lock().map_err(|_| "overlay mutex poisoned")?;
    if !layout.visible {
        return Err("Overlay is hidden".into());
    }
    layout.expanded = expanded && anchor.is_some();
    layout.card_height = card_height;
    layout.card_width = card_width.unwrap_or(0.0);
    layout.anchor = if expanded { anchor } else { None };
    let direction = apply_overlay_layout(&app, &mut layout)?;
    if let (true, Some(window)) = (layout.expanded, app.get_webview_window("overlay")) {
        if let Ok(ns_window) = native_window(&window) {
            log!("[emendo] overlay-panel {}", platform::overlay_panel_state(ns_window));
            if NATIVE_MATERIAL {
                // Queued after the resize: the shadow follows the new size.
                let ns_window = ns_window as usize;
                let _ = app.run_on_main_thread(move || platform::set_window_shadow(ns_window as *mut std::ffi::c_void));
            }
        }
    }
    Ok(direction)
}

/// Re-emits the focused field, so a freshly (re)loaded frontend starts from
/// the current state instead of waiting for the next keystroke.
#[tauri::command]
fn refresh_field() {
    platform::resend_focused_field();
}

#[tauri::command]
fn hide_overlay(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    if let Ok(mut layout) = state.overlay.lock() {
        layout.visible = false;
        layout.expanded = false;
        layout.anchor = None;
    }
    refresh_underlines(&app);
    if let Some(window) = app.get_webview_window("overlay") {
        window.hide().map_err(|e| e.to_string())?;
        let _ = window.emit("overlay-hidden", ());
    }
    Ok(())
}

/// The menu-bar entry: Emendo has no Dock icon; settings, pausing and
/// quitting live here.
struct Tray {
    status: MenuItem<Wry>,
    check_document: MenuItem<Wry>,
    /// What the main window reports about the focused field's document.
    document: Mutex<DocumentState>,
    pause: MenuItem<Wry>,
    paused: Mutex<bool>,
    /// "Turn Off/On Emendo in <app>" for the app in front.
    app_toggle: MenuItem<Wry>,
    /// "Turn Off Emendo in <app> for 1 Hour".
    app_snooze: MenuItem<Wry>,
    app: Mutex<Option<platform::AppStatus>>,
    settings: MenuItem<Wry>,
    quit: MenuItem<Wry>,
    /// The menu the items live in: the telemetry item is inserted into, and
    /// removed again, at runtime.
    menu: Menu<Wry>,
    /// The disabled "Extended telemetry on" item, present while the extended
    /// switch is on (`None` otherwise).
    telemetry: Mutex<Option<MenuItem<Wry>>>,
}

const SNOOZE_SECONDS: u64 = 60 * 60;

/// Local "HH:MM" for seconds since the epoch.
fn local_time(seconds: u64) -> String {
    let Some(parts) = local_tm(seconds) else {
        return String::new();
    };
    format!("{:02}:{:02}", parts.tm_hour, parts.tm_min)
}

/// Updates the per-app menu entries for the app in front.
fn update_app_items(app: &AppHandle, status: Option<platform::AppStatus>) {
    // Telemetry tag: the app in front (bundle id). Empty when there is none.
    let bundle_id = status.as_ref().map(|s| s.bundle_id.as_str()).unwrap_or("");
    telemetry::set_tag("app", bundle_id);
    // The local log names the app too, once per switch: its lines on fields
    // and marks say nothing about which app they belong to.
    static LAST_APP: Mutex<String> = Mutex::new(String::new());
    if let Ok(mut last) = LAST_APP.lock() {
        if *last != bundle_id {
            *last = bundle_id.to_string();
            log!("[emendo] app-in-front bundle={bundle_id}");
        }
    }
    let tray = app.state::<Tray>();
    let (toggle, toggle_enabled, snooze, snooze_enabled) = match &status {
        None => (t("tray.off_in_this_app"), false, t("tray.off_for_hour"), false),
        Some(s) if s.excluded => (
            tf("tray.on_in_app", &[("app", &s.name)]),
            true,
            tf("tray.off_in_app_for_hour", &[("app", &s.name)]),
            false,
        ),
        Some(s) if s.snoozed_until.is_some() => (
            tf("tray.on_in_app", &[("app", &s.name)]),
            true,
            tf(
                "tray.status.off_in_app_until",
                &[("app", &s.name), ("time", &local_time(s.snoozed_until.unwrap_or_default()))],
            ),
            false,
        ),
        Some(s) => (
            tf("tray.off_in_app", &[("app", &s.name)]),
            true,
            tf("tray.off_in_app_for_hour", &[("app", &s.name)]),
            true,
        ),
    };
    let _ = tray.app_toggle.set_text(toggle);
    let _ = tray.app_toggle.set_enabled(toggle_enabled);
    let _ = tray.app_snooze.set_text(snooze);
    let _ = tray.app_snooze.set_enabled(snooze_enabled);
    let stored = tray.app.lock().map(|mut current| *current = status);
    if stored.is_err() {
        log!("[emendo] tray app mutex poisoned");
    }
}

/// Re-reads the front app's status after the user changed it from the menu.
fn refresh_app_items(app: &AppHandle) {
    let tray = app.state::<Tray>();
    let current = tray.app.lock().ok().and_then(|current| current.clone());
    if let Some(mut status) = current {
        status.excluded = app
            .state::<AppState>()
            .config
            .lock()
            .is_ok_and(|config| config.excluded_apps.iter().any(|a| a.bundle_id == status.bundle_id));
        update_app_items(app, Some(status));
    }
}

fn toggle_front_app(app: &AppHandle) {
    let Some(status) = app.state::<Tray>().app.lock().ok().and_then(|current| current.clone()) else {
        return;
    };
    if status.snoozed_until.is_some() && !status.excluded {
        platform::unsnooze_app(&status.bundle_id);
        update_app_items(app, Some(platform::AppStatus { snoozed_until: None, ..status }));
        return;
    }
    let state = app.state::<AppState>();
    let config = {
        let Ok(mut config) = state.config.lock() else { return };
        if status.excluded {
            config.excluded_apps.retain(|a| a.bundle_id != status.bundle_id);
        } else {
            config.excluded_apps.push(ExcludedApp {
                bundle_id: status.bundle_id.clone(),
                name: status.name.clone(),
            });
        }
        config.clone()
    };
    platform::unsnooze_app(&status.bundle_id);
    apply_excluded_apps(&config);
    if let Err(error) = write_config(app, &config) {
        log!("[emendo] saving excluded apps failed: {}", telemetry::scrub::short_error(&error));
    }
    let _ = app.emit_to("main", "config-changed", &config);
    refresh_app_items(app);
}

fn snooze_front_app(app: &AppHandle) {
    let Some(status) = app.state::<Tray>().app.lock().ok().and_then(|current| current.clone()) else {
        return;
    };
    platform::snooze_app(&status.bundle_id, SNOOZE_SECONDS);
    let until = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
        + SNOOZE_SECONDS;
    update_app_items(app, Some(platform::AppStatus { snoozed_until: Some(until), ..status }));
}

// ---------- Global shortcuts ----------

/// Registers `shortcuts` in place of the ones registered so far, and notes
/// those another app already has (`get_shortcuts` reports them).
fn register_shortcuts(app: &AppHandle, shortcuts: &Shortcuts) {
    use tauri_plugin_global_shortcut::GlobalShortcutExt;
    let manager = app.global_shortcut();
    if let Err(error) = manager.unregister_all() {
        log!("[emendo] shortcuts-unregister failed error={}", telemetry::scrub::short_error(&error));
    }
    let mut errors = std::collections::HashMap::new();
    for action in SHORTCUT_ACTIONS {
        let Some(setting) = shortcuts.get(action) else { continue };
        if setting.keys.trim().is_empty() {
            continue;
        }
        let result = setting
            .keys
            .parse::<tauri_plugin_global_shortcut::Shortcut>()
            .map_err(|error| error.to_string())
            .and_then(|hotkey| manager.register(hotkey).map_err(|error| error.to_string()));
        log!("[emendo] shortcut action={action} keys={:?} ok={}", setting.keys, result.is_ok());
        if let Err(error) = result {
            log!("[emendo] shortcut-register failed action={action} error={}", telemetry::scrub::short_error(&error));
            telemetry::error("shortcut", telemetry::class::OTHER, &[]);
            errors.insert(action.to_string(), t("shortcut.taken"));
        }
    }
    if let Ok(mut current) = app.state::<AppState>().shortcut_errors.lock() {
        *current = errors;
    }
}

/// A registered shortcut was pressed: tell the main window (which runs the
/// checks) once the keys are let go, as typing a replacement while they are
/// still held would turn the typed keys into shortcuts of the app.
fn on_shortcut(app: &AppHandle, pressed: &tauri_plugin_global_shortcut::Shortcut) {
    let state = app.state::<AppState>();
    let action = {
        let Ok(config) = state.config.lock() else { return };
        SHORTCUT_ACTIONS.into_iter().find(|action| {
            config
                .shortcuts
                .get(action)
                .and_then(|setting| setting.keys.parse::<tauri_plugin_global_shortcut::Shortcut>().ok())
                .is_some_and(|hotkey| hotkey == *pressed)
        })
    };
    let Some(action) = action else { return };
    log!("[emendo] shortcut pressed action={action}");
    let app = app.clone();
    std::thread::spawn(move || {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while platform::modifiers_held() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        // Compose opens the card at the selection: anchored to it as when
        // the handle is hovered. Without a selection the main window says so.
        if action == "compose" {
            let selection = app.state::<AppState>().underlines.lock().ok().and_then(|underlines| underlines.handle.map(|(_, rect)| rect));
            if let Some(rect) = selection {
                let hover = UnderlineHover { key: SELECTION_KEY.into(), rect, tab: Some("compose".into()) };
                let _ = app.emit_to("overlay", "underline-hover", &hover);
                return;
            }
        }
        let _ = app.emit_to("main", "shortcut", action);
    });
}

/// A shortcut as the settings show it: the saved one, the built-in default
/// and why it does not work, if it does not.
#[derive(Debug, Clone, Serialize)]
struct ShortcutInfo {
    action: String,
    shortcut: ShortcutSetting,
    default: ShortcutSetting,
    error: Option<String>,
}

fn shortcut_infos(state: &AppState) -> Vec<ShortcutInfo> {
    let shortcuts = state.config.lock().map(|config| config.shortcuts.clone()).unwrap_or_default();
    let defaults = Shortcuts::default();
    let errors = state.shortcut_errors.lock().map(|errors| errors.clone()).unwrap_or_default();
    SHORTCUT_ACTIONS
        .into_iter()
        .map(|action| ShortcutInfo {
            action: action.into(),
            shortcut: shortcuts.get(action).cloned().unwrap_or_default(),
            default: defaults.get(action).cloned().unwrap_or_default(),
            error: errors.get(action).cloned(),
        })
        .collect()
}

#[tauri::command]
fn get_shortcuts(state: State<'_, AppState>) -> Vec<ShortcutInfo> {
    shortcut_infos(&state)
}

/// Sets the shortcut of `action` (`None`: its default; empty keys: off).
/// It is registered before it is saved: one another app already has is
/// refused, and the previous one stays.
#[tauri::command]
fn set_shortcut(
    app: AppHandle,
    state: State<'_, AppState>,
    action: String,
    shortcut: Option<ShortcutSetting>,
) -> Result<Vec<ShortcutInfo>, String> {
    let previous = state.config.lock().map_err(|_| "config mutex poisoned")?.clone();
    let mut next = previous.shortcuts.clone();
    let slot = next.get_mut(&action).ok_or_else(|| format!("unknown shortcut action {action:?}"))?;
    *slot = shortcut.unwrap_or_else(|| Shortcuts::default().get(&action).cloned().unwrap_or_default());
    let keys = slot.keys.trim().to_string();
    if !keys.is_empty() && keys.parse::<tauri_plugin_global_shortcut::Shortcut>().is_err() {
        return Err(tf("shortcut.invalid", &[("keys", &keys)]));
    }
    register_shortcuts(&app, &next);
    let refused = state.shortcut_errors.lock().map_err(|_| "shortcut mutex poisoned")?.get(&action).cloned();
    if let Some(error) = refused {
        register_shortcuts(&app, &previous.shortcuts);
        return Err(error);
    }
    let config = AppConfig { shortcuts: next, ..previous };
    write_config(&app, &config)?;
    *state.config.lock().map_err(|_| "config mutex poisoned")? = config;
    Ok(shortcut_infos(&state))
}

/// While the settings record a new shortcut, the registered ones are let go,
/// so their keys reach the settings window (and trigger nothing).
#[tauri::command]
fn pause_shortcuts(app: AppHandle, state: State<'_, AppState>, paused: bool) {
    if paused {
        use tauri_plugin_global_shortcut::GlobalShortcutExt;
        let _ = app.global_shortcut().unregister_all();
    } else {
        let shortcuts = state.config.lock().map(|config| config.shortcuts.clone()).unwrap_or_default();
        register_shortcuts(&app, &shortcuts);
    }
}

/// The menu-bar icon: a template image (black + alpha) that macOS tints for
/// light and dark menu bars.
fn tray_icon_image() -> tauri::image::Image<'static> {
    let decoder = png::Decoder::new(&include_bytes!("../assets/tray-icon.png")[..]);
    let mut reader = decoder.read_info().expect("tray icon is a valid PNG");
    let mut rgba = vec![0; reader.output_buffer_size()];
    let frame = reader.next_frame(&mut rgba).expect("tray icon decodes");
    assert_eq!(frame.color_type, png::ColorType::Rgba, "tray icon must be RGBA");
    rgba.truncate(frame.buffer_size());
    tauri::image::Image::new_owned(rgba, frame.width, frame.height)
}

/// The tray icon with `dot` drawn in, where the platform draws it itself.
fn drawn_tray_icon(template: &tauri::image::Image<'_>, dot: Option<platform::StatusDot>) -> Option<tauri::image::Image<'static>> {
    let (rgba, size) = platform::tray_icon(template.rgba(), template.width(), dot)?;
    Some(tauri::image::Image::new_owned(rgba, size, size))
}

fn show_settings(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
}

/// Creates the disabled "Extended telemetry on" item and inserts it into
/// `menu` right after the status item (index 0). Never fails the caller.
fn insert_telemetry_item(app: &AppHandle, menu: &Menu<Wry>) -> Option<MenuItem<Wry>> {
    let item = match MenuItem::with_id(app, "telemetry", t("tray.telemetry_extended"), false, None::<&str>) {
        Ok(item) => item,
        Err(error) => {
            log!("[emendo] tray-telemetry-item-failed error={}", telemetry::scrub::short_error(&error));
            return None;
        }
    };
    if let Err(error) = menu.insert(&item, 1) {
        log!("[emendo] tray-telemetry-item-failed error={}", telemetry::scrub::short_error(&error));
        return None;
    }
    Some(item)
}

/// Shows or hides the disabled `telemetry` item to match the config, right
/// after the status item. Idempotent: added only when absent, removed only
/// when present, and its text refreshed on every call. Never fails the
/// caller: a tray item must not keep the save from succeeding.
fn sync_telemetry_tray_item(app: &AppHandle) {
    let Some(tray) = app.try_state::<Tray>() else { return };
    let extended = app
        .state::<AppState>()
        .config
        .lock()
        .map(|config| config.telemetry_extended)
        .unwrap_or(false);
    let mut slot = tray.telemetry.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    match (extended, slot.take()) {
        (true, None) => *slot = insert_telemetry_item(app, &tray.menu),
        (true, Some(item)) => {
            let _ = item.set_text(t("tray.telemetry_extended"));
            *slot = Some(item);
        }
        (false, Some(item)) => {
            if let Err(error) = tray.menu.remove(&item) {
                log!("[emendo] tray-telemetry-item-failed error={}", telemetry::scrub::short_error(&error));
            }
            *slot = None;
        }
        (false, None) => {}
    }
}

fn build_tray(app: &tauri::App) -> tauri::Result<()> {
    let status = MenuItem::with_id(app, "status", t("tray.starting"), false, None::<&str>)?;
    let check_document = MenuItem::with_id(app, "check_document", t("tray.check_document"), false, None::<&str>)?;
    let pause = MenuItem::with_id(app, "pause", t("tray.pause"), true, None::<&str>)?;
    let app_toggle = MenuItem::with_id(app, "app_toggle", t("tray.off_in_this_app"), false, None::<&str>)?;
    let app_snooze = MenuItem::with_id(app, "app_snooze", t("tray.off_for_hour"), false, None::<&str>)?;
    // macOS shows the shortcuts it answers while the menu is open; a Windows
    // tray menu answers none, so it shows none.
    let shortcut = |keys: &'static str| cfg!(target_os = "macos").then_some(keys);
    let settings = MenuItem::with_id(app, "settings", t("tray.settings"), true, shortcut("CmdOrCtrl+,"))?;
    let quit = MenuItem::with_id(app, "quit", t("tray.quit"), true, shortcut("CmdOrCtrl+Q"))?;
    let menu = Menu::with_items(
        app,
        &[
            &status,
            &check_document,
            &PredefinedMenuItem::separator(app)?,
            &pause,
            &app_toggle,
            &app_snooze,
            &PredefinedMenuItem::separator(app)?,
            &settings,
            &PredefinedMenuItem::separator(app)?,
            &quit,
        ],
    )?;
    // While the extended switch is on the menu shows the disabled
    // "Extended telemetry on" item right after the status item.
    let telemetry_item = if app
        .state::<AppState>()
        .config
        .lock()
        .map(|config| config.telemetry_extended)
        .unwrap_or(false)
    {
        insert_telemetry_item(app.handle(), &menu)
    } else {
        None
    };
    // The template image is black and only macOS tints it; Windows gets it
    // drawn in the taskbar's colour.
    let icon = drawn_tray_icon(&tray_icon_image(), None).unwrap_or_else(tray_icon_image);
    TrayIconBuilder::with_id("emendo")
        .icon(icon)
        .icon_as_template(true)
        .tooltip("Emendo")
        .menu(&menu)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "settings" => show_settings(app),
            "pause" => {
                let tray = app.state::<Tray>();
                let paused = {
                    let mut paused = tray.paused.lock().expect("tray mutex poisoned");
                    *paused = !*paused;
                    *paused
                };
                let _ = tray
                    .pause
                    .set_text(t(if paused { "tray.resume" } else { "tray.pause" }));
                let _ = app.emit_to("main", "pause-changed", paused);
            }
            "check_document" => {
                let _ = app.emit_to("main", "check-document", ());
            }
            "app_toggle" => toggle_front_app(app),
            "app_snooze" => snooze_front_app(app),
            "quit" => {
                // The main window flushes its tracker, then the flush thread
                // (this one stays free) flushes the sentry queue, cleans up
                // the exit marker, and exits.
                quit_with_flush(app)
            }
            _ => {}
        })
        .build(app)?;
    app.manage(Tray {
        status,
        check_document,
        document: Mutex::new(DocumentState::default()),
        pause,
        paused: Mutex::new(false),
        app_toggle,
        app_snooze,
        app: Mutex::new(None),
        settings,
        quit,
        menu,
        telemetry: Mutex::new(telemetry_item),
    });
    Ok(())
}

/// The flush already in progress at quit, when there is one: the sender of
/// the channel the flush thread waits on. A second "Quit" click sees it and
/// is ignored.
#[derive(Default)]
struct QuitFlush(Mutex<Option<std::sync::mpsc::Sender<()>>>);

/// "Quit Emendo": the main window flushes its outcome tracker and answers
/// with `telemetry_flushed`; this thread — the menu-bar event handler's thread
/// stays free — waits for the answer with a 500 ms timeout, flushes the
/// sentry queue with a second of grace, and then cleans up and exits.
fn quit_with_flush(app: &AppHandle) {
    let flush = app.state::<QuitFlush>();
    let (sender, receiver) = std::sync::mpsc::channel::<()>();
    {
        let mut slot = flush.0.lock().expect("the quit-flush mutex is not poisoned");
        if slot.is_some() {
            // A flush is already pending: a second click is ignored.
            return;
        }
        *slot = Some(sender);
    }
    let _ = app.emit_to("main", "telemetry-flush", ());
    let handle = app.clone();
    std::thread::spawn(move || {
        let _ = await_flush(&receiver, std::time::Duration::from_millis(500));
        telemetry::flush(std::time::Duration::from_millis(1000));
        if let Ok(dir) = handle.path().app_data_dir() {
            telemetry::marker::clean_exit(&dir);
        }
        handle.exit(0)
    });
}

/// Waits up to `timeout` for the flush signal; whether it arrived.
fn await_flush(receiver: &std::sync::mpsc::Receiver<()>, timeout: std::time::Duration) -> bool {
    receiver.recv_timeout(timeout).is_ok()
}

/// The main window's answer to `telemetry-flush`: its tracker has been
/// flushed, so the flush thread may go on to the sentry queue.
#[tauri::command]
fn telemetry_flushed(state: State<'_, QuitFlush>) {
    if let Some(sender) = state.0.lock().expect("the quit-flush mutex is not poisoned").take() {
        let _ = sender.send(());
    }
}

/// The focused field's document, as far as the menu bar cares.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DocumentState {
    /// A long document of which only a part is checked.
    can_check_document: bool,
    /// (done, total) segments of a running whole-document check.
    progress: Option<(usize, usize)>,
    /// After a whole-document check: what it found ("37 Hinweise"), worded
    /// by the frontend, which knows the plural forms.
    checked: Option<String>,
}

/// Set by the main window, which runs the checks.
#[tauri::command]
fn set_document_state(tray: State<'_, Tray>, document: DocumentState) -> Result<(), String> {
    *tray.document.lock().map_err(|_| "tray mutex poisoned")? = document;
    Ok(())
}

/// A system notification from Emendo (the end of a whole-document check).
#[tauri::command]
fn notify(title: String, body: String) {
    log!("[emendo] notify title_len={} body_len={}", title.chars().count(), body.chars().count());
    platform::notify(&title, &body);
}

/// What the menu bar shows: the status line, the tooltip and the dot.
#[derive(Debug, Clone, PartialEq)]
struct TrayView {
    status: String,
    tooltip: String,
    dot: Option<platform::StatusDot>,
    can_check_document: bool,
}

/// Everything the menu-bar status is made of.
struct TrayInputs {
    paused: bool,
    app: Option<platform::AppStatus>,
    now: u64,
    accessibility: bool,
    model: Reach,
    /// `None` while LanguageTool is turned off.
    languagetool: Option<Reach>,
    document: DocumentState,
}

/// Green: Emendo checks in the app in front and its servers answer. Red:
/// something keeps it from working. No dot: it is off in this app (or paused),
/// or has not heard from the language model yet.
fn tray_view(inputs: &TrayInputs) -> TrayView {
    use platform::StatusDot::{Green, Red};
    let off_in_app = inputs.app.as_ref().and_then(|app| {
        if app.excluded {
            Some(tf("tray.status.off_in_app", &[("app", &app.name)]))
        } else {
            app.snoozed_until
                .filter(|until| *until > inputs.now)
                .map(|until| tf("tray.status.off_in_app_until", &[("app", &app.name), ("time", &local_time(until))]))
        }
    });
    let (status, detail, dot) = if inputs.paused {
        (t("tray.status.paused"), None, None)
    } else if let Some(off) = off_in_app {
        (off, None, None)
    } else if !inputs.accessibility {
        (t("tray.status.needs_access"), None, Some(Red))
    } else if let Reach::Unreachable(error) = &inputs.model {
        (t("tray.status.model_unreachable"), Some(error.clone()), Some(Red))
    } else if let Reach::Failed(error) = &inputs.model {
        (t("tray.status.model_error"), Some(error.clone()), Some(Red))
    } else if let Some(Reach::Unreachable(error)) = &inputs.languagetool {
        (t("tray.status.languagetool_unreachable"), Some(error.clone()), Some(Red))
    } else if let Some(Reach::Failed(error)) = &inputs.languagetool {
        (t("tray.status.languagetool_error"), Some(error.clone()), Some(Red))
    } else if inputs.model == Reach::Unknown {
        (t("tray.status.connecting"), None, None)
    } else if let Some((done, total)) = inputs.document.progress.filter(|(done, total)| done < total) {
        (
            tf("tray.status.checking_document", &[("done", &done.to_string()), ("total", &total.to_string())]),
            None,
            Some(Green),
        )
    } else if let Some(checked) = &inputs.document.checked {
        (tf("tray.status.document_checked", &[("issues", checked)]), None, Some(Green))
    } else {
        (t("tray.status.checking"), None, Some(Green))
    };
    let tooltip = match detail {
        Some(detail) => format!("Emendo: {status}\n{}", detail.chars().take(200).collect::<String>()),
        None => format!("Emendo: {status}"),
    };
    TrayView {
        can_check_document: dot == Some(Green) && inputs.document.can_check_document && inputs.document.progress.is_none(),
        status,
        tooltip,
        dot,
    }
}

fn tray_inputs(app: &AppHandle) -> TrayInputs {
    let tray = app.state::<Tray>();
    let state = app.state::<AppState>();
    let languagetool_enabled = state
        .config
        .lock()
        .is_ok_and(|config| config.languagetool_enabled && !config.languagetool_url.trim().is_empty());
    let (model, languagetool) = state
        .health
        .lock()
        .map(|health| (health.model.reach.clone(), health.languagetool.reach.clone()))
        .unwrap_or_default();
    TrayInputs {
        paused: tray.paused.lock().is_ok_and(|paused| *paused),
        app: tray.app.lock().ok().and_then(|app| app.clone()),
        now: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs()),
        accessibility: platform::accessibility_status(),
        model,
        languagetool: languagetool_enabled.then_some(languagetool),
        document: tray.document.lock().map(|document| document.clone()).unwrap_or_default(),
    }
}

/// While a server is not reachable, ask it this often whether it is back.
const PROBE_RETRY: std::time::Duration = std::time::Duration::from_secs(15);
/// While it answers but nothing was checked for this long, ask whether it
/// still does, so the dot also turns red when the server goes down idle.
const PROBE_IDLE: std::time::Duration = std::time::Duration::from_secs(60);

/// Asks a server whether it answers, without generating anything: the
/// model list of the language model's server, LanguageTool's language list.
async fn probe(client: &Client, url: String, api_key: String) -> Reach {
    let mut request = client.get(url).timeout(std::time::Duration::from_secs(5));
    if !api_key.trim().is_empty() {
        request = request.bearer_auth(api_key.trim());
    }
    match request.send().await {
        Err(error) => Reach::Unreachable(tf("tray.probe.unreachable", &[("error", &error.to_string())])),
        // A server without the list still answered.
        Ok(response) if response.status().is_success() || response.status() == reqwest::StatusCode::NOT_FOUND => Reach::Ok,
        Ok(response) => Reach::Failed(tf("tray.probe.status", &[("status", &response.status().to_string())])),
    }
}

/// Starts a probe of `server` when it is due.
fn probe_if_due(app: &AppHandle, server: Server) {
    let state = app.state::<AppState>();
    let config = match state.config.lock() {
        Ok(config) => config.clone(),
        Err(_) => return,
    };
    let (url, api_key) = match server {
        Server::Model => (models_endpoint(&config.base_url), config.api_key.clone()),
        Server::LanguageTool if config.languagetool_enabled && !config.languagetool_url.trim().is_empty() => {
            let check = languagetool_endpoint(&config.languagetool_url);
            (format!("{}/languages", check.trim_end_matches("/check")), String::new())
        }
        Server::LanguageTool => return,
    };
    {
        let Ok(mut health) = state.health.lock() else { return };
        let entry = health.of(server);
        let due = match entry.reach {
            Reach::Unknown => true,
            Reach::Ok => entry.checked.elapsed() >= PROBE_IDLE,
            Reach::Unreachable(_) | Reach::Failed(_) => entry.checked.elapsed() >= PROBE_RETRY,
        };
        if !due || entry.probing {
            return;
        }
        entry.probing = true;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let state = app.state::<AppState>();
        let reach = probe(&state.client, url, api_key).await;
        let same_config = state.config.lock().is_ok_and(|current| {
            current.base_url == config.base_url
                && current.api_key == config.api_key
                && current.languagetool_url == config.languagetool_url
        });
        let Ok(mut health) = state.health.lock() else { return };
        let entry = health.of(server);
        entry.probing = false;
        if !same_config {
            return;
        }
        entry.checked = std::time::Instant::now();
        // A probe only shows that the server answers: an error from a real
        // request (e.g. an unknown model) stays until a request succeeds.
        if !(reach == Reach::Ok && matches!(entry.reach, Reach::Failed(_))) {
            entry.reach = reach;
        }
    });
}

/// Keeps the menu-bar status line, tooltip and dot current, and asks the
/// servers whether they answer when nothing else has for a while.
fn start_status_watch(app: AppHandle) {
    std::thread::spawn(move || {
        let mut shown: Option<TrayView> = None;
        let template = tray_icon_image();
        let mut drawn: Option<Vec<u8>> = None;
        loop {
            probe_if_due(&app, Server::Model);
            probe_if_due(&app, Server::LanguageTool);
            let view = tray_view(&tray_inputs(&app));
            // Drawn every turn: the taskbar's colour can change at any time.
            if let Some(icon) = drawn_tray_icon(&template, view.dot) {
                if drawn.as_deref() != Some(icon.rgba()) {
                    drawn = Some(icon.rgba().to_vec());
                    if let Some(tray) = app.tray_by_id("emendo") {
                        let _ = tray.set_icon(Some(icon));
                    }
                }
            }
            if shown.as_ref() != Some(&view) {
                let tray = app.state::<Tray>();
                let _ = tray.status.set_text(&view.status);
                let _ = tray.check_document.set_enabled(view.can_check_document);
                if let Some(icon) = app.tray_by_id("emendo") {
                    let _ = icon.set_tooltip(Some(&view.tooltip));
                }
                let dot = view.dot;
                let _ = app.run_on_main_thread(move || platform::set_status_dot(dot));
                if shown.as_ref().map(|shown| shown.dot) != Some(view.dot) {
                    log!("[emendo] tray status={:?} dot={:?}", view.status, view.dot);
                }
                shown = Some(view);
            }
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
    });
}

/// The client for the language model and LanguageTool.
///
/// Always a direct connection, never through a proxy: the servers are the
/// organisation's own (an address in the user's network), and reqwest would
/// otherwise take `HTTP(S)_PROXY` from the environment and, on macOS, the
/// proxy from the system settings, without the exceptions a PAC file makes
/// for in-house addresses. Through the proxy those servers time out
/// ("server not reachable") although the browser reaches them.
fn http_client() -> Client {
    Client::builder()
        .no_proxy()
        // Without timeouts an unreachable server (dropped packets) would
        // leave checks hanging forever instead of reporting an error.
        .connect_timeout(std::time::Duration::from_secs(5))
        .timeout(std::time::Duration::from_secs(180))
        .build()
        .expect("HTTP client")
}

pub fn run() {
    log_panics();
    tauri::Builder::default()
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(|app, shortcut, event| {
                    if event.state == tauri_plugin_global_shortcut::ShortcutState::Pressed {
                        on_shortcut(app, shortcut);
                    }
                })
                .build(),
        )
        .manage(AppState {
            config: Mutex::new(AppConfig::default()),
            client: http_client(),
            overlay: Mutex::new(OverlayLayout::default()),
            underlines: Mutex::new(Underlines::default()),
            detected_model: Mutex::new(None),
            context_windows: Mutex::new(std::collections::HashMap::new()),
            requests: Mutex::new(std::collections::HashMap::new()),
            unsupported_params: Mutex::new(std::collections::HashSet::new()),
            health: Mutex::new(Health::default()),
            shortcut_errors: Mutex::new(std::collections::HashMap::new()),
        })
        .manage(QuitFlush::default())
        .invoke_handler(tauri::generate_handler![
            app_ready,
            get_config,
            save_config,
            list_models,
            get_telemetry_info,
            app_version,
            check_updates,
            request_deletion,
            report_event,
            telemetry_flushed,
            get_language,
            set_language,
            add_to_dictionary,
            mark_wrong,
            unmark_wrong,
            clear_wrong,
            set_rule_disabled,
            get_accessibility_status,
            get_process_path,
            get_appearance,
            open_accessibility_settings,
            open_project_page,
            check_text,
            check_languagetool,
            languagetool_fingerprint,
            cancel_check,
            prompt_fingerprint,
            load_result_cache,
            save_result_cache,
            explain_issues,
            verify_findings,
            apply_fix,
            apply_fixes,
            read_field_text,
            show_overlay,
            set_overlay_expanded,
            hide_overlay,
            set_underlines,
            set_selection_handle,
            set_overlay_focus,
            copy_text,
            rewrite_text,
            compose_text,
            get_compose_budget,
            preview_compose_budget,
            update_rewrite_settings,
            set_document_state,
            notify,
            refresh_field,
            get_shortcuts,
            set_shortcut,
            pause_shortcuts,
        ])
        .setup(|app| {
            // The previous run's marker, log tail and the log file's
            // modification time are read before the log file is opened:
            // `init` flushes this run's buffered lines into it, which would
            // turn the tail into this run's own lines. Telemetry must never
            // keep the app from starting.
            let app_data_dir = match app.path().app_data_dir() {
                Ok(dir) => Some(dir),
                Err(error) => {
                    log!("[emendo] data-dir-unavailable error={}", telemetry::scrub::short_error(&error));
                    None
                }
            };
            let previous_run = app_data_dir
                .as_ref()
                .and_then(|dir| telemetry::marker::start(dir, env!("CARGO_PKG_VERSION"), now_secs()));
            let app_log_dir = match app.path().app_log_dir() {
                Ok(dir) => Some(dir),
                Err(error) => {
                    log!("[emendo] log-dir-unavailable error={}", telemetry::scrub::short_error(&error));
                    None
                }
            };
            let previous_tail = app_log_dir.as_ref().map(|dir| telemetry::logfile::previous_tail(dir, 200)).unwrap_or_default();
            let previous_log_mtime = app_log_dir.as_ref().and_then(|dir| telemetry::logfile::previous_mtime(dir));
            // Lines logged before this call are already in the ring. Telemetry
            // must never keep the app from starting: with a missing log dir the
            // app just goes on without a log file.
            if let Some(dir) = &app_log_dir {
                telemetry::logfile::init(dir);
            }
            // Before loading: a new configuration's categories are named in it.
            i18n::set_language(i18n::resolve(""));
            let mut config = load_config(&app.handle());
            i18n::set_language(i18n::resolve(&config.language));
            localize_names(&mut config, i18n::language());
            // Telemetry: bound to the effective configuration, with the UI
            // language as a tag. A telemetry failure never keeps the app up.
            telemetry::configure(
                telemetry_consent(&config, parse_preset(PRESET).as_ref()),
                &telemetry_install_id(&app.handle()),
                env!("CARGO_PKG_VERSION"),
            );
            telemetry::set_tag("ui_language", &i18n::language());
            // A run that did not exit cleanly is reported, with the previous
            // run's log tail as breadcrumbs. The event goes through the
            // consent gate like any other event; the log line says so either
            // way.
            if let Some(previous) = previous_run {
                // The uptime is the previous run's last log line (its
                // modification time) minus the time it started. Unknown start
                // or missing/earlier mtime: no uptime.
                let uptime_s = match previous_log_mtime {
                    Some(mtime) if previous.started > 0 && mtime >= previous.started => Some(mtime - previous.started),
                    _ => None,
                };
                let mut fields: Vec<(&str, serde_json::Value)> = vec![
                    ("previous_version", serde_json::json!(previous.version)),
                    ("previous_pid", serde_json::json!(previous.pid)),
                ];
                if let Some(uptime_s) = uptime_s {
                    fields.push(("uptime_s", serde_json::json!(uptime_s)));
                }
                telemetry::error_with_breadcrumbs("unexpected-exit", "exit", &fields, previous_tail);
                log!(
                    "[emendo] unexpected-exit previous_version={}{}",
                    previous.version,
                    uptime_s.map(|uptime| format!(" uptime_s={uptime}")).unwrap_or_default()
                );
            }
            title_settings_window(app.handle());
            // The one-time consent question: with an effective URL and no
            // answer yet, the settings window shows itself and the frontend
            // opens the dialog.
            let ask_consent = {
                let preset = parse_preset(PRESET);
                !effective_telemetry_url(&config, preset.as_ref()).trim().is_empty()
                    && !config.telemetry_asked
            };
            apply_start_at_login(config.start_at_login);
            check_for_update(app.handle().clone());
            log!(
                "[emendo] config language={} system={:?} modes={} languagetool={}",
                i18n::language(),
                platform::preferred_languages(),
                config.rewrite_modes.len(),
                config.languagetool_enabled && !config.languagetool_url.trim().is_empty()
            );
            apply_excluded_apps(&config);
            let shortcuts = config.shortcuts.clone();
            *app.state::<AppState>()
                .config
                .lock()
                .expect("config mutex poisoned") = config;
            APP_READY.store(true, std::sync::atomic::Ordering::SeqCst);
            register_shortcuts(app.handle(), &shortcuts);
            if let Some(overlay) = app.get_webview_window("overlay") {
                match native_window(&overlay) {
                    Ok(ns_window) => {
                        platform::make_overlay_panel(ns_window);
                        platform::raise_panel_level(ns_window);
                    }
                    Err(error) => {
                        log!("[emendo] overlay-panel-failed error={}", telemetry::scrub::short_error(&error));
                        telemetry::error("overlay", telemetry::class::OTHER, &[]);
                    }
                }
                if NATIVE_MATERIAL {
                    // Active even though Emendo never is: the card must not look dimmed.
                    let effects = EffectsBuilder::new().effect(Effect::Popover).state(EffectState::Active).radius(12.0).build();
                    if let Err(error) = overlay.set_effects(effects) {
                        log!("[emendo] card-material-failed error={}", telemetry::scrub::short_error(&error));
                        telemetry::error("overlay", telemetry::class::OTHER, &[]);
                    }
                }
            }
            if SETTINGS_MATERIAL {
                if let Some(main) = app.get_webview_window("main") {
                    let effect = if cfg!(windows) { Effect::Mica } else { Effect::Sidebar };
                    let effects = EffectsBuilder::new().effect(effect).state(EffectState::FollowsWindowActiveState).build();
                    if let Err(error) = main.set_effects(effects) {
                        log!("[emendo] sidebar-material-failed error={}", telemetry::scrub::short_error(&error));
                        telemetry::error("overlay", telemetry::class::OTHER, &[]);
                    }
                }
            }
            if let Some(underlines) = app.get_webview_window("underlines") {
                if let Ok(ns_window) = native_window(&underlines) {
                    platform::make_overlay_panel(ns_window);
                }
                // Clicks must reach the app underneath.
                let _ = underlines.set_ignore_cursor_events(true);
            }
            start_hover_tracker(app.handle().clone());
            start_underline_tracker(app.handle().clone());
            platform::start_scroll_watch();
            let handle = app.handle().clone();
            platform::watch_app_activation(move |pid| on_app_activated(&handle, pid));
            let handle = app.handle().clone();
            // The user picked another accent colour in System Settings.
            // Each window asks for its own appearance (get_appearance).
            platform::watch_appearance(move || {
                let _ = handle.emit("appearance-changed", ());
            });
            // A menu-bar app: no Dock icon, no app menu, settings via the tray.
            #[cfg(target_os = "macos")]
            app.set_activation_policy(tauri::ActivationPolicy::Accessory);
            build_tray(app)?;
            start_status_watch(app.handle().clone());
            // Without Accessibility access nothing works; show the settings,
            // which explain how to grant it.
            if !platform::accessibility_status() {
                show_settings(app.handle());
            }
            // The one-time consent question: ask when the effective URL is
            // non-empty and the user has never answered. The frontend opens
            // the dialog itself.
            if ask_consent {
                show_settings(app.handle());
            }
            let handle = app.handle().clone();
            let app_handle = app.handle().clone();
            docs_bridge::start();
            platform::start_monitor(
                app.handle().clone(),
                move |field| {
                    telemetry::set_tag("field_role", &field.role);
                    follow_field(&handle, field.bounds);
                },
                move |status| update_app_items(&app_handle, status),
            );
            Ok(())
        })
        .on_window_event(|window, event| {
            // Closing the settings only hides them; Emendo keeps running in
            // the menu bar until "Quit Emendo".
            if let WindowEvent::CloseRequested { api, .. } = event {
                if window.label() == "main" {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
        })
        .build(tauri::generate_context!())
        .expect("error while running Emendo")
        .run(|app, event| {
            // A clean exit: the marker is removed, so the next start does not
            // report this run as an unexpected exit.
            if let tauri::RunEvent::Exit = event {
                if let Ok(dir) = app.path().app_data_dir() {
                    telemetry::marker::clean_exit(&dir);
                }
            }
        });
}

#[cfg(test)]
mod eval;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_probe_without_a_rectangle_is_no_motion() {
        let at = Some([10, 20, 8, 18]);
        assert_eq!(probe_moved(at, None), (false, at), "no answer: keep the last rectangle");
        assert_eq!(probe_moved(at, at), (false, at));
        assert_eq!(probe_moved(at, Some([10, 60, 8, 18])), (true, Some([10, 60, 8, 18])), "scrolled");
        assert_eq!(probe_moved(None, at), (false, at), "a first rectangle is a reference");
        // Word's pattern: rectangle, none, rectangle — no motion at all.
        let (moved, seen) = probe_moved(at, None);
        assert!(!moved);
        assert!(!probe_moved(seen, at).0);
    }

    #[test]
    fn marks_survive_one_layout_without_rectangles() {
        assert!(keep_marks_without_rects(6, false, true, 0), "Word busy for a moment");
        assert!(!keep_marks_without_rects(6, false, true, 1), "again: the text left the screen");
        assert!(!keep_marks_without_rects(6, true, true, 0), "measured");
        assert!(!keep_marks_without_rects(6, false, false, 0), "nothing drawn to keep");
        assert!(!keep_marks_without_rects(0, false, true, 0), "no spans: clear");
    }

    #[test]
    fn provider_reads_old_and_unknown_settings_as_custom() {
        let old: AppConfig = serde_json::from_str(r#"{"base_url":"http://x/v1/","model":""}"#).unwrap();
        assert_eq!(old.provider, Provider::Custom);
        let newer: AppConfig = serde_json::from_str(r#"{"provider":"someday","base_url":"http://x/v1/","model":""}"#).unwrap();
        assert_eq!(newer.provider, Provider::Custom);
        let ollama: AppConfig = serde_json::from_str(r#"{"provider":"ollama","base_url":"http://x/v1/","model":""}"#).unwrap();
        assert_eq!(ollama.provider, Provider::Ollama);
        assert_eq!(serde_json::to_value(Provider::Llamacpp).unwrap(), "llamacpp");
    }

    #[test]
    fn dialects_send_only_what_the_server_knows() {
        assert!(Provider::Custom.dialect().thinking_kwargs);
        assert!(!Provider::Custom.dialect().model_required);
        assert!(!Provider::Openai.dialect().thinking_kwargs);
        assert!(Provider::Openai.dialect().max_completion_tokens);
        assert!(Provider::Ollama.dialect().model_required);
        assert!(Provider::Anthropic.dialect().anthropic_headers);
    }

    #[test]
    fn rejected_param_names_the_field_to_drop() {
        let sent = ["temperature", "chat_template_kwargs", "response_format"];
        let openai = r#"{"error":{"message":"Unsupported value: 'temperature' does not support 0.1 with this model.","param":"temperature"}}"#;
        assert_eq!(rejected_param(openai, &sent), Some("temperature"));
        let unknown = r#"{"error":{"message":"Unrecognized request argument supplied: chat_template_kwargs","param":null}}"#;
        assert_eq!(rejected_param(unknown, &sent), Some("chat_template_kwargs"));
        assert_eq!(rejected_param("guided decoding is not available", &sent), Some("response_format"));
        // Unnamed: the schema, as before; without one sent, a real error.
        assert_eq!(rejected_param("Bad Request", &sent), Some("response_format"));
        assert_eq!(rejected_param("Bad Request", &["temperature"]), None);
    }

    #[test]
    fn model_lists_skip_models_that_cannot_chat() {
        assert!(is_chat_model("gpt-4.1-mini"));
        assert!(is_chat_model("qwen3:8b"));
        assert!(!is_chat_model("text-embedding-3-small"));
        assert!(!is_chat_model("nomic-embed-text:latest"));
        assert!(!is_chat_model("whisper-1"));
    }

    #[test]
    fn await_flush_is_true_as_soon_as_the_signal_arrives() {
        let (sender, receiver) = std::sync::mpsc::channel::<()>();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(50));
            sender.send(()).expect("the receiver is still alive");
        });
        let start = std::time::Instant::now();
        assert!(await_flush(&receiver, std::time::Duration::from_secs(5)));
        assert!(
            start.elapsed() < std::time::Duration::from_secs(2),
            "the signal, not the timeout, woke the wait: {:?}",
            start.elapsed()
        );
    }

    #[test]
    fn await_flush_is_false_after_the_timeout_when_the_signal_never_comes() {
        let (_sender, receiver) = std::sync::mpsc::channel::<()>();
        let start = std::time::Instant::now();
        assert!(!await_flush(&receiver, std::time::Duration::from_millis(100)));
        assert!(
            start.elapsed() >= std::time::Duration::from_millis(90),
            "the full timeout elapsed: {:?}",
            start.elapsed()
        );
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn card_window_is_exactly_the_card_on_native_material() {
        assert!(NATIVE_MATERIAL, "the cards sit on the native material");
        let word = Rect { x: 100.0, y: 100.0, width: 40.0, height: 16.0 };
        let frame = anchored_frame(&word, CARD_WIDTH, 150.0, &SCREEN);
        assert_eq!(frame.window, Rect { x: word.x, y: word.bottom() + ANCHOR_GAP, width: CARD_WIDTH, height: 150.0 });
        // The hover tracker's card area (window minus the margin) is the card.
        let just_inside_top = word.bottom() + ANCHOR_GAP + 0.5;
        assert!(contains(&frame.window, word.x + 1.0, just_inside_top, WINDOW_PAD));
        assert!(!contains(&frame.window, word.x + 1.0, word.bottom() + ANCHOR_GAP - 0.5, WINDOW_PAD));
    }

    #[test]
    fn preset_supplies_shared_settings_but_not_personal_ones() {
        let preset = parse_preset(
            r#"{"base_url":"http://llm:8000/v1","model":"m","languagetool_enabled":true,
                "languagetool_url":"http://lt:8010","dictionary":["Emendo"],
                "language":"de","translate_language":"en-US",
                "wrong_suggestions":[{"sentence":"Ein Satz.","start":0,"end":3,"original":"Ein","replacement":"Kein"}],
                "disabled_rules":["COMMA_RULE"]}"#,
        )
        .expect("valid preset");
        assert_eq!(preset.base_url, "http://llm:8000/v1");
        assert_eq!(preset.model, "m");
        assert!(preset.languagetool_enabled);
        assert_eq!(preset.languagetool_url, "http://lt:8010");
        assert!(preset.dictionary.is_empty());
        assert!(preset.wrong_suggestions.is_empty(), "marked suggestions are personal");
        assert!(preset.disabled_rules.is_empty(), "turned-off rules are personal");
        assert_eq!(preset.language, "");
        assert_eq!(preset.translate_language, "");
        assert_eq!(preset.categories.len(), default_categories().len(), "missing fields keep their defaults");
    }

    fn wrong_case(sentence: &str, original: &str, replacement: &str, at: &str) -> WrongSuggestion {
        let start = sentence.find(original).unwrap_or(0);
        WrongSuggestion {
            sentence: sentence.into(),
            start,
            end: start + original.len(),
            original: original.into(),
            replacement: replacement.into(),
            reason: None,
            category: Some("correctness".into()),
            source: "llm".into(),
            rule: None,
            spelling: false,
            at: at.into(),
        }
    }

    #[test]
    fn upsert_wrong_replaces_same_case() {
        let mut list = Vec::new();
        upsert_wrong(&mut list, wrong_case("Hallo Vera, wir sehen uns.", "wir", "Wir", "1"));
        upsert_wrong(&mut list, wrong_case("Ein anderer Satz.", "anderer", "zweiter", "2"));
        let mut again = wrong_case("Hallo Vera, wir sehen uns.", "wir", "Wir", "3");
        again.reason = Some("style".into());
        upsert_wrong(&mut list, again);
        assert_eq!(list.len(), 2, "the same case is updated, not stored twice");
        assert_eq!(list[1].original, "wir", "the updated case is the newest");
        assert_eq!(list[1].reason.as_deref(), Some("style"));
    }

    #[test]
    fn upsert_wrong_drops_unknown_reason() {
        let mut list = Vec::new();
        let mut case = wrong_case("Ein Satz.", "Ein", "Kein", "1");
        case.reason = Some("whatever".into());
        upsert_wrong(&mut list, case);
        assert_eq!(list[0].reason, None);
    }

    #[test]
    fn upsert_wrong_caps_the_list() {
        let mut list = Vec::new();
        for i in 0..=WRONG_LIMIT {
            upsert_wrong(&mut list, wrong_case(&format!("Satz {i}."), "Satz", "Text", &i.to_string()));
        }
        assert_eq!(list.len(), WRONG_LIMIT);
        assert_eq!(list[0].sentence, "Satz 1.", "the oldest is dropped");
    }

    #[test]
    fn keep_personal_lists_keeps_the_learn_switch() {
        let mut current = AppConfig::default();
        current.learn_from_wrong = Some(true);
        let mut form = AppConfig::default();
        assert_eq!(form.learn_from_wrong, None, "the form does not send the switch");
        keep_personal_lists(&mut form, &current);
        assert_eq!(form.learn_from_wrong, Some(true));
    }

    #[test]
    fn learn_from_wrong_is_saved_then_preset_then_build_default() {
        let mut saved = AppConfig::default();
        let mut preset = AppConfig::default();
        preset.learn_from_wrong = Some(true);
        assert!(effective_learn_from_wrong(&saved, Some(&preset)), "an install without its own value follows the preset");
        saved.learn_from_wrong = Some(false);
        assert!(!effective_learn_from_wrong(&saved, Some(&preset)), "a saved value wins");
        saved.learn_from_wrong = None;
        assert_eq!(effective_learn_from_wrong(&saved, None), cfg!(debug_assertions));
    }

    #[test]
    fn keep_personal_lists_keeps_current_marks() {
        let mut current = AppConfig::default();
        current.wrong_suggestions.push(wrong_case("Ein Satz.", "Ein", "Kein", "1"));
        current.disabled_rules.push("COMMA_RULE".into());
        let mut form = AppConfig::default();
        keep_personal_lists(&mut form, &current);
        assert_eq!(form.wrong_suggestions.len(), 1);
        assert_eq!(form.disabled_rules, ["COMMA_RULE"]);
    }

    #[test]
    fn a_config_from_before_shortcuts_gets_the_default_one() {
        let config: AppConfig = serde_json::from_str(r#"{"base_url":"http://llm/v1","model":""}"#).expect("valid config");
        assert_eq!(config.shortcuts, Shortcuts::default());
        let expected = if cfg!(target_os = "macos") { "Control+Alt+KeyE" } else { "Control+Alt+Shift+KeyE" };
        assert_eq!(config.shortcuts.improve.keys, expected);
        // Every default is one the shortcut plugin can register.
        let defaults = Shortcuts::default();
        for action in SHORTCUT_ACTIONS {
            let keys = &defaults.get(action).expect("known action").keys;
            assert!(keys.parse::<tauri_plugin_global_shortcut::Shortcut>().is_ok(), "{keys}");
        }
        // Turned off stays off.
        let off: Shortcuts = serde_json::from_str(r#"{"improve":{"keys":"","key":""}}"#).expect("valid shortcuts");
        assert!(off.improve.keys.is_empty());
    }

    #[test]
    fn no_or_broken_preset_means_built_in_defaults() {
        assert!(parse_preset("").is_none());
        assert!(parse_preset("  \n").is_none());
        assert!(parse_preset("{not json").is_none());
    }

    #[test]
    fn embedded_preset_is_valid_when_present() {
        if !PRESET.trim().is_empty() {
            assert!(parse_preset(PRESET).is_some(), "src-tauri/preset/settings.json does not parse");
        }
    }

    #[test]
    fn preset_cannot_switch_telemetry_on() {
        // The preset is organisation-managed: it may supply the URL, but
        // turning the sending on is the user's decision alone.
        let preset = parse_preset(
            r#"{"base_url":"http://llm:8000/v1","model":"m",
                "telemetry_errors":true,"telemetry_extended":true,"telemetry_asked":true,
                "telemetry_url":"https://k@h/glitchtip/1"}"#,
        )
        .expect("valid preset");
        assert!(!preset.telemetry_errors, "the preset must not switch error reports on");
        assert!(!preset.telemetry_extended, "the preset must not switch extended feedback on");
        assert!(!preset.telemetry_asked, "the preset must not mark the question as asked");
        assert_eq!(
            preset.telemetry_url.as_deref(),
            Some("https://k@h/glitchtip/1"),
            "the preset's URL is kept"
        );
    }

    #[test]
    fn missing_url_falls_back_to_preset() {
        // `None` (never saved) means the preset's URL applies at every start.
        let preset = AppConfig {
            telemetry_url: Some("a".into()),
            ..AppConfig::default()
        };
        let saved = AppConfig::default();
        assert_eq!(saved.telemetry_url, None);
        assert_eq!(effective_telemetry_url(&saved, Some(&preset)), "a");
        assert_eq!(effective_telemetry_url(&saved, None), "", "without a preset the URL stays empty");
    }

    #[test]
    fn initial_config_without_saved_file_uses_preset_without_pinning_its_url() {
        // A fresh install (or an unreadable/broken settings.json) starts from
        // the preset, whose telemetry URL must stay unset: the form shows it,
        // and the first save must not pin it.
        let preset = AppConfig {
            telemetry_url: Some("https://k@h/glitchtip/1".into()),
            ..AppConfig::default()
        };
        for saved_json in [None, Some("{not json")] {
            let config = initial_config(saved_json, Some(preset.clone()));
            assert_eq!(config.telemetry_url, None, "saved_json={saved_json:?}");
            assert_eq!(
                effective_telemetry_url(&config, Some(&preset)),
                "https://k@h/glitchtip/1",
                "saved_json={saved_json:?}"
            );
        }
    }

    #[test]
    fn initial_config_keeps_the_saved_settings_as_they_are() {
        // The saved file wins over the preset and is kept as it is — even a
        // saved empty URL (the user cleared it: the preset stays out).
        let preset = AppConfig {
            telemetry_url: Some("https://k@h/glitchtip/2".into()),
            ..AppConfig::default()
        };
        let config = initial_config(
            Some(r#"{"base_url":"http://llm:8000/v1","model":"m","telemetry_url":""}"#),
            Some(preset.clone()),
        );
        assert_eq!(config.telemetry_url, Some(String::new()));
        assert_eq!(effective_telemetry_url(&config, Some(&preset)), "");
        let config = initial_config(
            Some(r#"{"base_url":"http://llm:8000/v1","model":"m","telemetry_url":"https://k@h/glitchtip/3"}"#),
            Some(preset),
        );
        assert_eq!(config.telemetry_url, Some("https://k@h/glitchtip/3".into()));
    }

    #[test]
    fn saved_empty_url_wins_over_preset() {
        // The form sends `null` while the field is untouched and `""` once the
        // user has cleared it: only `None` falls back to the preset.
        let saved = AppConfig {
            telemetry_url: Some(String::new()),
            ..AppConfig::default()
        };
        let preset = AppConfig {
            telemetry_url: Some("a".into()),
            ..AppConfig::default()
        };
        assert_eq!(effective_telemetry_url(&saved, Some(&preset)), "");
    }

    #[test]
    fn telemetry_defaults_are_off() {
        let config = AppConfig::default();
        assert_eq!(config.telemetry_url, None);
        assert!(!config.telemetry_errors);
        assert!(!config.telemetry_extended);
        assert!(!config.telemetry_asked);
    }

    #[test]
    #[cfg(not(target_os = "macos"))]
    fn card_window_has_a_shadow_margin_without_native_material() {
        assert!(!NATIVE_MATERIAL);
        let word = Rect { x: 100.0, y: 100.0, width: 40.0, height: 16.0 };
        let frame = anchored_frame(&word, CARD_WIDTH, 150.0, &SCREEN);
        let card_top = word.bottom() + ANCHOR_GAP;
        assert_eq!(
            frame.window,
            Rect {
                x: word.x - WINDOW_PAD,
                y: card_top - WINDOW_PAD,
                width: CARD_WIDTH + 2.0 * WINDOW_PAD,
                height: 150.0 + 2.0 * WINDOW_PAD,
            }
        );
        // The hover tracker's card area (window minus the margin) is the card.
        assert!(contains(&frame.window, word.x + 1.0, card_top + 0.5, WINDOW_PAD));
        assert!(!contains(&frame.window, word.x + 1.0, card_top - 0.5, WINDOW_PAD));
    }

    #[test]
    fn hex_color_rounds_and_clamps() {
        assert_eq!(hex_color(0.0, 0.478, 1.0), "#007aff");
        assert_eq!(hex_color(1.2, -0.1, 0.5), "#ff0080");
    }

    #[test]
    fn parses_plain_issue_json() {
        let analysis = parse_analysis(r#"{"issues":[{"original":"cat","message":"Use the plural form","replacement":"cats","category":"grammar"}]}"#).expect("valid analysis");
        assert_eq!(analysis.issues.len(), 1);
        assert_eq!(analysis.issues[0].replacement.as_deref(), Some("cats"));
    }

    fn issue(original: &str, replacement: &str) -> Issue {
        Issue {
            start: 99,
            end: 99,
            original: original.into(),
            message: String::new(),
            replacement: Some(replacement.into()),
            alternatives: Vec::new(),
            category: None,
            source: None,
            spelling: false,
            rule: None,
        }
    }

    fn languagetool_response(json: &str) -> LanguageToolResponse {
        serde_json::from_str(json).expect("valid LanguageTool response")
    }

    #[test]
    fn languagetool_matches_keep_utf16_offsets_and_map_categories() {
        // The emoji is two UTF-16 units: LanguageTool's offsets count it twice.
        let text = "😀 Das ist ein Ergebniss. Sehr sehr gut.";
        let response = languagetool_response(
            r#"{"matches":[
                {"message":"Möglicher Tippfehler: <suggestion>Ergebnis</suggestion>","offset":15,"length":9,
                 "replacements":[{"value":"Ergebnis"},{"value":"Ergebnisse"}],"rule":{"id":"GERMAN_SPELLER_RULE","issueType":"misspelling"}},
                {"message":"Wiederholung","offset":26,"length":9,"replacements":[{"value":"Sehr"}],"rule":{"id":"WORD_REPEAT","issueType":"style"}},
                {"message":"No suggestion","offset":3,"length":3,"replacements":[],"rule":{"id":"X","issueType":"grammar"}}
            ]}"#,
        );
        let issues = languagetool_issues(text, response, &default_categories(), &default_text_languages());
        assert_eq!(issues.len(), 2);
        assert_eq!((issues[0].start, issues[0].end), (15, 24));
        assert_eq!(issues[0].original, "Ergebniss");
        assert_eq!(issues[0].replacement.as_deref(), Some("Ergebnis"));
        assert_eq!(issues[0].alternatives, ["Ergebnisse"], "the further suggestions, for the model's verdict");
        assert!(issues[1].alternatives.is_empty());
        assert_eq!(issues[0].category.as_deref(), Some("correctness"));
        assert_eq!(issues[0].message, "Möglicher Tippfehler: “Ergebnis”");
        assert_eq!(issues[0].source.as_deref(), Some("languagetool"));
        assert!(issues[0].spelling);
        assert!(!issues[1].spelling);
        assert_eq!(issues[1].original, "Sehr sehr");
        assert_eq!(issues[1].category.as_deref(), Some("style"));
    }

    #[test]
    fn languagetool_drops_disabled_categories_overlaps_and_bad_spans() {
        let text = "She dont like it.";
        let response = languagetool_response(
            r#"{"matches":[
                {"message":"a","offset":4,"length":4,"replacements":[{"value":"don't"}],"rule":{"issueType":"misspelling"}},
                {"message":"b","offset":0,"length":8,"replacements":[{"value":"She doesn't"}],"rule":{"issueType":"grammar"}},
                {"message":"c","offset":15,"length":9,"replacements":[{"value":"x"}],"rule":{"issueType":"grammar"}},
                {"message":"d","offset":9,"length":4,"replacements":[{"value":"enjoy"}],"rule":{"issueType":"style"}}
            ]}"#,
        );
        let mut categories = default_categories();
        categories.iter_mut().filter(|c| c.id == "style").for_each(|c| c.enabled = false);
        let issues = languagetool_issues(text, response, &categories, &default_text_languages());
        // "b" overlaps "a" (kept: it starts first), "c" runs past the text,
        // "d" belongs to the disabled style category.
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].original, "She dont");
    }

    #[test]
    fn complete_issues_reads_finished_objects_of_a_growing_answer() {
        let partial = r#"{"issues":[{"original":"a {b}","replacement":"c \"d\"","category":"correctness"},{"original":"Ergeb"#;
        let issues = complete_issues(partial);
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].original, "a {b}");
        assert_eq!(issues[0].replacement.as_deref(), Some("c \"d\""));
        let done = format!("{partial}niss\",\"replacement\":\"Ergebnis\",\"category\":\"correctness\"}}]}}");
        assert_eq!(complete_issues(&done).len(), 2);
        assert!(complete_issues(r#"{"iss"#).is_empty());
    }

    #[test]
    fn check_message_lists_known_issues_before_the_text() {
        assert_eq!(check_message("Text ohne Hinweise.", &[], &[], "", ""), "Text ohne Hinweise.");
        let known = [KnownIssue { original: "Ergebniss".into(), replacement: "Ergebnis".into() }];
        let message = check_message("Ein Ergebniss.", &known, &[], "", "");
        assert!(message.starts_with("Already reported"));
        assert!(message.contains("- \"Ergebniss\" -> \"Ergebnis\"\n"));
        assert!(message.ends_with("\n\nText:\nEin Ergebniss."));
    }

    #[test]
    fn check_message_marks_where_the_text_stands_in_its_context() {
        let message = check_message("- im Intranet,", &[], &[], "\nDer Chat sucht\n- im Internet,\n", "\n- in der Bilddatenbank.\n");
        assert_eq!(
            message,
            "Document (for context; check only the part marked with ⟦ ⟧):\n<<<\nDer Chat sucht\n- im Internet,\n⟦- im Intranet,⟧\n- in der Bilddatenbank.\n>>>\n\nText:\n- im Intranet,"
        );
        // Text at the start of the field: no context before it.
        let message = check_message("Hallo Vera,", &[], &[], "  ", "\n\nwie geht es?");
        assert!(message.contains("<<<\n⟦Hallo Vera,⟧\n\nwie geht es?\n>>>"));
        let known = [KnownIssue { original: "Ergebniss".into(), replacement: "Ergebnis".into() }];
        let message = check_message("Ein Ergebniss.", &known, &[], "Vorher. ", "");
        assert!(message.starts_with("Already reported"));
        assert!(message.ends_with("\n\nDocument (for context; check only the part marked with ⟦ ⟧):\n<<<\nVorher. ⟦Ein Ergebniss.⟧\n>>>\n\nText:\nEin Ergebniss."));
    }

    #[test]
    fn check_message_puts_counter_examples_first() {
        let mut case = wrong_case("Hallo Vera, wir sehen uns.", "wir", "Wir", "1");
        case.reason = Some("already_correct".into());
        let known = [KnownIssue { original: "Satzz".into(), replacement: "Satz".into() }];
        let message = check_message("Ein Satz.", &known, &[case], "", "");
        assert!(message.starts_with("The user marked these earlier suggestions as wrong."), "{message}");
        assert!(message.contains("1. In \"Hallo Vera, wir sehen uns.\": \"wir\" -> \"Wir\" (the text was already correct)\n"), "{message}");
        assert!(message.find("The user marked").unwrap() < message.find("Already reported").unwrap());
        assert!(message.ends_with("Text:\nEin Satz."));
    }

    #[test]
    fn check_message_with_only_counter_examples_is_not_bare() {
        let message = check_message("Ein Satz.", &[], &[wrong_case("Noch ein Satz.", "Noch", "Auch", "1")], "", "");
        assert!(message.contains("\"Noch\" -> \"Auch\"\n"), "no reason, no parentheses: {message}");
        assert!(message.ends_with("\n\nText:\nEin Satz."), "{message}");
    }

    #[test]
    fn counter_example_block_cuts_long_sentences() {
        let long = format!("{} wir.", "Wort ".repeat(80));
        let block = counter_example_block(&[wrong_case(&long, "wir", "Wir", "1")]);
        let line = block.lines().nth(1).unwrap();
        assert!(line.contains('…'), "{line}");
        assert!(line.chars().count() < 260, "{line}");
    }

    #[test]
    fn counter_examples_respects_switch_order_and_limit() {
        let mut config = AppConfig::default();
        config.learn_from_wrong = Some(false);
        config.wrong_suggestions.push(wrong_case("Ein Satz.", "Ein", "Kein", "01"));
        assert!(counter_examples(&config).is_empty(), "the switch is off");
        config.learn_from_wrong = Some(true);
        config.wrong_suggestions = (0..12).map(|i| wrong_case(&format!("Satz {i:02}."), &format!("{i:02}"), "x", &format!("{i:02}"))).collect();
        let cases = counter_examples(&config);
        assert_eq!(cases.len(), 10);
        assert_eq!(cases[0].at, "11", "newest first");
        config.wrong_suggestions = vec![wrong_case("Eins wir.", "wir", "Wir", "1"), wrong_case("Zwei wir.", "wir", "Wir", "2")];
        let cases = counter_examples(&config);
        assert_eq!(cases.len(), 1, "one per pair");
        assert_eq!(cases[0].sentence, "Zwei wir.");
    }

    #[test]
    fn verify_message_lists_counter_examples() {
        let finding = Finding {
            original: "wir".into(),
            replacement: "Wir".into(),
            alternatives: Vec::new(),
            message: "Capital.".into(),
            rule: String::new(),
            spelling: false,
        };
        let message = verify_message("Hallo Vera, wir.", &[finding], &[wrong_case("Hallo Tom, wir.", "wir", "Wir", "1")]);
        assert!(message.starts_with("The user marked these earlier suggestions as wrong."), "{message}");
        assert!(message.contains("\n\nText:\nHallo Vera, wir."), "{message}");
    }

    #[test]
    fn verify_message_numbers_the_findings() {
        let finding = |original: &str, replacement: &str, message: &str, spelling: bool| Finding {
            original: original.into(),
            replacement: replacement.into(),
            alternatives: Vec::new(),
            message: message.into(),
            rule: String::new(),
            spelling,
        };
        let findings = [
            finding("Pahmeyer", "Palmeyer", "Possible spelling mistake.", true),
            finding("Hi", "Hi ha", " Volíeu dir «hi ha»? ", false),
        ];
        let message = verify_message("Hi Vera, Pahmeyer here.", &findings, &[]);
        assert!(message.starts_with("Text:\nHi Vera, Pahmeyer here.\n\nFindings:\n"));
        assert!(message.contains("1. \"Pahmeyer\" -> \"Palmeyer\" (unknown word)\n"));
        assert!(message.ends_with("2. \"Hi\" -> \"Hi ha\" (Volíeu dir «hi ha»?)\n"));
    }

    #[test]
    fn verify_message_offers_all_suggestions_in_order() {
        // LanguageTool's first suggestion for "willt" is "will"; the sentence
        // needs its second, "willst".
        let finding = Finding {
            original: "willt".into(),
            replacement: "will".into(),
            alternatives: vec!["willst".into(), "wollt".into()],
            message: String::new(),
            rule: String::new(),
            spelling: true,
        };
        let message = verify_message("Wenn du es mir geben willt, dann gebe ich es Theresa.", &[finding], &[]);
        assert!(message.ends_with("1. \"willt\" -> \"will\" or \"willst\" or \"wollt\" (unknown word)\n"), "{message}");
    }

    #[test]
    fn dictionary_words_are_trimmed_and_unique() {
        let words = ["Thünen", " Pahmeyer ", "", "Thünen", "thünen"].map(String::from).to_vec();
        assert_eq!(normalize_dictionary(words), ["Thünen", "Pahmeyer", "thünen"]);
    }

    #[test]
    fn languagetool_form_disables_rules() {
        let mut config = AppConfig::default();
        let form = languagetool_form(&config, "Ein Text.").unwrap();
        assert!(form.iter().all(|(key, _)| *key != "disabledRules"), "no rules turned off: no field");
        assert!(form.contains(&("text", "Ein Text.".to_string())));
        config.disabled_rules = vec!["A".into(), "B".into()];
        let form = languagetool_form(&config, "Ein Text.").unwrap();
        assert!(form.contains(&("disabledRules", "A,B".to_string())), "{form:?}");
    }

    #[test]
    fn languagetool_language_is_german_or_english_when_the_text_says_so() {
        let language = |text: &str| match languagetool_language(text, &default_text_languages()) {
            LanguageToolLanguage::Named(code) => code,
            LanguageToolLanguage::Auto => "auto",
            LanguageToolLanguage::Unchecked => "unchecked",
        };
        // Telemetry: LanguageTool took these for Dutch and Catalan
        // ("Schutzhütten" → "Schuilhutten", "Bedrohungen" → "Badoquegen").
        assert_eq!(language("AT 73-16 Schutzhütten (Tourismus), AT 73-18 Hangsicherung (Wein/Obst), nur ein mögliches Projektthema"), "de-DE");
        assert_eq!(language("13 (Landnutzungswandel, Bedrohungen); F; A Altklausur f003 Nr. 6 (auch f004 Nr. 7)"), "de-DE");
        assert_eq!(language("Die Ergebnisse sind gut und wir sind zufrieden."), "de-DE");
        assert_eq!(language("I hope this fits the plan of the project."), "en-US");
        assert_eq!(language("The results are good, and we are happy with them."), "en-US");
        // English with a German name in it stays English.
        assert_eq!(language("Thanks to the team at Thünen for the data."), "en-US");
        // No hint either way: LanguageTool decides, preferring German and English.
        assert_eq!(language("Hi Vera,"), "auto");
        assert_eq!(language("AT 73-16, AT 73-18"), "auto");
    }

    #[test]
    fn languagetool_language_follows_the_users_languages() {
        let codes: Vec<String> = ["de", "fr", "fi"].map(String::from).to_vec();
        let french = "Les résultats sont bons et nous sommes contents de la suite.";
        assert_eq!(languagetool_language(french, &codes), LanguageToolLanguage::Named("fr"));
        // Not among the user's languages: LanguageTool decides (and its
        // findings are dropped unless it lands on one of them).
        assert_eq!(languagetool_language("Nous sommes contents.", &default_text_languages()), LanguageToolLanguage::Auto);
        // Finnish, which LanguageTool does not check: no request.
        assert_eq!(languagetool_language("Tämä on lyhyt teksti, ja se ei ole pitkä.", &codes), LanguageToolLanguage::Unchecked);
        let mut config = AppConfig::default();
        config.text_languages = codes;
        assert!(languagetool_form(&config, "Tämä on lyhyt teksti, ja se ei ole pitkä.").is_none());
        let form = languagetool_form(&config, "Hi Vera,").unwrap();
        assert!(form.contains(&("preferredLanguages", "de,fr".to_string())), "{form:?}");
        assert!(form.contains(&("preferredVariants", "de-DE".to_string())), "{form:?}");
        config.text_languages = vec!["fi".into()];
        assert!(languagetool_form(&config, "Hi Vera,").is_none(), "no language LanguageTool knows");
        assert!(expected_language("fr-FR", &["fr".into()]));
        assert!(!expected_language("fr", &default_text_languages()));
        assert_eq!(text_languages_of(&["xx".into()]), default_text_languages(), "unknown codes: the default");
        assert_eq!(text_languages_of(&["fr".into(), "de-AT".into()]), ["de", "fr"]);
    }

    #[test]
    fn languagetool_form_names_the_language() {
        let config = AppConfig::default();
        let form = languagetool_form(&config, "Das ist ein Satz und noch einer.").unwrap();
        assert!(form.contains(&("language", "de-DE".to_string())), "{form:?}");
        // LanguageTool refuses preferred variants with a named language.
        assert!(form.iter().all(|(key, _)| !key.starts_with("preferred")), "{form:?}");
        let form = languagetool_form(&config, "Hi Vera,").unwrap();
        assert!(form.contains(&("language", "auto".to_string())), "{form:?}");
        assert!(form.contains(&("preferredLanguages", "de,en".to_string())), "{form:?}");
        assert!(form.contains(&("preferredVariants", "de-DE,en-US".to_string())), "{form:?}");
    }

    #[test]
    fn languagetool_findings_in_another_language_are_dropped() {
        let text = "Hi Vera,";
        let json = |code: &str| {
            format!(
                r#"{{"language":{{"code":"{code}"}},"matches":[{{"message":"m","offset":0,"length":2,"replacements":[{{"value":"Hi ha"}}],"rule":{{"id":"R","issueType":"grammar"}}}}]}}"#
            )
        };
        let categories = default_categories();
        assert!(languagetool_issues(text, languagetool_response(&json("ca-ES")), &categories, &default_text_languages()).is_empty(), "Catalan: dropped");
        assert_eq!(languagetool_issues(text, languagetool_response(&json("en-US")), &categories, &default_text_languages()).len(), 1);
        assert_eq!(languagetool_issues(text, languagetool_response(&json("de-DE")), &categories, &default_text_languages()).len(), 1);
        // A server that names no language: kept.
        let unnamed = r#"{"matches":[{"message":"m","offset":0,"length":2,"replacements":[{"value":"Hi ha"}],"rule":{"id":"R","issueType":"grammar"}}]}"#;
        assert_eq!(languagetool_issues(text, languagetool_response(unnamed), &categories, &default_text_languages()).len(), 1);
    }

    #[test]
    fn languagetool_fingerprint_covers_disabled_rules() {
        let mut config = AppConfig::default();
        config.languagetool_enabled = true;
        config.languagetool_url = "http://lt:8010".into();
        let before = languagetool_fingerprint_of(&config);
        config.disabled_rules = vec!["A".into()];
        assert_ne!(languagetool_fingerprint_of(&config), before);
    }

    #[test]
    fn languagetool_endpoint_accepts_server_or_api_urls() {
        assert_eq!(languagetool_endpoint("http://host:8010"), "http://host:8010/v2/check");
        assert_eq!(languagetool_endpoint("http://host:8010/"), "http://host:8010/v2/check");
        assert_eq!(languagetool_endpoint("http://host:8010/v2/"), "http://host:8010/v2/check");
        assert_eq!(languagetool_endpoint(" http://host/lt/v2/check "), "http://host/lt/v2/check");
    }

    #[test]
    fn resolves_offsets_from_original_text_not_model_offsets() {
        let text = "Ich habe das gestern gemacht weil ich zeit hatte. Das Ergebniss war gut.";
        let issues = resolve_issues(
            text,
            vec![
                issue("Ergebniss", "Ergebnis"),
                issue("gemacht weil", "gemacht, weil"),
                issue("zeit", "Zeit"),
            ],
        );
        let chars: Vec<char> = text.chars().collect();
        let spans: Vec<String> = issues
            .iter()
            .map(|i| chars[i.start..i.end].iter().collect())
            .collect();
        assert_eq!(spans, ["gemacht weil", "zeit", "Ergebniss"]);
    }

    #[test]
    fn uses_utf16_offsets_for_non_ascii_text() {
        // "ö"/"ü"/"ß" are one UTF-16 unit, "😀" is two.
        let text = "Schöne Grüße 😀, bis bald";
        let issues = resolve_issues(text, vec![issue("bald", "später")]);
        assert_eq!((issues[0].start, issues[0].end), (21, 25));
    }

    #[test]
    fn drops_issues_that_cannot_be_located_or_change_nothing() {
        let text = "Das ist gut.";
        let issues = resolve_issues(
            text,
            vec![issue("nicht da", "x"), issue("gut", "gut"), issue("", "x")],
        );
        assert!(issues.is_empty());
    }

    #[test]
    fn drops_issues_that_only_repeat_the_text_next_to_them() {
        // The model suggested the period that already follows the span.
        let text = "ja, committe das. Anschließend sollten wir";
        assert!(resolve_issues(text, vec![issue("committe das", "committe das.")]).is_empty());
        let text = "Er sagte „Hallo“";
        assert!(resolve_issues(text, vec![issue("Hallo“", "„Hallo“")]).is_empty());
    }

    #[test]
    fn skips_an_occurrence_where_the_suggestion_is_already_applied() {
        let text = "Gut. Gut";
        let issues = resolve_issues(text, vec![issue("Gut", "Gut.")]);
        assert_eq!((issues.len(), issues[0].start), (1, 5));
    }

    #[test]
    fn matches_repeated_originals_to_successive_occurrences() {
        let text = "das das Haus";
        let issues = resolve_issues(text, vec![issue("das", "Das"), issue("das", "dass")]);
        assert_eq!((issues[0].start, issues[1].start), (0, 4));
    }

    #[test]
    fn prompt_lists_only_enabled_categories() {
        let mut categories = default_categories();
        categories[2].enabled = false;
        let prompt = system_prompt(&categories);
        assert!(prompt.contains("\"correctness\":"));
        assert!(prompt.contains("\"clarity\":"));
        assert!(!prompt.contains("\"style\":"));
    }

    #[test]
    fn normalizes_model_categories() {
        let categories = default_categories();
        assert_eq!(normalize_category(Some("Clarity"), &categories).as_deref(), Some("clarity"));
        assert_eq!(normalize_category(Some("grammar"), &categories).as_deref(), Some("correctness"));
        assert_eq!(normalize_category(None, &categories).as_deref(), Some("correctness"));
    }

    #[test]
    fn old_settings_files_get_the_default_categories() {
        let config: AppConfig =
            serde_json::from_str(r#"{"base_url":"http://x/v1/","model":""}"#).expect("old config");
        assert_eq!(config.categories.len(), 3);
    }

    #[test]
    fn repairs_raw_control_characters_inside_strings() {
        let raw = "{\"issues\":[{\"original\":\"a\tb\",\n\"message\":\"line\nbreak\",\"replacement\":\"a b\"}]}";
        let analysis = parse_analysis(raw).expect("repaired JSON");
        assert_eq!(analysis.issues[0].original, "a\tb");
        assert_eq!(analysis.issues[0].message, "line\nbreak");
    }

    #[test]
    fn accepts_empty_object_and_bare_list() {
        assert!(parse_analysis("{}").expect("empty object").issues.is_empty());
        let analysis = parse_analysis(r#"[{"original":"a b","message":"m","replacement":"a, b"}]"#)
            .expect("bare list");
        assert_eq!(analysis.issues.len(), 1);
    }

    #[test]
    fn parses_fenced_issue_json() {
        let analysis =
            parse_analysis("```json\n{\"issues\":[]}\n```").expect("valid fenced analysis");
        assert!(analysis.issues.is_empty());
    }

    #[test]
    fn builds_models_endpoint_with_one_separator() {
        assert_eq!(models_endpoint("http://localhost:8000/v1/"), "http://localhost:8000/v1/models");
    }

    #[test]
    fn builds_chat_completions_endpoint_with_one_separator() {
        assert_eq!(
            chat_completions_endpoint("http://127.0.0.1:8103/v1/"),
            "http://127.0.0.1:8103/v1/chat/completions"
        );
        assert_eq!(
            chat_completions_endpoint("http://127.0.0.1:8103/v1"),
            "http://127.0.0.1:8103/v1/chat/completions"
        );
    }

    #[test]
    fn deserializes_overlay_payload_from_frontend_shape() {
        let payload: OverlayPayload = serde_json::from_str(
            r#"{"issues":[],"checking":true,"fieldBounds":{"x":120.0,"y":120.0,"width":300.0,"height":40.0}}"#,
        )
        .expect("frontend overlay payload should deserialize");
        assert_eq!(payload.field_bounds.x, 120.0);
        assert_eq!(payload.field_bounds.height, 40.0);
        assert_eq!(payload.state["checking"], true);
    }

    const SCREEN: Rect = Rect {
        x: 0.0,
        y: 32.0,
        width: 1440.0,
        height: 868.0,
    };

    fn layout(field: Rect, expanded: bool, card_height: f64) -> OverlayLayout {
        OverlayLayout {
            visible: true,
            field,
            expanded,
            card_height,
            window: Rect::default(),
            anchor: None,
            card_width: 0.0,
        }
    }

    #[test]
    fn overlay_has_no_window_without_an_open_card() {
        let field = Rect { x: 100.0, y: 200.0, width: 400.0, height: 120.0 };
        assert_eq!(overlay_frame(&layout(field, false, 0.0), &SCREEN), None);
        // Expanded without a word to anchor to: nothing to show either.
        assert_eq!(overlay_frame(&layout(field, true, 200.0), &SCREEN), None);
    }

    #[test]
    fn open_card_sits_at_its_word_and_fits_on_screen() {
        let field = Rect { x: 100.0, y: 200.0, width: 400.0, height: 120.0 };
        let word = Rect { x: 300.0, y: 240.0, width: 60.0, height: 18.0 };
        let open = OverlayLayout { anchor: Some(word), ..layout(field, true, 5000.0) };
        let frame = overlay_frame(&open, &SCREEN).expect("an open card has a window");
        assert_eq!(frame.window.x + WINDOW_PAD, word.x);
        assert_eq!(frame.window.height, CARD_MAX_HEIGHT + 2.0 * WINDOW_PAD);
    }

    #[test]
    fn anchored_card_opens_below_the_word_or_above_near_the_bottom() {
        let word = Rect { x: 300.0, y: 400.0, width: 60.0, height: 18.0 };
        let below = anchored_frame(&word, CARD_WIDTH, 150.0, &SCREEN);
        assert_eq!(below.direction, Direction::Down);
        assert_eq!(below.window.y + WINDOW_PAD, word.bottom() + ANCHOR_GAP);
        assert_eq!(below.window.x + WINDOW_PAD, word.x);
        let low_word = Rect { y: 850.0, ..word };
        let above = anchored_frame(&low_word, CARD_WIDTH, 150.0, &SCREEN);
        assert_eq!(above.direction, Direction::Up);
        assert_eq!(above.window.bottom() - WINDOW_PAD, low_word.y - ANCHOR_GAP);
    }

    #[test]
    fn wide_card_shifts_left_to_stay_on_screen() {
        let field = Rect { x: 100.0, y: 200.0, width: 400.0, height: 120.0 };
        let selection = Rect { x: 1600.0, y: 240.0, width: 300.0, height: 40.0 };
        let open = OverlayLayout { anchor: Some(selection), card_width: 520.0, ..layout(field, true, 200.0) };
        let frame = overlay_frame(&open, &SCREEN).expect("an open card has a window");
        assert_eq!(frame.window.width, 520.0 + 2.0 * WINDOW_PAD);
        assert_eq!(frame.window.right() - WINDOW_PAD, SCREEN.right() - SCREEN_MARGIN);
    }

    #[test]
    fn handle_spans_all_lines_left_of_the_text_and_is_never_tiny() {
        let lines = [
            Rect { x: 200.0, y: 100.0, width: 300.0, height: 16.0 },
            Rect { x: 120.0, y: 118.0, width: 380.0, height: 16.0 },
            Rect { x: 120.0, y: 136.0, width: 90.0, height: 16.0 },
        ];
        let handle = handle_rect(&lines, None).expect("a selection with lines has a handle");
        assert_eq!(handle.right(), 120.0 + HANDLE_OVERLAP);
        assert_eq!((handle.y, handle.bottom()), (100.0, 152.0));
        // One short line: the handle stays big enough to hit.
        let one = handle_rect(&lines[..1], None).unwrap();
        assert_eq!(one.height, HANDLE_MIN_HEIGHT);
        assert_eq!(one.y + one.height / 2.0, 108.0);
        assert_eq!(handle_rect(&[], None), None);
    }

    #[test]
    fn handle_sits_left_of_the_paragraph_not_of_the_selection() {
        let lines = [Rect { x: 300.0, y: 100.0, width: 120.0, height: 16.0 }];
        let handle = handle_rect(&lines, Some(80.0)).unwrap();
        assert_eq!(handle.right(), 80.0 + HANDLE_OVERLAP);
        assert_eq!(handle.y + handle.height / 2.0, 108.0);
        // A later line of the selection that starts further left wins.
        let handle = handle_rect(&lines, Some(400.0)).unwrap();
        assert_eq!(handle.right(), 300.0 + HANDLE_OVERLAP);
    }

    #[test]
    fn rewrites_lose_fences_and_added_quotes_only() {
        assert_eq!(clean_rewrite("```text\nKurz und gut.\n```", "Lang."), "Kurz und gut.");
        assert_eq!(clean_rewrite("  \"Kurz und gut.\" ", "Lang."), "Kurz und gut.");
        assert_eq!(clean_rewrite("„Kurz.“", "Lang."), "Kurz.");
        // Quotes the input had are the user's.
        assert_eq!(clean_rewrite("\"Kurz.\"", "\"Lang.\""), "\"Kurz.\"");
        assert_eq!(clean_rewrite("Er sagte \"ja\".", "x"), "Er sagte \"ja\".");
    }

    #[test]
    fn messages_start_with_today() {
        assert_eq!(
            dated("Text:\nendete".into(), Some("Wednesday, 11 November 2026, 09:15")),
            "Today is Wednesday, 11 November 2026, 09:15 (for dates and tenses; not part of the text).\n\nText:\nendete"
        );
        assert_eq!(dated("Text:\nx".into(), None), "Text:\nx");
        let now = now_for_model().expect("local time");
        assert!(now.contains(" 20") && now.contains(", ") && now.contains(':'), "{now}");
    }

    #[test]
    fn context_window_is_read_from_the_model_lists_of_several_servers() {
        let list = |entry: serde_json::Value| serde_json::json!({ "object": "list", "data": [{ "id": "other", "max_model_len": 1 }, entry] });
        let vllm = list(serde_json::json!({ "id": "gemma", "max_model_len": 32768 }));
        assert_eq!(listed_context_window(&vllm, "gemma"), Some(32768));
        let openrouter = list(serde_json::json!({ "id": "x/y", "context_length": "131072" }));
        assert_eq!(listed_context_window(&openrouter, "x/y"), Some(131072));
        let nested = list(serde_json::json!({ "id": "x/z", "top_provider": { "context_length": 64000 } }));
        assert_eq!(listed_context_window(&nested, "x/z"), Some(64000));
        let gemini = list(serde_json::json!({ "id": "models/gemini-2.5-pro", "inputTokenLimit": 1048576 }));
        assert_eq!(listed_context_window(&gemini, "gemini-2.5-pro"), Some(1048576));
        // OpenAI lists none; an unknown model has none.
        assert_eq!(listed_context_window(&list(serde_json::json!({ "id": "gpt-5", "owned_by": "openai" })), "gpt-5"), None);
        assert_eq!(listed_context_window(&vllm, "missing"), None);
        // Without a model: the first entry (a server with one model).
        assert_eq!(listed_context_window(&vllm, ""), Some(1));
    }

    #[test]
    fn ollama_context_window_comes_from_the_loaded_model() {
        let ps = serde_json::json!({ "models": [{ "name": "gemma3:12b", "context_length": 8192 }, { "name": "llama3.1:latest", "context_length": 4096 }] });
        assert_eq!(ollama_context_window(&ps, "gemma3:12b"), Some(8192));
        assert_eq!(ollama_context_window(&ps, "llama3.1"), Some(4096));
        assert_eq!(ollama_context_window(&ps, "qwen3"), None);
        assert_eq!(server_root("http://localhost:11434/v1/"), "http://localhost:11434");
    }

    #[test]
    fn compose_budget_leaves_room_for_the_answer_and_the_note() {
        let small = compose_budget(8192, None, None, 300);
        assert_eq!(small.max_tokens, 2048);
        assert_eq!(small.chars, (8192 - 2048 - 700) * 3);
        let large = compose_budget(128_000, Some(128_000), None, 0);
        assert_eq!(large.max_tokens, 4096);
        assert_eq!(large.chars, (128_000 - 4096 - 600) * 3);
        assert_eq!(compose_budget(10_000_000, None, None, 0).chars, COMPOSE_CONTEXT_MAX);
        // A tiny window leaves nothing for context rather than overflowing.
        assert_eq!(compose_budget(512, None, None, 3000).chars, 0);
        let manual = compose_budget(8192, None, Some(50_000), 0);
        assert!(manual.manual);
        assert_eq!(manual.chars, 50_000);
    }

    #[test]
    fn compose_message_gives_the_note_and_the_context_with_its_place() {
        let message = compose_message("  kurz zusagen\r", Some("Hallo Vera,\r\r[[NOTE]]\r\r> Passt Dienstag?"));
        assert!(message.starts_with("Note (what to write):\nkurz zusagen\n\n"));
        assert!(message.ends_with("Hallo Vera,\n\n[[NOTE]]\n\n> Passt Dienstag?"));
        for empty in [None, Some(""), Some(" [[NOTE]]\n")] {
            assert!(compose_message("schreib was", empty).ends_with("The field holds no other text."));
        }
    }

    #[test]
    fn old_settings_files_get_the_compose_shortcut() {
        let shortcuts: Shortcuts = serde_json::from_str(r#"{"improve":{"keys":"Control+Alt+KeyI","key":"I"}}"#).unwrap();
        assert_eq!(shortcuts.improve.key, "I");
        assert_eq!(shortcuts.compose, default_compose_shortcut());
        assert!(shortcuts.compose.keys.parse::<tauri_plugin_global_shortcut::Shortcut>().is_ok());
    }

    #[test]
    fn rewrite_message_names_the_language_of_the_text() {
        // An English text with a German instruction came back German (2026-12-09).
        let message = rewrite_message(
            "Contribution to Task 3.2 by updating the method and data to create a new version of the database.",
            "Formuliere den Text um.",
            &default_text_languages(),
        );
        assert_eq!(
            message,
            "Instruction: Formuliere den Text um.\nThe text is in English. Unless the instruction asks for a translation, \
             write the result in English.\n\nText:\nContribution to Task 3.2 by updating the method and data to create a new \
             version of the database."
        );
        assert_eq!(text_language("Die Zahlen für 2020 basieren auf dem Datensatz und sind vergleichbar.", &default_text_languages()), Some("German"));
        assert_eq!(text_language("Please do so until December.", &default_text_languages()), None, "one word is not enough");
        assert_eq!(text_language("The Thünen-Institut und die Daten of the EU", &default_text_languages()), None, "mixed");
        assert_eq!(text_language("Hallo", &default_text_languages()), None);
        assert_eq!(text_language("Nous avons mis à jour la méthode et les données pour la base.", &["fr".into(), "it".into(), "es".into()]), Some("French"));
        assert_eq!(text_language("Abbiamo aggiornato il metodo e i dati per creare una nuova versione della banca dati.", &["fr".into(), "it".into(), "es".into()]), Some("Italian"));
    }

    #[test]
    fn rewrite_message_puts_the_instruction_before_the_text() {
        assert_eq!(rewrite_message("Hallo", " Shorten it. ", &default_text_languages()), "Instruction: Shorten it.\n\nText:\nHallo");
    }

    #[test]
    fn rewrite_message_gives_the_model_paragraph_breaks_it_reads_as_such() {
        // Word and Outlook end paragraphs with a lone \r, which models do
        // not read as a break: they answered with one paragraph, and the
        // card puts the field's breaks back only for as many paragraphs.
        assert_eq!(
            rewrite_message("Eins.\rZwei.\r\rDrei.\r\nVier.", "Rephrase.", &default_text_languages()),
            "Instruction: Rephrase.\n\nText:\nEins.\nZwei.\n\nDrei.\nVier."
        );
    }

    #[test]
    fn old_settings_files_get_the_default_rewrite_modes() {
        let config: AppConfig = serde_json::from_str(r#"{"base_url":"http://x/v1/","model":""}"#).unwrap();
        let ids: Vec<_> = config.rewrite_modes.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, ["rephrase", "translate", "shorten", "friendly", "formal"]);
        assert_eq!(config.default_action, IMPROVE);
        assert!(config.rewrite_modes.iter().find(|m| m.id == "translate").unwrap().prompt.contains("{language}"));
    }

    #[test]
    fn unchanged_built_in_names_follow_the_ui_language() {
        let mut config: AppConfig = serde_json::from_str(r#"{"base_url":"http://x/v1/","model":""}"#).unwrap();
        localize_names(&mut config, "en");
        config.rewrite_modes[1].name = "Mein Übersetzen".into();
        let prompt = config.rewrite_modes[0].prompt.clone();
        localize_names(&mut config, "de");
        let names: Vec<_> = config.rewrite_modes.iter().map(|m| m.name.as_str()).collect();
        assert_eq!(names[0], i18n::t_in("de", "rewrite.rephrase.name"));
        assert_ne!(names[0], i18n::t_in("en", "rewrite.rephrase.name"));
        // Renamed by the user: kept.
        assert_eq!(names[1], "Mein Übersetzen");
        assert_eq!(config.categories[0].name, i18n::t_in("de", "category.correctness.name"));
        assert_eq!(config.rewrite_modes[0].prompt, prompt);
        localize_names(&mut config, "en");
        assert_eq!(config.rewrite_modes[0].name, "Rephrase");
    }

    #[test]
    fn default_action_falls_back_to_improve() {
        let modes = default_rewrite_modes();
        assert_eq!(valid_default_action("shorten", &modes), "shorten");
        assert_eq!(valid_default_action("gone", &modes), IMPROVE);
        let off: Vec<_> = modes.into_iter().map(|m| RewriteMode { enabled: false, ..m }).collect();
        assert_eq!(valid_default_action("shorten", &off), IMPROVE);
    }

    fn inputs() -> TrayInputs {
        TrayInputs {
            paused: false,
            app: Some(platform::AppStatus {
                bundle_id: "com.apple.TextEdit".into(),
                name: "TextEdit".into(),
                excluded: false,
                snoozed_until: None,
            }),
            now: 1_000,
            accessibility: true,
            model: Reach::Ok,
            languagetool: None,
            document: DocumentState::default(),
        }
    }

    #[test]
    fn dot_is_green_when_the_app_is_on_and_the_model_answers() {
        assert_eq!(tray_view(&inputs()).dot, Some(platform::StatusDot::Green));
    }

    #[test]
    fn no_dot_where_emendo_is_off() {
        let mut off = inputs();
        off.app.as_mut().unwrap().excluded = true;
        off.model = Reach::Unreachable("down".into());
        assert_eq!(tray_view(&off).dot, None);
        assert_eq!(tray_view(&off).status, "Off in TextEdit");
        let mut snoozed = inputs();
        snoozed.app.as_mut().unwrap().snoozed_until = Some(2_000);
        assert_eq!(tray_view(&snoozed).dot, None);
        // An expired snooze no longer counts.
        snoozed.app.as_mut().unwrap().snoozed_until = Some(500);
        assert_eq!(tray_view(&snoozed).dot, Some(platform::StatusDot::Green));
        let paused = TrayInputs { paused: true, ..inputs() };
        assert_eq!(tray_view(&paused).dot, None);
    }

    #[test]
    fn dot_is_red_for_errors() {
        let red = Some(platform::StatusDot::Red);
        assert_eq!(tray_view(&TrayInputs { model: Reach::Unreachable("refused".into()), ..inputs() }).dot, red);
        assert_eq!(tray_view(&TrayInputs { model: Reach::Failed("500".into()), ..inputs() }).dot, red);
        assert_eq!(tray_view(&TrayInputs { accessibility: false, ..inputs() }).dot, red);
        let languagetool_down = TrayInputs { languagetool: Some(Reach::Unreachable("refused".into())), ..inputs() };
        assert_eq!(tray_view(&languagetool_down).dot, red);
        assert!(tray_view(&languagetool_down).tooltip.contains("refused"));
    }

    #[test]
    fn no_dot_before_the_model_was_heard_from() {
        assert_eq!(tray_view(&TrayInputs { model: Reach::Unknown, ..inputs() }).dot, None);
    }

    #[test]
    fn whole_document_check_is_offered_only_when_it_can_run() {
        let long = DocumentState { can_check_document: true, ..Default::default() };
        assert!(tray_view(&TrayInputs { document: long.clone(), ..inputs() }).can_check_document);
        assert!(!tray_view(&TrayInputs { document: long.clone(), paused: true, ..inputs() }).can_check_document);
        let running = DocumentState { progress: Some((3, 10)), ..Default::default() };
        let view = tray_view(&TrayInputs { document: running, ..inputs() });
        assert!(!view.can_check_document);
        assert_eq!(view.status, "Checking document… 3/10");
    }

    #[test]
    fn a_checked_document_says_what_was_found() {
        let checked = DocumentState { checked: Some("37 suggestions".into()), ..Default::default() };
        let view = tray_view(&TrayInputs { document: checked.clone(), ..inputs() });
        assert_eq!(view.status, "Document checked · 37 suggestions");
        assert_eq!(view.dot, Some(platform::StatusDot::Green));
        // A server problem still comes first.
        let view = tray_view(&TrayInputs { document: checked, model: Reach::Failed("500".into()), ..inputs() });
        assert_eq!(view.dot, Some(platform::StatusDot::Red));
    }

    #[test]
    fn windows_are_placed_with_the_scale_the_field_was_measured_with() {
        // A field 172 px from the top, measured at 150 %: the window goes to
        // 172 px too, whatever scale Tauri knows for it.
        let frame = Rect { x: -18.0, y: 172.0 / 1.5, width: 1718.0, height: 803.0 };
        let (position, size) = native_frame(&frame, Some(1.5));
        assert!(matches!(position, tauri::Position::Physical(p) if (p.x, p.y) == (-27, 172)), "{position:?}");
        assert!(matches!(size, tauri::Size::Physical(s) if (s.width, s.height) == (2577, 1205)), "{size:?}");
        // macOS works in points.
        let (position, size) = native_frame(&frame, None);
        assert!(matches!(position, tauri::Position::Logical(p) if p.x == -18.0), "{position:?}");
        assert!(matches!(size, tauri::Size::Logical(s) if s.width == 1718.0), "{size:?}");
    }
}
