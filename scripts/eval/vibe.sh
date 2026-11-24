#!/bin/sh
# Answers one eval request with Mistral Vibe in headless mode, for
# EMENDO_EVAL_COMMAND in src-tauri/src/eval.rs: the user message on stdin, the
# system prompt in $EMENDO_EVAL_SYSTEM_FILE. It runs in an empty folder with
# no tools, so only Vibe's own framing is added to the app's prompt.
#
#   EMENDO_EVAL_COMMAND=$PWD/scripts/eval/vibe.sh VIBE_MODEL=mistral-large-4-0 VIBE_THINKING=low ...
set -e
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir "$work/cwd"
cat > "$work/prompt.txt"
vibe --prompt-file "$work/prompt.txt" --system-prompt-file "$EMENDO_EVAL_SYSTEM_FILE" \
  --model "${VIBE_MODEL:-mistral-large-4-0}" --thinking "${VIBE_THINKING:-low}" \
  --max-turns 1 --enabled-tools none --output text --trust --workdir "$work/cwd" 2>"$work/err" \
  || { cat "$work/err" >&2; exit 1; }
