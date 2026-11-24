// The pure part of the webview error reporting: what a failure turns into
// before it crosses the webview boundary. No import that needs a browser
// `window`, so the Node tests can load it. Only an error's name and its
// frames' positions are produced — never its message.

/// The error class of a failure, read from its message alone (or the value,
/// when it is a plain string), case-insensitively. The string is inspected
/// locally only; it is never sent.
export function classOf(error) {
  const text = (typeof error === "string" ? error : error && typeof error.message === "string" ? error.message : "").toLowerCase();
  if (text.includes("timed out") || text.includes("timeout")) return "timeout";
  if (text.includes("connect") || text.includes("refused")) return "connect";
  if (text.includes("json")) return "json";
  return "other";
}

/// One stack frame, `file:line:col`. WebKit (JSC) frames carry the function
/// name in front of the URL (`fn@url`, `async*fn@url`, `@url`); it is
/// dropped. The origin (`scheme://host[:port]`, the host empty as in
/// `file:///…`) and any query or hash is stripped — or null when the line
/// carries no position.
function frameOf(line) {
  const match = line.match(/([^\s()]+):(\d+):(\d+)/);
  if (!match) return null;
  let file = match[1];
  // The function name ends at the last "@" that starts the URL.
  const at = file.lastIndexOf("@");
  if (at !== -1) {
    const url = file.slice(at + 1);
    if (url.includes("://") || url.startsWith("/")) file = url;
  }
  file = file.replace(/^[a-zA-Z][a-zA-Z0-9+.-]*:\/\/[^/]*(?=\/)/, "").replace(/[?#].*$/, "");
  return `${file}:${match[2]}:${match[3]}`;
}

/// The positions of a stack's frames, at most 20. V8's first line is the
/// message (the error's name, the message after a ":"): it is skipped, so
/// the message is never read. WebKit (JSC) stacks have no message line;
/// every line is a frame and nothing is skipped.
function framesOf(stack, name) {
  if (typeof stack !== "string") return [];
  const lines = stack.split("\n");
  const first = lines[0];
  const isMessage = name !== "" && (first === name || first.startsWith(name + ":"));
  const frames = [];
  for (const line of isMessage ? lines.slice(1) : lines) {
    const frame = frameOf(line);
    if (!frame) continue;
    frames.push(frame);
    if (frames.length === 20) break;
  }
  return frames;
}

/// What leaves the webview for a failure: its name and its frames'
/// positions. A non-Error value (a string or undefined rejection reason)
/// becomes "unknown" without frames; any other value its type. Never throws,
/// and never includes the message or the value's own text.
export function sanitizeError(error) {
  try {
    if (error instanceof Error) {
      const name = typeof error.name === "string" && error.name ? error.name : "Error";
      return { name, frames: framesOf(error.stack, name) };
    }
    if (error == null || typeof error === "string") return { name: "unknown", frames: [] };
    return { name: typeof error, frames: [] };
  } catch {
    return { name: "unknown", frames: [] };
  }
}
