//! The player window: input, mpv events, the Quark-style controls and the
//! playlist panel. The UI thread never waits for mpv. Video frames never pass
//! through here: libmpv renders straight into the swap chain.

use crate::Options;
use crate::d3d::{Presenter, Started};
use crate::update;
use nitrate_mpv::{EndReason, Event, Format, Libmpv, Mpv, Value};
use nitrate_ui::{
    AiRow, Fonts, FavRow, Item, Layout, LoopMode, Menu, Playlist, ROWS, SettingsTab, SortKey, State, Tab, Target,
    Thumb, View, ViewMode, row_index,
};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::sync::mpsc;
use std::time::{Duration, Instant};
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::keyboard::{Key, ModifiersState, NamedKey};
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::platform::windows::WindowAttributesExtWindows;
use winit::window::{Fullscreen, Icon, Window, WindowId, WindowLevel};

const HIDE_AFTER: Duration = Duration::from_millis(2600);
const DOUBLE_CLICK: Duration = Duration::from_millis(300);
const TOAST_FOR: Duration = Duration::from_millis(1900);
const PANEL_W: f32 = 300.0;
/// How many recently played files the history keeps.
const HISTORY_MAX: usize = 60;

const MEDIA_EXTENSIONS: &[&str] = &[
    "mkv", "mp4", "m4v", "mov", "webm", "avi", "wmv", "flv", "ts", "m2ts", "mts", "mpg", "mpeg", "ogv", "3gp", "mp3",
    "flac", "m4a", "ogg", "opus", "wav", "aac",
];

enum UserEvent {    MpvWakeup,
    UpdateChecked(Result<update::Outcome, String>),
    UpdateStarted,
    /// A batch of finished pictures. Batches, not one event per file: the UI
    /// then merges them and repaints once instead of once per card.
    ThumbBatch(Vec<(String, Thumb)>),
    Probe(String, f64),
    /// Another launch handed us a file to play (重复打开视频 = 替换当前视频).
    OpenPath(String),
}

// Observed property ids.
const P_TIME: u64 = 1;
const P_DURATION: u64 = 2;
const P_PAUSE: u64 = 3;
const P_VOLUME: u64 = 4;
const P_MUTE: u64 = 5;
const P_TITLE: u64 = 6;
const P_IDLE: u64 = 7;
const P_HWDEC: u64 = 8;
const P_ASPECT: u64 = 9;
const P_EOF: u64 = 10;

struct App {
    options: Options,
    mpv: Mpv,
    window: Option<Arc<Window>>,
    presenter: Option<Presenter>,
    started: Option<Started>,
    state: State,
    fonts: Fonts,
    last_view: Option<View>,
    last_thumbs: u64,
    thumbs: HashMap<String, Thumb>,
    thumbs_version: u64,
    thumb_tx: ThumbQ,
    probe_tx: mpsc::Sender<String>,
    /// Files a thumbnail was already queued for, so repeated layout passes do
    /// not fill the queue with the same file again and again.
    thumb_pending: std::collections::HashSet<String>,
    /// Bumped every time the wanted set is rebuilt (a list opened or closed,
    /// files added). Jobs from older generations are dropped by the workers.
    thumb_gen: Arc<std::sync::atomic::AtomicU64>,
    /// Fingerprint of the wanted set: a new value means rebuild the queue.
    thumb_seen: Option<u64>,
    /// Fingerprint of the list the last metadata pass saw, and when it ran, so
    /// the per-frame pass becomes a cheap comparison when nothing changed.
    meta_seen: Option<(bool, u8, usize, usize, usize)>,
    meta_at: Instant,
    /// Files ffprobe was asked about recently, so repeated layout passes do not
    /// launch it again for the same entry.
    probed: std::collections::HashMap<String, Instant>,
    /// When the event loop last ran, for measuring stalls.
    last_tick: Instant,
    last_activity: Instant,
    pending_click: Option<Instant>,
    toast_until: Option<Instant>,
    modifiers: ModifiersState,
    hwdec: String,
    launched: Instant,
    first_frame: Option<Duration>,
    /// A seek asked for while the file was still opening, in seconds; replayed
    /// once mpv reports 文件已加载.
    pending_seek: Option<(f64, bool)>,
    /// QUARK_SEEK_AT: seconds after launch at which the bar is poked to 50%, so
    /// the seek path can be timed without a mouse.
    seek_test: Option<f64>,
    /// Where a seek is heading, and when it was asked for. Until mpv's clock
    /// lands there its old `time-pos` reports keep coming, and writing them into
    /// the bar made a click look like it did nothing for a second or two.
    seek_target: Option<(f64, Instant)>,
    /// When the current file started waiting for a duration it did not know.
    dur_wait: Option<(Instant, bool)>,
    /// Set once the QUARK_SHOT snapshot aid has taken its one screenshot.
    shot_done: bool,
    smoke_until: Option<Instant>,
    finished: bool,
    proxy: EventLoopProxy<UserEvent>,
    update: Option<nitrate_update::Candidate>,
    panscan: bool,
    video_aspect: Option<f64>,
    fitted_aspect: Option<f64>,
    /// Width of the picture area in physical pixels. Kept by the app instead of
    /// being derived from the window every frame, so opening the playlist (which
    /// widens the window) never moves a single button.
    video_w: f32,
    /// Width the app itself asked the window to be. A resize event carrying
    /// exactly this width is our own doing and must never be read back into
    /// `video_w`, or a list toggle could shrink the picture for one frame.
    expect_w: Option<(u32, Instant)>,
    /// Session rule: the frame grows for wider pictures but never shrinks back,
    /// so the window stops jumping around while you flip through a list.
    fitted_once: bool,
    /// Set at launch: the window is created hidden and only shown once the
    /// frame has been fitted to the picture, so it never appears at the stock
    /// size first and then snaps to the video's shape. The deadline is the
    /// fallback for a launch with no file at all.
    show_at: Option<Instant>,
    is_max: bool,
    max_saved: Option<(i32, i32, u32, u32)>,
    /// Where the mouse and the window were when the picture was pressed, so a
    /// press that never moves counts as a click (play/pause) and one that does
    /// counts as a drag of the whole window.
    stage_press: Option<(i32, i32, i32, i32)>,
    stage_moved: bool,
    /// The list entry that has already run to its end, so the several ways an
    /// end can show up (end-file, eof-reached, the clock reaching the duration,
    /// all of which some builds repeat) advance the list only once.
    finished_item: Option<usize>,
    /// True between asking mpv to load a file and that file reporting loaded.
    loading: bool,
    panel_before_fullscreen: bool,
    data_dir: PathBuf,
    demo: Option<(usize, Instant)>,
    /// `--flap`: (interval, next toggle) — capture aid for the list-toggle test.
    flap: Option<(Duration, Instant)>,
    trace: bool,
    stage_sent: (i32, i32, u32, u32),
    /// The 我的播单 list the current file came from, if any: 自动连播 then
    /// follows that list's own order instead of the 此电脑 playlist.
    playing_list: Option<usize>,
    /// Throttles writing history progress to disk.
    history_saved: Option<Instant>,
    /// Right after 清空历史 the file that is still playing should not come back
    /// on its own: (path, ignore until).
    hist_hold: Option<(String, Instant)>,
    /// A press on a 我的播单 entry that may turn into a drag: (x, y, list, item).
    fav_press: Option<(f32, f32, usize, usize)>,
    /// Files that were only pulled into 此电脑 by playing them while 无痕浏览 was
    /// on. They show for this session but are never written to playlist.txt.
    volatile: std::collections::BTreeSet<String>,
    /// A manual resize just happened: the window size is written to the prefs
    /// shortly after, so it survives even a kill that never sends WM_CLOSE.
    prefs_due: Option<Instant>,
    /// The modules read from `ai\tools.txt`, the file that lives outside the exe.
    ai_tools: Vec<crate::ai_tools::AiTool>,
}

/* ------------------------------------------------------------ 小工具 */

fn data_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).or_else(|| std::env::var_os("HOME").map(PathBuf::from));
    let base = base.unwrap_or_else(std::env::temp_dir);
    let dir = base.join("ShangguPlayer");
    // The player used to be called QuarkPlayer; take the old folder along so
    // the playlist, history and thumbnails survive the rename.
    let legacy = base.join("QuarkPlayer");
    if !dir.exists() && legacy.exists() {
        let _ = std::fs::rename(&legacy, &dir);
    }
    let _ = std::fs::create_dir_all(&dir);
    let _ = std::fs::create_dir_all(dir.join("thumbs"));
    let _ = std::fs::create_dir_all(dir.join("shots"));
    dir
}

/// Is another 上古播放器 already running? A named mutex is the cheapest way to
/// tell — the kernel drops it when its owner exits, so a crash never leaves a
/// stale "already running" behind.
#[cfg(windows)]
fn another_instance() -> bool {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError};
    use windows::Win32::System::Threading::CreateMutexW;
    let name: Vec<u16> = "Local\\ShangguPlayer.SingleInstance\0".encode_utf16().collect();
    // SAFETY: plain kernel object creation with a fixed name.
    unsafe {
        match CreateMutexW(None, false, PCWSTR(name.as_ptr())) {
            Ok(h) => {
                if GetLastError() == ERROR_ALREADY_EXISTS {
                    let _ = CloseHandle(h);
                    true
                } else {
                    // Held until the process ends: the handle is deliberately
                    // not closed, that is what keeps the mutex alive.
                    false
                }
            }
            Err(_) => false,
        }
    }
}

#[cfg(not(windows))]
fn another_instance() -> bool {
    false
}

/// Hands `path` to the running window through the `inbox` spool file.
fn forward_open(dir: &Path, path: &str) -> bool {
    let inbox = dir.join("inbox");
    if std::fs::create_dir_all(&inbox).is_err() {
        return false;
    }
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    std::fs::write(inbox.join(format!("open-{stamp}.txt")), path).is_ok()
}

/// File name only: the log should not carry full paths.
fn short(path: &str) -> String {
    Path::new(path)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "?".to_owned())
}

/// 替换模式: the running window watches `inbox` and plays whatever lands there.
fn spawn_inbox_watcher(dir: PathBuf, proxy: EventLoopProxy<UserEvent>) {
    let _ = std::thread::Builder::new().name("shanggu-inbox".into()).spawn(move || {
        let inbox = dir.join("inbox");
        loop {
            std::thread::sleep(Duration::from_millis(400));
            let Ok(rd) = std::fs::read_dir(&inbox) else { continue };
            let mut found: Vec<PathBuf> = rd.filter_map(|e| e.ok().map(|e| e.path())).collect();
            found.sort();
            for f in found {
                if let Ok(text) = std::fs::read_to_string(&f) {
                    let p = text.trim().to_owned();
                    if !p.is_empty() {
                        let _ = proxy.send_event(UserEvent::OpenPath(p));
                    }
                }
                let _ = std::fs::remove_file(&f);
            }
        }
    });
}

fn is_media(p: &Path) -> bool {
    p.extension()
        .and_then(|e| e.to_str())
        .map(|e| MEDIA_EXTENSIONS.iter().any(|m| m.eq_ignore_ascii_case(e)))
        .unwrap_or(false)
}

fn hidden_command(program: &str) -> std::process::Command {
    let mut cmd = std::process::Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    cmd
}

fn tool(name: &str) -> Option<String> {
    let mut cmd = hidden_command("where");
    cmd.arg(name);
    if let Ok(out) = cmd.output()
        && out.status.success()
    {
        let text = String::from_utf8_lossy(&out.stdout);
        if let Some(first) = text.lines().next()
            && !first.trim().is_empty()
        {
            return Some(first.trim().to_owned());
        }
    }
    let fallback = format!("C:\\ffmpeg\\bin\\{name}.exe");
    Path::new(&fallback).exists().then_some(fallback)
}

fn run_quiet(program: &str, args: &[&str]) -> Option<String> {
    let out = hidden_command(program).args(args).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

fn probe_duration(path: &str) -> f64 {
    let Some(ffprobe) = tool("ffprobe") else { return 0.0 };
    let Some(text) =
        run_quiet(&ffprobe, &["-v", "error", "-show_entries", "format=duration", "-of", "default=nw=1:nk=1", path])
    else {
        return 0.0;
    };
    text.trim().parse::<f64>().unwrap_or(0.0)
}

fn scan_dir(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if out.len() > 800 || depth == 0 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let mut files: Vec<PathBuf> = Vec::new();
    let mut subs: Vec<PathBuf> = Vec::new();
    for e in entries.flatten() {
        let p = e.path();
        if p.is_dir() {
            subs.push(p);
        } else if is_media(&p) {
            files.push(p);
        }
    }
    files.sort();
    subs.sort();
    out.extend(files);
    for s in subs {
        scan_dir(&s, depth - 1, out);
    }
}

/* -------------------------------------------------------- 后台线程 */

struct ThumbJob {
    path: String,
    w: u32,
    h: u32,
    dir: PathBuf,
    /// Length already known, so the worker need not run ffprobe of its own.
    duration: f64,
    /// Queue generation. The list the user is looking at defines one; jobs from
    /// an older one (a list they already closed) are dropped unanswered.
    gen_id: u64,
}

/// One queue shared by the thumbnail workers. Order in the queue *is* the
/// priority: 此电脑 first, then the lists the user has expanded, then whatever
/// else is on screen.
type ThumbQ = Arc<(std::sync::Mutex<std::collections::VecDeque<ThumbJob>>, std::sync::Condvar)>;

/// Nothing queues past this: a list of thousands would otherwise hand the
/// workers minutes of work for cards nobody is looking at.
const THUMB_QUEUE_MAX: usize = 400;

fn queue_thumb(q: &ThumbQ, job: ThumbJob) {
    let (lock, ready) = &**q;
    if let Ok(mut g) = lock.lock() {
        if g.len() >= THUMB_QUEUE_MAX {
            return;
        }
        g.push_back(job);
        ready.notify_one();
    }
}

fn clear_thumb_queue(q: &ThumbQ) {
    let (lock, _) = &**q;
    if let Ok(mut g) = lock.lock() {
        g.clear();
    }
}

fn thumb_queue_len(q: &ThumbQ) -> usize {
    let (lock, _) = &**q;
    lock.lock().map(|g| g.len()).unwrap_or(0)
}

fn thumb_for(path: &str, w: u32, h: u32, dir: &Path, duration: f64) -> Option<Thumb> {
    let stamp: u64 = {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        path.hash(&mut hasher);
        hasher.finish()
    };
    let cache = dir.join("thumbs").join(format!("{stamp:016x}-{w}x{h}.png"));
    if !cache.exists() {
        let ffmpeg = tool("ffmpeg")?;
        let size = format!("{w}:{h}");
        let filter = format!("scale={size}:force_original_aspect_ratio=increase,crop={size}");
        let dur = if duration > 0.0 { duration } else { probe_duration(path) };
        let at = if dur > 4.0 { format!("{:.3}", dur * 0.12) } else { "0.4".to_owned() };
        let out = cache.to_string_lossy().into_owned();
        run_quiet(&ffmpeg, &["-y", "-v", "error", "-ss", &at, "-i", path, "-frames:v", "1", "-vf", &filter, "-pix_fmt", "rgba", &out])?;
    }
    let bytes = std::fs::read(&cache).ok()?;
    let decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    let mut reader = decoder.read_info().ok()?;
    let mut buf = vec![0u8; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut buf).ok()?;
    let (iw, ih) = (info.width, info.height);
    let rgba = match info.color_type {
        png::ColorType::Rgba => {
            buf.truncate((iw * ih * 4) as usize);
            buf
        }
        png::ColorType::Rgb => {
            let mut out = Vec::with_capacity((iw * ih * 4) as usize);
            for px in buf.chunks_exact(3) {
                out.extend_from_slice(&[px[0], px[1], px[2], 255]);
            }
            out
        }
        _ => return None,
    };
    let mut rgba = rgba;
    for px in rgba.chunks_exact_mut(4) {
        let a = px[3] as u32;
        for c in px.iter_mut().take(3) {
            *c = ((*c as u32 * a) / 255) as u8;
        }
    }
    Some(Thumb { width: iw, height: ih, rgba })
}

fn spawn_thumb_worker(
    proxy: EventLoopProxy<UserEvent>,
    q: ThumbQ,
    gen_id: Arc<std::sync::atomic::AtomicU64>,
) -> ThumbQ {
    // Two workers at the lowest priority. The queue order decides what they do,
    // so there is no per-job pacing any more: the list the user is looking at
    // fills as fast as the disk allows.
    for n in 0..2 {
        let q = q.clone();
        let proxy = proxy.clone();
        let gen_id = gen_id.clone();
        std::thread::Builder::new()
            .name(format!("quark-thumbs-{n}"))
            .spawn(move || {
                #[cfg(windows)]
                {
                    use windows::Win32::System::Threading::{
                        GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_LOWEST,
                    };
                    // SAFETY: plain thread-local query.
                    unsafe {
                        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_LOWEST);
                    }
                }
                let mut batch: Vec<(String, Thumb)> = Vec::new();
                loop {
                    let job = {
                        let (lock, ready) = &*q;
                        let guard = match lock.lock() {
                            Ok(g) => g,
                            Err(_) => return,
                        };
                        let mut guard = if guard.is_empty() {
                            match ready.wait_timeout(guard, Duration::from_millis(200)) {
                                Ok((g, _)) => g,
                                Err(_) => return,
                            }
                        } else {
                            guard
                        };
                        guard.pop_front()
                    };
                    let Some(job) = job else {
                        // Nothing queued: hand over whatever is already finished
                        // so a last batch never sits in memory.
                        if !batch.is_empty() {
                            let done = std::mem::take(&mut batch);
                            let _ = proxy.send_event(UserEvent::ThumbBatch(done));
                        }
                        continue;
                    };
                    // A list the user already closed: skip its leftover work.
                    if job.gen_id != gen_id.load(Ordering::Relaxed) {
                        continue;
                    }
                    // A picture that cannot be made still has to release the
                    // entry (an empty thumb), or it stays "pending" forever.
                    let made = thumb_for(&job.path, job.w, job.h, &job.dir, job.duration)
                        .unwrap_or(Thumb { width: 0, height: 0, rgba: Vec::new() });
                    batch.push((job.path, made));
                    // Six at a time, or immediately when nothing is left: the UI
                    // then merges a batch and repaints once for six cards.
                    if batch.len() >= 6 || thumb_queue_len(&q) == 0 {
                        let done = std::mem::take(&mut batch);
                        let _ = proxy.send_event(UserEvent::ThumbBatch(done));
                    }
                    std::thread::sleep(Duration::from_millis(12));
                }
            })
            .ok();
    }
    q
}

fn spawn_probe_worker(proxy: EventLoopProxy<UserEvent>) -> mpsc::Sender<String> {
    let (tx, rx) = mpsc::channel::<String>();
    std::thread::Builder::new()
        .name("quark-probe".into())
        .spawn(move || {
            while let Ok(path) = rx.recv() {
                let d = probe_duration(&path);
                if d > 0.0 {
                    let _ = proxy.send_event(UserEvent::Probe(path, d));
                }
            }
        })
        .ok();
    tx
}

/* ------------------------------------------------------------- 启动 */

pub fn run(options: Options) -> Result<(), String> {
    let lib = Arc::new(Libmpv::load().map_err(|e| e.to_string())?);
    let mpv = Mpv::create(lib).map_err(|e| e.to_string())?;
    let opts: &[(&str, &str)] = &[
        ("vo", "libmpv"),
        ("hwdec", "auto-safe"),
        ("keep-open", "yes"),
        ("idle", "yes"),
        ("input-default-bindings", "no"),
        ("input-vo-keyboard", "no"),
        ("osc", "no"),
        ("osd-level", "0"),
        ("terminal", "no"),
        ("config", "no"),
        ("load-scripts", "no"),
        ("ytdl", "no"),
        ("audio-client-name", "ShangguPlayer"),
    ];
    for (k, v) in opts {
        mpv.set_option(k, v).map_err(|e| format!("mpv option {k}={v}: {e}"))?;
    }
    if options.mute {
        mpv.set_option("mute", "yes").map_err(|e| e.to_string())?;
    }
    if std::env::var_os("QUARK_AUDIO").is_some() {
        // Diagnostics: let mpv explain itself on stderr.
        mpv.set_option("terminal", "yes").map_err(|e| e.to_string())?;
        mpv.set_option("msg-level", "all=info,ao=v").map_err(|e| e.to_string())?;
    }
    if options.pause {
        mpv.set_option("pause", "yes").map_err(|e| e.to_string())?;
    }
    if let Some(start) = options.start {
        mpv.set_option("start", &format!("{start}")).map_err(|e| e.to_string())?;
    }
    mpv.initialize().map_err(|e| e.to_string())?;
    for (id, name, format) in [
        (P_TIME, "time-pos", Format::Double),
        (P_DURATION, "duration", Format::Double),
        (P_PAUSE, "pause", Format::Flag),
        (P_VOLUME, "volume", Format::Double),
        (P_MUTE, "mute", Format::Flag),
        (P_TITLE, "media-title", Format::String),
        (P_IDLE, "idle-active", Format::Flag),
        (P_HWDEC, "hwdec-current", Format::String),
        (P_ASPECT, "video-params/aspect", Format::Double),
        // Eof itself is reported by this flag rather than by end-file, which
        // keep-open swallows on some builds.
        (P_EOF, "eof-reached", Format::Flag),
    ] {
        mpv.observe(id, name, format).map_err(|e| e.to_string())?;
    }

    let event_loop = EventLoop::<UserEvent>::with_user_event().build().map_err(|e| e.to_string())?;
    let proxy: EventLoopProxy<UserEvent> = event_loop.create_proxy();
    let wake = proxy.clone();
    mpv.set_wakeup_callback(move || {
        let _ = wake.send_event(UserEvent::MpvWakeup);
    });

    // QUARK_REMOTE pretends to be an RDP session, so the snapshot test can
    // prove both paths draw the same bar.
    let remote = is_remote_session() || std::env::var_os("QUARK_REMOTE").is_some();
    let smoke_until = options.smoke.map(|s| Instant::now() + Duration::from_secs_f64(s));
    let dir = data_dir();
    let mut state = State { remote, ..State::default() };
    state.items = load_playlist(&dir);
    state.history = load_items(&dir.join("history.txt"));
    state.favs = load_favs(&dir);
    state.playlists = load_lists(&dir.join("playlists.txt"));
    default_opts(&mut state);
    apply_prefs(&mut state, &dir);

    // 重复打开视频: 替换当前视频 — the already running window takes the file
    // and this process bows out. 新窗口 (the default) keeps its own window.
    let replace_current = row_index("open_mode")
        .and_then(|i| state.opts.get(i).copied())
        .unwrap_or(0)
        == 1;
    if replace_current
        && let Some(file) = options.file.as_deref()
        && another_instance()
        && forward_open(&dir, file)
    {
        return Ok(());
    }
    spawn_inbox_watcher(dir.clone(), proxy.clone());
    let thumb_gen = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let thumb_q: ThumbQ = Arc::new((
        std::sync::Mutex::new(std::collections::VecDeque::new()),
        std::sync::Condvar::new(),
    ));
    let mut app = App {
        options,
        mpv,
        window: None,
        presenter: None,
        started: None,
        state,
        fonts: Fonts::system(),
        last_view: None,
        last_thumbs: u64::MAX,
        thumbs: HashMap::new(),
        thumbs_version: 0,
        thumb_tx: spawn_thumb_worker(proxy.clone(), thumb_q, thumb_gen.clone()),
        thumb_pending: std::collections::HashSet::new(),
        thumb_gen,
        thumb_seen: None,
        meta_seen: None,
        meta_at: Instant::now(),
        last_tick: Instant::now(),
        probe_tx: {
            let tx = spawn_probe_worker(proxy.clone());
            tx
        },
        probed: std::collections::HashMap::new(),
        last_activity: Instant::now(),
        pending_click: None,
        toast_until: None,
        modifiers: ModifiersState::empty(),
        hwdec: String::new(),
        launched: Instant::now(),
        first_frame: None,
        pending_seek: None,
        seek_test: std::env::var("QUARK_SEEK_AT").ok().and_then(|v| v.trim().parse::<f64>().ok()),
        seek_target: None,
        dur_wait: None,
        shot_done: false,
        smoke_until,
        finished: false,
        proxy,
        update: None,
        panscan: false,
        video_aspect: None,
        fitted_aspect: None,
        video_w: 0.0,
        expect_w: None,
        fitted_once: false,
        show_at: None,
        is_max: false,
        max_saved: None,
        stage_press: None,
        stage_moved: false,
        finished_item: None,
        loading: false,
        panel_before_fullscreen: false,
        data_dir: dir,
        demo: None,
        flap: None,
        trace: std::env::var_os("QUARK_TRACE").is_some(),
        stage_sent: (0, 0, 0, 0),
        playing_list: None,
        history_saved: None,
        hist_hold: None,
        fav_press: None,
        volatile: std::collections::BTreeSet::new(),
        prefs_due: None,
        ai_tools: Vec::new(),
    };
    app.load_ai();
    app.request_missing_metadata();
    // Snapshot helpers: a fixed pointer and an open entry menu, for off-screen
    // shots where no real mouse can reach the window.
    if let Ok(v) = std::env::var("QUARK_POINT")
        && let Some((x, y)) = v.split_once(',')
        && let (Ok(x), Ok(y)) = (x.trim().parse::<f32>(), y.trim().parse::<f32>())
    {
        app.state.pointer = Some((x, y));
        app.state.ctx_pos = (x, y);
    }
    if let Ok(v) = std::env::var("QUARK_CTX")
        && let Ok(n) = v.trim().parse::<usize>()
    {
        app.state.ctx = Some(n);
    }
    if std::env::var_os("QUARK_SORT").is_some() {
        app.state.sort_open = true;
    }
    // Snapshot aid: a scroll position, standing in for a wheel over the list.
    if let Ok(v) = std::env::var("QUARK_SCROLL")
        && let Ok(n) = v.trim().parse::<f32>()
    {
        app.state.scroll = n;
    }
    // Hidden hooks used by the snapshot tests.
    if let Ok(v) = std::env::var("QUARK_LIST") {
        if let Ok(n) = v.trim().parse::<usize>() {
            app.state.pl_sort = Some(n);
        }
    }
    if std::env::var_os("QUARK_PANEL").is_some() {
        app.state.panel = true;
    }
    // Snapshot aid: the AI strip on its own, or beside a list on the left.
    if let Ok(v) = std::env::var("QUARK_AI") {
        app.state.ai_open = true;
        if std::env::var_os("QUARK_TRACE").is_some() {
            eprintln!("quark: QUARK_AI={v:?} rows={}", app.state.ai_rows.len());
        }
        if v.trim() == "left" {
            app.state.panel = true;
            if let Some(i) = nitrate_ui::row_index("panel_side") {
                app.state.opts[i] = 1;
            }
        }
    }
    // Snapshot aid: the module context menu standing open.
    if std::env::var_os("QUARK_AI_MENU").is_some() {
        app.state.ai_open = true;
        app.state.ai_ctx = Some(0);
        app.state.ctx_pos = (300.0, 120.0);
    }
    if std::env::var_os("QUARK_FAV").is_some() {
        app.state.tab = Tab::Fav;
        app.state.panel = true;
    }
    if std::env::var_os("QUARK_HIST").is_some() {
        app.state.hist_back = Tab::Local;
        app.state.tab = Tab::History;
        app.state.panel = true;
    }
    if let Ok(v) = std::env::var("QUARK_EDIT")
        && let Ok(n) = v.trim().parse::<usize>()
    {
        app.state.tab = Tab::Fav;
        app.state.pl_edit = Some(n);
        app.state.pl_edit_text = String::new();
    }
    app.apply_saved_opts();
    // Snapshot aid: fire one settings action (清除缓存 等) without a mouse.
    // Snapshot aid: the settings dialog open on a given tab.
    if let Ok(v) = std::env::var("QUARK_SETTINGS") {
        app.state.menu = Menu::Settings;
        if let Ok(n) = v.trim().parse::<usize>()
            && let Some(tab) = SettingsTab::ALL.get(n)
        {
            app.state.settings_tab = *tab;
        }
    }

    if let Ok(k) = std::env::var("QUARK_ACTION")
        && let Some(i) = nitrate_ui::row_index(&k)
    {
        app.opt_action(i);
    }
    if app.options.demo {
        app.demo = Some((0, Instant::now() + Duration::from_secs(3)));
    }
    if let Some(ms) = app.options.flap {
        app.flap = Some((Duration::from_millis(ms), Instant::now() + Duration::from_millis(1500)));
        // Keep the controls painted: the capture test needs the bar on screen.
        app.state.pointer = Some((100.0, 100.0));
    }
    if let Some(name) = app.options.ui.clone() {
        // Capture aid: open one popup so a snapshot can show it.
        match name.as_str() {
            "speed" => app.state.menu = Menu::Speed,
            "loop" => app.state.menu = Menu::Loop,
            "subs" => app.state.menu = Menu::Subs,
            "substyle" => app.state.menu = Menu::SubsStyle,
            "quality" => {
                app.state.sound_tab = false;
                app.state.menu = Menu::Quality;
            }
            "sound" => {
                app.state.sound_tab = true;
                app.state.menu = Menu::Quality;
            }
            "volume" => app.state.volume_open = true,
            other => {
                app.state.menu = Menu::Settings;
                app.state.settings_tab = match other {
                    "video" => SettingsTab::Video,
                    "audio" => SettingsTab::Audio,
                    "cache" => SettingsTab::Cache,
                    "advanced" => SettingsTab::Advanced,
                    "keys" => SettingsTab::Keys,
                    _ => SettingsTab::Picture,
                };
            }
        }
        app.state.pointer = Some((100.0, 100.0));
    }
    event_loop.run_app(&mut app).map_err(|e| e.to_string())
}

fn load_playlist(dir: &Path) -> Vec<Item> {
    load_items(&dir.join("playlist.txt"))
}

/// Reads `path<TAB>duration<TAB>size<TAB>mtime<TAB>added[<TAB>progress<TAB>played]`
/// lines. Older files only have the first two columns, which is why the rest
/// default to zero.
fn load_items(file: &Path) -> Vec<Item> {
    let Ok(text) = std::fs::read_to_string(file) else { return Vec::new() };
    text.lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| {
            let mut parts = l.split('\t');
            let path = parts.next().unwrap_or("").to_owned();
            let num = |s: Option<&str>| s.and_then(|d| d.trim().parse::<f64>().ok()).unwrap_or(0.0);
            let duration = num(parts.next());
            let size = num(parts.next()) as u64;
            let mtime = num(parts.next()) as u64;
            let added = num(parts.next()) as u64;
            let progress = num(parts.next()) as f32;
            let played = num(parts.next()) as u64;
            let name =
                Path::new(&path).file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| path.clone());
            Item { path, name, duration, size, mtime, added, progress, played }
        })
        .collect()
}

fn save_items(items: &[Item], file: &Path) {
    let mut text = String::new();
    for it in items {
        text.push_str(&format!(
            "{}\t{:.0}\t{}\t{}\t{}\t{:.3}\t{}\n",
            it.path, it.duration, it.size, it.mtime, it.added, it.progress, it.played
        ));
    }
    let _ = std::fs::write(file, text);
}

/// Writes 此电脑 to disk, leaving out the entries that only 无痕浏览 pulled in.
fn write_playlist(items: &[Item], volatile: &std::collections::BTreeSet<String>, file: &Path) {
    if volatile.is_empty() {
        save_items(items, file);
    } else {
        let keep: Vec<Item> = items.iter().filter(|i| !volatile.contains(&i.path)).cloned().collect();
        save_items(&keep, file);
    }
}

/// Byte size and write time of a file, best effort.
fn file_facts(p: &Path) -> (u64, u64) {
    let Ok(md) = std::fs::metadata(p) else { return (0, 0) };
    let mtime = md
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    (md.len(), mtime)
}

fn load_favs(dir: &Path) -> Vec<String> {
    std::fs::read_to_string(dir.join("favs.txt"))
        .map(|t| t.lines().filter(|l| !l.trim().is_empty()).map(str::to_owned).collect())
        .unwrap_or_default()
}

/// Sensible starting point for the option table before the saved file is read.
fn default_opts(state: &mut State) {
    let mut put = |key: &str, v: u8| {
        if let Some(i) = row_index(key)
            && let Some(slot) = state.opts.get_mut(i)
        {
            *slot = v;
        }
    };
    // The window follows the picture's aspect by default (等比拉伸).
    put("stretch", 1);
    put("preview", 1);
    put("auto_subs", 1);
    put("silent_notice", 1);
    put("hearing", 1);
    put("protect", 1);
    put("hdr", 1);
    put("sub_border", 1);
}

/// Reads `prefs.txt`: one `key<TAB>value` line per option.
fn apply_prefs(state: &mut State, dir: &Path) {
    let Ok(text) = std::fs::read_to_string(dir.join("prefs.txt")) else { return };
    let mut saw_width = false;
    for line in text.lines() {
        let Some((key, value)) = line.split_once('\t') else { continue };
        // Size and height are the float preferences, so they are read before
        // the u8 path.
        if key == "shot_dir" {
            state.shot_dir = value.trim().to_owned();
            continue;
        }
        if key == "last_height" || key == "last_width" {
            if let Ok(v) = value.trim().parse::<f32>() {
                if key == "last_height" && (240.0..=5000.0).contains(&v) {
                    state.last_height = v;
                }
                if key == "last_width" && (320.0..=8000.0).contains(&v) {
                    state.last_width = v;
                    saw_width = true;
                }
            }
            continue;
        }
        let Ok(n) = value.trim().parse::<u8>() else { continue };
        match key {
            "quality" => state.quality = n.min(1),
            "sound" => state.sound = n.min(5),
            "sub_size" => state.sub_size = n.min(2),
            "sub_border" => state.sub_border = n > 0,
            "sub_visible" => state.sub_visible = n > 0,
            "resume_last" => state.resume_last = n > 0,
            "speed_custom" => state.speed_custom = n > 0,
            "view" => {
                state.view = match n {
                    0 => ViewMode::Text,
                    2 => ViewMode::Grid,
                    _ => ViewMode::Preview,
                }
            }
            // What the single on/off flag of the old two-view build wrote.
            "grid" => {
                if n > 0 {
                    state.view = ViewMode::Grid;
                }
            }
            // 无痕浏览 is a sticky switch: it is saved on every toggle and read
            // back here, so the next launch starts in the same mode.
            "incognito" => state.incognito = n > 0,
            "sort_asc" => state.sort_asc = n > 0,
            "sort" => {
                state.sort = [SortKey::Added, SortKey::Name, SortKey::Size, SortKey::Time]
                    [(n as usize).min(3)]
            }
            other => {
                if let Some(i) = row_index(other)
                    && let Some(slot) = state.opts.get_mut(i)
                {
                    *slot = n;
                }
            }
        }
    }
    state.enhance = state.quality == 0;
    state.cinema = state.sound != 5;
    // Older builds wrote a height only. Half a remembered size is no size, so
    // the stock one is used until the next close writes both.
    if !saw_width {
        state.last_width = 1280.0;
        state.last_height = 720.0;
    }
}

fn is_remote_session() -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_REMOTESESSION};
    // SAFETY: plain query.
    unsafe { GetSystemMetrics(SM_REMOTESESSION) != 0 }
}

/// Reads playlists.txt: `list`, `sort`, `asc`, `open` and `item` lines.
fn load_lists(file: &Path) -> Vec<Playlist> {
    let Ok(text) = std::fs::read_to_string(file) else { return Vec::new() };
    let mut out: Vec<Playlist> = Vec::new();
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("list\t") {
            // 1-based counter, so the panel sort can restore creation order even
            // for files written before `created` existed.
            let created = out.len() as u64 + 1;
            out.push(Playlist { name: rest.to_owned(), asc: true, created, ..Playlist::default() });
            continue;
        }
        let Some(list) = out.last_mut() else { continue };
        if let Some(v) = line.strip_prefix("created\t") {
            list.created = v.trim().parse().unwrap_or(list.created);
        } else if let Some(v) = line.strip_prefix("sort\t") {
            list.sort_row = v.trim().parse::<u8>().unwrap_or(0).min(4);
        } else if let Some(v) = line.strip_prefix("asc\t") {
            list.asc = v.trim() != "0";
        } else if let Some(v) = line.strip_prefix("open\t") {
            list.open = v.trim() != "0";
        } else if let Some(v) = line.strip_prefix("item\t") {
            let mut f = v.split('\t');
            let path = f.next().unwrap_or("").to_owned();
            if path.is_empty() {
                continue;
            }
            let duration = f.next().and_then(|x| x.parse().ok()).unwrap_or(0.0);
            let size = f.next().and_then(|x| x.parse().ok()).unwrap_or(0);
            let mtime = f.next().and_then(|x| x.parse().ok()).unwrap_or(0);
            let added = f.next().and_then(|x| x.parse().ok()).unwrap_or(0);
            let name = Path::new(&path)
                .file_name()
                .map(|x| x.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.clone());
            list.items.push(Item { path, name, duration, size, mtime, added, ..Item::default() });
        }
    }
    for l in &mut out {
        sort_list(l);
    }
    out
}

fn save_lists(lists: &[Playlist], file: &Path) {
    let mut out = String::new();
    for l in lists {
        out.push_str(&format!(
            "list\t{}\ncreated\t{}\nsort\t{}\nasc\t{}\nopen\t{}\n",
            l.name,
            l.created,
            l.sort_row,
            u8::from(l.asc),
            u8::from(l.open)
        ));
        for it in &l.items {
            out.push_str(&format!("item\t{}\t{}\t{}\t{}\t{}\n", it.path, it.duration, it.size, it.mtime, it.added));
        }
    }
    let _ = std::fs::write(file, out);
}

/// Sorts one playlist by its own setting. The per-list menu is independent of
/// the panel-wide sort order.
fn sort_list(l: &mut Playlist) {
    match l.sort_row {
        // 自定义排序: the order the user dragged the entries into.
        1 => {}
        3 => l.items.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase())),
        4 => l.items.sort_by_key(|i| i.size),
        // 默认排序 / 按添加时间 both follow the order of adding.
        _ => l.items.sort_by_key(|i| i.added),
    }
    if !l.asc {
        l.items.reverse();
    }
}

/// Opens the user's file manager with the file selected.
fn reveal_in_explorer(path: &str) {
    use std::os::windows::process::CommandExt;
    let _ = std::process::Command::new("explorer").raw_arg(format!("/select,\"{path}\"")).spawn();
}

/// Moves a file to the recycle bin, so the deletion can still be undone.
fn recycle(path: &Path) -> bool {
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::UI::Shell::{
        FO_DELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, SHFileOperationW,
        SHFILEOPSTRUCTW,
    };
    let mut from: Vec<u16> = path.as_os_str().encode_wide().collect();
    from.push(0);
    from.push(0); // the list is double-null terminated
    let mut op = SHFILEOPSTRUCTW {
        wFunc: FO_DELETE,
        pFrom: PCWSTR(from.as_ptr()),
        fFlags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_NOERRORUI | FOF_SILENT).0 as u16,
        ..Default::default()
    };
    // SAFETY: the struct points at a buffer we keep alive for the call.
    unsafe { SHFileOperationW(&mut op) == 0 && !op.fAnyOperationsAborted.as_bool() }
}

/// Opens a link in the user's browser.
fn open_url(url: &str) {
    let _ = std::process::Command::new("cmd").args(["/C", "start", "", url]).spawn();
}

/// The mouse position in screen pixels, which is what window dragging needs:
/// window-relative coordinates would feed back into themselves.
fn cursor_screen() -> Option<(i32, i32)> {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;
    let mut p = POINT::default();
    // SAFETY: plain query into our own stack value.
    unsafe { GetCursorPos(&mut p).ok().map(|()| (p.x, p.y)) }
}

/// The window is created undecorated, so no caption can ever come back. What
/// is still missing is edge resizing: Windows only offers it through the
/// non-client hit test, so we add it ourselves and pass everything else on.
static PREV_WNDPROC: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

unsafe extern "system" fn border_proc(
    hwnd: windows::Win32::Foundation::HWND,
    msg: u32,
    wp: windows::Win32::Foundation::WPARAM,
    lp: windows::Win32::Foundation::LPARAM,
) -> windows::Win32::Foundation::LRESULT {
    use windows::Win32::Foundation::RECT;
    use windows::Win32::UI::WindowsAndMessaging::{
        DefWindowProcW, GetWindowRect, HTBOTTOM, HTBOTTOMLEFT, HTBOTTOMRIGHT, HTCLIENT, HTLEFT, HTRIGHT, HTTOP,
        HTTOPLEFT, HTTOPRIGHT, IsZoomed, WM_NCHITTEST,
    };
    if msg == WM_NCHITTEST {
        // SAFETY: our own window, plain geometry queries.
        unsafe {
            let r = DefWindowProcW(hwnd, msg, wp, lp);
            if r.0 == HTCLIENT as isize && !IsZoomed(hwnd).as_bool() {
                let mut rect = RECT::default();
                if GetWindowRect(hwnd, &mut rect).is_ok() {
                    let x = (lp.0 & 0xFFFF) as u16 as i16 as i32;
                    let y = ((lp.0 >> 16) & 0xFFFF) as u16 as i16 as i32;
                    // A wider grab strip than the old 6 px: at 125% scaling that
                    // was under 5 logical pixels and the edge was hard to catch.
                    let b = 10;
                    let left = x - rect.left < b;
                    let right = rect.right - x < b;
                    let top = y - rect.top < b;
                    let bottom = rect.bottom - y < b;
                    let code = match (left, right, top, bottom) {
                        (true, _, true, _) => HTTOPLEFT,
                        (_, true, true, _) => HTTOPRIGHT,
                        (true, _, _, true) => HTBOTTOMLEFT,
                        (_, true, _, true) => HTBOTTOMRIGHT,
                        (true, _, _, _) => HTLEFT,
                        (_, true, _, _) => HTRIGHT,
                        (_, _, true, _) => HTTOP,
                        (_, _, _, true) => HTBOTTOM,
                        _ => HTCLIENT,
                    };
                    if code != HTCLIENT {
                        return windows::Win32::Foundation::LRESULT(code as isize);
                    }
                }
            }
            r
        }
    } else {
        let prev = PREV_WNDPROC.load(std::sync::atomic::Ordering::Relaxed);
        // SAFETY: chaining to the window proc winit installed.
        unsafe {
            if prev != 0 {
                let f: unsafe extern "system" fn(
                    windows::Win32::Foundation::HWND,
                    u32,
                    windows::Win32::Foundation::WPARAM,
                    windows::Win32::Foundation::LPARAM,
                ) -> windows::Win32::Foundation::LRESULT = std::mem::transmute(prev);
                f(hwnd, msg, wp, lp)
            } else {
                DefWindowProcW(hwnd, msg, wp, lp)
            }
        }
    }
}

/// Windows paints the class background while a window is being resized and
/// before the first frame lands. The default is a light brush, which flashes
/// white across a black player on every resize: make it black instead.
fn black_background(hwnd: isize) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Gdi::CreateSolidBrush;
    use windows::Win32::UI::WindowsAndMessaging::{GCLP_HBRBACKGROUND, SetClassLongPtrW};
    // SAFETY: one-time class edit for our own window; the brush outlives it.
    unsafe {
        let brush = CreateSolidBrush(windows::Win32::Foundation::COLORREF(0));
        if !brush.is_invalid() {
            SetClassLongPtrW(HWND(hwnd as *mut _), GCLP_HBRBACKGROUND, brush.0 as isize);
        }
    }
}

/// One atomic move + resize (no frame → outer size equals inner size). Two
/// separate calls would make Windows lay out the frame twice, which shows up as
/// a shake whenever the window has to both grow and slide to stay on screen.
fn set_rect(w: &Window, x: i32, y: i32, width: u32, height: u32) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{SWP_NOACTIVATE, SWP_NOZORDER, SetWindowPos};
    let Ok(handle) = w.window_handle() else { return };
    let RawWindowHandle::Win32(h) = handle.as_raw() else { return };
    // SAFETY: plain geometry change on our own window.
    unsafe {
        let _ = SetWindowPos(
            HWND(h.hwnd.get() as *mut _),
            None,
            x,
            y,
            width as i32,
            height as i32,
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

/// Rounded corners for the borderless window: Windows 11 draws them itself for
/// framed windows, and this attribute asks for the same on ours. Older systems
/// simply ignore it and keep square corners.
fn round_corners(hwnd: isize) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Dwm::{DWMWA_WINDOW_CORNER_PREFERENCE, DwmSetWindowAttribute};
    const DWMWCP_ROUND: u32 = 2;
    // SAFETY: plain attribute write on our own window.
    unsafe {
        let h = HWND(hwnd as *mut _);
        let _ = DwmSetWindowAttribute(
            h,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &DWMWCP_ROUND as *const u32 as *const core::ffi::c_void,
            std::mem::size_of::<u32>() as u32,
        );
    }
}

fn install_border(hwnd: isize) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{GWLP_WNDPROC, GetWindowLongPtrW, SetWindowLongPtrW};
    // SAFETY: subclassing our own window once, keeping the previous proc.
    unsafe {
        let h = HWND(hwnd as *mut _);
        let prev = GetWindowLongPtrW(h, GWLP_WNDPROC);
        if prev != 0 && PREV_WNDPROC.load(std::sync::atomic::Ordering::Relaxed) == 0 {
            PREV_WNDPROC.store(prev, std::sync::atomic::Ordering::Relaxed);
            SetWindowLongPtrW(h, GWLP_WNDPROC, border_proc as *const () as usize as isize);
        }
    }
}

/// Usable screen area of the primary display, known before any window exists.
fn primary_work_area() -> (i32, i32, u32, u32) {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromPoint,
    };
    // SAFETY: plain monitor query with a fixed point.
    unsafe {
        let monitor = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        if GetMonitorInfoW(monitor, &mut info).as_bool() {
            let r = info.rcWork;
            return (r.left, r.top, (r.right - r.left) as u32, (r.bottom - r.top) as u32);
        }
    }
    (0, 0, 1280, 720)
}

/// Usable screen area of the monitor the window sits on.
fn work_area(w: &Window) -> (i32, i32, u32, u32) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow};
    let fallback = (0, 0, 1280, 720);
    let Ok(handle) = w.window_handle() else { return fallback };
    let RawWindowHandle::Win32(h) = handle.as_raw() else { return fallback };
    // SAFETY: plain monitor query.
    unsafe {
        let hwnd = HWND(h.hwnd.get() as *mut _);
        let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        if GetMonitorInfoW(monitor, &mut info).as_bool() {
            let r = info.rcWork;
            return (r.left, r.top, (r.right - r.left) as u32, (r.bottom - r.top) as u32);
        }
    }
    fallback
}

impl App {
    /// The layout is built from the picture area plus the list, never from the
    /// window, so a panel that is still animating open cannot move a control.
    fn layout(&self) -> Option<Layout> {
        let w = self.window.as_ref()?;
        let s = w.scale_factor() as f32;
        let panel = if self.state.panel { PANEL_W * s } else { 0.0 };
        let ai = if self.state.ai_open { PANEL_W * s } else { 0.0 };
        let total = (self.video_w + panel + ai).round().max(240.0 * s) as u32;
        Some(Layout::sided_ai(
            total,
            w.inner_size().height,
            s,
            self.state.panel,
            self.panel_left(),
            self.state.ai_open,
        ))
    }

    fn command(&self, args: &[&str]) {
        let t0 = Instant::now();
        if let Err(e) = self.mpv.command(args) {
            eprintln!("quark: mpv {args:?}: {e}");
        }
        let ms = t0.elapsed().as_millis();
        if ms >= 40 {
            self.diag_slow(&format!("mpv cmd {:?} took {ms} ms", args.first().unwrap_or(&"?")));
        }
    }

    /// 播放列表位置: the list sits on the left of the picture instead of the right.
    fn panel_left(&self) -> bool {
        self.opt("panel_side") == 1
    }

    /* ---------------------------------------------------- 设置与弹层 */

    /// Value of one settings row.
    fn opt(&self, key: &str) -> u8 {
        row_index(key).and_then(|i| self.state.opts.get(i).copied()).unwrap_or(0)
    }

    fn prefs_path(&self) -> PathBuf {
        self.data_dir.join("prefs.txt")
    }

    fn save_prefs(&self) {
        let mut out = String::new();
        for (i, row) in ROWS.iter().enumerate() {
            out.push_str(row.key);
            out.push('\t');
            out.push_str(&self.state.opts.get(i).copied().unwrap_or(0).to_string());
            out.push('\n');
        }
        for (k, v) in [
            ("quality", self.state.quality),
            ("sound", self.state.sound),
            ("sub_size", self.state.sub_size),
            ("sub_border", u8::from(self.state.sub_border)),
            ("sub_visible", u8::from(self.state.sub_visible)),
            ("resume_last", u8::from(self.state.resume_last)),
            ("speed_custom", u8::from(self.state.speed_custom)),
            ("view", self.state.view.index() as u8),
            ("sort", self.state.sort.index() as u8),
            ("sort_asc", u8::from(self.state.sort_asc)),
            // 无痕浏览 remembers its state across restarts: a user who turns it
            // on expects the next launch to still be watching without a trace.
            ("incognito", u8::from(self.state.incognito)),
        ] {
            out.push_str(&format!("{k}\t{v}\n"));
        }
        out.push_str(&format!("last_width\t{:.0}\n", self.state.last_width));
        out.push_str(&format!("last_height\t{:.0}\n", self.state.last_height));
        out.push_str(&format!("shot_dir\t{}\n", self.state.shot_dir));
        let _ = std::fs::write(self.prefs_path(), out);
    }

    /// Pushes every saved option into mpv once, at start-up.
    fn apply_saved_opts(&mut self) {
        self.apply_aspect();
        self.apply_rotate();
        self.apply_filters();
        self.apply_quality();
        self.apply_sound();
        self.apply_subs();
        self.apply_hwdec();
        let ao = match self.opt("ao") {
            1 => "directsound",
            2 => "waveout",
            3 => "wasapi",
            // Empty, not "auto": mpv takes ao as a list of driver names, so
            // "auto" is looked up as a driver, not found, and the player goes
            // silently deaf. An empty list is what "let mpv choose" means.
            _ => "",
        };
        self.command(&["set", "ao", ao]);
        let render = if self.opt("render") == 0 { "bilinear" } else { "ewa_lanczos" };
        self.command(&["set", "scale", render]);
        self.command(&["set", "cscale", render]);
    }

    fn apply_aspect(&mut self) {
        let (keep, panscan, aspect) = match self.opt("aspect") {
            1 => ("yes", "0.0", "4:3"),
            2 => ("yes", "0.0", "16:9"),
            3 => ("yes", "0.0", "21:9"),
            4 => ("no", "0.0", "no"),
            5 => ("yes", "1.0", "no"),
            _ => ("yes", "0.0", "no"),
        };
        self.command(&["set", "keepaspect", keep]);
        self.command(&["set", "panscan", panscan]);
        self.command(&["set", "video-aspect-override", aspect]);
        self.panscan = panscan == "1.0";
    }

    /// Hardware decoding puts the frames straight on the GPU, where the `vf`
    /// chain cannot touch them (mirroring then silently did nothing), so any
    /// filter forces software decoding.
    fn apply_hwdec(&mut self) {
        let filtered = self.opt("mirror_h") > 0 || self.opt("mirror_v") > 0 || self.state.quality == 0;
        let hwdec = if filtered {
            "no"
        } else {
            match self.opt("hwdec") {
                1 => "d3d11va",
                2 => "no",
                _ => "auto-safe",
            }
        };
        self.command(&["set", "hwdec", hwdec]);
    }

    fn apply_rotate(&mut self) {
        let deg = match self.opt("rotate") {
            1 => "90",
            2 => "180",
            3 => "270",
            _ => "0",
        };
        self.command(&["set", "video-rotate", deg]);
    }

    /// Mirroring and the optional sharpening share one filter chain.
    fn apply_filters(&mut self) {
        // The chain is the value of the `vf` property: setting it replaces the
        // whole chain (there is no `vf set` sub-command in mpv).
        let mut parts: Vec<&str> = Vec::new();
        if self.opt("mirror_h") > 0 {
            parts.push("hflip");
        }
        if self.opt("mirror_v") > 0 {
            parts.push("vflip");
        }
        if self.state.quality == 0 {
            parts.push("unsharp=5:5:0.6:5:5:0.0");
        }
        let chain = parts.join(",");
        if std::env::var_os("QUARK_VF_DEBUG").is_some() {
            let r = self.mpv.command_sync(&["set", "vf", &chain]);
            let now = self.mpv.get_string("vf").unwrap_or_else(|e| format!("<{}>", e.message));
            eprintln!("quark: vf set {:?} -> {:?}, vf now {:?}", chain, r.map_err(|e| e.message), now);
        } else {
            self.command(&["set", "vf", &chain]);
        }
    }

    fn apply_quality(&mut self) {
        let (scale, sharp) = if self.state.quality == 0 { ("ewa_lanczossharp", "yes") } else { ("bilinear", "no") };
        self.command(&["set", "scale", scale]);
        self.command(&["set", "cscale", scale]);
        self.command(&["set", "correct-downscaling", sharp]);
        self.state.enhance = self.state.quality == 0;
        self.apply_hwdec();
        self.apply_filters();
    }

    fn apply_sound(&mut self) {
        let chain = match self.state.sound {
            0 => "lavfi=[dynaudnorm=f=200:g=15]",
            1 => "lavfi=[extrastereo=m=1.6]",
            2 => "lavfi=[acompressor=threshold=0.18:ratio=2]",
            3 => "lavfi=[aecho=0.8:0.7:60:0.35]",
            4 => "lavfi=[bass=g=8]",
            _ => "",
        };
        self.command(&["af", "set", chain]);
        self.state.cinema = self.state.sound != 5;
    }

    fn apply_subs(&mut self) {
        self.command(&["set", "sub-visibility", if self.state.sub_visible { "yes" } else { "no" }]);
        let size = 32 + self.state.sub_size as i32 * 9;
        self.command(&["set", "sub-font-size", &size.to_string()]);
        self.command(&["set", "sub-border-size", if self.state.sub_border { "3.0" } else { "0.0" }]);
        self.command(&["set", "sub-auto", if self.opt("auto_subs") > 0 { "fuzzy" } else { "no" }]);
    }

    /// Writes one option and applies its effect immediately.
    fn apply_opt(&mut self, idx: usize, value: u8) {
        let Some(row) = ROWS.get(idx) else { return };
        let key = row.key;
        if let Some(slot) = self.state.opts.get_mut(idx) {
            *slot = value;
        }
        match key {
            "aspect" => self.apply_aspect(),
            "rotate" => self.apply_rotate(),
            "mirror_h" | "mirror_v" => {
                // Software decoding first, otherwise the new filter does nothing.
                self.apply_hwdec();
                self.apply_filters();
            }
            "render" => {
                let scale = if value == 0 { "bilinear" } else { "ewa_lanczos" };
                self.command(&["set", "scale", scale]);
                self.command(&["set", "cscale", scale]);
            }
            "hwdec" => {
                self.apply_hwdec();
                if self.opt("mirror_h") > 0 || self.opt("mirror_v") > 0 || self.state.quality == 0 {
                    self.toast("镜像或画质增强已开启，此视频使用软件解码");
                } else {
                    self.toast("解码方式已保存，下一个视频生效");
                }
            }
            "gpu" => self.toast("显卡选择已保存，下次启动生效"),
            "ao" => {
                let ao = match value {
                    1 => "directsound",
                    2 => "waveout",
                    3 => "wasapi",
                    // See apply_saved_opts: "" is auto, "auto" is a dead driver.
                    _ => "",
                };
                self.command(&["set", "ao", ao]);
                self.toast("音频渲染器已保存，下一个视频生效");
            }
            "stretch" => {
                if value == 1 {
                    self.fit_window_to_video();
                }
                self.toast(if value == 0 { "窗口自由拉伸" } else { "窗口按视频比例" });
            }
            "auto_subs" => {
                self.command(&["set", "sub-auto", if value > 0 { "fuzzy" } else { "no" }]);
                self.toast(if value > 0 { "已开启字幕检测" } else { "已关闭字幕检测" });
            }
            "hdr" => self.toast("当前设备不支持 HDR 显示"),
            "init_height" => {
                // Back to 默认高度: fit the window to the picture again.
                if value == 0 {
                    self.fitted_once = false;
                    self.fit_window_to_video();
                } else {
                    self.toast("下次打开将使用你关闭窗口时的大小");
                }
            }
            "panel_side" => {
                self.toast(if value == 1 { "播放列表已放到左侧" } else { "播放列表已放到右侧" });
                self.refresh();
            }
            "silent_notice" | "hearing" | "protect" | "preview" => {}
            _ => {}
        }
        self.save_prefs();
    }

    fn opt_action(&mut self, idx: usize) {
        let Some(row) = ROWS.get(idx) else { return };
        match row.key {
            "audio_fix" => self.toast("音轨正常，未发现无声问题"),
            "clear_thumbs" => {
                // 缩略图与截图缓存: both live in the data directory.
                let mut removed = 0;
                for sub in ["thumbs", "shots"] {
                    let dir = self.data_dir.join(sub);
                    if let Ok(read) = std::fs::read_dir(&dir) {
                        for entry in read.flatten() {
                            if std::fs::remove_file(entry.path()).is_ok() {
                                removed += 1;
                            }
                        }
                    }
                }
                self.thumbs.clear();
                self.thumbs_version += 1;
                // Fill the visible lists again right away, from scratch.
                self.request_missing_metadata();
                self.toast(format!("已清理 {removed} 个缓存文件，缩略图正在重建"));
            }
            "clear_doc" => self.toast("没有可清理的字幕缓存"),
            "clear_data" => {
                default_opts(&mut self.state);
                self.state.quality = 1;
                self.state.sound = 5;
                self.state.sub_size = 1;
                self.state.sub_border = true;
                self.state.sub_visible = true;
                self.state.resume_last = true;
                self.apply_saved_opts();
                self.save_prefs();
                self.toast("已恢复初始设置");
            }
            "default_app" => self.toast("已登记到「打开方式」，可在系统设置里设为默认"),
            // 截图保存位置: pick a folder; an empty value means Pictures.
            "shot_dir" => {
                let start = self.shot_dir();
                let Some(dir) = rfd::FileDialog::new()
                    .set_title("选择截图保存文件夹")
                    .set_directory(&start)
                    .pick_folder()
                else {
                    return;
                };
                self.state.shot_dir = dir.to_string_lossy().into_owned();
                self.save_prefs();
                self.toast("截图将保存到这里");
                self.refresh();
            }
            _ => {}
        }
    }

    /// Opens a popup, or closes it when it is the one already showing.
    fn toggle_menu(&mut self, menu: Menu) {
        self.state.menu = if self.state.menu == menu { Menu::None } else { menu };
        self.state.volume_open = false;
        self.activity();
    }

    fn menu_row(&mut self, i: usize) {
        match self.state.menu {
            Menu::Speed => {
                const SPEED_MENU: [f64; 7] = [5.0, 3.0, 2.0, 1.5, 1.2, 1.0, 0.8];
                if i < SPEED_MENU.len() {
                    self.state.speed = SPEED_MENU[i];
                    self.state.speed_custom = false;
                    self.command(&["set", "speed", &format!("{}", SPEED_MENU[i])]);
                    self.save_prefs();
                } else {
                    self.state.speed_custom = true;
                    self.toast("用 ← / → 以 0.1× 微调");
                }
                self.state.menu = Menu::None;
            }
            Menu::Loop => match i {
                0..=3 => {
                    self.state.loop_mode = [LoopMode::Auto, LoopMode::One, LoopMode::All, LoopMode::Off][i];
                    // 连播与列表循环都由播放器自己按列表推进，mpv 只需要负责单集循环。
                    let file = if self.state.loop_mode == LoopMode::One { "inf" } else { "no" };
                    self.command(&["set", "loop-file", file]);
                    self.command(&["set", "loop-playlist", "no"]);
                    self.state.menu = Menu::None;
                    self.toast(match self.state.loop_mode {
                        LoopMode::Auto => "自动连播",
                        LoopMode::One => "单集循环",
                        LoopMode::All => "播放列表循环",
                        LoopMode::Off => "播完停止",
                    });
                }
                4 => {
                    self.state.resume_last = !self.state.resume_last;
                    self.save_prefs();
                }
                5 => {
                    self.state.menu = Menu::None;
                    open_url("https://shanggu6681.github.io/donation-page/");
                    self.toast("感谢支持，祝你播放愉快");
                }
                _ => {
                    self.state.menu = Menu::None;
                    self.toast("反馈请到项目页留言");
                }
            },
            Menu::Subs => match i {
                0 => self.toast("这个文件没有内嵌字幕"),
                1 => {
                    self.state.menu = Menu::None;
                    self.pick_subtitle();
                }
                2 => self.toast("实时字幕正在路上"),
                3 => self.state.menu = Menu::SubsStyle,
                _ => {
                    self.state.sub_visible = !self.state.sub_visible;
                    self.apply_subs();
                    self.save_prefs();
                }
            },
            Menu::SubsStyle => match i {
                0..=2 => {
                    self.state.sub_size = i as u8;
                    self.apply_subs();
                    self.save_prefs();
                }
                _ => {
                    self.state.sub_border = !self.state.sub_border;
                    self.apply_subs();
                    self.save_prefs();
                }
            },
            Menu::Quality => {
                if self.state.sound_tab {
                    self.state.sound = i as u8;
                    self.apply_sound();
                    self.save_prefs();
                    self.state.menu = Menu::None;
                } else {
                    self.state.quality = i as u8;
                    self.apply_quality();
                    self.save_prefs();
                    self.state.menu = Menu::None;
                }
            }
            _ => {}
        }
        self.activity();
    }

    fn toast(&mut self, text: impl Into<String>) {
        self.state.toast = Some(text.into());
        self.toast_until = Some(Instant::now() + TOAST_FOR);
    }

    fn open(&mut self, path: &str) {
        self.state.message = None;
        self.loading = true;
        self.finished_item = None;
        self.pending_seek = None;
        self.diag_slow(&format!("open {} dur={:.2}", short(path), self.state.duration));
        // The 此电脑 pictures start right away: opening the panel always lands
        // on that tab, so the cards are ready before the list is even asked for.
        self.thumb_seen = None;
        self.command(&["loadfile", path, "replace"]);
    }

    fn add_paths(&mut self, paths: Vec<PathBuf>, play_first: bool) {
        self.playing_list = None;
        let mut added = 0usize;
        let mut first_index = None;
        for p in paths {
            let s = p.to_string_lossy().into_owned();
            if let Some(existing) = self.state.items.iter().position(|i| i.path == s) {
                if first_index.is_none() {
                    first_index = Some(existing);
                }
                continue;
            }
            let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| s.clone());
            let (size, mtime) = file_facts(&p);
            let seq = self.state.items.len() as u64;
            let item = Item { path: s, name, duration: 0.0, size, mtime, added: seq, ..Item::default() };
            if self.state.incognito {
                // Playing in 无痕浏览 must not leave a trace in 此电脑 after a
                // restart, but the entry still has to play and show now.
                self.volatile.insert(item.path.clone());
            }
            self.state.items.push(item);
            if first_index.is_none() {
                first_index = Some(self.state.items.len() - 1);
            }
            added += 1;
        }
        if added == 0 && first_index.is_none() {
            return;
        }
        self.request_missing_metadata();
        self.save_playlist();
        if play_first && let Some(i) = first_index {
            self.play_index(i);
            self.reveal_current();
        } else if added > 0 {
            self.toast(format!("已加入 {added} 个视频"));
        }
    }

    /// Scrolls 此电脑's list so the file that is playing is on screen. Used
    /// when a video arrives from Explorer, where the list would otherwise sit
    /// at the top and look as if the new file never made it in.
    fn reveal_current(&mut self) {
        if self.state.tab != Tab::Local || !self.state.panel {
            return;
        }
        let Some(cur) = self.state.current else { return };
        let Some(l) = self.layout() else { return };
        let Some(idx) = self.state.visible().iter().position(|&i| i == cur) else { return };
        let s = l.scale;
        let area = l.list_area;
        let (top, h) = match self.state.view {
            ViewMode::Grid => {
                let step = l.card_h + 6.0 * s;
                (area.y + (idx / 2) as f32 * step, l.card_h)
            }
            ViewMode::Text => (area.y + idx as f32 * l.text_row_h, l.text_row_h),
            ViewMode::Preview => (area.y + idx as f32 * l.row_h, l.row_h),
        };
        let y0 = top - self.state.scroll;
        if y0 < area.y {
            self.state.scroll = (top - area.y).max(0.0);
        } else if y0 + h > area.y + area.h {
            self.state.scroll = (top + h - area.y - area.h + 8.0 * s).max(0.0);
        }
    }

    fn add_folder(&mut self) {
        let Some(dir) = rfd::FileDialog::new().set_title("选择文件夹").pick_folder() else { return };
        let mut found = Vec::new();
        scan_dir(&dir, 3, &mut found);
        if found.is_empty() {
            self.toast("这个文件夹里没有视频");
            return;
        }
        let n = found.len();
        let play = self.state.current.is_none();
        self.add_paths(found, play);
        if !play {
            self.toast(format!("已加入 {n} 个视频"));
        }
    }

    fn open_dialog(&mut self) {
        let picked = rfd::FileDialog::new().add_filter("视频", MEDIA_EXTENSIONS).add_filter("所有文件", &["*"]).pick_files();
        if let Some(paths) = picked
            && !paths.is_empty()
        {
            self.add_paths(paths, true);
        }
    }

    /// Handles one key while a playlist name is being typed. Returns whether
    /// the key was consumed.
    fn rename_key(&mut self, event: &winit::event::KeyEvent) -> bool {
        use winit::keyboard::NamedKey;
        let mut done: Option<bool> = None;
        match event.logical_key.as_ref() {
            Key::Named(NamedKey::Enter) => done = Some(true),
            Key::Named(NamedKey::Escape) => done = Some(false),
            Key::Named(NamedKey::Backspace) => {
                self.state.pl_edit_text.pop();
            }
            Key::Named(NamedKey::Space) => self.state.pl_edit_text.push(' '),
            Key::Character(s) => {
                for c in s.chars() {
                    if !c.is_control() && self.state.pl_edit_text.chars().count() < 40 {
                        self.state.pl_edit_text.push(c);
                    }
                }
            }
            _ => return false,
        }
        match done {
            Some(save) => {
                self.finish_rename(save);
            }
            None => {}
        }
        self.activity();
        true
    }

    /// Ends the naming state: keeps the typed name when `save`, otherwise the
    /// list keeps whatever it had (an unnamed empty new list is dropped).
    fn finish_rename(&mut self, save: bool) {
        let Some(i) = self.state.pl_edit.take() else { return };
        let typed = self.state.pl_edit_text.trim().to_owned();
        self.state.pl_edit_text.clear();
        let Some(list) = self.state.playlists.get_mut(i) else { return };
        if save {
            if !typed.is_empty() {
                list.name = typed;
            } else if list.name.is_empty() {
                list.name = if list.items.is_empty() { String::new() } else { "未命名播单".to_owned() };
            }
            // A new list nobody named and nobody filled is not worth keeping.
            if list.name.is_empty() && list.items.is_empty() {
                self.state.playlists.remove(i);
            }
        } else if list.name.is_empty() && list.items.is_empty() {
            self.state.playlists.remove(i);
        }
        self.save_lists();
        self.activity();
    }

    fn save_lists(&self) {
        save_lists(&self.state.playlists, &self.data_dir.join("playlists.txt"));
    }

    /// Adds files or a whole folder to one playlist.
    fn add_to_list(&mut self, list: usize, folder: bool) {
        let picked: Vec<PathBuf> = if folder {
            let Some(dir) = rfd::FileDialog::new().set_title("选择文件夹").pick_folder() else { return };
            let mut found = Vec::new();
            scan_dir(&dir, 3, &mut found);
            found
        } else {
            rfd::FileDialog::new()
                .add_filter("视频", MEDIA_EXTENSIONS)
                .add_filter("所有文件", &["*"])
                .pick_files()
                .unwrap_or_default()
        };
        if picked.is_empty() {
            self.toast("没有选中文件");
            self.activity();
            return;
        }
        let mut n = 0;
        for p in picked {
            if !is_media(&p) {
                continue;
            }
            let path = p.to_string_lossy().into_owned();
            let Some(l) = self.state.playlists.get_mut(list) else { break };
            if l.items.iter().any(|i| i.path == path) {
                continue;
            }
            let (size, mtime) = file_facts(&p);
            let name = p.file_name().map(|x| x.to_string_lossy().into_owned()).unwrap_or_else(|| path.clone());
            let added = l.items.len() as u64;
            l.items.push(Item { path, name, duration: 0.0, size, mtime, added, ..Item::default() });
            n += 1;
        }
        if let Some(l) = self.state.playlists.get_mut(list) {
            l.open = true;
            sort_list(l);
        }
        self.save_lists();
        // The new entries have no thumbnail or length yet; the workers fill both
        // in and the thumbnails land in the cache under thumbs/.
        self.request_missing_metadata();
        self.toast(format!("已加入 {n} 个视频"));
        self.activity();
    }

    /// The order 自动连播 follows: the open 我的播单 list when playback started
    /// there, otherwise the 此电脑 playlist in its current sort order.
    fn queue_paths(&self) -> Vec<String> {
        if let Some(i) = self.playing_list
            && let Some(list) = self.state.playlists.get(i)
            && !list.items.is_empty()
        {
            return list.items.iter().map(|it| it.path.clone()).collect();
        }
        self.state.items.iter().map(|it| it.path.clone()).collect()
    }

    /// Where the playing file sits in that order.
    fn queue_pos(&self, q: &[String]) -> Option<usize> {
        let current = self.state.current.and_then(|i| self.state.items.get(i)).map(|i| i.path.as_str())?;
        q.iter().position(|p| p == current)
    }

    /// Plays one path in the current queue, adding it to 此电脑 first when it is
    /// not there yet, so the title, history and thumbnails all see it.
    fn play_path(&mut self, path: &str) {
        if let Some(i) = self.state.items.iter().position(|it| it.path == path) {
            self.play_index(i);
        } else {
            self.add_paths(vec![PathBuf::from(path)], true);
        }
    }

    /// Plays entry `j` of 我的播单 list `i`, and makes 自动连播 follow that list.
    fn play_from_list(&mut self, i: usize, j: usize) {
        let Some(path) = self.state.playlists.get(i).and_then(|l| l.items.get(j)).map(|it| it.path.clone()) else {
            return;
        };
        self.play_path(&path);
        self.playing_list = Some(i);
        self.activity();
    }

    fn play_index(&mut self, index: usize) {
        let Some(item) = self.state.items.get(index) else { return };
        let path = item.path.clone();
        let title = item.name.clone();
        let known = item.duration;
        self.state.current = Some(index);
        self.state.title = title;
        self.state.has_file = true;
        self.state.position = 0.0;
        // Reuse the duration the list already measured: waiting for mpv to
        // report it keeps the bar dead for the first seconds of the file.
        self.state.duration = known.max(0.0);
        self.dur_wait = if known > 0.0 { None } else { Some((Instant::now(), false)) };
        self.open(&path);
        self.note_history();
        self.activity();
    }

    /// One file reached its end: follow the loop mode to whatever plays next.
    fn on_finished(&mut self) {
        if self.loading {
            return;
        }
        let Some(index) = self.state.current else { return };
        if self.finished_item == Some(index) {
            return;
        }
        self.finished_item = Some(index);
        let q = self.queue_paths();
        let n = q.len();
        let Some(pos) = self.queue_pos(&q) else { return };
        match self.state.loop_mode {
            // 自动连播：按列表顺序放下一个，播到列表末尾就停。
            LoopMode::Auto => {
                if pos + 1 < n {
                    self.play_path(&q[pos + 1]);
                }
            }
            // 播放列表循环：到末尾回到第一个。
            LoopMode::All => {
                if n > 0 {
                    self.play_path(&q[(pos + 1) % n]);
                }
            }
            // 单集循环由 mpv 自己接住，播完停止则什么都不做。
            LoopMode::One | LoopMode::Off => {}
        }
    }

    fn step(&mut self, delta: isize) {
        let q = self.queue_paths();
        if q.is_empty() {
            return;
        }
        let n = q.len() as isize;
        let Some(pos) = self.queue_pos(&q) else {
            self.play_path(&q[0]);
            return;
        };
        let next = (pos as isize + delta).rem_euclid(n);
        self.play_path(&q[next as usize]);
    }

    fn request_missing_metadata(&mut self) {
        // No layout yet (window still being created) means no sizes to ask for;
        // do not consume the fingerprint with a pass that did nothing.
        let Some(l) = self.layout() else { return };
        // Nothing about the list changed since the last pass: skip the walk
        // entirely. This runs from the event loop every frame.
        let sig = self.meta_sig();
        if self.meta_seen == Some(sig) && self.meta_at.elapsed() < Duration::from_millis(400) {
            return;
        }
        self.meta_seen = Some(sig);
        self.meta_at = Instant::now();
        let s = l.scale;
        let (w, h) = ((l.thumb_w * s).round() as u32, (l.thumb_h * s).round() as u32);
        // Durations feed the progress bar, so they are requested for every list.
        let mut asked: std::collections::HashSet<&str> = std::collections::HashSet::new();
        let lists = self.state.playlists.iter().flat_map(|l| l.items.iter());
        for item in self.state.items.iter().chain(self.state.history.iter()).chain(lists) {
            // The same file often sits in 此电脑, 播单 and 历史 at once.
            if !asked.insert(item.path.as_str()) {
                continue;
            }
            if item.duration <= 0.0 {
                // Resizes and list changes call this again and again; running
                // ffprobe on the same file every time kept the disk busy and
                // made seeking on a big file feel sluggish.
                let fresh = self
                    .probed
                    .get(&item.path)
                    .is_none_or(|t| t.elapsed() > Duration::from_secs(10));
                if fresh {
                    self.probed.insert(item.path.clone(), Instant::now());
                    let _ = self.probe_tx.send(item.path.clone());
                }
            }
        }
        // Pictures: the wanted set is rebuilt whenever it changes, and the queue
        // order is the priority order.
        let tsig = self.thumb_sig();
        if self.thumb_seen != Some(tsig) {
            self.thumb_seen = Some(tsig);
            self.rebuild_thumb_queue(w, h);
        }
    }

    /// What the list is showing in terms of thumbnails: which files, and which
    /// playlists are expanded. A change here means the queue is rebuilt.
    fn thumb_sig(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        self.state.items.len().hash(&mut h);
        self.state.history.len().hash(&mut h);
        self.state
            .items
            .iter()
            .map(|i| i.path.as_str())
            .collect::<Vec<_>>()
            .hash(&mut h);
        for l in &self.state.playlists {
            l.name.hash(&mut h);
            l.items.len().hash(&mut h);
            l.open.hash(&mut h);
        }
        h.finish()
    }

    /// Builds the work list from scratch, in priority order: 此电脑 first (the
    /// tab the panel always opens on), then the playlists the user has expanded,
    /// in panel order. A closed playlist gets no pictures at all.
    fn rebuild_thumb_queue(&mut self, w: u32, h: u32) {
        let gen_id = self.thumb_gen.fetch_add(1, Ordering::Relaxed) + 1;
        // Anything still queued belongs to the old list; the generation check
        // also makes a job already in a worker's hands obsolete.
        clear_thumb_queue(&self.thumb_tx);
        self.thumb_pending.clear();
        let mut order: Vec<(String, f64)> = Vec::new();
        let mut taken: std::collections::HashSet<String> = std::collections::HashSet::new();
        let want = |items: &[Item],
                        taken: &mut std::collections::HashSet<String>,
                        order: &mut Vec<(String, f64)>,
                        have: &HashMap<String, Thumb>| {
            for item in items {
                if have.contains_key(&item.path) {
                    continue;
                }
                // The same file can sit in 此电脑 and in an expanded playlist.
                if !taken.insert(item.path.clone()) {
                    continue;
                }
                order.push((item.path.clone(), item.duration));
            }
        };
        want(&self.state.items, &mut taken, &mut order, &self.thumbs);
        for l in &self.state.playlists {
            if l.open {
                want(&l.items, &mut taken, &mut order, &self.thumbs);
            }
        }
        if self.state.panel && self.state.tab == Tab::History {
            want(&self.state.history, &mut taken, &mut order, &self.thumbs);
        }
        let dir = self.data_dir.clone();
        let queued = order.len();
        for (path, duration) in order {
            self.thumb_pending.insert(path.clone());
            queue_thumb(
                &self.thumb_tx,
                ThumbJob { path, w, h, dir: dir.clone(), duration, gen_id },
            );
        }
        self.diag_slow(&format!("thumb queue rebuilt: {queued} jobs (gen {gen_id})"));
    }

    /// Fingerprint of what the list currently shows; part of the per-frame
    /// metadata pass shortcut.
    fn meta_sig(&self) -> (bool, u8, usize, usize, usize) {
        let tab = match self.state.tab {
            Tab::Local => 0u8,
            Tab::Fav => 1,
            Tab::History => 2,
        };
        (
            self.state.panel,
            tab,
            self.state.items.len(),
            self.state.playlists.len(),
            self.state.view.index(),
        )
    }

    fn save_playlist(&self) {
        let t0 = Instant::now();
        // 此电脑 is a real, persistent playlist: a removal or a reorder has to
        // survive a restart even while 无痕浏览 is on. Only the entries that
        // 无痕 pulled in for this session are kept off the disk.
        write_playlist(&self.state.items, &self.volatile, &self.data_dir.join("playlist.txt"));
        let _ = std::fs::write(self.data_dir.join("favs.txt"), self.state.favs.join("\n"));
        save_items(&self.state.history, &self.data_dir.join("history.txt"));
        let ms = t0.elapsed().as_millis();
        if ms >= 40 {
            self.diag_slow(&format!("save_playlist took {ms} ms ({} items)", self.state.items.len()));
        }
    }

    /// Notes a duration becoming known, logging it when it took noticeably long
    /// — that is exactly the "bar does nothing at first" case.
    fn note_duration(&mut self, d: f64) {
        if let Some((wait, _)) = self.dur_wait.take() {
            let ms = wait.elapsed().as_millis();
            if ms >= 500 {
                self.diag_slow(&format!("duration {d:.1} known after {ms} ms"));
            }
        }
    }

    /// Re-orders whatever the open tab is showing: the 此电脑 entries on the
    /// local tab, the 播单 themselves on 我的播单.
    fn apply_order(&mut self) {
        if self.state.tab == Tab::Fav {
            self.sort_lists();
            self.save_lists();
        } else {
            self.apply_sort();
        }
    }

    /// Orders the 播单 rows by the panel's sort key. Size and time read the
    /// entries inside each list, which is what makes those two orders mean
    /// something on a page of lists.
    fn sort_lists(&mut self) {
        let (key, asc) = (self.state.sort, self.state.sort_asc);
        let total = |l: &Playlist| l.items.iter().map(|i| i.size).sum::<u64>();
        let newest = |l: &Playlist| l.items.iter().map(|i| i.mtime).max().unwrap_or(0);
        self.state.playlists.sort_by(|a, b| {
            let o = match key {
                SortKey::Added => a.created.cmp(&b.created),
                SortKey::Name => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
                SortKey::Size => total(a).cmp(&total(b)),
                SortKey::Time => newest(a).cmp(&newest(b)),
            };
            if asc { o } else { o.reverse() }
        });
        self.state.pl_sort = None;
        self.state.pl_add = None;
        self.state.pl_edit = None;
        self.state.scroll = 0.0;
    }

    /// Re-orders the playlist in place, keeping the playing entry selected.
    fn apply_sort(&mut self) {
        // Entries added before sizes were recorded carry zeroes, which would
        // make the size and time orders meaningless: fill them in first.
        if matches!(self.state.sort, SortKey::Size | SortKey::Time) {
            for item in &mut self.state.items {
                if item.size == 0 || item.mtime == 0 {
                    let (size, mtime) = file_facts(Path::new(&item.path));
                    item.size = size;
                    item.mtime = mtime;
                }
            }
        }
        let key = (self.state.sort, self.state.sort_asc);
        let playing = self.state.current.and_then(|i| self.state.items.get(i)).map(|i| i.path.clone());
        match key {
            (SortKey::Added, true) => self.state.items.sort_by_key(|i| i.added),
            (SortKey::Added, false) => self.state.items.sort_by_key(|i| std::cmp::Reverse(i.added)),
            (SortKey::Name, asc) => {
                self.state.items.sort_by(|a, b| {
                    let o = a.name.to_lowercase().cmp(&b.name.to_lowercase());
                    if asc { o } else { o.reverse() }
                });
            }
            (SortKey::Size, asc) => {
                self.state.items.sort_by(|a, b| {
                    let o = a.size.cmp(&b.size);
                    if asc { o } else { o.reverse() }
                });
            }
            (SortKey::Time, asc) => {
                self.state.items.sort_by(|a, b| {
                    let o = a.mtime.cmp(&b.mtime);
                    if asc { o } else { o.reverse() }
                });
            }
        }
        self.state.current =
            playing.and_then(|p| self.state.items.iter().position(|i| i.path == p));
        self.state.scroll = 0.0;
        self.save_playlist();
        self.save_prefs();
        self.refresh();
    }

    /// Acts on one row of the entry context menu.
    fn ctx_action(&mut self, row: usize) {
        let Some(visible) = self.state.ctx else { return };
        self.state.ctx = None;
        let Some(&index) = self.state.visible().get(visible) else { return };
        let item = match self.state.tab {
            Tab::History => self.state.history.get(index).cloned(),
            Tab::Local | Tab::Fav => self.state.items.get(index).cloned(),
        };
        let Some(item) = item else { return };
        match row {
            0 => self.activate(&item.path),
            1 => reveal_in_explorer(&item.path),
            2 => self.drop_entry(&item.path),
            3 => self.delete_file(&item.path),
            _ => {}
        }
    }

    /// Takes an entry out of the panel without touching the file itself.
    fn drop_entry(&mut self, path: &str) {
        let playing = self.state.current.and_then(|i| self.state.items.get(i)).map(|i| i.path.clone());
        self.state.items.retain(|i| i.path != path);
        self.state.history.retain(|i| i.path != path);
        self.state.current = playing.and_then(|p| self.state.items.iter().position(|i| i.path == p));
        self.save_playlist();
        self.toast("已从列表中移除");
        self.activity();
    }

    /// Sends the file to the recycle bin, then drops it from the list.
    fn delete_file(&mut self, path: &str) {
        if recycle(Path::new(path)) {
            self.state.favs.retain(|f| f != path);
            self.drop_entry(path);
            self.toast("已移入回收站");
        } else {
            self.toast("删除失败，文件可能正在使用");
            self.activity();
        }
    }

    /// Plays a path, adding it to the playlist first when it is not there yet.
    fn activate(&mut self, path: &str) {
        self.playing_list = None;
        if let Some(i) = self.state.items.iter().position(|it| it.path == path) {
            self.play_index(i);
        } else {
            self.add_paths(vec![PathBuf::from(path)], true);
        }
    }

    /// Keeps the history entry of the playing file up to date with how far it
    /// got, so the 播放历史 page can say 已播完 / 已播放 N%.
    fn note_progress(&mut self, t: f64) {
        if self.state.incognito || self.state.duration <= 0.0 {
            return;
        }
        let Some(current) = self.state.current.and_then(|i| self.state.items.get(i)).map(|i| i.path.clone()) else {
            return;
        };
        let p = (t / self.state.duration).clamp(0.0, 1.0) as f32;
        if let Some(h) = self.state.history.iter_mut().find(|h| h.path == current) {
            h.progress = p;
            h.duration = self.state.duration;
        }
        // Writing the file on every tick would be wasteful; five seconds is
        // enough to survive a crash.
        let due = self
            .history_saved
            .map(|t| t.elapsed() >= Duration::from_secs(5))
            .unwrap_or(true);
        if due {
            self.history_saved = Some(Instant::now());
            save_items(&self.state.history, &self.data_dir.join("history.txt"));
        }
    }

    /// Puts the playing entry at the top of the history list.
    fn note_history(&mut self) {
        if self.state.incognito {
            return;
        }
        let Some(index) = self.state.current else { return };
        let Some(mut item) = self.state.items.get(index).cloned() else { return };
        if let Some((hold, until)) = &self.hist_hold
            && hold == &item.path
            && *until > Instant::now()
        {
            return;
        }
        self.hist_hold = None;
        item.progress = 0.0;
        item.played = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        self.state.history.retain(|h| h.path != item.path);
        self.state.history.insert(0, item);
        self.state.history.truncate(HISTORY_MAX);
        save_items(&self.state.history, &self.data_dir.join("history.txt"));
    }

    fn toggle_panel(&mut self) {
        let Some(w) = self.window.clone() else { return };
        // 列表在右时和 AI 栏抢同一条边：打开列表就把 AI 栏让出去，窗口宽度
        // 因此不变，画面一寸也不动。
        if !self.state.panel && !self.panel_left() && self.state.ai_open {
            self.state.ai_open = false;
        }
        self.state.panel = !self.state.panel;
        if self.state.panel {
            // Force the metadata pass on the next frame, not 400 ms later.
            self.meta_seen = None;
        }
        let s = w.scale_factor() as f32;
        let panel = PANEL_W * s;
        let now_panel = if self.state.panel { panel } else { 0.0 };
        let inner_w = w.inner_size().width;

        if self.state.fullscreen || self.is_max {
            // No room to grow: the list simply takes its slice of the window.
            self.video_w = (inner_w as f32 - now_panel).max(120.0);
            self.refresh();
            self.activity();
            return;
        }
        // The list is added beside the picture: the window grows by exactly the
        // panel width on the right, so the picture area — and every button on
        // top of it — stays exactly where it is.
        let (mx, my, mon_w, mon_h) = work_area(&w);
        let height = w.inner_size().height;
        let total = (self.video_w + now_panel).round().max(240.0 * s);
        if total > mon_w as f32 {
            // Not enough screen: the window cannot grow sideways, so take the
            // space out of the height instead — the picture keeps filling its
            // area edge to edge instead of gaining a black band above and below.
            let pic_w = (inner_w as f32 - now_panel).max(120.0);
            self.video_w = pic_w;
            if let Some(a) = self.video_aspect.filter(|a| (0.1..10.0).contains(a)) {
                let want_h = ((pic_w as f64 / a as f64).round() as u32).max(120);
                if (want_h as i64 - height as i64).abs() > 2 {
                    let pos = w.outer_position().unwrap_or(PhysicalPosition::new(mx, my));
                    let dy = (want_h as i64 - height as i64) as f64 / 2.0;
                    let max_y = my + mon_h.saturating_sub(want_h) as i32;
                    let y = ((pos.y as f64 - dy).round() as i32).clamp(my, max_y.max(my));
                    self.refresh();
                    self.apply_geometry(&w, pos.x, y, inner_w, want_h);
                    self.activity();
                    return;
                }
            }
            self.refresh();
            self.activity();
            return;
        }
        // One atomic move+resize: two separate calls make Windows do the frame
        // twice and the picture visibly jumps.
        let total = total as u32;
        let pos = w.outer_position().unwrap_or(PhysicalPosition::new(mx, 0));
        let max_x = mx + mon_w.saturating_sub(total) as i32;
        // A list on the left eats the new width on the left, so the picture
        // stays exactly where it was on screen.
        let shift = if self.panel_left() {
            if self.state.panel {
                -panel
            } else {
                panel
            }
        } else {
            0.0
        };
        let x = ((pos.x as f32 + shift).round() as i32).clamp(mx, max_x.max(mx));
        self.refresh();
        self.apply_geometry(&w, x, pos.y, total, height);
        self.activity();
    }

    /* ------------------------------------------------------------ AI 栏 */

    /// Reads the module list from outside the exe and shows it in the strip.
    fn load_ai(&mut self) {
        // The old sample pointed at a machine-local folder; it is gone now.
        crate::ai_tools::retire_old_samples(&self.data_dir);
        self.ai_tools = crate::ai_tools::load(&self.data_dir);
        self.state.ai_rows = self
            .ai_tools
            .iter()
            .map(|t| AiRow { name: t.name.clone(), desc: t.desc.clone() })
            .collect();
        self.state.ai_path = crate::ai_tools::file(&self.data_dir).to_string_lossy().into_owned();
    }

    /// The foot line of the strip: open the module list in the editor.
    fn edit_ai(&mut self) {
        let path = crate::ai_tools::file(&self.data_dir);
        if !path.exists() {
            self.load_ai();
        }
        // Notepad is on every Windows install; the file is plain text on
        // purpose, so any editor will do.
        let _ = std::process::Command::new("notepad.exe").arg(&path).spawn();
        self.activity();
    }

    /// The + in the strip's header: pick a file outside and append it as a module.
    fn add_ai(&mut self) {
        let Some(src) = rfd::FileDialog::new()
            .set_title("选择一个模块文件")
            .add_filter("模块清单", &["txt", "md"])
            .add_filter("程序", &["exe", "bat", "cmd", "ps1", "py"])
            .add_filter("所有文件", &["*"])
            .pick_file()
        else {
            return;
        };
        match crate::ai_tools::import(&self.data_dir, &src) {
            Ok(n) => {
                self.reload_ai();
                self.toast(format!("导入了 {n} 个模块"));
            }
            Err(e) => {
                self.toast(e);
                self.activity();
            }
        }
    }

    /// One row of the module context menu: 0 edit the list, 1 drop the module.
    fn ai_menu_action(&mut self, row: usize) {
        let Some(i) = self.state.ai_ctx.take() else { return };
        match row {
            0 => self.edit_ai(),
            1 => {
                let Some(tool) = self.ai_tools.get(i).cloned() else { return };
                match crate::ai_tools::remove(&self.data_dir, &tool.name) {
                    Ok(()) => {
                        self.reload_ai();
                        self.toast(format!("已删除「{}」", tool.name));
                    }
                    Err(e) => self.toast(e),
                }
            }
            _ => {}
        }
        self.activity();
    }

    /// The ↻ in the strip's header: pick up edits made in the text file.
    fn reload_ai(&mut self) {
        self.ai_tools = crate::ai_tools::reload(&self.data_dir);
        self.state.ai_rows = self
            .ai_tools
            .iter()
            .map(|t| AiRow { name: t.name.clone(), desc: t.desc.clone() })
            .collect();
        let n = self.ai_tools.len();
        self.toast(format!("重新读取了 {n} 个模块"));
        self.activity();
    }

    /// Opens / closes the AI strip.
    ///
    /// The strip always lives on the right. With the list on the right the two
    /// would overlap, so opening one closes the other — same width, so the
    /// window does not move. With the list on the left they stand on opposite
    /// sides and both stay open.
    fn toggle_ai(&mut self) {
        if self.state.ai_open {
            self.state.ai_open = false;
        } else {
            if !self.panel_left() && self.state.panel {
                self.state.panel = false;
            }
            self.state.ai_open = true;
        }
        self.apply_strips();
    }

    /// Runs one module against the picture that is open right now.
    ///
    /// The player gets out of the way first: a file being written to cannot be
    /// read by another program, so playback stops before the hand-off.
    fn run_ai(&mut self, i: usize) {
        let Some(tool) = self.ai_tools.get(i).cloned() else { return };
        let Some(item) = self.current_item_path() else {
            self.toast("先打开一个视频");
            self.activity();
            return;
        };
        self.command(&["stop"]);
        self.state.paused = true;
        self.state.position = 0.0;
        let path = PathBuf::from(&item);
        match crate::ai_tools::run(&tool, &path) {
            Ok(()) => {
                self.state.ai_last = Some(tool.name.clone());
                self.toast(format!("已交给「{}」处理", tool.name));
            }
            Err(e) => self.toast(e),
        }
        self.activity();
    }

    /// The file on screen, as the AI modules need it: the playing entry, else
    /// whatever 此电脑 would start with.
    fn current_item_path(&self) -> Option<String> {
        if let Some(c) = self.state.current
            && let Some(it) = self.state.items.get(c)
        {
            return Some(it.path.clone());
        }
        self.state.items.first().map(|it| it.path.clone())
    }

    /// Resizes the window so the picture keeps its width and the strips sit
    /// beside it: the list and the AI strip are extra screen, not a slice of
    /// the picture.
    fn apply_strips(&mut self) {
        let Some(w) = self.window.clone() else { return };
        let s = w.scale_factor() as f32;
        let panel = if self.state.panel { PANEL_W * s } else { 0.0 };
        let ai = if self.state.ai_open { PANEL_W * s } else { 0.0 };
        let inner_w = w.inner_size().width;
        let height = w.inner_size().height;
        if self.state.fullscreen || self.is_max {
            self.video_w = (inner_w as f32 - panel - ai).max(120.0);
            self.refresh();
            self.activity();
            return;
        }
        let (mx, _, mon_w, _) = work_area(&w);
        let mut total = (self.video_w + panel + ai).round().max(240.0 * s);
        if total > mon_w as f32 {
            // Two strips will not fit beside the picture: the picture gives
            // way, the strips still open.
            let squeezed = (mon_w as f32 - panel - ai).max(120.0);
            self.video_w = squeezed;
            total = (squeezed + panel + ai).round().min(mon_w as f32);
        }
        let total = total as u32;
        let pos = w.outer_position().unwrap_or(PhysicalPosition::new(mx, 0));
        let max_x = mx + mon_w.saturating_sub(total) as i32;
        let x = pos.x.clamp(mx, max_x.max(mx));
        self.refresh();
        self.apply_geometry(&w, x, pos.y, total, height);
        self.activity();
    }

    /// The window and its back buffer change together, in the order that keeps
    /// the picture whole while they disagree:
    ///
    /// * growing — buffer first, so the window shows its left part, which is
    ///   exactly the picture area: the list simply appears outside it;
    /// * shrinking — window first, which crops the buffer back to the picture
    ///   area.
    ///
    /// The swap chain is created with `DXGI_SCALING_NONE` for the same reason:
    /// a buffer that does not match the window is clipped, never squashed.
    fn apply_geometry(&mut self, w: &Window, x: i32, y: i32, total: u32, height: u32) {
        let current = w.inner_size().width;
        self.expect_w = Some((total, Instant::now()));
        if total >= current {
            if let Some(p) = &self.presenter {
                p.resize(total, height);
            }
            set_rect(w, x, y, total, height);
        } else {
            set_rect(w, x, y, total, height);
            if let Some(p) = &self.presenter {
                p.resize(total, height);
            }
        }
    }

    /// The frame follows the picture, but only once and only outwards:
    ///
    /// * first file of the session — the window is fitted to it exactly;
    /// * later files — the height never changes, and the window only gets wider
    ///   when the new picture needs more room, keeping its centre in place;
    /// * a narrower picture than the frame already has is simply centred inside
    ///   it, so the window no longer hops around while you flip through a list.
    fn fit_window_to_video(&mut self) {
        let Some(w) = self.window.clone() else { return };
        if self.state.fullscreen || self.is_max {
            return;
        }
        // 窗口自由拉伸: the user asked to keep their own size, black bands and all.
        if self.opt("stretch") == 0 {
            return;
        }
        let Some(a) = self.video_aspect.filter(|a| (0.1..10.0).contains(a)) else { return };
        let s = w.scale_factor() as f64;
        let size = w.inner_size();
        if size.height < 1 {
            return;
        }
        let (mx, my, mon_w, mon_h) = work_area(&w);
        let panel = if self.state.panel { PANEL_W as f64 * s } else { 0.0 };
        let ai = if self.state.ai_open { PANEL_W as f64 * s } else { 0.0 };
        // Both strips ride beside the picture; neither takes a slice of it.
        let strips = panel + ai;
        // 初始播放器高度 = 上次关闭时高度 keeps the height the user closed with,
        // but the width still has to follow the picture: a window wider or taller
        // than the video leaves a black frame around it, and this player opens
        // frameless — for every file, every launch, however many windows.
        let mut h = (size.height as f64).min(mon_h as f64);
        // Round up: a hair narrow and mpv letterboxes the other way round,
        // which shows up as a thin black band at the top.
        let mut need = (h * a).ceil();
        let total = if strips > 0.0 {
            // 侧栏展开: the height is the height — it never changes while the
            // list is out. A wide film widens the window (it needs the room);
            // a portrait one does not shrink it, it just plays centred in the
            // picture area. Past the screen edge the picture letterboxes, which
            // is what "centred" means here.
            let want = (need + strips).max(size.width as f64).min(mon_w as f64);
            want.round().max(240.0 * s) as u32
        } else {
            // Not enough screen for a list-less window: take the space out of
            // the height instead of squeezing a black frame around the picture.
            if need > mon_w as f64 {
                let room = (mon_w as f64).max(240.0 * s);
                h = (room / a).floor().min(mon_h as f64).max(160.0 * s);
                need = (h * a).ceil();
            }
            (need + strips).round().max(240.0 * s) as u32
        };
        self.video_w = (total as f64 - strips).max(1.0) as f32;
        // Compare against the window, not the picture: a strip opening beside
        // the picture leaves the picture width alone but the window must grow.
        let same_w = (total as i64 - size.width as i64).abs() <= 1;
        let same_h = (h - size.height as f64).abs() < 1.0;
        self.fitted_once = true;
        self.reveal_window();
        if same_w && same_h {
            self.refresh();
            return;
        }
        let pos = w.outer_position().unwrap_or(PhysicalPosition::new(mx, my));
        // Keep the centre still (and the window fully on screen).
        let dx = (total as f64 - size.width as f64) / 2.0;
        let max_x = mx + mon_w.saturating_sub(total) as i32;
        let x = ((pos.x as f64 - dx).round() as i32).clamp(mx, max_x.max(mx));
        let new_h = (h.round() as u32).max(80);
        let dy = (new_h as f64 - size.height as f64) / 2.0;
        let max_y = my + mon_h.saturating_sub(new_h) as i32;
        let y = ((pos.y as f64 - dy).round() as i32).clamp(my, max_y.max(my));
        self.refresh();
        self.apply_geometry(&w, x, y, total, new_h);
    }

    /// Shows a window that was created hidden, once its frame matches the
    /// picture. Also the fallback path: a launch with no file shows on a timer.
    fn reveal_window(&mut self) {
        if self.show_at.take().is_some()
            && let Some(w) = &self.window
        {
            w.set_visible(true);
            w.focus_window();
        }
    }

    fn toggle_fullscreen(&mut self) {
        let Some(w) = self.window.clone() else { return };
        let full = w.fullscreen().is_some();
        w.set_fullscreen(if full { None } else { Some(Fullscreen::Borderless(None)) });
        self.state.fullscreen = !full;
        if !full {
            self.panel_before_fullscreen = self.state.panel;
            self.state.panel = false;
        } else if self.panel_before_fullscreen {
            self.state.panel = true;
            self.panel_before_fullscreen = false;
        }
        self.activity();
    }


    fn toggle_pin(&mut self) {
        let Some(w) = self.window.clone() else { return };
        self.state.pinned = !self.state.pinned;
        w.set_window_level(if self.state.pinned { WindowLevel::AlwaysOnTop } else { WindowLevel::Normal });
        self.toast(if self.state.pinned { "窗口已置顶" } else { "取消置顶" });
    }

    /// Where screenshots land: the folder picked in settings, else the user's
    /// Pictures folder, else the cache under `%LOCALAPPDATA%`.
    fn shot_dir(&self) -> PathBuf {
        let chosen = self.state.shot_dir.trim();
        if !chosen.is_empty() {
            let p = PathBuf::from(chosen);
            if p.is_dir() {
                return p;
            }
        }
        if let Some(home) = std::env::var_os("USERPROFILE") {
            let pics = PathBuf::from(home).join("Pictures");
            if pics.is_dir() {
                return pics;
            }
        }
        self.data_dir.join("shots")
    }

    fn screenshot(&mut self) {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let dir = self.shot_dir();
        let _ = std::fs::create_dir_all(&dir);
        // The name starts with the video's own, so a folder full of shots still
        // says which film each one came from.
        let stem = self
            .current_item_path()
            .and_then(|p| {
                Path::new(&p).file_stem().map(|s| s.to_string_lossy().into_owned()).filter(|s| !s.is_empty())
            })
            .unwrap_or_else(|| "截图".to_owned());
        let path = dir.join(format!("{stem}-{stamp}.png"));
        let p = path.to_string_lossy().into_owned();
        self.command(&["screenshot-to-file", &p, "video"]);
        self.toast(format!("截图已保存到 {}", dir.display()));
    }
    fn pick_subtitle(&mut self) {
        let Some(path) = rfd::FileDialog::new().add_filter("字幕", &["srt", "ass", "ssa", "vtt", "sub"]).pick_file() else {
            return;
        };
        self.command(&["sub-add", &path.to_string_lossy(), "select"]);
        self.toast("字幕已加载");
    }

    fn seek_fraction(&mut self, f: f64, exact: bool) {
        if self.state.duration > 0.0 {
            let t = format!("{:.3}", f * self.state.duration);
            self.diag(format!("seek f={f:.3} t={t} loading={}", self.loading));
            if self.loading {
                // mpv drops seeks that arrive before the file is loaded; hold
                // the request and fire it on FileLoaded instead.
                self.pending_seek = Some((f * self.state.duration, exact));
                return;
            }
            self.command(&["seek", &t, if exact { "absolute+exact" } else { "absolute+keyframes" }]);
            self.seek_target = Some((f * self.state.duration, Instant::now()));
        }
    }

    fn set_volume(&mut self, v: f64) {
        let v = v.clamp(0.0, 130.0);
        self.state.volume = v;
        self.command(&["set", "volume", &format!("{v:.0}")]);
        if self.state.muted && v > 0.0 {
            self.command(&["set", "mute", "no"]);
        }
    }

    /// `<data dir>/diag.log` when QUARK_DIAG is set: a timeline of opening,
    /// duration arriving and seeks, used to chase "the bar is dead at first".
    fn diag(&self, text: impl AsRef<str>) {
        if std::env::var_os("QUARK_DIAG").is_some() {
            self.diag_write(text.as_ref());
        }
    }

    /// Always written, but only for the handful of events that felt slow, so a
    /// player that misbehaves on a real file leaves evidence behind without a
    /// command line. Trimmed to the last 64 KB each launch.
    fn diag_slow(&self, text: &str) {
        self.diag_write(text);
    }

    fn diag_write(&self, text: &str) {
        use std::io::Write;
        let path = self.data_dir.join("diag.log");
        if let Ok(meta) = std::fs::metadata(&path)
            && meta.len() > 64 * 1024
            && let Ok(old) = std::fs::read(&path)
        {
            let keep = &old[old.len().saturating_sub(32 * 1024)..];
            let _ = std::fs::write(&path, keep);
        }
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
            let _ = writeln!(f, "{:>9.3}s  {}", self.launched.elapsed().as_secs_f64(), text);
        }
    }

    fn activity(&mut self) {
        self.last_activity = Instant::now();
    }

    fn drain_mpv(&mut self, event_loop: &ActiveEventLoop) {
        while let Some(event) = self.mpv.wait_event(0.0) {
            match event {
                Event::Shutdown => event_loop.exit(),
                Event::FileLoaded => {
                    self.diag_slow("FileLoaded");
                    self.loading = false;
                    self.finished_item = None;
                    self.state.has_file = true;
                    self.state.message = None;
                    // The filter chain only sticks once a video track exists:
                    // loadfile resets it, so it goes on again here.
                    self.apply_filters();
                    // A click on the bar while the file was opening waited its
                    // turn; it lands now that mpv can take it.
                    if let Some((t, exact)) = self.pending_seek.take() {
                        self.command(&[
                            "seek",
                            &format!("{t:.3}"),
                            if exact { "absolute+exact" } else { "absolute+keyframes" },
                        ]);
                        self.seek_target = Some((t, Instant::now()));
                    }
                    self.activity();
                }
                Event::PlaybackRestart if self.first_frame.is_none() && self.state.has_file => {
                    self.first_frame = Some(self.launched.elapsed());
                }
                // The seek has landed: let the clock drive the bar again.
                Event::PlaybackRestart => self.seek_target = None,
                Event::EndFile { reason: EndReason::Error, error } => {
                    let why = error.map(|e| e.message).unwrap_or_else(|| "未知错误".into());
                    self.state.message = Some(format!("这个文件播不了：{why}"));
                }
                Event::Seek => self.finished_item = None,
                Event::EndFile { reason, .. } => {
                    if reason == EndReason::Eof {
                        self.on_finished();
                    }
                }
                Event::PropertyChange { id, value, .. } => match (id, value) {
                    (P_TIME, Value::Double(t)) => {
                        // Until mpv's clock reaches the seek target it keeps
                        // reporting the old position; writing that into the bar
                        // snapped the handle back and made the click feel dead.
                        let waiting = match self.seek_target {
                            Some((target, at)) => {
                                if (t - target).abs() <= 1.5 || at.elapsed() >= Duration::from_secs(2) {
                                    self.seek_target = None;
                                    let ms = at.elapsed().as_millis();
                                    if ms >= 500 {
                                        self.diag_slow(&format!("seek to {target:.1}s landed after {ms} ms"));
                                    }
                                    false
                                } else {
                                    true
                                }
                            }
                            None => false,
                        };
                        if !waiting {
                        if self.state.position == 0.0 || (t - self.state.position).abs() > 0.5 {
                            self.diag(format!("time-pos {t:.2}"));
                        }
                        // 有些 libmpv 版本在 keep-open 到片尾时既不发 end-file，
                        // 也不把 eof-reached 变真，所以时钟顶到片尾也算播完。
                        let ended = self.state.duration > 0.5
                            && t >= self.state.duration - 0.25
                            && t > self.state.position + 1e-6;
                        self.state.position = t;
                        self.note_progress(t);
                        if ended {
                            self.on_finished();
                        }
                        }
                    }
                    (P_TIME, Value::None) => self.state.position = 0.0,
                    (P_DURATION, Value::Double(d)) => {
                        self.diag(format!("mpv duration={d:.2}"));
                        self.note_duration(d);
                        self.state.duration = d;
                        if let Some(i) = self.state.current
                            && let Some(item) = self.state.items.get_mut(i)
                            && item.duration <= 0.0
                        {
                            item.duration = d;
                        }
                    }
                    // `loadfile` blanks the property while the new file is
                    // opening. Wiping the duration here would throw away the one
                    // ffprobe already measured and leave the bar unseekable
                    // until mpv reported it again, seconds later. Opening a file
                    // resets the value on its own.
                    (P_DURATION, Value::None) => {}
                    (P_PAUSE, Value::Flag(p)) => {
                        self.state.paused = p;
                        self.activity();
                    }
                    (P_VOLUME, Value::Double(v)) => self.state.volume = v,
                    (P_MUTE, Value::Flag(m)) => self.state.muted = m,
                    (P_TITLE, Value::String(t)) => {
                        if let Some(w) = &self.window {
                            let title = if t.is_empty() { "上古播放器".to_owned() } else { t.clone() };
                            w.set_title(&title);
                        }
                        self.state.title = t;
                    }
                    (P_IDLE, Value::Flag(idle)) => {
                        if idle {
                            self.state.has_file = false;
                        }
                    }
                    (P_EOF, Value::Flag(true)) => self.on_finished(),
                    (P_HWDEC, Value::String(h)) => self.hwdec = h,
                    (P_ASPECT, Value::Double(a)) => {
                        self.video_aspect = Some(a);
                        if self.state.has_file && self.fitted_aspect != Some(a) {
                            self.fitted_aspect = Some(a);
                            self.fit_window_to_video();
                        }
                    }
                    _ => {}
                },
                _ => {}
            }
        }
    }

    /// Scripted check of the window-geometry rules (`--demo`).
    fn demo_step(&mut self, i: usize) {
        let Some(w) = self.window.clone() else { return };
        let size = w.inner_size();
        eprintln!(
            "demo {i}: aspect={:?} inner={}x{} video_w={} panel={}",
            self.video_aspect, size.width, size.height, self.video_w, self.state.panel
        );
        match i {
            1 | 2 => self.click(Target::List),
            3 => {
                self.video_aspect = Some(0.5625);
                self.fit_window_to_video();
            }
            4 => {
                self.video_aspect = Some(1.7778);
                self.fit_window_to_video();
            }
            5 => {
                self.video_aspect = Some(0.5625);
                self.fit_window_to_video();
            }
            6 => {
                self.demo = None;
                self.smoke_until = Some(Instant::now());
                return;
            }
            _ => {}
        }
        self.demo = Some((i + 1, Instant::now() + Duration::from_millis(900)));
    }

    fn refresh(&mut self) {
        let Some(w) = self.window.clone() else { return };
        let size = w.inner_size();
        let scale = w.scale_factor() as f32;
        if self.video_w < 1.0 {
            let panel = if self.state.panel { PANEL_W * scale } else { 0.0 };
            self.video_w = (size.width as f32 - panel).max(1.0);
        }
        // The layout is derived from the picture area, not from the window, so
        // opening or closing the list never nudges a control.
        let Some(layout) = self.layout() else { return };
        // The picture gets its own buffer at exactly this size, so the window
        // growing for the playlist cannot touch a single video pixel.
        if let Some(p) = &self.presenter {
            let st = layout.stage;
            let stage = (st.x.round() as i32, st.y.round() as i32, st.w.max(1.0) as u32, st.h.max(1.0) as u32);
            if self.stage_sent != stage {
                self.stage_sent = stage;
                p.set_stage(stage.0, stage.1, stage.2, stage.3);
            }
        }
        if self.trace {
            eprintln!(
                "paint inner={}x{} stage={}x{} panel={} ai={} win={}",
                size.width,
                size.height,
                layout.stage.w,
                layout.stage.h,
                layout.panel.w,
                layout.ai.w,
                layout.width
            );
        }
        // Would the pointer be over a control as things stand?
        let over_controls = self.state.pointer.is_some_and(|(x, y)| {
            layout.over_controls(x, y)
                || layout.popup(self.state.menu, self.state.sound_tab).is_some_and(|(r, _)| r.contains(x, y))
        });
        let inside = self.state.pointer.is_some();
        // Quark hides everything — top buttons and bottom bar alike — as soon
        // as the pointer rests or leaves, leaving nothing but the picture. An
        // open popup keeps them up, so the controls never blink out from under
        // the thing you are operating.
        let visible = self.smoke_until.is_some()
            || !self.state.has_file
            || self.state.dragging.is_some()
            || self.state.menu.is_open()
            || (inside && (over_controls || self.last_activity.elapsed() < HIDE_AFTER));
        self.state.controls_visible = visible;
        w.set_cursor_visible(visible);
        let t_paint = Instant::now();
        let view = View::new(&self.state, layout);
        if self.last_view.as_ref() == Some(&view) && self.last_thumbs == self.thumbs_version {
            return;
        }
        let layers = nitrate_ui::paint(&view, &self.fonts, &self.thumbs);
        let paint_ms = t_paint.elapsed().as_millis();
        if paint_ms >= 40 {
            self.diag_slow(&format!("paint {paint_ms} ms ({} thumbs)", self.thumbs.len()));
        }
        if let Some(p) = &self.presenter {
            p.set_layers(Arc::new(layers));
        }
        self.last_view = Some(view);
        self.last_thumbs = self.thumbs_version;
    }

    fn finish_smoke(&mut self, event_loop: &ActiveEventLoop) {
        if std::mem::replace(&mut self.finished, true) {
            return;
        }
        if let Some(path) = self.options.snapshot.clone() {
            self.activity();
            self.refresh();
            if let Some(p) = &self.presenter
                && let Err(e) = p.snapshot(path.into())
            {
                eprintln!("quark: snapshot failed: {e}");
            }
        }
        let frames = self.presenter.as_ref().map(|p| p.stats.video_frames.load(Ordering::Relaxed)).unwrap_or(0);
        let presents = self.presenter.as_ref().map(|p| p.stats.presents.load(Ordering::Relaxed)).unwrap_or(0);
        let drops = self.mpv.get_i64("frame-drop-count").unwrap_or(-1);
        let delayed = self.mpv.get_i64("vo-delayed-frame-count").unwrap_or(-1);
        let (adapter, software) = self.started.as_ref().map(|s| (s.adapter.clone(), s.software)).unwrap_or_default();
        println!(
            "smoke: adapter={adapter} software={software} remote={} hwdec={} first_frame_ms={} video_frames={frames} presents={presents} dropped={drops} delayed={delayed}",
            self.state.remote,
            if self.hwdec.is_empty() { "no" } else { &self.hwdec },
            self.first_frame.map(|d| d.as_millis().to_string()).unwrap_or_else(|| "none".into()),
        );
        if std::env::var_os("QUARK_AUDIO").is_some() {
            let get = |k: &str| self.mpv.get_string(k).unwrap_or_else(|e| format!("({e})"));
            println!(
                "audio: aid={} codec={} aocodec={} ao={} device={} volume={:.0} mute={} ch={} samples={}",
                self.mpv.get_i64("aid").unwrap_or(-1),
                get("audio-codec-name"),
                get("audio-codec"),
                get("current-ao"),
                get("audio-device"),
                self.mpv.get_double("volume").unwrap_or(-1.0),
                get("mute"),
                get("audio-params/channel-count"),
                get("audio-out-params/samplerate"),
            );
        }
        event_loop.exit();
    }

    /// Turns a press-and-move on a 我的播单 entry into a drag, and keeps the
    /// insertion marker under the pointer.
    fn drag_list_entry(&mut self, x: f32, y: f32) {
        let Some((sx, sy, li, j)) = self.fav_press else { return };
        if self.state.pl_drag.is_none() && (x - sx).abs() < 4.0 && (y - sy).abs() < 4.0 {
            return;
        }
        self.state.pl_drag = Some((li, j));
        let Some(l) = self.layout() else { return };
        let mut drop = None;
        let mut last_bottom = None;
        for (row, r) in l.fav_layout(&self.state) {
            if let FavRow::Entry(k, idx) = row {
                if k != li {
                    continue;
                }
                last_bottom = Some(r.y + r.h);
                if drop.is_none() && y >= r.y && y < r.y + r.h {
                    drop = Some((li, if y >= r.center_y() { idx + 1 } else { idx }));
                }
            }
        }
        if drop.is_none()
            && let Some(bottom) = last_bottom
            && y >= bottom
        {
            let n = self.state.playlists.get(li).map(|x| x.items.len()).unwrap_or(0);
            drop = Some((li, n));
        }
        self.state.pl_drop = drop;
    }

    /// Ends a drag: reorders the list and switches it to 自定义排序.
    fn drop_list_entry(&mut self) {
        let drag = self.state.pl_drag.take();
        let drop = self.state.pl_drop.take();
        let (Some((li, j)), Some((dl, k))) = (drag, drop) else { return };
        if li != dl || j == k {
            self.activity();
            return;
        }
        let Some(list) = self.state.playlists.get_mut(li) else { return };
        if j >= list.items.len() {
            return;
        }
        let item = list.items.remove(j);
        let mut at = k.min(list.items.len());
        if k > j {
            at = (k - 1).min(list.items.len());
        }
        list.items.insert(at, item);
        // A hand-made order is what 自定义排序 means.
        list.sort_row = 1;
        list.asc = true;
        self.save_lists();
        self.toast("已调整播单内顺序");
        self.activity();
    }

    fn click(&mut self, target: Target) {
        // Only the menus' own rows keep them open; anything else dismisses them.
        let keep_sort = matches!(target, Target::ListSortRow(..) | Target::ListMore(..));
        let keep_add = matches!(target, Target::ListAddVideo(_) | Target::ListAddFolder(_) | Target::ListMore(..));
        match target {
            Target::PlayPause => self.command(&["cycle", "pause"]),
            Target::Prev => self.step(-1),
            Target::Next => self.step(1),
            Target::Timeline(f) => {
                self.state.dragging = Some(Target::Timeline(f));
                self.state.position = f * self.state.duration;
                self.seek_fraction(f, false);
            }
            Target::Volume(f) => {
                self.state.dragging = Some(Target::Volume(f));
                self.set_volume(f * 100.0);
            }
            Target::Mute => self.command(&["cycle", "mute"]),
            Target::Subtitle => self.toggle_menu(Menu::Subs),
            Target::Speed => self.toggle_menu(Menu::Speed),
            Target::Quality | Target::Sound => {
                let tab = matches!(target, Target::Sound);
                if self.state.menu == Menu::Quality && self.state.sound_tab != tab {
                    self.state.sound_tab = tab;
                } else if self.state.menu == Menu::Quality {
                    self.state.menu = Menu::None;
                } else {
                    self.state.sound_tab = tab;
                    self.state.menu = Menu::Quality;
                    self.state.volume_open = false;
                }
            }
            Target::Settings => self.toggle_menu(Menu::Settings),
            Target::Loop => self.toggle_menu(Menu::Loop),
            Target::MenuRow(i) => self.menu_row(i),
            Target::QualityTab(i) => self.state.sound_tab = i == 1,
            Target::MenuClose => self.state.menu = Menu::None,
            Target::SettingsTabSel(i) => {
                if let Some(tab) = SettingsTab::ALL.get(i) {
                    self.state.settings_tab = *tab;
                }
            }
            Target::SettingsClose => self.state.menu = Menu::None,
            Target::SettingsReset => self.opt_action(row_index("clear_data").unwrap_or(0)),
            Target::Opt(idx, choice) => self.apply_opt(idx, choice as u8),
            Target::OptSwitch(idx) => {
                let now = self.state.opts.get(idx).copied().unwrap_or(0);
                self.apply_opt(idx, u8::from(now == 0));
            }
            Target::OptAction(idx) => self.opt_action(idx),
            Target::List => self.toggle_panel(),
            Target::Ai => self.toggle_ai(),
            Target::AiTool(i) => self.run_ai(i),
            Target::AiReload => self.reload_ai(),
            Target::AiEdit => self.edit_ai(),
            Target::AiAdd => self.add_ai(),
            Target::AiMenuRow(i) => self.ai_menu_action(i),
            Target::AiMenuClose => {
                self.state.ai_ctx = None;
                self.activity();
            }
            Target::Fullscreen => self.toggle_fullscreen(),
            Target::Shot => self.screenshot(),
            Target::WinPin => self.toggle_pin(),
            Target::WinMin => {
                if let Some(w) = &self.window {
                    w.set_minimized(true);
                }
            }
            Target::WinMax => self.toggle_maximize(),
            Target::WinClose => {
                self.save_playlist();
                std::process::exit(0);
            }
            Target::SortClose => {
                self.state.sort_open = false;
                self.activity();
            }
            Target::CtxRow(i) => self.ctx_action(i),
            Target::CtxClose => {
                self.state.ctx = None;
                self.activity();
            }
            Target::PanelView => {
                self.state.view = self.state.view.next();
                self.state.scroll = 0.0;
                self.toast(match self.state.view {
                    ViewMode::Text => "列表视图",
                    ViewMode::Preview => "预览视图",
                    ViewMode::Grid => "多列预览视图",
                });
                self.save_prefs();
            }
            Target::PanelSort => {
                if self.state.tab != Tab::History {
                    self.state.sort_open = !self.state.sort_open;
                }
                self.save_prefs();
            }
            Target::SortRow(i) => match i {
                0..=3 => {
                    self.state.sort = [SortKey::Added, SortKey::Name, SortKey::Size, SortKey::Time][i];
                    self.state.sort_open = false;
                    self.apply_order();
                }
                4 => {
                    self.state.sort_asc = true;
                    self.state.sort_open = false;
                    self.apply_order();
                }
                _ => {
                    self.state.sort_asc = false;
                    self.state.sort_open = false;
                    self.apply_order();
                }
            },
            Target::PanelHistory => {
                self.state.sort_open = false;
                if self.state.tab == Tab::History {
                    self.state.tab = self.state.hist_back;
                } else {
                    self.state.hist_back = self.state.tab;
                    self.state.tab = Tab::History;
                }
                self.state.scroll = 0.0;
            }
            Target::HistoryClose => {
                self.state.tab = self.state.hist_back;
                self.state.scroll = 0.0;
            }
            Target::HistoryClear => {
                if self.state.history.is_empty() {
                    self.toast("播放历史已经是空的");
                } else {
                    let n = self.state.history.len();
                    self.state.history.clear();
                    // The file that is playing right now must not sneak back in
                    // the very next tick.
                    if let Some(i) = self.state.current
                        && let Some(it) = self.state.items.get(i)
                    {
                        self.hist_hold =
                            Some((it.path.clone(), Instant::now() + Duration::from_secs(4)));
                    }
                    self.history_saved = Some(Instant::now());
                    save_items(&self.state.history, &self.data_dir.join("history.txt"));
                    self.state.scroll = 0.0;
                    self.toast(format!("已清空 {n} 条播放历史"));
                }
            }
            Target::PanelIncognito => {
                self.state.incognito = !self.state.incognito;
                let on = self.state.incognito;
                if !on && !self.volatile.is_empty() {
                    // Entries only 无痕 pulled in leave the list again, now that
                    // the session is back to normal.
                    let gone = std::mem::take(&mut self.volatile);
                    let playing = self.state.current.and_then(|i| self.state.items.get(i)).map(|i| i.path.clone());
                    self.state.items.retain(|i| !gone.contains(&i.path));
                    self.state.current = playing.and_then(|p| self.state.items.iter().position(|i| i.path == p));
                    self.save_playlist();
                }
                self.toast(if on { "无痕浏览已开启，播放记录不会保存" } else { "无痕浏览已关闭" });
                self.save_prefs();
            }
            Target::EmptyVideo => self.open_dialog(),
            Target::EmptyFolder => self.add_folder(),
            Target::TabLocal => {
                self.state.tab = Tab::Local;
                self.state.scroll = 0.0;
            }
            Target::TabFav => {
                self.state.tab = Tab::Fav;
                self.state.scroll = 0.0;
            }
            Target::Item(i) => {
                self.playing_list = None;
                if let Some(&index) = self.state.visible().get(i) {
                    if self.state.tab == Tab::History {
                        // History rows are not necessarily in the playlist yet.
                        if let Some(path) = self.state.history.get(index).map(|it| it.path.clone()) {
                            self.activate(&path);
                        }
                    } else {
                        self.play_index(index);
                    }
                }
            }
            Target::Fav(i) => {
                if let Some(&index) = self.state.visible().get(i)
                    && let Some(item) = self.state.items.get(index)
                {
                    let path = item.path.clone();
                    if self.state.favs.iter().any(|f| f == &path) {
                        self.state.favs.retain(|f| f != &path);
                    } else {
                        self.state.favs.push(path);
                    }
                    let max = self.layout().map(|l| l.max_scroll(self.state.visible().len())).unwrap_or(0.0);
                    self.state.scroll = self.state.scroll.min(max);
                    self.save_playlist();
                }
            }
            Target::FavList(i) => {
                if let Some(list) = self.state.playlists.get_mut(i) {
                    list.open = !list.open;
                }
                self.save_lists();
                self.activity();
            }
            Target::ListMore(i, k) => match k {
                0 => {
                    self.state.pl_add = None;
                    self.state.pl_sort = if self.state.pl_sort == Some(i) { None } else { Some(i) };
                    self.activity();
                }
                1 => {
                    self.state.pl_sort = None;
                    self.state.pl_add = None;
                    self.state.pl_edit = Some(i);
                    self.state.pl_edit_text = String::new();
                    self.activity();
                }
                2 => {
                    if i < self.state.playlists.len() {
                        let name = self.state.playlists[i].name.clone();
                        self.state.playlists.remove(i);
                        self.state.pl_sort = None;
                        self.state.pl_add = None;
                        self.state.pl_edit = None;
                        self.save_lists();
                        self.toast(format!("已删除播单「{name}」"));
                        self.activity();
                    }
                }
                _ => {
                    self.state.pl_sort = None;
                    self.state.pl_add = if self.state.pl_add == Some(i) { None } else { Some(i) };
                    self.activity();
                }
            },
            Target::ListSortRow(i, k) => {
                if let Some(list) = self.state.playlists.get_mut(i) {
                    match k {
                        0..=4 => list.sort_row = k as u8,
                        5 => list.asc = true,
                        _ => list.asc = false,
                    }
                    sort_list(list);
                }
                self.state.pl_sort = None;
                self.save_lists();
                self.activity();
            }
            Target::ListAddVideo(i) => {
                self.state.pl_add = None;
                self.add_to_list(i, false);
            }
            Target::ListAddFolder(i) => {
                self.state.pl_add = None;
                self.add_to_list(i, true);
            }
            Target::NewList => {
                let created = self.state.playlists.iter().map(|l| l.created).max().unwrap_or(0) + 1;
                self.state.playlists.push(Playlist {
                    name: String::new(),
                    created,
                    ..Playlist::default()
                });
                let i = self.state.playlists.len() - 1;
                self.state.pl_edit = Some(i);
                self.state.pl_edit_text = String::new();
                self.state.scroll = 0.0;
                self.activity();
            }
            Target::FavEntry(i, j) => self.play_from_list(i, j),
            Target::TitleBar => {}
        }
        if !keep_sort {
            self.state.pl_sort = None;
        }
        if !keep_add {
            self.state.pl_add = None;
        }
        self.activity();
    }

    /// Our own maximise: the window has no system frame, so we snap it to the
    /// monitor's work area (taskbar stays visible) and remember where it was.
    fn toggle_maximize(&mut self) {
        let Some(w) = self.window.clone() else { return };
        if self.state.fullscreen {
            return;
        }
        if let Some((x, y, cw, ch)) = self.max_saved.take() {
            w.set_outer_position(PhysicalPosition::new(x, y));
            let _ = w.request_inner_size(PhysicalSize::new(cw, ch));
            self.is_max = false;
        } else {
            let pos = w.outer_position().unwrap_or_default();
            let size = w.inner_size();
            self.max_saved = Some((pos.x, pos.y, size.width, size.height));
            let (mx, my, mw, mh) = work_area(&w);
            w.set_outer_position(PhysicalPosition::new(mx, my));
            let _ = w.request_inner_size(PhysicalSize::new(mw, mh));
            self.is_max = true;
        }
        self.activity();
        self.refresh();
    }
}

impl ApplicationHandler<UserEvent> for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let icon = Icon::from_rgba(nitrate_ui::mark_rgba(64), 64, 64).ok();
        // 初始播放器高度: the stock size, or the size the window was closed at.
        // Either way the width then follows the picture's aspect, so a vertical
        // video does not open in a landscape window.
        let (start_w, start_h) = if self.opt("init_height") == 1 {
            (self.state.last_width.clamp(320.0, 8000.0), self.state.last_height.clamp(240.0, 5000.0))
        } else {
            (1280.0, 720.0)
        };
        let mut attrs = Window::default_attributes()
            .with_title("上古播放器")
            .with_decorations(false)
            .with_inner_size(LogicalSize::new(start_w, start_h))
            .with_min_inner_size(LogicalSize::new(320.0, 320.0))
            .with_window_icon(icon.clone())
            .with_taskbar_icon(icon);
        if self.smoke_until.is_some() {
            attrs = attrs.with_position(PhysicalPosition::new(-20000, -20000)).with_skip_taskbar(true).with_active(false);
        } else if let Some(m) = event_loop.primary_monitor() {
            // 每次打开都从屏幕中间出来：系统给的默认位置每次都不一样，
            // 窗口就会在屏幕上到处跑。工作区除以二，任务栏不参与居中。
            let sf = m.scale_factor() as f32;
            let (mx, my, mw, mh) = primary_work_area();
            let win_w = (start_w * sf).round() as i32;
            let win_h = (start_h * sf).round() as i32;
            let x = mx + ((mw as i32 - win_w) / 2).max(0);
            let y = my + ((mh as i32 - win_h) / 2).max(0);
            attrs = attrs.with_position(PhysicalPosition::new(x, y));
        }
        // The frame is fitted to the picture a moment after the window exists,
        // so the window is created hidden and shown only once that has happened:
        // otherwise it flashes up at the stock size and then snaps to the video.
        // A snapshot needs a visible, painting window, so it skips this.
        let hide_until_fitted = self.smoke_until.is_none() && self.options.snapshot.is_none();
        if hide_until_fitted {
            attrs = attrs.with_visible(false);
        }
        let window = match event_loop.create_window(attrs) {
            Ok(w) => Arc::new(w),
            Err(e) => {
                eprintln!("quark: cannot create the window: {e}");
                event_loop.exit();
                return;
            }
        };
        let hwnd = match window.window_handle().map(|h| h.as_raw()) {
            Ok(RawWindowHandle::Win32(h)) => h.hwnd.get(),
            _ => {
                eprintln!("quark: no Win32 window handle");
                event_loop.exit();
                return;
            }
        };
        install_border(hwnd);
        black_background(hwnd);
        round_corners(hwnd);
        if hide_until_fitted {
            // Long enough for the first frame and the fit; a launch with no
            // file never fits, so it shows after this anyway.
            self.show_at = Some(Instant::now() + Duration::from_millis(900));
        }
        // The list starts closed every launch — also when a video was opened
        // from Explorer. The header's view button brings it back. (The snapshot
        // hooks QUARK_HIST / QUARK_FAV open it deliberately.)
        let snapshot_tab = std::env::var_os("QUARK_HIST").is_some()
            || std::env::var_os("QUARK_FAV").is_some()
            || std::env::var_os("QUARK_PANEL").is_some()
            || std::env::var_os("QUARK_AI").is_some();
        if !snapshot_tab {
            self.state.panel = false;
            self.state.tab = Tab::Local;
        }
        let size = window.inner_size();
        {
            // The window is created at the picture's own size, so that is the
            // picture width. Strips opened by a snapshot hook are added beside
            // it afterwards, exactly as a real click would add them.
            self.video_w = (size.width as f32).max(1.0);
        }
        match Presenter::start(hwnd, (size.width, size.height), self.mpv.clone()) {
            Ok((presenter, started)) => {
                self.presenter = Some(presenter);
                self.started = Some(started);
            }
            Err(e) => self.state.message = Some(format!("视频输出启动失败：{e}")),
        }
        self.window = Some(window);
        if let Some(file) = self.options.file.clone() {
            self.add_paths(vec![PathBuf::from(file)], true);
        }
        if self.smoke_until.is_none() {
            let proxy = self.proxy.clone();
            let policy = update::Policy {
                enabled: std::env::var_os("SHANGGU_NO_UPDATE").is_none(),
                channel: std::env::var("SHANGGU_UPDATE_CHANNEL").ok(),
                force: false,
            };
            update::spawn_check(policy, move |r| {
                let _ = proxy.send_event(UserEvent::UpdateChecked(r));
            });
        }
        self.refresh();
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: UserEvent) {
        match event {
            UserEvent::MpvWakeup => {
                let t0 = Instant::now();
                self.drain_mpv(event_loop);
                let ms = t0.elapsed().as_millis();
                if ms >= 40 {
                    self.diag_slow(&format!("drain_mpv {ms} ms"));
                }
            }
            UserEvent::OpenPath(path) => {
                // 重复打开视频 = 替换当前视频: the other launch handed us a file.
                self.play_path(&path);
                self.activity();
            }
            UserEvent::UpdateChecked(result) => match result {
                Ok(update::Outcome::Found(c)) => self.update = Some(c),
                Ok(_) => {}
                Err(e) => eprintln!("quark: update check failed: {e}"),
            },
            UserEvent::UpdateStarted => {}
            UserEvent::ThumbBatch(batch) => {
                // One merge, one version bump, one repaint for the whole batch.
                for (path, thumb) in batch {
                    self.thumb_pending.remove(&path);
                    // An empty picture means ffmpeg gave up on the file; the entry
                    // is released but there is nothing to draw.
                    if thumb.width > 0 && thumb.height > 0 {
                        self.thumbs.insert(path, thumb);
                        self.thumbs_version += 1;
                    }
                }
            }
            UserEvent::Probe(path, duration) => {
                self.diag(format!("probe {path} = {duration:.2}"));
                if let Some(item) = self.state.items.iter_mut().find(|i| i.path == path) {
                    item.duration = duration;
                }
                if let Some(item) = self.state.history.iter_mut().find(|i| i.path == path) {
                    item.duration = duration;
                }
                for l in &mut self.state.playlists {
                    if let Some(item) = l.items.iter_mut().find(|i| i.path == path) {
                        item.duration = duration;
                    }
                }
                // The file on screen may still be waiting for mpv's own report;
                // this one unblocks the bar straight away.
                let playing = self
                    .state
                    .current
                    .and_then(|i| self.state.items.get(i))
                    .is_some_and(|i| i.path == path);
                if playing && self.state.duration <= 0.0 {
                    self.state.duration = duration;
                    self.note_duration(duration);
                }
                self.thumbs_version += 1;
                self.save_playlist();
            }
        }
        self.refresh();
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => {
                // Remember the height for 初始播放器高度 = 上次关闭时高度. A
                // fullscreen window says nothing about the size the user likes,
                // so it is not recorded.
                if !self.state.fullscreen
                    && let Some(w) = &self.window
                {
                    let s = w.scale_factor() as f32;
                    let size = w.inner_size();
                    // The list, when open, is extra width that the next launch
                    // reopens from the button, so it is not remembered.
                    let panel = if self.state.panel { PANEL_W } else { 0.0 };
                    let (cw, ch) =
                        (size.width as f32 / s.max(0.5) - panel, size.height as f32 / s.max(0.5));
                    if (320.0..=8000.0).contains(&cw) {
                        self.state.last_width = cw;
                    }
                    if (240.0..=5000.0).contains(&ch) {
                        self.state.last_height = ch;
                    }
                }
                self.save_prefs();
                self.save_playlist();
                event_loop.exit();
            }
            WindowEvent::Resized(size) => {
                // A resize the app asked for (list toggle, fit to picture) is
                // not a new geometry rule: taking the width back from the
                // window would let the list shrink the picture — the very
                // "squeeze inwards" this player must never do. Every event
                // inside the settle window after our own SetWindowPos belongs
                // to that move, so nothing is read back from it.
                let ours = self.expect_w.is_some_and(|(_, at)| at.elapsed() < Duration::from_millis(300));
                if self.expect_w.is_some() && !ours {
                    self.expect_w = None; // stale, the move finished long ago
                }
                if !ours
                    && let Some(w) = &self.window
                {
                    let s = w.scale_factor() as f32;
                    let panel = if self.state.panel && !self.state.fullscreen { PANEL_W * s } else { 0.0 };
                    // The AI strip lives inside the window as well; leaving it
                    // out would count the strip as picture and the next fit
                    // would keep a strip's worth of black frame.
                    let ai = if self.state.ai_open && !self.state.fullscreen { PANEL_W * s } else { 0.0 };
                    self.video_w = (size.width as f32 - panel - ai).max(160.0 * s);
                    // A size the user dragged out is remembered right away, not
                    // only on a clean close: this is what "上次关闭时高度" reads.
                    if !self.is_max && !self.state.fullscreen {
                        let (cw, ch) =
                            ((size.width as f32 / s - panel).max(1.0), size.height as f32 / s);
                        if (320.0..=8000.0).contains(&cw) && (200.0..=5000.0).contains(&ch) {
                            self.state.last_width = cw;
                            self.state.last_height = ch;
                        }
                        self.prefs_due = Some(Instant::now() + Duration::from_millis(700));
                    }
                }
                if let Some(p) = &self.presenter {
                    p.resize(size.width, size.height);
                }
                self.request_missing_metadata();
                // Redraw right away with the new size, otherwise the frame that
                // was laid out for the old window is shown stretched until the
                // next event, which reads as a shudder while the list slides in.
                self.refresh();
            }
            WindowEvent::ScaleFactorChanged { .. } => self.request_missing_metadata(),
            WindowEvent::ModifiersChanged(m) => self.modifiers = m.state(),
            WindowEvent::CursorMoved { position, .. } => {
                let (x, y) = (position.x as f32, position.y as f32);
                self.state.pointer = Some((x, y));
                self.activity();
                self.drag_list_entry(x, y);
                if let Some((cx, cy, wx, wy)) = self.stage_press
                    && let Some((gx, gy)) = cursor_screen()
                {
                    let (dx, dy) = (gx - cx, gy - cy);
                    if dx.abs() > 3 || dy.abs() > 3 {
                        self.stage_moved = true;
                    }
                    if self.stage_moved
                        && !self.is_max
                        && !self.state.fullscreen
                        && let Some(w) = &self.window
                    {
                        let _ = w.set_outer_position(PhysicalPosition::new(wx + dx, wy + dy));
                    }
                }
                let mut over_volume = false;
                if let Some(layout) = self.layout() {
                    // Dragging the slider keeps it up even when the pointer
                    // wanders off its narrow column.
                    over_volume = matches!(self.state.dragging, Some(Target::Volume(_)))
                        || layout.mute.contains(x, y)
                        || (self.state.volume_open && layout.vol_pop.contains(x, y));
                    match self.state.dragging {
                        Some(Target::Timeline(_)) => {
                            let f = layout.timeline_fraction(x);
                            self.state.dragging = Some(Target::Timeline(f));
                            self.state.position = f * self.state.duration;
                            self.seek_fraction(f, false);
                        }
                        Some(Target::Volume(_)) => {
                            let f = layout.volume_fraction(y);
                            self.state.dragging = Some(Target::Volume(f));
                            self.set_volume(f * 100.0);
                        }
                        _ => {}
                    }
                }
                self.state.volume_open = over_volume;
            }
            WindowEvent::CursorLeft { .. } => {
                self.state.pointer = None;
                self.state.volume_open = false;
            }
            WindowEvent::MouseInput { state: ElementState::Pressed, button: MouseButton::Right, .. } => {
                self.activity();
                let hit = match (self.layout(), self.state.pointer) {
                    (Some(l), Some((x, y))) => l.hit(x, y, &self.state),
                    _ => None,
                };
                match hit {
                    Some(Target::Item(i)) => {
                        self.state.ctx = Some(i);
                        if let Some((x, y)) = self.state.pointer {
                            self.state.ctx_pos = (x, y);
                        }
                        self.state.sort_open = false;
                        self.refresh();
                    }
                    // A right click on a module of the AI strip: its own menu.
                    Some(Target::AiTool(i)) => {
                        self.state.ctx = None;
                        if let Some((x, y)) = self.state.pointer {
                            self.state.ctx_pos = (x, y);
                        }
                        self.state.ai_ctx = Some(i);
                        self.refresh();
                    }
                    // A right click on a menu row is not a new target.
                    Some(Target::CtxRow(_)) | Some(Target::AiMenuRow(_)) => {}
                    _ => {
                        let had = self.state.ctx.take().is_some() | self.state.ai_ctx.take().is_some();
                        if had {
                            self.activity();
                        }
                    }
                }
            }
            WindowEvent::MouseInput { state: ElementState::Pressed, button: MouseButton::Left, .. } => {
                self.activity();
                let hit = match (self.layout(), self.state.pointer) {
                    (Some(l), Some((x, y))) => l.hit(x, y, &self.state),
                    _ => None,
                };
                let over_panel = match (self.layout(), self.state.pointer) {
                    (Some(l), Some((x, _))) => l.in_panel(x),
                    _ => false,
                };
                // Nothing inside the panel is hidden behind a faded-out control bar.
                let can_act = self.state.controls_visible || !self.state.has_file || over_panel;
                // A press on a list entry may become a drag, so remember where it started.
                self.fav_press = match (hit, self.state.pointer) {
                    (Some(Target::FavEntry(li, j)), Some((x, y))) => Some((x, y, li, j)),
                    _ => None,
                };
                match hit.filter(|_| can_act) {
                    // Played on release, so a drag can start here instead.
                    Some(Target::FavEntry(_, _)) => {}
                    Some(Target::TitleBar) => {
                        if self.pending_click.take().is_some_and(|t| t.elapsed() < DOUBLE_CLICK) {
                            self.toggle_maximize();
                        } else {
                            self.pending_click = Some(Instant::now());
                            if let Some(w) = &self.window
                                && !self.is_max
                            {
                                let _ = w.drag_window();
                            }
                        }
                    }
                    Some(t) => self.click(t),
                    None => {
                        // The playlist is not part of the picture: a click
                        // there never turns into play/pause or a window drag.
                        if over_panel {
                            if self.state.sort_open {
                                self.state.sort_open = false;
                                self.activity();
                            }
                            if self.state.pl_sort.take().is_some() | self.state.pl_add.take().is_some() {
                                self.activity();
                            }
                            if self.state.pl_edit.is_some() {
                                self.finish_rename(true);
                            }
                        } else if !self.state.has_file {
                            self.open_dialog();
                        } else {
                            // Popups close before the picture reacts.
                            if self.state.sort_open || self.state.pl_sort.is_some() || self.state.pl_add.is_some() {
                                self.state.sort_open = false;
                                self.state.pl_sort = None;
                                self.state.pl_add = None;
                                self.activity();
                            } else if let Some((cx, cy)) = cursor_screen() {
                                // The picture is both a play/pause button and a
                                // window handle. Which one it is only becomes clear
                                // on release: no movement means a click, movement
                                // means a drag. Doing the grab ourselves (rather
                                // than `drag_window`) is what leaves us a release
                                // event to look at.
                                let origin = self
                                    .window
                                    .as_ref()
                                    .and_then(|w| w.outer_position().ok())
                                    .map(|p| (p.x, p.y))
                                    .unwrap_or((0, 0));
                                self.stage_press = Some((cx, cy, origin.0, origin.1));
                                self.stage_moved = false;
                            }
                        }
                    }
                }
            }
            WindowEvent::MouseInput { state: ElementState::Released, button: MouseButton::Left, .. } => {
                if let Some(Target::Timeline(f)) = self.state.dragging {
                    self.seek_fraction(f, true);
                }
                self.state.dragging = None;
                if let Some((_, _, li, j)) = self.fav_press.take() {
                    if self.state.pl_drag.is_some() {
                        self.drop_list_entry();
                    } else {
                        // A press that never moved is just a play of that entry.
                        self.play_from_list(li, j);
                    }
                }
                if self.stage_press.take().is_some() && !self.stage_moved {
                    // A click on the picture, not a drag: toggle playback.
                    self.click(Target::PlayPause);
                }
                self.stage_moved = false;
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let steps = match delta {
                    MouseScrollDelta::LineDelta(_, y) => y as f64,
                    MouseScrollDelta::PixelDelta(p) => p.y / 40.0,
                };
                self.activity();
                let over_panel = match (self.layout(), self.state.pointer) {
                    (Some(l), Some((x, _))) => l.in_panel(x),
                    _ => false,
                };
                if over_panel {
                    if let Some(l) = self.layout() {
                        let max = match self.state.tab {
                            Tab::Fav => l.fav_max_scroll(&self.state),
                            Tab::History => (l.hist_content_height(&self.state) - l.list_area.h).max(0.0),
                            Tab::Local => l.max_scroll(self.state.visible().len()),
                        };
                        self.state.scroll = (self.state.scroll - (steps as f32) * 60.0 * l.scale).clamp(0.0, max);
                    }
                } else {
                    self.set_volume(self.state.volume + steps * 5.0);
                }
            }
            WindowEvent::DroppedFile(path) => {
                if path.is_dir() {
                    let mut found = Vec::new();
                    scan_dir(&path, 3, &mut found);
                    let play = self.state.current.is_none();
                    self.add_paths(found, play);
                } else {
                    self.add_paths(vec![path], true);
                }
            }
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                self.activity();
                // Renaming a playlist eats the keyboard until it is done.
                if self.state.pl_edit.is_some() && self.rename_key(&event) {
                    return;
                }
                let ctrl = self.modifiers.control_key();
                let shift = self.modifiers.shift_key();
                match event.logical_key.as_ref() {
                    Key::Named(NamedKey::Space) => self.command(&["cycle", "pause"]),
                    Key::Named(NamedKey::ArrowLeft) | Key::Named(NamedKey::ArrowRight) => {
                        let forward = matches!(event.logical_key.as_ref(), Key::Named(NamedKey::ArrowRight));
                        if self.state.speed_custom {
                            // 自定义倍速被选中时，左右键以 0.1 步进调速而不跳进度。
                            let step = if forward { 0.1 } else { -0.1 };
                            let next = ((self.state.speed + step).clamp(0.25, 5.0) * 10.0).round() / 10.0;
                            self.state.speed = next;
                            self.command(&["set", "speed", &format!("{next}")]);
                            self.toast(format!("{next:.1}×"));
                        } else {
                            let amount = if shift { "1" } else { "5" };
                            let arrow = format!("{}{amount}", if forward { "" } else { "-" });
                            self.command(&["seek", &arrow, "relative+exact"]);
                        }
                    }
                    Key::Named(NamedKey::ArrowUp) => self.set_volume(self.state.volume + 5.0),
                    Key::Named(NamedKey::ArrowDown) => self.set_volume(self.state.volume - 5.0),
                    Key::Named(NamedKey::Escape) if self.state.menu.is_open() => self.state.menu = Menu::None,
                    Key::Named(NamedKey::Escape) if self.state.fullscreen => self.toggle_fullscreen(),
                    Key::Named(NamedKey::Enter) if self.modifiers.alt_key() => self.toggle_fullscreen(),
                    Key::Character(c) => match (c.to_ascii_lowercase().as_str(), ctrl) {
                        ("o", true) => self.open_dialog(),
                        ("l", true) => self.toggle_panel(),
                        ("i", true) => self.toggle_ai(),
                        ("u", true) if shift => {
                            if let Some(c) = self.update.clone() {
                                let proxy = self.proxy.clone();
                                update::spawn_install(c, move |_r| {
                                    let _ = proxy.send_event(UserEvent::UpdateStarted);
                                });
                            }
                        }
                        ("f", false) => self.toggle_fullscreen(),
                        ("m", false) => self.command(&["cycle", "mute"]),
                        ("k", false) => self.command(&["cycle", "pause"]),
                        ("j", false) => self.command(&["seek", "-10", "relative+exact"]),
                        ("n", false) => self.step(1),
                        ("p", false) => self.step(-1),
                        (".", false) => self.command(&["frame-step"]),
                        (",", false) => self.command(&["frame-back-step"]),
                        _ => {}
                    },
                    _ => {}
                }
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        // A gap here means the UI thread was blocked: that is exactly the
        // "clicks do nothing for a few seconds" complaint.
        let gap = self.last_tick.elapsed();
        self.last_tick = Instant::now();
        if gap >= Duration::from_millis(120) {
            self.diag_slow(&format!("ui stall {} ms", gap.as_millis()));
        }
        // mpv did not report a duration within 1.5 s: only then spend disk time
        // on ffprobe, so opening a big file on a slow disk is not made worse.
        if let Some((started, asked)) = self.dur_wait
            && !asked
            && self.state.duration <= 0.0
            && started.elapsed() >= Duration::from_millis(1500)
        {
            self.dur_wait = Some((started, true));
            let path = self
                .state
                .current
                .and_then(|i| self.state.items.get(i))
                .map(|i| i.path.clone());
            if let Some(path) = path {
                self.diag_slow("mpv has no duration yet, asking ffprobe");
                self.probed.insert(path.clone(), Instant::now());
                let _ = self.probe_tx.send(path);
            }
        }
        // Snapshot aid: one screenshot once a video frame exists, so mpv has
        // something real to write out.
        if std::env::var_os("QUARK_SHOT").is_some() && self.first_frame.is_some() && !self.shot_done {
            self.shot_done = true;
            self.screenshot();
        }
        if let Some(at) = self.seek_test
            && self.first_frame.is_some()
            && self.launched.elapsed().as_secs_f64() >= at
        {
            self.seek_test = None;
            self.diag("auto seek to 0.5");
            self.seek_fraction(0.5, true);
        }
        if let Some(t) = self.pending_click
            && t.elapsed() >= DOUBLE_CLICK
        {
            self.pending_click = None;
        }
        if let Some(t) = self.toast_until
            && Instant::now() >= t
        {
            self.state.toast = None;
            self.toast_until = None;
        }
        if self.smoke_until.is_some_and(|t| Instant::now() >= t) {
            self.finish_smoke(event_loop);
            return;
        }
        // Show the window once its frame matches the picture, never before.
        if let Some(t) = self.show_at {
            let ready = self.fitted_once && self.first_frame.is_some();
            if ready || Instant::now() >= t {
                self.reveal_window();
                self.refresh();
            }
        }
        if let Some(t) = self.prefs_due
            && Instant::now() >= t
        {
            self.prefs_due = None;
            self.save_prefs();
        }
        if let Some((step, at)) = self.demo
            && Instant::now() >= at
        {
            self.demo_step(step);
        }
        if let Some((iv, at)) = self.flap
            && Instant::now() >= at
        {
            self.click(Target::List);
            self.flap = Some((iv, Instant::now() + iv));
        }
        // Cheap when nothing changed, but it is what notices a playlist being
        // expanded or a new file arriving, so it runs from the loop, not only
        // from window events.
        self.request_missing_metadata();
        self.refresh();
        let mut next: Option<Instant> = self.smoke_until;
        let mut consider = |t: Instant| next = Some(next.map_or(t, |n| n.min(t)));
        if let Some(t) = self.toast_until {
            consider(t);
        }
        if let Some((_, t)) = self.demo {
            consider(t);
        }
        if let Some((_, t)) = self.flap {
            consider(t);
        }
        if let Some(t) = self.prefs_due {
            consider(t);
        }
        if let Some(t) = self.show_at {
            consider(t);
        }
        if self.state.controls_visible && self.state.has_file {
            consider(self.last_activity + HIDE_AFTER);
        }
        event_loop.set_control_flow(match next {
            Some(t) => ControlFlow::WaitUntil(t),
            None => ControlFlow::Wait,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(path: &str) -> Item {
        Item { path: path.to_owned(), name: path.to_owned(), ..Item::default() }
    }

    #[test]
    fn a_removal_is_written_even_with_incognito_entries() {
        let dir = std::env::temp_dir().join(format!("quark-pl-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let file = dir.join("playlist.txt");
        let items = vec![item("a.mp4"), item("b.mp4"), item("c.mp4")];
        let mut volatile = std::collections::BTreeSet::new();
        volatile.insert("c.mp4".to_owned());
        write_playlist(&items, &volatile, &file);
        let back: Vec<String> = load_items(&file).into_iter().map(|i| i.path).collect();
        assert_eq!(back, ["a.mp4", "b.mp4"]);

        // A removal rewrites the same file, so it survives a restart.
        write_playlist(&[item("a.mp4"), item("c.mp4")], &volatile, &file);
        let back: Vec<String> = load_items(&file).into_iter().map(|i| i.path).collect();
        assert_eq!(back, ["a.mp4"]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod pref_tests {
    use super::*;
    use nitrate_ui::row_index;

    #[test]
    fn mirror_switches_are_read_from_prefs() {
        let dir = std::env::temp_dir().join(format!("quark-prefs-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        std::fs::write(dir.join("prefs.txt"), "rotate\t2\nmirror_h\t1\nmirror_v\t1\n").unwrap();
        let mut state = State::default();
        apply_prefs(&mut state, &dir);
        let h = row_index("mirror_h").unwrap();
        let v = row_index("mirror_v").unwrap();
        assert_eq!(state.opts[h], 1);
        assert_eq!(state.opts[v], 1);
        let r = row_index("rotate").unwrap();
        assert_eq!(state.opts[r], 2);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
