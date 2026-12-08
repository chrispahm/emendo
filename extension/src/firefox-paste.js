// Page world: Firefox's clipboard item needs the document's principal so
// Docs can read it. The isolated probe has already verified the selection.
document.addEventListener("emendo-docs-paste", (event) => {
  const iframe = event.target;
  // Which guard stopped the paste (no text). Docs does not cancel the
  // event, so whether it took the text shows only in the annotated text.
  const report = (step) => console.info(`[emendo] firefox paste: ${step}`);
  if (!iframe.matches?.("iframe.docs-texteventtarget-iframe")) return report("not the input iframe");
  if (typeof event.detail !== "string") return report(`detail is ${typeof event.detail}`);
  const target = iframe.contentDocument?.querySelector("[contenteditable=true]");
  if (!target) return report("no editable");
  if (!document.hasFocus()) return report("no focus");
  const { ClipboardEvent } = iframe.contentWindow;
  // Gecko ignores `clipboardData` in the constructor and gives the event an
  // empty DataTransfer (measured live: no types). It takes the text from its
  // own `dataType`/`data` fields instead, or through the event's DataTransfer.
  const paste = new ClipboardEvent("paste", {
    bubbles: true, cancelable: true, dataType: "text/plain", data: event.detail,
  });
  if (paste.clipboardData && !paste.clipboardData.types?.length) {
    paste.clipboardData.setData("text/plain", event.detail);
  }
  if (!paste.clipboardData?.types?.length) return report("no clipboard data");
  target.dispatchEvent(paste);
}, true);
