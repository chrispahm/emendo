use std::{fs, path::PathBuf, sync::Mutex};

use reqwest::Client;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State, WindowEvent};

mod platform;
use platform::Rect;

/// The default port of vLLM and SGLang's OpenAI-compatible servers.
const DEFAULT_BASE_URL: &str = "http://localhost:8000/v1/";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    pub base_url: String,
    pub model: String,
    #[serde(default)]
    pub api_key: String,
    #[serde(default = "default_debounce")]
    pub debounce_ms: u64,
    #[serde(default = "default_temperature")]
    pub temperature: f32,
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
            base_url: DEFAULT_BASE_URL.to_string(),
            // Empty: use the first model the server lists (see resolve_model).
            model: String::new(),
            api_key: String::new(),
            debounce_ms: default_debounce(),
            temperature: default_temperature(),
        }
    }
}

struct AppState {
    config: Mutex<AppConfig>,
    client: Client,
    overlay: Mutex<OverlayLayout>,
    /// Model found on the server when none is configured: (base URL, model).
    detected_model: Mutex<Option<(String, String)>>,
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
}

// Overlay geometry in logical points. Keep in sync with the CSS variables in
// src/styles.css (--badge, --pad, --card-width, --card-inset).
const BADGE_SIZE: f64 = 26.0;
/// Transparent margin around the visible content so its shadow is not clipped.
const WINDOW_PAD: f64 = 10.0;
/// Distance between the badge and the field's bottom-right corner.
const BADGE_INSET: f64 = 6.0;
/// The expanded card extends this far beyond the badge, so the badge copy in
/// the card header lands exactly where the collapsed badge was.
const CARD_INSET: f64 = 6.0;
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

/// Badge position: bottom-right corner inside the visible field, or vertically
/// centred at the right edge of single-line fields. Always kept on screen.
fn badge_rect(field: &Rect, screen: &Rect) -> Rect {
    let x = field.right() - BADGE_INSET - BADGE_SIZE;
    let y = if field.height >= BADGE_SIZE + 2.0 * BADGE_INSET {
        field.bottom() - BADGE_INSET - BADGE_SIZE
    } else {
        field.y + (field.height - BADGE_SIZE) / 2.0
    };
    Rect {
        x: clamp(x, screen.x + SCREEN_MARGIN, screen.right() - SCREEN_MARGIN - BADGE_SIZE),
        y: clamp(y, screen.y + SCREEN_MARGIN, screen.bottom() - SCREEN_MARGIN - BADGE_SIZE),
        width: BADGE_SIZE,
        height: BADGE_SIZE,
    }
}

/// Window frame for the overlay. Collapsed, the window is just the badge (so it
/// never blocks clicks on the app underneath). Expanded, the card grows from
/// the badge: right edges aligned, downward if it fits on screen, else upward.
fn overlay_frame(layout: &OverlayLayout, screen: &Rect) -> OverlayFrame {
    let badge = badge_rect(&layout.field, screen);
    if !layout.expanded {
        return OverlayFrame {
            window: Rect {
                x: badge.x - WINDOW_PAD,
                y: badge.y - WINDOW_PAD,
                width: BADGE_SIZE + 2.0 * WINDOW_PAD,
                height: BADGE_SIZE + 2.0 * WINDOW_PAD,
            },
            direction: Direction::Down,
        };
    }
    let card_height = clamp(layout.card_height, BADGE_SIZE + 2.0 * CARD_INSET, CARD_MAX_HEIGHT)
        .min(screen.height - 2.0 * SCREEN_MARGIN);
    let width = CARD_WIDTH + 2.0 * WINDOW_PAD;
    let height = card_height + 2.0 * WINDOW_PAD;
    let card_right = badge.right() + CARD_INSET;
    let x = clamp(
        card_right + WINDOW_PAD - width,
        screen.x + SCREEN_MARGIN - WINDOW_PAD,
        screen.right() - SCREEN_MARGIN + WINDOW_PAD - width,
    );
    let card_top = badge.y - CARD_INSET;
    let fits_below = card_top + card_height <= screen.bottom() - SCREEN_MARGIN;
    let (y, direction) = if fits_below {
        (card_top - WINDOW_PAD, Direction::Down)
    } else {
        let card_bottom = badge.bottom() + CARD_INSET;
        let y = (card_bottom - card_height - WINDOW_PAD).max(screen.y + SCREEN_MARGIN - WINDOW_PAD);
        (y, Direction::Up)
    };
    OverlayFrame {
        window: Rect { x, y, width, height },
        direction,
    }
}

fn apply_overlay_layout(app: &AppHandle, layout: &mut OverlayLayout) -> Result<OverlayFrame, String> {
    let window = app
        .get_webview_window("overlay")
        .ok_or("Overlay window not found")?;
    let frame = overlay_frame(layout, &platform::display_bounds(&layout.field));
    layout.window = frame.window;
    window
        .set_size(tauri::Size::Logical(tauri::LogicalSize::new(
            frame.window.width,
            frame.window.height,
        )))
        .map_err(|e| e.to_string())?;
    window
        .set_position(tauri::Position::Logical(tauri::LogicalPosition::new(
            frame.window.x,
            frame.window.y,
        )))
        .map_err(|e| e.to_string())?;
    Ok(frame)
}

/// Tells the overlay whether the cursor is over its visible content (badge or
/// card). Polled because the inactive overlay webview gets no hover events.
fn start_hover_tracker(app: AppHandle) {
    std::thread::spawn(move || {
        let mut inside = false;
        loop {
            std::thread::sleep(std::time::Duration::from_millis(40));
            let window = {
                let state = app.state::<AppState>();
                let Ok(layout) = state.overlay.lock() else { continue };
                layout.visible.then_some(layout.window)
            };
            let now_inside = match (window, platform::cursor_position()) {
                (Some(w), Some((x, y))) => {
                    x >= w.x + WINDOW_PAD
                        && x <= w.right() - WINDOW_PAD
                        && y >= w.y + WINDOW_PAD
                        && y <= w.bottom() - WINDOW_PAD
                }
                _ => false,
            };
            if now_inside != inside {
                inside = now_inside;
                let _ = app.emit_to("overlay", "overlay-pointer", inside);
            }
        }
    });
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
        Ok(frame) => {
            let _ = app.emit_to("overlay", "overlay-direction", frame.direction);
        }
        Err(error) => eprintln!("[emendo] overlay-follow-failed error={error}"),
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
    pub message: String,
    #[serde(default)]
    pub replacement: Option<String>,
    #[serde(default)]
    pub category: Option<String>,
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

#[derive(Debug, Serialize)]
struct ChatCompletionRequest<'a> {
    model: &'a str,
    messages: Vec<ChatMessageRequest<'a>>,
    temperature: f32,
    max_tokens: u32,
    /// Turns off the "thinking" phase of reasoning models such as Qwen3
    /// (understood by vLLM and SGLang). With thinking enabled the model spent
    /// the whole token budget reasoning on longer texts and returned no JSON,
    /// and was ~5x slower.
    chat_template_kwargs: serde_json::Value,
}

#[derive(Debug, Serialize)]
struct ChatMessageRequest<'a> {
    role: &'a str,
    content: &'a str,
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

fn load_config(app: &AppHandle) -> AppConfig {
    config_path(app)
        .ok()
        .and_then(|path| fs::read_to_string(path).ok())
        .and_then(|json| serde_json::from_str(&json).ok())
        .unwrap_or_default()
}

#[tauri::command]
fn get_config(state: State<'_, AppState>) -> AppConfig {
    state.config.lock().expect("config mutex poisoned").clone()
}

#[tauri::command]
fn save_config(
    app: AppHandle,
    state: State<'_, AppState>,
    config: AppConfig,
) -> Result<AppConfig, String> {
    if config.base_url.trim().is_empty() {
        return Err("The base URL is required".into());
    }
    let json = serde_json::to_string_pretty(&config).map_err(|e| e.to_string())?;
    fs::write(config_path(&app)?, json).map_err(|e| e.to_string())?;
    *state.config.lock().map_err(|_| "config mutex poisoned")? = config.clone();
    Ok(config)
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

#[tauri::command]
fn open_accessibility_settings() -> Result<(), String> {
    platform::open_accessibility_settings()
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

/// The configured model, or — when none is set — the first model the server
/// lists under `/models` (most on-premise servers serve exactly one).
async fn resolve_model(state: &AppState, config: &AppConfig) -> Result<String, String> {
    if !config.model.trim().is_empty() {
        return Ok(config.model.trim().to_string());
    }
    if let Some((base_url, model)) = state.detected_model.lock().map_err(|_| "model mutex poisoned")?.clone() {
        if base_url == config.base_url {
            return Ok(model);
        }
    }
    let mut request = state.client.get(models_endpoint(&config.base_url));
    if !config.api_key.trim().is_empty() {
        request = request.bearer_auth(config.api_key.trim());
    }
    let models: ModelList = request
        .send()
        .await
        .map_err(|e| format!("Could not list the server's models: {e}"))?
        .json()
        .await
        .map_err(|e| format!("Invalid model list from the server: {e}"))?;
    let model = models
        .data
        .into_iter()
        .next()
        .ok_or("The server lists no models; set a model ID in the settings")?
        .id;
    *state.detected_model.lock().map_err(|_| "model mutex poisoned")? =
        Some((config.base_url.clone(), model.clone()));
    Ok(model)
}

#[tauri::command]
async fn check_text(text: String, state: State<'_, AppState>) -> Result<Analysis, String> {
    if text.trim().is_empty() {
        return Ok(Analysis { issues: Vec::new() });
    }

    let config = state
        .config
        .lock()
        .map_err(|_| "config mutex poisoned")?
        .clone();
    let endpoint = chat_completions_endpoint(&config.base_url);
    let model = resolve_model(&state, &config).await?;
    eprintln!(
        "[emendo] check-text chars={} endpoint={} model={}",
        text.chars().count(),
        endpoint,
        model
    );
    let system_prompt = "You are a precise writing assistant. Check the user's text for grammar, spelling, punctuation, and obvious clarity problems. Return JSON only, with no markdown or explanation, in this exact shape: {\"issues\":[{\"original\":\"exact text from the input\",\"replacement\":\"corrected text\",\"message\":\"Short explanation\",\"category\":\"grammar\"}]}. Rules: `original` must be copied character for character from the input and contain at least one complete word; include neighbouring words when needed to make it unique. `replacement` is the full corrected version of `original`. For a missing punctuation mark, include the word before it, e.g. original \"gemacht weil\", replacement \"gemacht, weil\". Do not report offsets. Write `message` in the language of the input text. Use an empty issues array when there are no problems.";
    let request = ChatCompletionRequest {
        model: &model,
        messages: vec![
            ChatMessageRequest {
                role: "system",
                content: system_prompt,
            },
            ChatMessageRequest {
                role: "user",
                content: &text,
            },
        ],
        temperature: config.temperature,
        // Room for many issues in a long chunk; a cut-off answer is invalid JSON.
        max_tokens: (512 + text.chars().count() as u32).min(4096),
        chat_template_kwargs: serde_json::json!({ "enable_thinking": false }),
    };

    let mut builder = state.client.post(endpoint).json(&request);
    if !config.api_key.trim().is_empty() {
        builder = builder.bearer_auth(config.api_key.trim());
    }
    let response = builder
        .send()
        .await
        .map_err(|e| format!("Backend request failed: {e}"))?;
    let status = response.status();
    let body = response
        .text()
        .await
        .map_err(|e| format!("Could not read backend response: {e}"))?;
    eprintln!("[emendo] backend-response status={} bytes={}", status, body.len());
    if !status.is_success() {
        return Err(format!("Backend returned {status}: {body}"));
    }
    let completion: ChatCompletionResponse = serde_json::from_str(&body)
        .map_err(|e| format!("Invalid chat completion response: {e}"))?;
    let choice = completion
        .choices
        .first()
        .ok_or("Backend returned no choices")?;
    let content = choice.message.content.as_deref().unwrap_or_default().trim();
    if content.is_empty() && choice.finish_reason.as_deref() == Some("length") {
        return Err("The model used its whole token budget without answering (is a thinking/reasoning mode enabled?)".into());
    }
    let mut analysis = parse_analysis(content)?;
    let reported = analysis.issues.len();
    analysis.issues = resolve_issues(&text, analysis.issues);
    if analysis.issues.len() != reported {
        eprintln!(
            "[emendo] dropped-issues count={} (original not found or no-op)",
            reported - analysis.issues.len()
        );
    }
    eprintln!(
        "[emendo] analysis-complete issues={}",
        analysis.issues.len()
    );
    Ok(analysis)
}

/// Locates each issue's `original` text in `text` and sets UTF-16 offsets.
/// Issues whose original cannot be found, that change nothing, or that overlap
/// an earlier issue are dropped rather than applied at a wrong position.
/// Repeated originals are matched to successive occurrences.
fn resolve_issues(text: &str, issues: Vec<Issue>) -> Vec<Issue> {
    let mut taken: Vec<(usize, usize)> = Vec::new();
    let mut resolved = Vec::new();
    for mut issue in issues {
        if issue.original.is_empty() || issue.replacement.as_deref() == Some(issue.original.as_str()) {
            continue;
        }
        let span = text
            .match_indices(issue.original.as_str())
            .map(|(byte, matched)| (byte, byte + matched.len()))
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
    let parsed = if cleaned.starts_with('[') {
        serde_json::from_str::<Vec<Issue>>(cleaned).map(|issues| Analysis { issues })
    } else {
        serde_json::from_str::<Analysis>(cleaned)
    };
    parsed.map_err(|e| {
        let start: String = cleaned.chars().take(60).collect();
        format!("Backend returned invalid issue JSON: {e} (answer starts with {start:?})")
    })
}

#[tauri::command]
fn apply_fix(
    segment_start: usize,
    segment_text: String,
    start: usize,
    end: usize,
    replacement: String,
) -> Result<(), String> {
    let started = std::time::Instant::now();
    let result = platform::replace_range(segment_start, &segment_text, start, end, &replacement);
    eprintln!(
        "[emendo] apply-fix ok={} after {:?}{}",
        result.is_ok(),
        started.elapsed(),
        result.as_ref().err().map(|e| format!(" error={e}")).unwrap_or_default()
    );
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
    let frame = {
        let mut layout = state.overlay.lock().map_err(|_| "overlay mutex poisoned")?;
        // Keep an open card open when a re-check result arrives; the UI
        // re-measures and resizes it right after rendering.
        layout.expanded = layout.visible && layout.expanded;
        layout.visible = true;
        layout.field = payload.field_bounds;
        apply_overlay_layout(&app, &mut layout)?
    };
    eprintln!(
        "[emendo] show-overlay issues={} window=({},{} {}x{}) field=({},{} {}x{})",
        payload
            .state
            .get("issues")
            .and_then(|issues| issues.as_array())
            .map_or(0, Vec::len),
        frame.window.x,
        frame.window.y,
        frame.window.width,
        frame.window.height,
        payload.field_bounds.x,
        payload.field_bounds.y,
        payload.field_bounds.width,
        payload.field_bounds.height
    );
    window
        .emit("overlay-state", payload)
        .map_err(|e| e.to_string())?;
    window.show().map_err(|e| e.to_string())?;
    if let Ok(ns_window) = window.ns_window() {
        eprintln!("[emendo] overlay-panel {}", platform::overlay_panel_state(ns_window));
    }
    Ok(())
}

/// Grows the overlay into the suggestion card (or shrinks it back to the
/// badge). Returns which way the card opened so the UI can mirror its layout.
#[tauri::command]
fn set_overlay_expanded(
    app: AppHandle,
    state: State<'_, AppState>,
    expanded: bool,
    card_height: f64,
) -> Result<Direction, String> {
    let frame = {
        let mut layout = state.overlay.lock().map_err(|_| "overlay mutex poisoned")?;
        if !layout.visible {
            return Err("Overlay is hidden".into());
        }
        layout.expanded = expanded;
        layout.card_height = card_height;
        apply_overlay_layout(&app, &mut layout)?
    };
    Ok(frame.direction)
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
    }
    if let Some(window) = app.get_webview_window("overlay") {
        window.hide().map_err(|e| e.to_string())?;
        let _ = window.emit("overlay-hidden", ());
    }
    Ok(())
}

pub fn run() {
    tauri::Builder::default()
        .manage(AppState {
            config: Mutex::new(AppConfig::default()),
            client: Client::new(),
            overlay: Mutex::new(OverlayLayout::default()),
            detected_model: Mutex::new(None),
        })
        .invoke_handler(tauri::generate_handler![
            get_config,
            save_config,
            get_accessibility_status,
            get_process_path,
            open_accessibility_settings,
            check_text,
            apply_fix,
            read_field_text,
            show_overlay,
            set_overlay_expanded,
            hide_overlay,
            refresh_field,
        ])
        .setup(|app| {
            let config = load_config(&app.handle());
            *app.state::<AppState>()
                .config
                .lock()
                .expect("config mutex poisoned") = config;
            if let Some(overlay) = app.get_webview_window("overlay") {
                match overlay.ns_window() {
                    Ok(ns_window) => platform::make_overlay_panel(ns_window),
                    Err(error) => eprintln!("[emendo] overlay-panel-failed error={error}"),
                }
            }
            start_hover_tracker(app.handle().clone());
            let handle = app.handle().clone();
            platform::start_monitor(app.handle().clone(), move |field| {
                follow_field(&handle, field.bounds)
            });
            Ok(())
        })
        .on_window_event(|window, event| {
            if window.label() == "main" && matches!(event, WindowEvent::CloseRequested { .. }) {
                if let Some(overlay) = window.app_handle().get_webview_window("overlay") {
                    let _ = overlay.close();
                }
            }
        })
        .run(tauri::generate_context!())
        .expect("error while running Emendo");
}

#[cfg(test)]
mod tests {
    use super::*;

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
            category: None,
        }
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
    fn matches_repeated_originals_to_successive_occurrences() {
        let text = "das das Haus";
        let issues = resolve_issues(text, vec![issue("das", "Das"), issue("das", "dass")]);
        assert_eq!((issues[0].start, issues[1].start), (0, 4));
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
        }
    }

    #[test]
    fn collapsed_badge_sits_in_bottom_right_corner_of_field() {
        let field = Rect { x: 100.0, y: 200.0, width: 400.0, height: 120.0 };
        let frame = overlay_frame(&layout(field, false, 0.0), &SCREEN);
        let badge_right = frame.window.right() - WINDOW_PAD;
        let badge_bottom = frame.window.bottom() - WINDOW_PAD;
        assert_eq!(badge_right, field.right() - BADGE_INSET);
        assert_eq!(badge_bottom, field.bottom() - BADGE_INSET);
        assert_eq!(frame.window.width, BADGE_SIZE + 2.0 * WINDOW_PAD);
    }

    #[test]
    fn badge_is_vertically_centred_in_single_line_fields() {
        let field = Rect { x: 100.0, y: 200.0, width: 300.0, height: 22.0 };
        let badge = badge_rect(&field, &SCREEN);
        assert_eq!(badge.y + badge.height / 2.0, field.y + field.height / 2.0);
    }

    #[test]
    fn expanded_card_opens_down_with_right_edge_at_badge() {
        let field = Rect { x: 100.0, y: 200.0, width: 400.0, height: 120.0 };
        let badge = badge_rect(&field, &SCREEN);
        let frame = overlay_frame(&layout(field, true, 200.0), &SCREEN);
        assert_eq!(frame.direction, Direction::Down);
        assert_eq!(frame.window.right() - WINDOW_PAD, badge.right() + CARD_INSET);
        assert_eq!(frame.window.y + WINDOW_PAD, badge.y - CARD_INSET);
    }

    #[test]
    fn expanded_card_flips_up_near_bottom_of_screen() {
        let field = Rect { x: 100.0, y: 760.0, width: 400.0, height: 120.0 };
        let badge = badge_rect(&field, &SCREEN);
        let frame = overlay_frame(&layout(field, true, 200.0), &SCREEN);
        assert_eq!(frame.direction, Direction::Up);
        assert_eq!(frame.window.bottom() - WINDOW_PAD, badge.bottom() + CARD_INSET);
    }

    #[test]
    fn expanded_card_stays_on_screen_for_fields_at_the_left_edge() {
        let field = Rect { x: 0.0, y: 200.0, width: 120.0, height: 30.0 };
        let frame = overlay_frame(&layout(field, true, 200.0), &SCREEN);
        assert!(frame.window.x + WINDOW_PAD >= SCREEN.x);
    }

    #[test]
    fn badge_is_clamped_to_screen_for_offscreen_fields() {
        let field = Rect { x: 1300.0, y: 850.0, width: 400.0, height: 300.0 };
        let badge = badge_rect(&field, &SCREEN);
        assert!(badge.right() <= SCREEN.right());
        assert!(badge.bottom() <= SCREEN.bottom());
    }
}
