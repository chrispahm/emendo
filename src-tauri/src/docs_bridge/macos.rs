//! Chrome launches a relay per native port. The relay passes native-messaging
//! frames through to the running app over an authenticated loopback socket.

use std::{
    collections::HashMap,
    env, fs,
    hash::{DefaultHasher, Hash, Hasher},
    io::{self, Read, Write},
    net::{Ipv4Addr, Shutdown, TcpListener, TcpStream},
    os::unix::fs::OpenOptionsExt,
    path::Path,
    sync::{mpsc, Arc, Mutex, OnceLock},
    thread,
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::platform::{FieldSnapshot, Rect, TextRange};

use super::{application_support, connection_path};

const ROLE: &str = "GoogleDocs";
const MAX_FRAME: usize = 8 * 1024 * 1024;
const FOCUS_AGE: Duration = Duration::from_secs(30);
const REFRESH_INTERVAL: Duration = Duration::from_secs(20);
const HOST: &str = "org.emendo.docs";

#[derive(Deserialize, Serialize)]
struct ConnectionFile {
    port: u16,
    token: String,
}

// Chrome can start a relay while the app is publishing a new endpoint.
fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let temporary = path.with_extension(Uuid::new_v4().to_string());
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&temporary)?;
    let result = file
        .write_all(bytes)
        .and_then(|_| fs::rename(&temporary, path));
    if result.is_err() {
        let _ = fs::remove_file(temporary);
    }
    result
}

pub fn relay() -> io::Result<()> {
    let connection: ConnectionFile = serde_json::from_slice(&fs::read(connection_path()?)?)?;
    let mut socket = TcpStream::connect((Ipv4Addr::LOCALHOST, connection.port))?;
    writeln!(socket, "{}", connection.token)?;
    let mut input = socket.try_clone()?;
    thread::spawn(move || {
        let _ = io::copy(&mut io::stdin().lock(), &mut input);
        let _ = input.shutdown(Shutdown::Both);
    });
    let mut stdout = io::stdout().lock();
    // stdout is line-buffered, but a Chrome frame may contain no newline.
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

fn register_host() -> io::Result<()> {
    let support = application_support()?;
    let manifest = serde_json::to_vec_pretty(&serde_json::json!({
        "name": HOST,
        "description": "Emendo for Google Docs",
        "path": env::current_exe()?,
        "type": "stdio",
        "allowed_origins": ["chrome-extension://allcnekmkplkecpfodaledkmclilpaem/"],
    }))?;
    let mut failed = 0;
    for browser in [
        "Google/Chrome",
        "Google/Chrome Beta",
        "Chromium",
        "Microsoft Edge",
        "BraveSoftware/Brave-Browser",
    ] {
        let directory = support.join(browser);
        if !directory.is_dir() {
            continue;
        }
        let hosts = directory.join("NativeMessagingHosts");
        let path = hosts.join(format!("{HOST}.json"));
        if fs::read(&path).ok().as_deref() == Some(&manifest) {
            continue;
        }
        if fs::create_dir_all(&hosts)
            .and_then(|_| write_atomic(&path, &manifest))
            .is_err()
        {
            failed += 1;
        }
    }
    if failed > 0 {
        log!("[emendo] docs-host-registration-failed count={failed}");
    }
    Ok(())
}

pub fn start() {
    match listen() {
        Ok(()) => {
            if register_host().is_err() {
                log!("[emendo] docs-host-registration-failed");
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

fn send_resend(socket: &mut TcpStream) -> io::Result<()> {
    let message = br#"{"type":"resend"}"#;
    socket.write_all(&(message.len() as u32).to_le_bytes())?;
    socket.write_all(message)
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
    let mut writer = socket.try_clone()?;
    writer.set_write_timeout(Some(Duration::from_secs(5)))?;
    let (active, closed) = mpsc::channel::<()>();
    // Refresh the focus lease even while a document sits unchanged.
    thread::spawn(move || loop {
        if send_resend(&mut writer).is_err() {
            let _ = writer.shutdown(Shutdown::Both);
            break;
        }
        if closed.recv_timeout(REFRESH_INTERVAL) != Err(mpsc::RecvTimeoutError::Timeout) {
            break;
        }
    });

    let connection = Uuid::new_v4();
    log!("[emendo] docs-connected");
    let mut frame = Vec::new();
    while read_frame(&mut socket, &mut frame).is_ok() {
        if let Ok(message) = serde_json::from_slice(&frame) {
            update(connection, message);
        }
    }
    drop(active);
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
    },
    Blur {
        tab: u64,
        doc: String,
    },
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct DocsKey {
    connection: Uuid,
    tab: u64,
    pub(crate) doc: String,
}

#[derive(Clone)]
pub(crate) struct DocsDocument {
    pub(crate) key: DocsKey,
    pub(crate) layout_version: u64,
    text: Arc<str>,
    units: Arc<[u16]>,
    runs: Arc<[Run]>,
    viewport: Viewport,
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

fn update(connection: Uuid, message: Message) {
    match message {
        Message::State {
            tab,
            doc,
            text,
            runs,
            viewport,
        } => {
            let units: Vec<_> = text.encode_utf16().collect();
            if doc.is_empty()
                || viewport.width <= 0.0
                || viewport.height <= 0.0
                || !valid_runs(&runs, &units)
            {
                return;
            }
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
    let mut window = DefaultHasher::new();
    doc.key.doc.hash(&mut window);
    FieldSnapshot {
        pid,
        window: window.finish(),
        role: ROLE.into(),
        secure: false,
        own_process: false,
        length: doc.units.len(),
        text: Some(doc.text.to_string()),
        bounds: bounds.unwrap_or_default(),
        caret_bounds: None,
        caret: None,
        selection: None,
        selected_text: None,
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
        }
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
}
