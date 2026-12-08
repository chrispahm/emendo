//! The browser launches a relay per native port. The relay passes native-messaging
//! frames through to the running app over an authenticated loopback socket.

use std::{
    collections::HashMap,
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    io::{self, Read, Write},
    net::{Ipv4Addr, Shutdown, TcpListener, TcpStream},
    path::Path,
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc, Arc, Mutex, MutexGuard, OnceLock,
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{
    i18n::t,
    platform::{FieldSnapshot, Fix, Rect, TextRange, SELECTION_LIMIT},
};

use super::{connection_path, register_host};

const ROLE: &str = "GoogleDocs";
const MAX_FRAME: usize = 8 * 1024 * 1024;
const FOCUS_AGE: Duration = Duration::from_secs(30);
const REFRESH_INTERVAL: Duration = Duration::from_secs(20);
const REPLACE_TIMEOUT: Duration = Duration::from_secs(4);

#[derive(Deserialize, Serialize)]
struct ConnectionFile {
    port: u16,
    token: String,
}

// The browser can start a relay while the app is publishing a new endpoint.
pub(super) fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let temporary = path.with_extension(Uuid::new_v4().to_string());
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(target_os = "macos")]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    // Windows inherits the ACL of the user's roaming AppData directory.
    let mut file = options.open(&temporary)?;
    let result = file
        .write_all(bytes)
        .and_then(|_| fs::rename(&temporary, path));
    if result.is_err() {
        let _ = fs::remove_file(temporary);
    }
    result
}

pub fn relay() -> io::Result<()> {
    #[cfg(windows)]
    super::windows::require_browser_pipes()?;
    let connection: ConnectionFile = serde_json::from_slice(&fs::read(connection_path()?)?)?;
    let mut socket = TcpStream::connect((Ipv4Addr::LOCALHOST, connection.port))?;
    writeln!(socket, "{}", connection.token)?;
    let mut input = socket.try_clone()?;
    thread::spawn(move || {
        let _ = io::copy(&mut io::stdin().lock(), &mut input);
        let _ = input.shutdown(Shutdown::Both);
    });
    let mut stdout = io::stdout().lock();
    // stdout is line-buffered, but a native-messaging frame may contain no newline.
    let mut buffer = [0; 8192];
    loop {
        let count = socket.read(&mut buffer)?;
        if count == 0 {
            return Ok(());
        }
        stdout.write_all(&buffer[..count])?;
        stdout.flush()?;
    }
}

pub fn start() {
    match listen() {
        Ok(()) => {
            if register_host().is_err() {
                log!("[emendo] docs-host-registration-failed count=1");
            }
        }
        Err(_) => log!("[emendo] docs-listen-failed"),
    }
}

fn listen() -> io::Result<()> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let connection = ConnectionFile {
        port: listener.local_addr()?.port(),
        token: Uuid::new_v4().to_string(),
    };
    let path = connection_path()?;
    if let Some(directory) = path.parent() {
        fs::create_dir_all(directory)?;
    }
    write_atomic(&path, &serde_json::to_vec(&connection)?)?;
    let token = format!("{}\n", connection.token);
    thread::spawn(move || {
        for socket in listener.incoming().flatten() {
            let token = token.clone();
            thread::spawn(move || {
                let _ = serve(socket, token.as_bytes());
            });
        }
    });
    log!("[emendo] docs-listening");
    Ok(())
}

fn read_frame(socket: &mut impl Read, frame: &mut Vec<u8>) -> io::Result<()> {
    let mut header = [0; 4];
    socket.read_exact(&mut header)?;
    let length = u32::from_le_bytes(header) as usize;
    if length > MAX_FRAME {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Native message is too large",
        ));
    }
    frame.resize(length, 0);
    socket.read_exact(frame)
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

type ReplaceResult = Result<String, ReplaceError>;

#[derive(Default)]
struct Pending(Mutex<HashMap<(u64, u64), mpsc::Sender<ReplaceResult>>>);

impl Pending {
    fn register(&self, id: u64, tab: u64) -> mpsc::Receiver<ReplaceResult> {
        let (sender, receiver) = mpsc::channel();
        lock(&self.0).insert((id, tab), sender);
        receiver
    }

    fn take(&self, id: u64, tab: u64) -> Option<mpsc::Sender<ReplaceResult>> {
        lock(&self.0).remove(&(id, tab))
    }

    fn answer(&self, id: u64, tab: u64, result: ReplaceResult) {
        if let Some(waiter) = self.take(id, tab) {
            let _ = waiter.send(result);
        }
    }

    fn wait(
        &self,
        id: u64,
        tab: u64,
        receiver: mpsc::Receiver<ReplaceResult>,
        timeout: Duration,
    ) -> ReplaceResult {
        let result = receiver.recv_timeout(timeout).unwrap_or_else(|error| {
            Err(match error {
                mpsc::RecvTimeoutError::Timeout => ReplaceError::Timeout,
                mpsc::RecvTimeoutError::Disconnected => ReplaceError::Gone,
            })
        });
        self.take(id, tab);
        result
    }
}

struct Connection {
    writer: Mutex<TcpStream>,
    pending: Pending,
}

impl Connection {
    fn send(&self, message: &[u8]) -> io::Result<()> {
        if message.len() > MAX_FRAME {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let mut writer = lock(&self.writer);
        let result = writer
            .write_all(&(message.len() as u32).to_le_bytes())
            .and_then(|_| writer.write_all(message));
        if result.is_err() {
            // After a partial frame the receiver can no longer find message boundaries.
            let _ = writer.shutdown(Shutdown::Both);
        }
        result
    }
}

fn connections() -> MutexGuard<'static, HashMap<Uuid, Arc<Connection>>> {
    static CONNECTIONS: OnceLock<Mutex<HashMap<Uuid, Arc<Connection>>>> = OnceLock::new();
    lock(CONNECTIONS.get_or_init(|| Mutex::new(HashMap::new())))
}

fn serve(mut socket: TcpStream, token: &[u8]) -> io::Result<()> {
    socket.set_read_timeout(Some(Duration::from_secs(5)))?;
    let mut received = vec![0; token.len()];
    socket.read_exact(&mut received)?;
    if received != token {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "Invalid bridge token",
        ));
    }
    socket.set_read_timeout(None)?;
    let writer = socket.try_clone()?;
    writer.set_write_timeout(Some(Duration::from_millis(250)))?;
    let connection = Uuid::new_v4();
    let peer = Arc::new(Connection {
        writer: Mutex::new(writer),
        pending: Pending::default(),
    });
    connections().insert(connection, Arc::clone(&peer));
    let (active, closed) = mpsc::channel::<()>();
    // Refresh the focus lease even while a document sits unchanged.
    #[cfg(windows)]
    // WebView2 can briefly activate the overlay before it gives focus back.
    let resend = br#"{"type":"resend","overlayFocusGrace":true}"#;
    #[cfg(target_os = "macos")]
    let resend = br#"{"type":"resend"}"#;
    let refresh = Arc::clone(&peer);
    thread::spawn(move || loop {
        if refresh.send(resend).is_err() {
            break;
        }
        if closed.recv_timeout(REFRESH_INTERVAL) != Err(mpsc::RecvTimeoutError::Timeout) {
            break;
        }
    });

    log!("[emendo] docs-connected");
    let mut frame = Vec::new();
    while read_frame(&mut socket, &mut frame).is_ok() {
        if let Ok(message) = serde_json::from_slice(&frame) {
            update(connection, &peer.pending, message);
        }
    }
    drop(active);
    connections().remove(&connection);
    lock(&peer.pending.0).clear();
    tabs().retain(|(owner, _), _| *owner != connection);
    log!("[emendo] docs-disconnected");
    Ok(())
}

#[derive(Clone, Copy, Deserialize, PartialEq)]
struct Viewport {
    width: f64,
    height: f64,
}

#[derive(Clone, Deserialize, PartialEq)]
struct Run {
    start: usize,
    text: String,
    #[serde(rename = "rect")]
    bounds: RunBounds,
    xs: Vec<f64>,
}

#[derive(Clone, Copy, Deserialize, PartialEq)]
struct RunBounds {
    left: f64,
    top: f64,
    width: f64,
    height: f64,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
enum Message {
    State {
        tab: u64,
        doc: String,
        text: String,
        runs: Vec<Run>,
        viewport: Viewport,
        view: Option<String>,
        selection: Option<TextRange>,
        caret: Option<usize>,
    },
    Blur {
        tab: u64,
        doc: String,
    },
    Replaced {
        id: u64,
        tab: u64,
        ok: bool,
        error: Option<String>,
    },
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ReplaceError {
    InvalidRange,
    Changed,
    Gone,
    Offscreen,
    Selection,
    Busy,
    Timeout,
    Rejected,
}

impl ReplaceError {
    fn from_code(code: Option<&str>) -> Self {
        match code {
            Some("changed") => Self::Changed,
            Some("offscreen") => Self::Offscreen,
            Some("selection") => Self::Selection,
            Some("busy") => Self::Busy,
            Some("timeout") => Self::Timeout,
            _ => Self::Rejected,
        }
    }

    pub(crate) fn message_key(&self) -> &'static str {
        match self {
            Self::InvalidRange => "fix.invalid_range",
            Self::Changed => "fix.changed_before",
            Self::Gone => "fix.field_gone",
            Self::Offscreen => "fix.google_docs_offscreen",
            Self::Selection => "fix.google_docs_selection",
            Self::Busy => "fix.google_docs_busy",
            Self::Timeout => "fix.timed_out",
            Self::Rejected => "fix.rejected",
        }
    }
}

fn document_range(
    units: &[u16],
    segment_start: usize,
    segment_text: &str,
    start: usize,
    end: usize,
) -> Result<(TextRange, String), ReplaceError> {
    let segment: Vec<_> = segment_text.encode_utf16().collect();
    let expected = segment
        .get(start..end)
        .and_then(|slice| String::from_utf16(slice).ok())
        .ok_or(ReplaceError::InvalidRange)?;
    let segment_end = segment_start
        .checked_add(segment.len())
        .ok_or(ReplaceError::InvalidRange)?;
    if units.get(segment_start..segment_end) != Some(segment.as_slice()) {
        return Err(ReplaceError::Changed);
    }
    // An empty insertion must also sit between Unicode characters.
    if start == end
        && units
            .get(segment_start + start)
            .is_some_and(|unit| (0xdc00..=0xdfff).contains(unit))
    {
        return Err(ReplaceError::InvalidRange);
    }
    Ok((
        TextRange {
            start: segment_start + start,
            end: segment_start + end,
        },
        expected,
    ))
}

pub(crate) fn replace_range(
    document: &DocsDocument,
    segment_start: usize,
    segment_text: &str,
    start: usize,
    end: usize,
    replacement: &str,
) -> ReplaceResult {
    let (range, expected) =
        document_range(&document.units, segment_start, segment_text, start, end)?;
    let view = document.view.as_deref().ok_or(ReplaceError::Rejected)?;
    let key = &document.key;
    let peer = connections()
        .get(&key.connection)
        .cloned()
        .ok_or(ReplaceError::Gone)?;
    static NEXT_ID: AtomicU64 = AtomicU64::new(1);
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let started = Instant::now();
    let deadline = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        + REPLACE_TIMEOUT;
    let message = serde_json::to_vec(&serde_json::json!({
        "type": "replace", "id": id, "tab": key.tab, "doc": key.doc,
        "start": range.start, "end": range.end, "expected": expected,
        "replacement": replacement, "caret": null, "view": view,
        "deadline": deadline.as_millis() as u64,
    }))
    .map_err(|_| ReplaceError::Rejected)?;
    let receiver = peer.pending.register(id, key.tab);
    if peer.send(&message).is_err() {
        peer.pending.take(id, key.tab);
        return Err(ReplaceError::Gone);
    }
    peer.pending.wait(
        id,
        key.tab,
        receiver,
        REPLACE_TIMEOUT.saturating_sub(started.elapsed()),
    )
}

pub(crate) fn check_view(is_docs: bool, view: Option<&str>) -> Result<(), String> {
    // An empty view identifies a card that was opened for a native field.
    if view.is_some_and(|view| view.is_empty() == is_docs) {
        return Err(t("fix.field_gone"));
    }
    Ok(())
}

pub(crate) fn replace_range_for_view(
    key: &DocsKey,
    view: Option<&str>,
    segment_start: usize,
    segment_text: &str,
    start: usize,
    end: usize,
    replacement: &str,
) -> Result<String, String> {
    let document = focused_document()
        .filter(|doc| &doc.key == key)
        .ok_or_else(|| t("fix.field_gone"))?;
    if view.is_some() && document.view.as_deref() != view {
        return Err(t("fix.changed_before"));
    }
    replace_range(
        &document,
        segment_start,
        segment_text,
        start,
        end,
        replacement,
    )
    .map_err(|error| t(error.message_key()))
}

pub(crate) fn replace_fixes_for_view(
    key: &DocsKey,
    fixes: &[Fix],
    view: Option<&str>,
) -> Result<(), String> {
    let mut next_view = view.map(str::to_owned);
    // Each fix reads the same tab again. The card supplies the steps back to
    // front, with the segment text expected after the previous fix.
    for fix in fixes {
        next_view = Some(replace_range_for_view(
            key,
            next_view.as_deref(),
            fix.segment_start,
            &fix.segment_text,
            fix.start,
            fix.end,
            &fix.replacement,
        )?);
    }
    Ok(())
}

pub(crate) fn matches_url(url: Option<&str>, doc: &str) -> bool {
    url.is_none_or(|url| {
        url.strip_prefix("https://docs.google.com/document/d/")
            .and_then(|path| path.split(['/', '?', '#']).next())
            == Some(doc)
    })
}

#[derive(Clone, PartialEq, Eq, Hash)]
pub(crate) struct DocsKey {
    connection: Uuid,
    tab: u64,
    pub(crate) doc: String,
}

impl DocsKey {
    pub(crate) fn window(&self) -> u64 {
        let mut hash = DefaultHasher::new();
        self.hash(&mut hash);
        hash.finish()
    }
}

#[derive(Clone)]
pub(crate) struct DocsDocument {
    pub(crate) key: DocsKey,
    pub(crate) layout_version: u64,
    text: Arc<str>,
    units: Arc<[u16]>,
    runs: Arc<[Run]>,
    viewport: Viewport,
    pub(crate) view: Option<String>,
    selection: Option<TextRange>,
    caret: Option<usize>,
}

struct TabState {
    document: DocsDocument,
    arrived: Instant,
    focused: bool,
}

type Tabs = HashMap<(Uuid, u64), TabState>;

fn tabs() -> std::sync::MutexGuard<'static, Tabs> {
    static TABS: OnceLock<Mutex<Tabs>> = OnceLock::new();
    TABS.get_or_init(|| Mutex::new(Tabs::new()))
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn valid_runs(runs: &[Run], units: &[u16]) -> bool {
    let mut previous_end = 0;
    for run in runs {
        let length = run.text.encode_utf16().count();
        let Some(end) = run.start.checked_add(length) else {
            return false;
        };
        if length == 0
            || run.start < previous_end
            || run.xs.len() != length + 1
            || !units
                .get(run.start..end)
                .is_some_and(|slice| slice.iter().copied().eq(run.text.encode_utf16()))
            || run.bounds.width < 0.0
            || run.bounds.height < 0.0
        {
            return false;
        }
        previous_end = end;
    }
    true
}

fn update(connection: Uuid, pending: &Pending, message: Message) {
    match message {
        Message::State {
            tab,
            doc,
            text,
            runs,
            viewport,
            view,
            selection,
            caret,
        } => {
            let units: Vec<_> = text.encode_utf16().collect();
            if doc.is_empty()
                || viewport.width <= 0.0
                || viewport.height <= 0.0
                || !valid_runs(&runs, &units)
            {
                return;
            }
            let selection =
                selection.filter(|range| range.start < range.end && range.end <= units.len());
            let caret = caret.filter(|&offset| offset <= units.len());
            let mut tabs = tabs();
            let previous = tabs.get(&(connection, tab));
            let layout_version = previous.map_or(0, |state| {
                let old = &state.document;
                old.layout_version
                    + u64::from(old.viewport != viewport || old.runs.as_ref() != runs)
            });
            if previous.is_none_or(|state| {
                !state.focused
                    || state.document.key.doc != doc
                    || state.document.layout_version != layout_version
                    || state.document.text.as_ref() != text
            }) {
                log!(
                    "[emendo] docs-state length={} runs={}",
                    units.len(),
                    runs.len()
                );
            }
            tabs.insert(
                (connection, tab),
                TabState {
                    document: DocsDocument {
                        key: DocsKey {
                            connection,
                            tab,
                            doc,
                        },
                        layout_version,
                        text: text.into(),
                        units: units.into(),
                        runs: runs.into(),
                        viewport,
                        view,
                        selection,
                        caret,
                    },
                    arrived: Instant::now(),
                    focused: true,
                },
            );
        }
        Message::Blur { tab, doc } => {
            if let Some(state) = tabs().get_mut(&(connection, tab)) {
                if state.document.key.doc == doc {
                    state.focused = false;
                }
            }
        }
        Message::Replaced { id, tab, ok, error } => {
            let result = if ok {
                // The probe publishes fresh state before acknowledging the paste.
                // Give the next fix this exact view, even if the user scrolls.
                tabs()
                    .get(&(connection, tab))
                    .filter(|state| state.focused)
                    .and_then(|state| state.document.view.clone())
                    .ok_or(ReplaceError::Gone)
            } else {
                Err(ReplaceError::from_code(error.as_deref()))
            };
            pending.answer(id, tab, result);
        }
    }
}

pub(crate) fn focused_document() -> Option<DocsDocument> {
    tabs()
        .values()
        .filter(|state| state.focused && state.arrived.elapsed() < FOCUS_AGE)
        .max_by_key(|state| state.arrived)
        .map(|state| state.document.clone())
}

fn screen_rect(viewport: Viewport, web: &Rect, css: RunBounds) -> Rect {
    let sx = web.width / viewport.width;
    let sy = web.height / viewport.height;
    Rect {
        x: web.x + css.left * sx,
        y: web.y + css.top * sy,
        width: css.width * sx,
        height: css.height * sy,
    }
}

pub(crate) fn snapshot(doc: &DocsDocument, web: &Rect, pid: i32) -> FieldSnapshot {
    let mut bounds: Option<Rect> = None;
    let mut visible: Option<TextRange> = None;
    for run in doc.runs.iter() {
        let Some(rect) = screen_rect(doc.viewport, web, run.bounds).intersect(web) else {
            continue;
        };
        bounds = Some(bounds.map_or(rect, |bounds| bounds.union(&rect)));
        let start = visible.map_or(run.start, |range| range.start);
        visible = Some(TextRange {
            start,
            end: run.start + run.xs.len() - 1,
        });
    }
    let selected_text = doc.selection.and_then(|range| {
        (range.end - range.start <= SELECTION_LIMIT)
            .then(|| String::from_utf16(&doc.units[range.start..range.end]).ok())
            .flatten()
    });
    FieldSnapshot {
        pid,
        window: doc.key.window(),
        docs_view: doc.view.clone(),
        role: ROLE.into(),
        secure: false,
        own_process: false,
        length: doc.units.len(),
        text: Some(doc.text.to_string()),
        bounds: bounds.unwrap_or_default(),
        caret_bounds: None,
        caret: doc.caret,
        selection: doc.selection,
        selected_text,
        paragraph: None,
        visible,
        visible_text: None,
    }
}

fn range_rects<'a>(
    doc: &'a DocsDocument,
    web: &'a Rect,
    start: usize,
    end: usize,
    clip: &'a Rect,
) -> impl Iterator<Item = Rect> + 'a {
    // Disjoint, ordered runs allow us to skip directly to the first overlap.
    let first = doc
        .runs
        .partition_point(|run| run.start + run.xs.len() - 1 <= start);
    doc.runs[first..]
        .iter()
        .take_while(move |run| run.start < end)
        .filter_map(move |run| {
            let run_end = run.start + run.xs.len() - 1;
            let from = start.max(run.start);
            let to = end.min(run_end);
            if from >= to {
                return None;
            }
            let a = run.xs[from - run.start];
            let b = run.xs[to - run.start];
            let css = RunBounds {
                left: a.min(b),
                width: (b - a).abs(),
                ..run.bounds
            };
            screen_rect(doc.viewport, web, css)
                .intersect(web)?
                .intersect(clip)
        })
}

pub(crate) fn span_rects(
    doc: &DocsDocument,
    web: &Rect,
    spans: &[(usize, usize, &str)],
    clip: &Rect,
) -> Vec<Vec<Rect>> {
    spans
        .iter()
        .map(|&(start, end, text)| {
            if start >= end
                || !doc
                    .units
                    .get(start..end)
                    .is_some_and(|units| units.iter().copied().eq(text.encode_utf16()))
            {
                return Vec::new();
            }
            range_rects(doc, web, start, end, clip).collect()
        })
        .collect()
}

pub(crate) fn probe_rect(doc: &DocsDocument, web: &Rect, start: usize, end: usize) -> Option<Rect> {
    range_rects(doc, web, start, start.saturating_add(1).min(end), web).next()
}

#[cfg(test)]
mod tests {
    use super::*;

    const VIEWPORT: Viewport = Viewport {
        width: 100.0,
        height: 100.0,
    };
    const WEB: Rect = Rect {
        x: 100.0,
        y: 200.0,
        width: 200.0,
        height: 150.0,
    };

    fn document() -> DocsDocument {
        let text = "a😀b cde";
        let runs = vec![
            Run {
                start: 0,
                text: "a😀b".into(),
                bounds: RunBounds {
                    left: 10.0,
                    top: -2.0,
                    width: 30.0,
                    height: 12.0,
                },
                xs: vec![10.0, 15.0, 20.0, 30.0, 40.0],
            },
            Run {
                start: 5,
                text: "cde".into(),
                bounds: RunBounds {
                    left: 10.0,
                    top: 12.0,
                    width: 22.0,
                    height: 12.0,
                },
                xs: vec![10.0, 18.0, 28.0, 32.0],
            },
        ];
        let units: Vec<_> = text.encode_utf16().collect();
        assert!(valid_runs(&runs, &units));
        DocsDocument {
            key: DocsKey {
                connection: Uuid::nil(),
                tab: 1,
                doc: "test-doc".into(),
            },
            layout_version: 0,
            text: text.into(),
            units: units.into(),
            runs: runs.into(),
            viewport: VIEWPORT,
            view: None,
            selection: None,
            caret: None,
        }
    }

    #[test]
    fn checks_the_document_key_when_a_url_is_available() {
        let doc = "abc-123";
        assert!(matches_url(None, doc));
        for suffix in ["", "/edit", "?tab=t.0", "#heading"] {
            let url = format!("https://docs.google.com/document/d/{doc}{suffix}");
            assert!(matches_url(Some(&url), doc));
        }
        for url in [
            "https://docs.google.com/document/d/abc-1234/edit",
            "https://docs.google.com/spreadsheets/d/abc-123/edit",
            "https://example.com/document/d/abc-123/edit",
        ] {
            assert!(!matches_url(Some(url), doc));
        }
    }

    #[test]
    fn a_view_can_only_apply_to_the_kind_of_field_it_came_from() {
        assert!(check_view(true, Some("docs-view")).is_ok());
        assert!(check_view(false, Some("")).is_ok());
        assert!(check_view(true, None).is_ok());
        assert!(check_view(false, None).is_ok());
        assert!(check_view(true, Some("")).is_err());
        assert!(check_view(false, Some("docs-view")).is_err());
    }

    #[test]
    fn maps_viewport_pixels_with_independent_scales_and_screen_offset() {
        let css = RunBounds {
            left: 10.0,
            top: 20.0,
            width: 30.0,
            height: 12.0,
        };
        assert_eq!(
            screen_rect(VIEWPORT, &WEB, css),
            Rect {
                x: 120.0,
                y: 230.0,
                width: 60.0,
                height: 18.0
            }
        );
    }

    #[test]
    fn snapshots_text_and_the_union_of_clipped_runs() {
        let mut doc = document();
        let field = snapshot(&doc, &WEB, 10);
        assert_eq!(field.role, "GoogleDocs");
        assert_eq!(field.pid, 10);
        assert_eq!(field.text.as_deref(), Some("a😀b cde"));
        assert_eq!(field.length, 8);
        assert_eq!(
            field.bounds,
            Rect {
                x: 120.0,
                y: 200.0,
                width: 60.0,
                height: 36.0
            }
        );
        assert_eq!(field.visible, Some(TextRange { start: 0, end: 8 }));
        assert!(field.paragraph.is_none());
        assert_eq!(field.window, snapshot(&doc, &WEB, 10).window);
        doc.key.doc = "other-doc".into();
        assert_ne!(field.window, snapshot(&doc, &WEB, 10).window);

        let scrolled = Rect {
            height: 15.0,
            ..WEB
        };
        let mut doc = document();
        doc.viewport.height = 10.0;
        assert_eq!(
            snapshot(&doc, &scrolled, 10).visible,
            Some(TextRange { start: 0, end: 4 })
        );
    }

    #[test]
    fn maps_a_utf16_span_within_one_run() {
        let doc = document();
        let rects = span_rects(&doc, &WEB, &[(1, 3, "😀")], &WEB);
        assert_eq!(
            rects,
            vec![vec![Rect {
                x: 130.0,
                y: 200.0,
                width: 30.0,
                height: 15.0
            }]]
        );
    }

    #[test]
    fn splits_a_wrapped_span_and_clips_each_run() {
        let clip = Rect {
            x: 128.0,
            width: 44.0,
            ..WEB
        };
        let rects = span_rects(&document(), &WEB, &[(3, 7, "b cd")], &clip);
        assert_eq!(
            rects,
            vec![vec![
                Rect {
                    x: 160.0,
                    y: 200.0,
                    width: 12.0,
                    height: 15.0
                },
                Rect {
                    x: 128.0,
                    y: 218.0,
                    width: 28.0,
                    height: 18.0
                },
            ]]
        );
    }

    #[test]
    fn skips_stale_text_and_out_of_bounds_spans() {
        let spans = [(3, 7, "b ce"), (4, 9, " cde!"), (4, 5, " ")];
        assert_eq!(
            span_rects(&document(), &WEB, &spans, &WEB),
            vec![vec![], vec![], vec![]]
        );
    }

    #[test]
    fn reads_consecutive_native_frames_and_rejects_an_oversized_header() {
        let mut wire = b"\x01\x00\x00\x00?\x02\x00\x00\x00{}".to_vec();
        wire.extend_from_slice(&((MAX_FRAME + 1) as u32).to_le_bytes());
        let mut frame = Vec::new();
        let mut reader = wire.as_slice();
        read_frame(&mut reader, &mut frame).unwrap();
        assert_eq!(frame, b"?");
        read_frame(&mut reader, &mut frame).unwrap();
        assert_eq!(frame, b"{}");
        assert_eq!(
            read_frame(&mut reader, &mut frame).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
    }

    #[test]
    fn apply_reply_must_match_both_request_and_tab() {
        let pending = Pending::default();
        let receiver = pending.register(10, 4);
        for reply in [
            r#"{"type":"replaced","id":9,"tab":4,"ok":true}"#,
            r#"{"type":"replaced","id":10,"tab":5,"ok":true}"#,
        ] {
            update(Uuid::nil(), &pending, serde_json::from_str(reply).unwrap());
            assert_eq!(receiver.try_recv(), Err(mpsc::TryRecvError::Empty));
        }
        let reply = r#"{"type":"replaced","id":10,"tab":4,"ok":false,"error":"selection"}"#;
        update(Uuid::nil(), &pending, serde_json::from_str(reply).unwrap());
        assert_eq!(
            pending.wait(10, 4, receiver, Duration::ZERO),
            Err(ReplaceError::Selection)
        );
    }

    #[test]
    fn successful_reply_hands_off_the_published_view_to_the_next_fix() {
        let connection = Uuid::new_v4();
        let pending = Pending::default();
        let receiver = pending.register(10, 4);
        for frame in [
            r#"{"type":"state","tab":4,"doc":"doc","text":"edited","runs":[],"viewport":{"width":100,"height":100},"view":"after-paste"}"#,
            r#"{"type":"replaced","id":10,"tab":4,"ok":true}"#,
        ] {
            update(connection, &pending, serde_json::from_str(frame).unwrap());
        }
        tabs().remove(&(connection, 4));
        assert_eq!(
            pending.wait(10, 4, receiver, Duration::ZERO),
            Ok("after-paste".into())
        );
    }

    #[test]
    fn unanswered_request_times_out_and_late_reply_is_ignored() {
        let pending = Pending::default();
        let receiver = pending.register(10, 4);
        assert_eq!(
            pending.wait(10, 4, receiver, Duration::from_millis(5)),
            Err(ReplaceError::Timeout)
        );
        assert!(pending.take(10, 4).is_none());
        pending.answer(10, 4, Ok("stale".into()));
        let receiver = pending.register(11, 4);
        pending.answer(11, 4, Ok("fresh".into()));
        assert_eq!(
            pending.wait(11, 4, receiver, Duration::ZERO),
            Ok("fresh".into())
        );
    }

    #[test]
    fn apply_error_codes_use_localized_messages() {
        for (code, key) in [
            ("changed", "fix.changed_before"),
            ("offscreen", "fix.google_docs_offscreen"),
            ("selection", "fix.google_docs_selection"),
            ("busy", "fix.google_docs_busy"),
            ("timeout", "fix.timed_out"),
            ("unexpected", "fix.rejected"),
        ] {
            assert_eq!(ReplaceError::from_code(Some(code)).message_key(), key);
        }
        assert_eq!(ReplaceError::Gone.message_key(), "fix.field_gone");
    }

    #[test]
    fn maps_utf16_ranges_and_checks_the_entire_segment() {
        let units: Vec<_> = "😀 first 😀 word".encode_utf16().collect();
        assert_eq!(
            document_range(&units, 9, "😀 word", 0, 2),
            Ok((TextRange { start: 9, end: 11 }, "😀".into())),
        );
        assert_eq!(
            document_range(&units, 9, "😀 word", 2, 2),
            Ok((TextRange { start: 11, end: 11 }, String::new())),
        );
        assert_eq!(
            document_range(&units, 9, "😀 work", 0, 2),
            Err(ReplaceError::Changed)
        );
        assert_eq!(
            document_range(&units, 9, "😀 word", 0, 1),
            Err(ReplaceError::InvalidRange)
        );
        assert_eq!(
            document_range(&units, 10, "", 0, 0),
            Err(ReplaceError::InvalidRange)
        );
        assert_eq!(
            document_range(&units, usize::MAX, "a", 0, 1),
            Err(ReplaceError::InvalidRange)
        );
    }
}
