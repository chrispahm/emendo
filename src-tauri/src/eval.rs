//! Sends prepared check requests to the configured model with the app's own
//! prompts, to compare how prompt or segmentation changes affect the answers.
//! Not a unit test: it needs the server and is run by hand.
//!
//! EMENDO_EVAL_IN=requests.json EMENDO_EVAL_OUT=answers.json \
//!   cargo test --manifest-path src-tauri/Cargo.toml --lib eval_requests -- --ignored
//!
//! `scripts/eval/` builds the requests from sample texts the way the checker
//! does and sums up the answers (see its README).
//!
//! The input is a JSON array of `{ "id", "text", "known"?, "before"?, "after"? }`;
//! each request is sent `EMENDO_EVAL_RUNS` times (default 5), 4 at a time. The
//! settings come from the app's `settings.json` (or `EMENDO_EVAL_CONFIG`). Each
//! message starts with today's date like the app's; `EMENDO_EVAL_TODAY` sets it
//! (e.g. "Wednesday, 11 November 2026, 09:15") so runs on other days compare.

use super::*;
use futures_util::StreamExt;

#[derive(Deserialize)]
struct EvalRequest {
    id: String,
    text: String,
    #[serde(default)]
    known: Vec<KnownIssue>,
    #[serde(default)]
    before: String,
    #[serde(default)]
    after: String,
}

#[test]
#[ignore]
fn eval_requests() {
    let input = std::env::var("EMENDO_EVAL_IN").expect("EMENDO_EVAL_IN");
    let output = std::env::var("EMENDO_EVAL_OUT").expect("EMENDO_EVAL_OUT");
    let runs: usize = std::env::var("EMENDO_EVAL_RUNS").ok().and_then(|v| v.parse().ok()).unwrap_or(5);
    let config_path = std::env::var("EMENDO_EVAL_CONFIG").unwrap_or_else(|_| {
        format!("{}/Library/Application Support/org.emendo.app/settings.json", std::env::var("HOME").unwrap())
    });
    let config: AppConfig = serde_json::from_str(&std::fs::read_to_string(config_path).unwrap()).unwrap();
    let requests: Vec<EvalRequest> = serde_json::from_str(&std::fs::read_to_string(input).unwrap()).unwrap();
    let state = AppState {
        config: Mutex::new(config.clone()),
        client: http_client(),
        overlay: Mutex::new(OverlayLayout::default()),
        underlines: Mutex::new(Underlines::default()),
        detected_model: Mutex::new(None),
        requests: Mutex::new(std::collections::HashMap::new()),
        unsupported_params: Mutex::new(std::collections::HashSet::new()),
        health: Mutex::new(Health::default()),
        shortcut_errors: Mutex::new(std::collections::HashMap::new()),
    };
    let system = system_prompt(&config.categories);
    // EMENDO_EVAL_TODAY fixes the date, so runs on different days compare.
    let now = std::env::var("EMENDO_EVAL_TODAY").ok().or_else(now_for_model);
    let jobs = requests.iter().flat_map(|request| (0..runs).map(move |run| (request, run)));
    let answers = tauri::async_runtime::block_on(
        futures_util::stream::iter(jobs)
            .map(|(request, run)| {
                let (state, config, system, now) = (&state, &config, &system, &now);
                async move {
                    let message = dated(check_message(&request.text, &request.known, &request.before, &request.after), now.as_deref());
                    let started = std::time::Instant::now();
                    let max_tokens = (256 + request.text.chars().count() as u32).min(4096);
                    let content = chat_json_once(state, config, system, &message, issues_schema(&config.categories), max_tokens, None).await;
                    let ms = started.elapsed().as_millis() as u64;
                    let issues = content
                        .and_then(|content| parse_analysis(&content))
                        .map(|analysis| resolve_issues(&request.text, analysis.issues));
                    serde_json::json!({
                        "id": request.id,
                        "run": run,
                        "ms": ms,
                        "issues": issues.as_ref().ok(),
                        "error": issues.as_ref().err(),
                    })
                }
            })
            .buffer_unordered(4)
            .collect::<Vec<_>>(),
    );
    std::fs::write(output, serde_json::to_string_pretty(&answers).unwrap()).unwrap();
}
