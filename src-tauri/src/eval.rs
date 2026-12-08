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
//! each request is sent `EMENDO_EVAL_RUNS` times (default 5), `EMENDO_EVAL_PARALLEL` at a time (default 4). The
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
    let parallel: usize = std::env::var("EMENDO_EVAL_PARALLEL").ok().and_then(|v| v.parse().ok()).unwrap_or(4);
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
        context_windows: Mutex::new(std::collections::HashMap::new()),
        requests: Mutex::new(std::collections::HashMap::new()),
        unsupported_params: Mutex::new(std::collections::HashSet::new()),
        health: Mutex::new(Health::default()),
        shortcut_errors: Mutex::new(std::collections::HashMap::new()),
    };
    let system = system_prompt(&config.categories);
    // EMENDO_EVAL_WRONG: a JSON file of marked suggestions (like
    // scripts/eval/wrong-examples.json) sent as counter-examples with every
    // request; the config's `learn_from_wrong` does not apply here.
    let wrong: Vec<WrongSuggestion> = std::env::var("EMENDO_EVAL_WRONG")
        .ok()
        .map(|path| serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap())
        .unwrap_or_default();
    let wrong = &wrong[..];
    // EMENDO_EVAL_TODAY fixes the date, so runs on different days compare.
    let now = std::env::var("EMENDO_EVAL_TODAY").ok().or_else(now_for_model);
    let max_tokens_override: Option<u32> = std::env::var("EMENDO_EVAL_MAX_TOKENS").ok().and_then(|v| v.parse().ok());
    let max_tokens_override = &max_tokens_override;
    // EMENDO_EVAL_COMMAND answers with a shell command instead of the
    // configured server (e.g. scripts/eval/vibe.sh): the user message on its
    // stdin, the system prompt in the file EMENDO_EVAL_SYSTEM_FILE names, the
    // answer on its stdout.
    let command = std::env::var("EMENDO_EVAL_COMMAND").ok();
    let command = command.as_deref();
    let system_file = format!("{output}.system.txt");
    if command.is_some() {
        std::fs::write(&system_file, &system).unwrap();
    }
    let system_file = &system_file;
    // Each answer goes to `<out>.partial.jsonl` as it arrives (its line count
    // is the progress). A run started again with the same EMENDO_EVAL_OUT skips
    // the requests answered there without an error; delete it to start over.
    let partial = format!("{output}.partial.jsonl");
    let earlier: Vec<serde_json::Value> = std::fs::read_to_string(&partial)
        .unwrap_or_default()
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect();
    let answered = |answer: &serde_json::Value| (answer["id"].as_str().unwrap_or_default().to_string(), answer["run"].as_u64().unwrap_or_default() as usize);
    let done: std::collections::HashSet<(String, usize)> = earlier.iter().filter(|a| a["error"].is_null()).map(answered).collect();
    let done = &done;
    let partial_file = Mutex::new(std::fs::OpenOptions::new().create(true).append(true).open(&partial).unwrap());
    let partial_file = &partial_file;
    let jobs = requests
        .iter()
        .flat_map(|request| (0..runs).map(move |run| (request, run)))
        .filter(|(request, run)| !done.contains(&(request.id.clone(), *run)));
    let answers = tauri::async_runtime::block_on(
        futures_util::stream::iter(jobs)
            .map(|(request, run)| {
                let (state, config, system, now, wrong) = (&state, &config, &system, &now, wrong);
                async move {
                    let message = dated(check_message(&request.text, &request.known, wrong, &request.before, &request.after), now.as_deref());
                    let started = std::time::Instant::now();
                    // EMENDO_EVAL_MAX_TOKENS raises the app's budget for models
                    // that always reason first (and fail in the app with it).
                    let max_tokens = max_tokens_override.unwrap_or((256 + request.text.chars().count() as u32).min(4096));
                    let content = match command {
                        Some(command) => run_command(command, &system_file, &message).await,
                        None => chat_json_once(state, config, system, &message, issues_schema(&config.categories), max_tokens, None).await,
                    };
                    let ms = started.elapsed().as_millis() as u64;
                    let issues = content
                        .and_then(|content| parse_analysis(&content))
                        .map(|analysis| resolve_issues(&request.text, analysis.issues));
                    let answer = serde_json::json!({
                        "id": request.id,
                        "run": run,
                        "ms": ms,
                        "issues": issues.as_ref().ok(),
                        "error": issues.as_ref().err(),
                    });
                    use std::io::Write;
                    writeln!(partial_file.lock().unwrap(), "{answer}").unwrap();
                    answer
                }
            })
            .buffer_unordered(parallel)
            .collect::<Vec<_>>(),
    );
    // The earlier answers without error, then this run's.
    let answers: Vec<_> = earlier.into_iter().filter(|a| a["error"].is_null() && done.contains(&answered(a))).chain(answers).collect();
    let mut seen = std::collections::HashSet::new();
    let answers: Vec<_> = answers.into_iter().rev().filter(|a| seen.insert(answered(a))).collect::<Vec<_>>().into_iter().rev().collect();
    std::fs::write(output, serde_json::to_string_pretty(&answers).unwrap()).unwrap();
}

/// One answer from EMENDO_EVAL_COMMAND (run by `sh -c`, off the async threads
/// so that four of them run at once).
async fn run_command(command: &str, system_file: &str, message: &str) -> Result<String, String> {
    let (command, system_file, message) = (command.to_string(), system_file.to_string(), message.to_string());
    tauri::async_runtime::spawn_blocking(move || {
        use std::io::Write;
        let mut child = std::process::Command::new("sh")
            .arg("-c")
            .arg(&command)
            .env("EMENDO_EVAL_SYSTEM_FILE", &system_file)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .map_err(|e| format!("Could not start the eval command: {e}"))?;
        child.stdin.take().unwrap().write_all(message.as_bytes()).map_err(|e| e.to_string())?;
        let output = child.wait_with_output().map_err(|e| e.to_string())?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(format!("Eval command failed ({}): {}", output.status, stderr.trim().chars().take(300).collect::<String>()));
        }
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}
