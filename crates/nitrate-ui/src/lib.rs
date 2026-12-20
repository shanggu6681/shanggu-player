//! Quark-style player controls on top of the Nitrate engine: layout, hit
//! testing and drawing. Plain CPU code, no windowing and no GPU calls, so it
//! is testable anywhere. The app turns player state into a [`View`]; when the
//! view changes it calls [`paint`], which returns small premultiplied RGBA
//! [`Layer`]s that the GPU composites over the video.

mod draw;
mod text;

pub use draw::mark_rgba;
pub use text::Fonts;

/// Panel width in logical pixels.
pub const PANEL_W: f32 = 300.0;

pub const AMBER: [u8; 3] = [0xFF, 0xD2, 0x5A];
pub const ORANGE: [u8; 3] = [0xFF, 0x7A, 0x1F];
pub const CRIMSON: [u8; 3] = [0xE5, 0x17, 0x3F];

/// A decoded thumbnail: premultiplied RGBA, already at display size.
#[derive(Debug, Clone, PartialEq)]
pub struct Thumb {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Local,
    Fav,
    History,
}

/// Order of the playlist.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SortKey {
    /// The order entries were added in.
    #[default]
    Added,
    Name,
    Size,
    Time,
}

impl SortKey {
    pub const ALL: [&'static str; 4] = ["默认排序", "按文件名", "按文件大小", "按修改时间"];
    pub fn index(self) -> usize {
        match self {
            SortKey::Added => 0,
            SortKey::Name => 1,
            SortKey::Size => 2,
            SortKey::Time => 3,
        }
    }
}

/// A user-made list of files, shown under 我的播单.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Playlist {
    pub name: String,
    pub items: Vec<Item>,
    /// The list is expanded and its entries are shown.
    pub open: bool,
    /// Which row of [`Playlist::sort_menu`] its own sorting uses.
    pub sort_row: u8,
    pub asc: bool,
    /// When the list was made (a counter, not a clock), so the panel-wide sort
    /// can go back to creation order.
    pub created: u64,
}

impl Playlist {
    /// Rows of the per-list sort menu.
    pub const SORT: [&'static str; 7] =
        ["默认排序", "自定义排序", "按添加时间", "按文件名", "按文件大小", "正序", "倒序"];
}

/// One line of the 我的播单 tab: a list header or one of its entries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FavRow {
    List(usize),
    Entry(usize, usize),
}

/// How the playlist draws its entries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ViewMode {
    /// Plain one-line text list, no thumbnails.
    Text,
    /// One column of thumbnail rows (the default).
    #[default]
    Preview,
    /// Two columns of cards.
    Grid,
}

impl ViewMode {
    /// The mode the header button switches to, and the label shown on hover.
    pub fn next(self) -> ViewMode {
        match self {
            ViewMode::Text => ViewMode::Preview,
            ViewMode::Preview => ViewMode::Grid,
            ViewMode::Grid => ViewMode::Text,
        }
    }

    pub fn next_label(self) -> &'static str {
        match self {
            ViewMode::Text => "切换预览视图",
            ViewMode::Preview => "切换多列预览视图",
            ViewMode::Grid => "切换列表视图",
        }
    }

    pub fn index(self) -> usize {
        match self {
            ViewMode::Text => 0,
            ViewMode::Preview => 1,
            ViewMode::Grid => 2,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LoopMode {
    /// Play the next list entry when one finishes.
    #[default]
    Auto,
    One,
    All,
    /// Stop at the end of the file.
    Off,
}

/// A popup above the controls.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Menu {
    #[default]
    None,
    Speed,
    Loop,
    Subs,
    SubsStyle,
    Quality,
    Settings,
}

impl Menu {
    pub fn is_open(self) -> bool {
        self != Menu::None
    }
}

/// Tabs of the settings dialog.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SettingsTab {
    #[default]
    Picture,
    Video,
    Audio,
    Cache,
    Advanced,
    Keys,
}

impl SettingsTab {
    pub const ALL: [SettingsTab; 6] = [
        SettingsTab::Picture,
        SettingsTab::Video,
        SettingsTab::Audio,
        SettingsTab::Cache,
        SettingsTab::Advanced,
        SettingsTab::Keys,
    ];

    pub fn title(self) -> &'static str {
        match self {
            SettingsTab::Picture => "画面设置",
            SettingsTab::Video => "视频设置",
            SettingsTab::Audio => "音频设置",
            SettingsTab::Cache => "缓存设置",
            SettingsTab::Advanced => "高级设置",
            SettingsTab::Keys => "快捷键设置",
        }
    }

    pub fn index(self) -> usize {
        Self::ALL.iter().position(|t| *t == self).unwrap_or(0)
    }
}

/// How a settings row is operated.
pub enum Kind {
    /// Radio options; the selected one is [`State::opts`] for that row.
    Choice(&'static [&'static str]),
    /// On / off switch.
    Toggle,
    /// A button carrying this caption.
    Action(&'static str),
    /// Read-only value on the right.
    Info(&'static str),
    /// A folder picker: the chosen folder (or the default) shows under the label.
    Folder,
}

/// One row of the settings dialog.
pub struct Row {
    pub tab: SettingsTab,
    pub group: &'static str,
    pub label: &'static str,
    pub desc: &'static str,
    /// Stable name the app maps to an actual player action.
    pub key: &'static str,
    pub kind: Kind,
}

/// Every row of every tab, in display order. The index into this table is the
/// row id used by [`Target::Opt`] and [`State::opts`].
pub static ROWS: &[Row] = &[
    // 画面设置
    Row {
        tab: SettingsTab::Picture,
        group: "窗口高度",
        label: "初始播放器高度",
        desc: "默认高度按视频比例打开窗口；上次高度沿用关闭时的窗口高度",
        key: "init_height",
        kind: Kind::Choice(&["默认高度", "上次关闭时高度"]),
    },
    Row {
        tab: SettingsTab::Picture,
        group: "画面比例",
        label: "画面比例",
        desc: "改变画面的显示比例，超出部分按模式处理",
        key: "aspect",
        kind: Kind::Choice(&["原始比例", "4:3", "16:9", "21:9", "铺满拉伸", "铺满裁剪"]),
    },
    Row {
        tab: SettingsTab::Picture,
        group: "画面旋转",
        label: "画面旋转",
        desc: "",
        key: "rotate",
        kind: Kind::Choice(&["不旋转", "90°", "180°", "270°"]),
    },
    Row { tab: SettingsTab::Picture, group: "画面镜像", label: "水平镜像", desc: "", key: "mirror_h", kind: Kind::Toggle },
    Row { tab: SettingsTab::Picture, group: "", label: "垂直镜像", desc: "", key: "mirror_v", kind: Kind::Toggle },
    Row {
        tab: SettingsTab::Picture,
        group: "提示",
        label: "画面设置更改后，仅当前视频生效",
        desc: "",
        key: "note_picture",
        kind: Kind::Info(""),
    },
    // 视频设置
    Row {
        tab: SettingsTab::Video,
        group: "HDR 设置",
        label: "当前设备不支持 HDR 显示，此功能已自动关闭",
        desc: "",
        key: "note_hdr",
        kind: Kind::Info(""),
    },
    Row {
        tab: SettingsTab::Video,
        group: "视频渲染模式",
        label: "视频渲染模式",
        desc: "性能模式耗电更少，稳定模式兼容性更好",
        key: "render",
        kind: Kind::Choice(&["性能模式（默认）", "稳定模式"]),
    },
    Row {
        tab: SettingsTab::Video,
        group: "视频解码模式",
        label: "视频解码模式",
        desc: "硬件解码由显卡完成，软件解码兼容性最好",
        key: "hwdec",
        kind: Kind::Choice(&["智能解码", "硬件解码", "软件解码"]),
    },
    Row {
        tab: SettingsTab::Video,
        group: "预览",
        label: "鼠标指向进度条时查看预览图",
        desc: "开启后显示时间提示，部分视频可能略微影响流畅度",
        key: "preview",
        kind: Kind::Toggle,
    },
    Row {
        tab: SettingsTab::Video,
        group: "播放显卡设置",
        label: "播放显卡设置",
        desc: "多显卡机器上可指定用于解码的显卡",
        key: "gpu",
        kind: Kind::Choice(&["智能选择", "独立显卡"]),
    },
    // 音频设置
    Row {
        tab: SettingsTab::Audio,
        group: "音频输出设备",
        label: "音频输出设备",
        desc: "",
        key: "device",
        kind: Kind::Info("系统默认"),
    },
    Row {
        tab: SettingsTab::Audio,
        group: "",
        label: "视频无声音检测与修复",
        desc: "",
        key: "audio_fix",
        kind: Kind::Action("启动检测与修复"),
    },
    Row {
        tab: SettingsTab::Audio,
        group: "提示",
        label: "视频播放无声音检测提示",
        desc: "",
        key: "silent_notice",
        kind: Kind::Toggle,
    },
    Row {
        tab: SettingsTab::Audio,
        group: "听力保护",
        label: "听力保护",
        desc: "当佩戴耳机时，自动降低音量，以保护您的听力不受损伤",
        key: "hearing",
        kind: Kind::Toggle,
    },
    Row {
        tab: SettingsTab::Audio,
        group: "音频渲染器设置",
        label: "音频渲染器设置",
        desc: "更换后对下一个打开的视频生效",
        key: "ao",
        kind: Kind::Choice(&["自动", "DirectSound", "WaveOut", "WASAPI"]),
    },
    // 缓存设置
    Row {
        tab: SettingsTab::Cache,
        group: "视频缓存",
        label: "视频缓存",
        desc: "缓存数据存放于本机，清空后不影响已保存的播放列表",
        key: "note_cache",
        kind: Kind::Info(""),
    },
    Row {
        tab: SettingsTab::Cache,
        group: "",
        label: "缩略图与截图缓存",
        desc: "",
        key: "clear_thumbs",
        kind: Kind::Action("清除缓存"),
    },
    Row {
        tab: SettingsTab::Cache,
        group: "本地 AI 文稿缓存",
        label: "字幕与文稿缓存",
        desc: "",
        key: "clear_doc",
        kind: Kind::Action("清除缓存"),
    },
    Row {
        tab: SettingsTab::Cache,
        group: "本地数据",
        label: "播放进度与偏好设置",
        desc: "",
        key: "clear_data",
        kind: Kind::Action("恢复初始设置"),
    },
    // 高级设置
    Row {
        tab: SettingsTab::Advanced,
        group: "截图",
        label: "截图保存位置",
        desc: "默认保存到系统图片文件夹；选一个文件夹后固定存到那里",
        key: "shot_dir",
        kind: Kind::Folder,
    },
    Row {
        tab: SettingsTab::Advanced,
        group: "播放列表位置",
        label: "播放列表位置",
        desc: "选择播放列表显示在画面的左侧还是右侧",
        key: "panel_side",
        kind: Kind::Choice(&["右侧", "左侧"]),
    },
    Row {
        tab: SettingsTab::Advanced,
        group: "窗口拉伸规则",
        label: "窗口拉伸规则",
        desc: "等比拉伸：按视频比例调整窗口，不留黑边；自由拉伸：窗口保持当前大小",
        key: "stretch",
        kind: Kind::Choice(&["自由拉伸", "等比拉伸"]),
    },
    Row {
        tab: SettingsTab::Advanced,
        group: "字幕",
        label: "开启字幕检测服务",
        desc: "打开视频时自动寻找同名字幕文件并加载，全部在本机完成",
        key: "auto_subs",
        kind: Kind::Toggle,
    },
    Row {
        tab: SettingsTab::Advanced,
        group: "默认本地视频播放器",
        label: "设置为默认本地视频播放器",
        desc: "",
        key: "default_app",
        kind: Kind::Action("设为默认"),
    },
    Row {
        tab: SettingsTab::Advanced,
        group: "",
        label: "默认本地视频播放器保护",
        desc: "始终以当前播放器打开本地视频文件",
        key: "protect",
        kind: Kind::Toggle,
    },
    Row {
        tab: SettingsTab::Advanced,
        group: "重复打开视频",
        label: "再次双击视频时",
        desc: "替换：在同一个窗口里换片播放；新窗口：另开一个窗口同时播放两个视频",
        key: "open_mode",
        kind: Kind::Choice(&["新窗口打开", "替换当前视频"]),
    },
    // 快捷键设置
    Row { tab: SettingsTab::Keys, group: "播放", label: "暂停 / 播放", desc: "", key: "k_space", kind: Kind::Info("Space") },
    Row { tab: SettingsTab::Keys, group: "", label: "快进", desc: "", key: "k_fwd", kind: Kind::Info("→  5s") },
    Row { tab: SettingsTab::Keys, group: "", label: "快退", desc: "", key: "k_back", kind: Kind::Info("←  5s") },
    Row { tab: SettingsTab::Keys, group: "画面", label: "上一帧", desc: "", key: "k_prev_frame", kind: Kind::Info(",") },
    Row { tab: SettingsTab::Keys, group: "", label: "下一帧", desc: "", key: "k_next_frame", kind: Kind::Info(".") },
    Row { tab: SettingsTab::Keys, group: "", label: "画面旋转", desc: "", key: "k_rotate", kind: Kind::Info("R") },
    Row { tab: SettingsTab::Keys, group: "倍速", label: "倍数快进", desc: "", key: "k_speed_up", kind: Kind::Info("C") },
    Row { tab: SettingsTab::Keys, group: "", label: "恢复 1 倍速", desc: "", key: "k_speed_one", kind: Kind::Info("Z") },
    Row { tab: SettingsTab::Keys, group: "", label: "自定义倍速", desc: "", key: "k_speed_custom", kind: Kind::Info("← / →  0.1x") },
    Row { tab: SettingsTab::Keys, group: "其他", label: "静音 / 恢复", desc: "", key: "k_mute", kind: Kind::Info("M") },
    Row { tab: SettingsTab::Keys, group: "", label: "全屏 / 退出全屏", desc: "", key: "k_fullscreen", kind: Kind::Info("F") },
   Row { tab: SettingsTab::Keys, group: "", label: "截图保存", desc: "", key: "k_shot", kind: Kind::Info("W") },
];

/// Row id of a settings key, for the app to read and write the option.
pub fn row_index(key: &str) -> Option<usize> {
    ROWS.iter().position(|r| r.key == key)
}

/// One entry of the playlist.
#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub path: String,
    pub name: String,
    pub duration: f64,
    /// Bytes on disk, for "按文件大小".
    pub size: u64,
    /// Last write time in seconds since the epoch, for "按修改时间".
    pub mtime: u64,
    /// When the entry was added, for "默认排序".
    pub added: u64,
    /// How far into the file playback got, 0..=1. Only the history uses it.
    pub progress: f32,
    /// When this history entry was last played, seconds since the epoch.
    pub played: u64,
}

impl Default for Item {
    fn default() -> Self {
        Self {
            path: String::new(),
            name: String::new(),
            duration: 0.0,
            size: 0,
            mtime: 0,
            added: 0,
            progress: 0.0,
            played: 0,
        }
    }
}

impl Item {
    pub fn new(path: impl Into<String>, name: impl Into<String>) -> Self {
        Self { path: path.into(), name: name.into(), ..Item::default() }
    }
}

/// Player state the controls show.
#[derive(Debug, Clone, PartialEq)]
pub struct State {
    pub has_file: bool,
    pub title: String,
    pub position: f64,
    pub duration: f64,
    pub paused: bool,
    pub volume: f64,
    pub muted: bool,
    pub fullscreen: bool,
    pub controls_visible: bool,
    pub remote: bool,
    pub pointer: Option<(f32, f32)>,
    pub dragging: Option<Target>,
    pub message: Option<String>,

    // Quark-style additions.
    pub panel: bool,
    pub tab: Tab,
    pub items: Vec<Item>,
    /// Recently played files, most recent first.
    pub history: Vec<Item>,
    /// Order the playlist is kept in.
    pub sort: SortKey,
    pub sort_asc: bool,
    /// The sort menu above the panel header is open.
    pub sort_open: bool,
    /// How the entries are drawn.
    pub view: ViewMode,
    /// Index into [`State::visible`] of the entry under the open context menu.
    pub ctx: Option<usize>,
    /// Where the context menu was opened, in window pixels.
    pub ctx_pos: (f32, f32),
    /// Nothing gets written to history or to the saved playlist.
    pub incognito: bool,
    /// Lists made by the user.
    pub playlists: Vec<Playlist>,
    /// Which list has its own sort menu open.
    pub pl_sort: Option<usize>,
    /// Which list has its "add" menu open.
    pub pl_add: Option<usize>,
    /// Which list is being renamed, and the text typed so far.
    pub pl_edit: Option<usize>,
    pub pl_edit_text: String,
    /// The entry being dragged on 我的播单 (list, item), and where it would land.
    pub pl_drag: Option<(usize, usize)>,
    pub pl_drop: Option<(usize, usize)>,
    /// Which tab the history tab returns to.
    pub hist_back: Tab,
    /// Index in `items` of the file being played.
    pub current: Option<usize>,
    pub favs: Vec<String>,
    pub scroll: f32,
    pub speed: f64,
    pub enhance: bool,
    pub cinema: bool,
    pub loop_mode: LoopMode,
   pub pinned: bool,
    pub volume_open: bool,
    pub toast: Option<String>,

    /// Which popup is open above the controls (never two at once).
    pub menu: Menu,
    /// Tab of the settings dialog.
    pub settings_tab: SettingsTab,
    /// Selected choice code of every row in [`ROWS`]; `0` means off for toggles.
    pub opts: Vec<u8>,
    /// The quality/sound popup shows the sound tab instead of the quality tab.
    pub sound_tab: bool,
    /// 0 = 至臻影音, 1 = 原画质.
    pub quality: u8,
    /// Index into the six sound presets; 5 is the neutral one.
    pub sound: u8,
    /// 0 / 1 / 2 = small / medium / large subtitle.
    pub sub_size: u8,
    pub sub_border: bool,
    /// `←` / `→` adjust the speed by 0.1x instead of seeking.
    pub speed_custom: bool,
    pub sub_visible: bool,
    pub resume_last: bool,
    pub hdr_on: bool,
    /// Window size (logical, list closed) the last session was closed at.
    pub last_width: f32,
    pub last_height: f32,

    /// Where screenshots go; empty means the system Pictures folder.
    pub shot_dir: String,

    /// The AI strip is open.
    pub ai_open: bool,
    /// Modules read from the editable list outside the exe.
    pub ai_rows: Vec<AiRow>,
    /// Where that list lives, shown at the foot of the AI strip.
    pub ai_path: String,
    /// The module started last, echoed in the strip for a moment.
    pub ai_last: Option<String>,
    /// The module whose context menu is open (index into [`State::ai_rows`]).
    pub ai_ctx: Option<usize>,
}

/// One module of the AI strip: a name and the line under it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct AiRow {
    pub name: String,
    pub desc: String,
}

impl Default for State {
    fn default() -> Self {
        Self {
            has_file: false,
            title: String::new(),
            position: 0.0,
            duration: 0.0,
            paused: false,
            volume: 100.0,
            muted: false,
            fullscreen: false,
            controls_visible: true,
            remote: false,
            pointer: None,
            dragging: None,
            message: None,
            panel: false,
            tab: Tab::Local,
            items: Vec::new(),
            history: Vec::new(),
            sort: SortKey::Added,
            sort_asc: true,
            sort_open: false,
            view: ViewMode::Preview,
            ctx: None,
            ctx_pos: (0.0, 0.0),
            incognito: false,
            playlists: Vec::new(),
            pl_sort: None,
            pl_add: None,
            pl_edit: None,
            pl_edit_text: String::new(),
            pl_drag: None,
            pl_drop: None,
            hist_back: Tab::Local,
            current: None,
            favs: Vec::new(),
            scroll: 0.0,
            speed: 1.0,
            enhance: false,
            cinema: false,
            loop_mode: LoopMode::Auto,
           pinned: false,
            volume_open: false,
            toast: None,
            menu: Menu::None,
            settings_tab: SettingsTab::Picture,
            opts: vec![0; ROWS.len()],
            sound_tab: false,
            quality: 1,
            sound: 5,
            sub_size: 1,
            sub_border: true,
            speed_custom: false,
            sub_visible: true,
            resume_last: true,
            hdr_on: false,
            last_width: 1280.0,
            last_height: 720.0,
            shot_dir: String::new(),
            ai_open: false,
            ai_rows: Vec::new(),
            ai_path: String::new(),
            ai_last: None,
            ai_ctx: None,
        }
    }
}

/// Something the pointer can act on.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Target {
    PlayPause,
    Prev,
    Next,
    Subtitle,
    Speed,
    Quality,
    Sound,
    Mute,
    Volume(f64),
    Settings,
    Loop,
   List,
    Fullscreen,
    Timeline(f64),
    Shot,
   WinPin,
    WinMin,
    WinMax,
    WinClose,
    PanelView,
    PanelSort,
    PanelHistory,
    PanelIncognito,
    /// One row of the sort menu: 0..=3 pick a key, 4..=5 pick the direction.
    SortRow(usize),
    /// A click outside the open sort menu: just close it.
    SortClose,
    /// A list header under 我的播单: expand or collapse it.
    FavList(usize),
    /// One of the four buttons on a hovered list header:
    /// 0 sort, 1 rename, 2 delete, 3 add.
    ListMore(usize, usize),
    /// One row of a list's own sort menu.
    ListSortRow(usize, usize),
    ListAddVideo(usize),
    ListAddFolder(usize),
    /// The round "+" button at the bottom right of 我的播单.
    NewList,
    /// One entry inside an expanded list.
    FavEntry(usize, usize),
    /// One row of the entry context menu:
    /// 0 play, 1 reveal in Explorer, 2 drop from the list, 3 delete the file.
    CtxRow(usize),
    /// A click anywhere outside the context menu.
    CtxClose,
    /// The two links of the empty playlist state.
    EmptyVideo,
    EmptyFolder,
    TabLocal,
    TabFav,
    /// Row of the visible list (index into [`State::visible`]).
    Item(usize),
    /// The star button of a visible row.
    Fav(usize),
    /// The X that leaves the 播放历史 page.
    HistoryClose,
    /// 播放历史: the button at the bottom right that empties the list.
    HistoryClear,
    TitleBar,

    /// 底栏的 AI 按钮：打开 / 关闭右侧的 AI 栏。
    Ai,
    /// AI 栏里的一个模块（索引与 [`State::ai_rows`] 对齐）。
    AiTool(usize),
    /// AI 栏右上角：重新读取 exe 外那份模块清单。
    AiReload,
    /// AI 栏最底下那行：打开清单文件本身去编辑。
    AiEdit,
    /// AI 栏头部 ↻ 左边那个 +：导入一个外部模块文件。
    AiAdd,
    /// AI 模块右键菜单的一行（0 编辑清单，1 删除这个模块）。
    AiMenuRow(usize),
    /// Click outside the module context menu: close it.
    AiMenuClose,

    /// A row of the open popup list (`Menu::Speed` … `Menu::Subs`).
    MenuRow(usize),
    /// One of the two tabs on the quality/sound popup.
    QualityTab(usize),
    /// Click outside a popup: close it without acting.
    MenuClose,
    /// Settings dialog: one of the six tabs.
    SettingsTabSel(usize),
    /// Settings dialog: close button.
    SettingsClose,
    /// Settings dialog: "恢复初始设置".
    SettingsReset,
    /// Settings dialog: pick option `1` of row `0` (index into [`ROWS`]).
    Opt(usize, usize),
    /// Settings dialog: flip the switch of row `0`.
    OptSwitch(usize),
    /// Settings dialog: press the button of row `0`.
    OptAction(usize),
}

impl State {
    /// The entries the panel is currently showing.
    pub fn list(&self) -> &[Item] {
        match self.tab {
            Tab::History => &self.history,
            Tab::Local | Tab::Fav => &self.items,
        }
    }

    /// Indices of [`State::list`] shown in the current tab.
    pub fn visible(&self) -> Vec<usize> {
        match self.tab {
            Tab::Local | Tab::History => (0..self.list().len()).collect(),
            // The 我的播单 tab draws its own rows now; nothing of `items` shows.
            Tab::Fav => Vec::new(),
        }
    }

    /// The lines of the 我的播单 tab: one per list, then the entries of the
    /// expanded ones.
    pub fn fav_rows(&self) -> Vec<FavRow> {
        let mut out = Vec::new();
        for (i, list) in self.playlists.iter().enumerate() {
            out.push(FavRow::List(i));
            if list.open {
                for j in 0..list.items.len() {
                    out.push(FavRow::Entry(i, j));
                }
            }
        }
        out
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }
    pub fn center_y(&self) -> f32 {
        self.y + self.h / 2.0
    }
    pub fn center_x(&self) -> f32 {
        self.x + self.w / 2.0
    }
}

/// Where everything sits, in physical pixels, for one window size and scale.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Layout {
    pub width: u32,
    pub height: u32,
    pub scale: f32,
    /// The stage (window minus the playlist panel).
    pub stage: Rect,
    pub bar: Rect,
    pub timeline: Rect,
    pub tcur: Rect,
    pub tdur: Rect,
    pub play: Rect,
    pub prev: Rect,
    pub next: Rect,
    pub subtitle: Rect,
    pub speed: Rect,
    pub quality: Rect,
    pub sound: Rect,
    pub pill: Rect,
    pub mute: Rect,
    pub vol_pop: Rect,
    pub settings: Rect,
    pub loop_btn: Rect,
   pub list_btn: Rect,
    pub fullscreen: Rect,
    /// Top strip: drag area plus the six window buttons.
    pub top: Rect,
    pub shot: Rect,
   pub win_pin: Rect,
    pub win_min: Rect,
    pub win_max: Rect,
    pub win_close: Rect,
    pub panel: Rect,
    pub panel_view: Rect,
    pub panel_sort: Rect,
    pub panel_history: Rect,
    pub panel_incognito: Rect,
    pub empty_icon: Rect,
    pub empty_video: Rect,
    pub empty_folder: Rect,
    pub tab_local: Rect,
    pub tab_fav: Rect,
    /// 播放历史: its "本地记录" heading and the X that leaves the page.
    pub hist_title: Rect,
    pub hist_close: Rect,
    /// 播放历史: the 清空历史 button in the panel's bottom right corner.
    pub hist_clear: Rect,
    pub list_area: Rect,
    pub row_h: f32,
    /// Row height of the plain text view.
    pub text_row_h: f32,
    pub thumb_w: f32,
    pub thumb_h: f32,
    pub card_w: f32,
    pub card_h: f32,
    pub card_gap: f32,
    /// The "+" that creates a playlist, bottom right of 我的播单.
    pub new_list: Rect,
    /// The AI strip on the right edge: the block, its header reload button and
    /// the module list inside it.
    pub ai: Rect,
    pub ai_btn: Rect,
    pub ai_reload: Rect,
    pub ai_add: Rect,
    pub ai_list: Rect,
    pub ai_row_h: f32,
}

impl Layout {
    /// Row height of the 我的播单 tab: list headers and their entries.
    pub fn fav_row_h(&self) -> f32 {
        46.0 * self.scale
    }

    /// The four buttons revealed on a hovered list header, right to left:
    /// sort, rename, delete, add.
    pub fn list_row_buttons(&self, row: Rect) -> [Rect; 4] {
        let s = self.scale;
        let b = 26.0 * s;
        let gap = 3.0 * s;
        let mut x = row.x + row.w - 10.0 * s;
        let mut out = [Rect { x: 0.0, y: 0.0, w: 0.0, h: 0.0 }; 4];
        for slot in out.iter_mut() {
            x -= b;
            *slot = Rect { x, y: row.center_y() - b / 2.0, w: b, h: b };
            x -= gap;
        }
        // Drawn right to left but named left to right: add, delete, rename, sort.
        out.reverse();
        out
    }

    /// A small menu hanging under `anchor`, with `n` rows.
    pub fn list_menu(&self, anchor: Rect, n: usize, w: f32, sep_at: usize) -> (Rect, Vec<Rect>) {
        let s = self.scale;
        let head = 8.0 * s;
        let rh = 34.0 * s;
        let sep = if sep_at < n { 9.0 * s } else { 0.0 };
        let h = head * 2.0 + rh * n as f32 + sep;
        let w = w.min(self.panel.w - 12.0 * s);
        let x = (anchor.x + anchor.w - w).clamp(self.panel.x + 6.0 * s, (self.panel.x + self.panel.w - w - 6.0 * s).max(self.panel.x + 6.0 * s));
        let y = (anchor.y + anchor.h + 2.0 * s).min((self.height as f32 - h - 6.0 * s).max(6.0 * s));
        let r = Rect { x, y, w, h };
        let mut rows = Vec::with_capacity(n);
        for i in 0..n {
            let extra = if i >= sep_at { sep } else { 0.0 };
            rows.push(Rect { x: r.x + 5.0 * s, y: r.y + head + rh * i as f32 + extra, w: r.w - 10.0 * s, h: rh - 2.0 * s });
        }
        (r, rows)
    }
}

impl Layout {
    /// The visible lines of the 我的播单 tab with their rectangles. The entry
    /// height follows the panel's view mode, so both drawing and hit-testing
    /// read the same geometry.
    pub fn fav_layout(&self, state: &State) -> Vec<(FavRow, Rect)> {
        let mut out = Vec::new();
        if self.panel.w <= 0.0 {
            return out;
        }
        let s = self.scale;
        let x = self.panel.x + 10.0 * s;
        let w = (self.panel.w - 20.0 * s).max(40.0);
        let head_h = self.fav_row_h();
        let mut y = self.list_area.y - state.scroll;
        let bottom = self.list_area.y + self.list_area.h;
        for (i, list) in state.playlists.iter().enumerate() {
            if y + head_h >= self.list_area.y && y <= bottom {
                out.push((FavRow::List(i), Rect { x: self.list_area.x, y, w: self.list_area.w, h: head_h }));
            }
            y += head_h;
            if !list.open {
                continue;
            }
            match state.view {
                ViewMode::Text => {
                    for j in 0..list.items.len() {
                        if y + self.text_row_h >= self.list_area.y && y <= bottom {
                            out.push((FavRow::Entry(i, j), Rect { x: self.list_area.x, y, w: self.list_area.w, h: self.text_row_h }));
                        }
                        y += self.text_row_h;
                    }
                    y += 4.0 * s;
                }
                ViewMode::Preview => {
                    for j in 0..list.items.len() {
                        if y + self.row_h >= self.list_area.y && y <= bottom {
                            out.push((FavRow::Entry(i, j), Rect { x: self.list_area.x, y, w: self.list_area.w, h: self.row_h }));
                        }
                        y += self.row_h;
                    }
                    y += 4.0 * s;
                }
                ViewMode::Grid => {
                    let gap = 8.0 * s;
                    let cw = ((w - gap) / 2.0).max(50.0);
                    let ch = cw * 9.0 / 16.0 + 32.0 * s;
                    for j in 0..list.items.len() {
                        let (r, c) = (j / 2, j % 2);
                        let rect = Rect {
                            x: x + c as f32 * (cw + gap),
                            y: y + r as f32 * (ch + gap),
                            w: cw,
                            h: ch,
                        };
                        if rect.y + rect.h >= self.list_area.y && rect.y <= bottom {
                            out.push((FavRow::Entry(i, j), rect));
                        }
                    }
                    let rows = list.items.len().div_ceil(2);
                    if rows > 0 {
                        y += rows as f32 * (ch + gap) + 4.0 * s;
                    }
                }
            }
        }
        out
    }

    /// Where one line of the 我的播单 tab sits, if it is on screen.
    pub fn fav_row_rect(&self, state: &State, want: FavRow) -> Option<Rect> {
        self.fav_layout(state).into_iter().find(|(r, _)| *r == want).map(|(_, r)| r)
    }

    /// The lines of the 播放历史 page: a group heading and then its entries.
    pub fn hist_layout(&self, state: &State) -> Vec<(Option<&'static str>, Option<usize>, Rect)> {
        let mut out = Vec::new();
        if self.panel.w <= 0.0 {
            return out;
        }
        let s = self.scale;
        let x = self.panel.x + 4.0 * s;
        let w = (self.panel.w - 8.0 * s).max(40.0);
        let head_h = 34.0 * s;
        let mut y = self.list_area.y - state.scroll;
        let bottom = self.list_area.y + self.list_area.h;
        let mut last = 9u8;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        for (i, it) in state.history.iter().enumerate() {
            let g = if it.played == 0 {
                2
            } else {
                let age = now.saturating_sub(it.played);
                if age < 86_400 { 0 } else if age < 172_800 { 1 } else { 2 }
            };
            if g != last {
                last = g;
                if y + head_h >= self.list_area.y && y <= bottom {
                    out.push((Some(HISTORY_GROUPS[g as usize]), None, Rect { x, y, w, h: head_h }));
                }
                y += head_h;
            }
            if y + self.row_h >= self.list_area.y && y <= bottom {
                out.push((None, Some(i), Rect { x, y, w, h: self.row_h }));
            }
            y += self.row_h;
        }
        out
    }
}

/// Headings of the 播放历史 page.
pub const HISTORY_GROUPS: [&str; 3] = ["今天", "昨天", "更早"];

impl Layout {
    pub fn new(width: u32, height: u32, scale: f32, panel_open: bool) -> Self {
        Self::sided(width, height, scale, panel_open, false)
    }

    /// As [`Layout::new`], with the playlist panel on the right or the left.
    pub fn sided(width: u32, height: u32, scale: f32, panel_open: bool, panel_left: bool) -> Self {
        Self::sided_ai(width, height, scale, panel_open, panel_left, false)
    }

    /// The full form: playlist side, and whether the AI strip is open.
    ///
    /// The AI strip always lives on the right edge. With the list on the right
    /// the two share that edge (one is closed before the other opens); with the
    /// list on the left they stand on opposite sides and the picture sits
    /// between them.
    pub fn sided_ai(
        width: u32,
        height: u32,
        scale: f32,
        panel_open: bool,
        panel_left: bool,
        ai_open: bool,
    ) -> Self {
        let s = scale.max(0.5);
        let (w, h) = (width as f32, height as f32);
        // A strip is content, not decoration: squeezed below its normal width
        // its cards and rows become unreadable columns. The AI strip therefore
        // takes its full width first and the picture area gives way, with the
        // list yielding next. Only when the window is smaller than the strip
        // plus a small picture floor is the strip itself cut down.
        let strip = PANEL_W * s;
        let floor = 160.0 * s;
        let ai_w = if ai_open { strip.min((w - floor).max(0.0)) } else { 0.0 };
        let panel_w = if panel_open { strip.min((w - ai_w - floor).max(0.0)) } else { 0.0 };
        let sw = (w - panel_w - ai_w).max(1.0);
        let m = 22.0 * s;

        let bar_h = (96.0 * s).min(h);
        let bar = Rect { x: 0.0, y: h - bar_h, w: sw, h: bar_h };
        let row2_y = h - 28.0 * s;
        let tl_y = h - 64.0 * s;

        let tw = 46.0 * s;
        let tcur = Rect { x: m, y: tl_y - 9.0 * s, w: tw, h: 18.0 * s };
        let tdur = Rect { x: sw - m - tw, y: tl_y - 9.0 * s, w: tw, h: 18.0 * s };
        let timeline = Rect {
            x: tcur.x + tw + 6.0 * s,
            y: tl_y - 9.0 * s,
            w: (tdur.x - 6.0 * s - (tcur.x + tw + 6.0 * s)).max(20.0),
            h: 18.0 * s,
        };

        let b = 34.0 * s;
        let gap = 5.0 * s;
        let play = Rect { x: m - 4.0 * s, y: row2_y - b / 2.0, w: b, h: b };
        let prev = Rect { x: play.x + b + gap, y: play.y, w: b, h: b };
        let next = Rect { x: prev.x + b + gap, y: play.y, w: b, h: b };

        // Right group, laid out right to left. Buttons that no longer fit a
        // narrow (vertical-video) window are dropped instead of overlapping.
        // A portrait window drops 字幕 and 画质/音效 on purpose so that every
        // other control still gets a place.
        // Judged on the picture area, not the window: the bar and every button
        // on it live inside `sw`, and a list (or the AI strip) standing beside
        // the picture must not make a portrait film look landscape.
        let portrait = h > sw;
        let icon = if portrait { 30.0 * s } else { 36.0 * s };
        let g = if portrait { 3.0 * s } else { 4.0 * s };
        let left_end = next.x + next.w;
        // A portrait window keeps a first tier that always shows — AI, 音量,
        // 播放列表, 全屏 — and lets 循环 / 设置 / 倍速 in only when the width
        // allows it. A landscape window has the room, so everything shows.
        let ai_btn_w = if portrait { 34.0 * s } else { 42.0 * s };
        let reserve = if portrait {
            // Never let an optional button sit on the AI button's seat.
            left_end + 8.0 * s + ai_btn_w + g
        } else {
            left_end + 200.0 * s
        };
        let mut x = sw - m;
        let mut right = |wd: f32, hgt: f32, required: bool| -> Rect {
            if !required && x - wd < reserve {
                return Rect { x: 0.0, y: 0.0, w: 0.0, h: 0.0 };
            }
            x -= wd;
            let r = Rect { x, y: row2_y - hgt / 2.0, w: wd, h: hgt };
            x -= g;
            r
        };
        let fullscreen = right(icon, icon, true);
        let list_btn = right(icon, icon, true);
        let loop_btn = right(icon, icon, false);
        let settings = right(icon, icon, false);
        let mute = right(if portrait { 30.0 * s } else { 34.0 * s }, icon, portrait);
        // 画质 / 音效 is the one block a portrait window gives up.
        let pill = if portrait {
            Rect { x: 0.0, y: 0.0, w: 0.0, h: 0.0 }
        } else {
            right(64.0 * s, 34.0 * s, false)
        };
        let quality = if pill.w > 0.0 {
            Rect { x: pill.x + 3.0 * s, y: pill.y + 2.0 * s, w: pill.w - 6.0 * s, h: pill.h / 2.0 - 2.0 * s }
        } else {
            Rect { x: 0.0, y: 0.0, w: 0.0, h: 0.0 }
        };
        let sound = if pill.w > 0.0 {
            Rect { x: pill.x + 3.0 * s, y: pill.center_y(), w: pill.w - 6.0 * s, h: pill.h / 2.0 - 2.0 * s }
        } else {
            Rect { x: 0.0, y: 0.0, w: 0.0, h: 0.0 }
        };
        let speed = right(if portrait { 40.0 * s } else { 42.0 * s }, icon, false);
        // 字幕 also steps aside in a portrait window.
        let subtitle = if portrait {
            Rect { x: 0.0, y: 0.0, w: 0.0, h: 0.0 }
        } else {
            right(42.0 * s, icon, false)
        };
        // AI 按钮 sits just left of 字幕; in a portrait window it is part of
        // the first tier and always has a place.
        let ai_btn = right(ai_btn_w, icon, portrait);
        let vol_pop = Rect {
            x: if mute.w > 0.0 { (mute.center_x() - 22.0 * s).max(2.0 * s) } else { (sw - 60.0 * s).max(2.0 * s) },
            y: row2_y - icon / 2.0 - 10.0 * s - 120.0 * s,
            w: 44.0 * s,
            h: 120.0 * s,
        };

        // Top strip.
        let top_h = (46.0 * s).min(h);
        let top = Rect { x: 0.0, y: 0.0, w: sw, h: top_h };
        let wb = 42.0 * s;
        let wh = 32.0 * s;
        let wy = (top_h - wh) / 2.0;
        let mut wx = sw - 4.0 * s;
        let mut winbtn = |wd: f32| -> Rect {
            wx -= wd;
            Rect { x: wx, y: wy, w: wd, h: wh }
        };
        let win_close = winbtn(wb);
        let win_max = winbtn(wb);
        let win_min = winbtn(wb);
        let win_pin = winbtn(wb);
       let shot = winbtn(wb);

        // Playlist panel.
        let panel = Rect { x: sw, y: 0.0, w: panel_w, h };
        let ph = 44.0 * s;
        let pb = 28.0 * s;
        let mut px = panel.x + panel_w - 10.0 * s;
        let mut header_btn = |wd: f32| -> Rect {
            px -= wd;
            let r = Rect { x: px, y: (ph - wd) / 2.0, w: wd, h: wd };
            px -= 4.0 * s;
            r
        };
        let panel_incognito = header_btn(pb);
        let panel_history = header_btn(pb);
        let panel_sort = header_btn(pb);
        let panel_view = header_btn(pb);
        // Cards are two per row; the geometry only depends on the panel width.
        let card_gap = 8.0 * s;
        let card_w = ((panel_w - 12.0 * s - card_gap) / 2.0).max(40.0 * s);
        let card_h = card_w * 9.0 / 16.0 + 36.0 * s;
        let tab_h = 34.0 * s;
        let tab_w = 62.0 * s;
        let tab_local = Rect { x: panel.x + 14.0 * s, y: ph + 4.0 * s, w: tab_w, h: tab_h };
        let tab_fav = Rect { x: tab_local.x + tab_w + 16.0 * s, y: tab_local.y, w: tab_w, h: tab_h };
        let hist_title = Rect { x: panel.x + 14.0 * s, y: tab_local.y, w: 120.0 * s, h: tab_h };
        let hb = 26.0 * s;
        let hist_close = Rect {
            x: panel.x + panel_w - 14.0 * s - hb,
            y: tab_local.y + (tab_h - hb) / 2.0,
            w: hb,
            h: hb,
        };
        let list_top = ph + tab_h + 12.0 * s;
        let list_area = Rect { x: panel.x, y: list_top, w: panel_w, h: (h - list_top).max(0.0) };
        // Empty state: one big folder-plus glyph and two clickable words.
        let empty_y = list_area.y + (list_area.h * 0.34).max(40.0 * s);
        let empty_icon = Rect {
            x: panel.x + (panel_w - 46.0 * s) / 2.0,
            y: empty_y,
            w: 46.0 * s,
            h: 46.0 * s,
        };
        let empty_video = Rect {
            x: panel.x + panel_w * 0.5 - 84.0 * s,
            y: empty_y + 74.0 * s,
            w: 52.0 * s,
            h: 22.0 * s,
        };
        let empty_folder = Rect { x: empty_video.x + 80.0 * s, y: empty_video.y, w: 60.0 * s, h: 22.0 * s };
        // The playlist "add" button sits in the bottom right corner.
        let nb = 36.0 * s;
        let new_list = Rect {
            x: panel.x + panel_w - 14.0 * s - nb,
            y: h - 14.0 * s - nb,
            w: nb,
            h: nb,
        };
        // 播放历史: 清空历史 sits in the same corner, as a wide pill.
        let hist_clear = Rect { x: panel.x + panel_w - 12.0 * s - 84.0 * s, y: h - 12.0 * s - 30.0 * s, w: 84.0 * s, h: 30.0 * s };

        // The AI strip, pinned to the right edge whatever side the list is on.
        let ai = Rect { x: sw + panel_w, y: 0.0, w: ai_w, h };
        let rb = 26.0 * s;
        let ai_reload = Rect { x: ai.x + ai_w - 10.0 * s - rb, y: (ph - rb) / 2.0, w: rb, h: rb };
        // The + that imports a module file sits just left of the ↻.
        let ai_add = Rect { x: ai_reload.x - 4.0 * s - rb, y: ai_reload.y, w: rb, h: rb };
        let ai_row_h = 84.0 * s;
        let ai_list = Rect {
            x: ai.x,
            y: ph + 6.0 * s,
            w: ai_w,
            h: (h - ph - 6.0 * s - 34.0 * s).max(0.0),
        };

        let mut l = Self {
            width,
            height,
            scale: s,
            stage: Rect { x: 0.0, y: 0.0, w: sw, h },
            bar,
            timeline,
            tcur,
            tdur,
            play,
            prev,
            next,
            subtitle,
            speed,
            quality,
            sound,
            pill,
            mute,
            vol_pop,
            settings,
            loop_btn,
           list_btn,
            fullscreen,
            top,
            shot,
           win_pin,
            win_min,
            win_max,
            win_close,
            panel,
            panel_view,
            panel_sort,
            panel_history,
            panel_incognito,
            empty_icon,
            empty_video,
            empty_folder,
            tab_local,
            tab_fav,
            hist_title,
            hist_close,
            hist_clear,
            list_area,
            row_h: 74.0 * s,
            text_row_h: 42.0 * s,
            thumb_w: 104.0 * s,
            thumb_h: 58.0 * s,
            card_w,
            card_h,
            card_gap,
            new_list,
            ai,
            ai_btn,
            ai_reload,
            ai_add,
            ai_list,
            ai_row_h,
        };
        if panel_left && panel_w > 0.0 {
            // The list sits on the left: the picture area — and every control
            // riding on it — slides right by exactly the panel width and keeps
            // its own arrangement. Window buttons stay in the top right, play
            // stays at the bottom left, the timeline still reads left to right:
            // only what lives inside the panel is mirrored, because the panel
            // itself is the mirror image it was on the right.
            let panel_was = l.panel.x;
            for r in [
                &mut l.stage,
                &mut l.bar,
                &mut l.timeline,
                &mut l.tcur,
                &mut l.tdur,
                &mut l.play,
                &mut l.prev,
                &mut l.next,
                &mut l.subtitle,
                &mut l.speed,
                &mut l.quality,
                &mut l.sound,
                &mut l.pill,
                &mut l.mute,
                &mut l.vol_pop,
                &mut l.settings,
                &mut l.loop_btn,
                &mut l.list_btn,
                &mut l.fullscreen,
                &mut l.top,
                &mut l.shot,
                &mut l.win_pin,
                &mut l.win_min,
                &mut l.win_max,
                &mut l.win_close,
            ] {
                r.x += panel_w;
            }
            // Then the panel block itself goes to the left edge, and everything
            // inside it flips about the panel's own axis — the window may have
            // an AI strip on its right, so `w_all` is not the mirror line.
            for r in [
                &mut l.panel_view,
                &mut l.panel_sort,
                &mut l.panel_history,
                &mut l.panel_incognito,
                &mut l.empty_icon,
                &mut l.empty_video,
                &mut l.empty_folder,
                &mut l.tab_local,
                &mut l.tab_fav,
                &mut l.hist_title,
                &mut l.hist_close,
                &mut l.hist_clear,
                &mut l.new_list,
            ] {
                let inside = r.x - panel_was;
                r.x = panel_w - inside - r.w;
            }
            l.panel.x = 0.0;
            // Entry rows are laid out from `list_area.x`, so the list itself
            // keeps reading left to right.
            l.list_area.x = l.panel.x;
        }
        l
    }

    /// True when `x` lies inside the playlist strip, whichever side it is on.
    pub fn in_panel(&self, x: f32) -> bool {
        self.panel.w > 0.0 && x >= self.panel.x && x <= self.panel.x + self.panel.w
    }

    /// The sort menu under the header button, plus its five rows.
    pub fn sort_menu(&self) -> Option<(Rect, Vec<Rect>)> {
        if self.panel.w <= 0.0 {
            return None;
        }
        let s = self.scale;
        let w = (196.0 * s).min(self.panel.w - 16.0 * s);
        let head = 8.0 * s;
        let rh = 34.0 * s;
        let sep = 9.0 * s;
        let h = head + rh * 6.0 + sep + 8.0 * s;
        let x = (self.panel_incognito.x + self.panel_incognito.w - w).max(self.panel.x + 8.0 * s);
        let y = self.panel_sort.y + self.panel_sort.h + 6.0 * s;
        let r = Rect { x, y, w, h };
        let mut rows = Vec::with_capacity(6);
        for i in 0..6 {
            let extra = if i >= 4 { sep } else { 0.0 };
            rows.push(Rect { x: r.x + 5.0 * s, y: r.y + head + rh * i as f32 + extra, w: r.w - 10.0 * s, h: rh - 2.0 * s });
        }
        Some((r, rows))
    }

    /// Cards of the grid view that are visible, as `(index, rect)`.
    pub fn cards(&self, count: usize, scroll: f32) -> Vec<(usize, Rect)> {        let mut out = Vec::new();
        if self.panel.w <= 0.0 || count == 0 {
            return out;
        }
        let step = self.card_h + 6.0 * self.scale;
        let first_row = (scroll / step).floor().max(0.0) as usize;
        let mut y = self.list_area.y - scroll % step;
        let mut i = first_row * 2;
        while i < count {
            for col in 0..2 {
                if i + col >= count {
                    break;
                }
                let x = self.panel.x + 6.0 * self.scale + col as f32 * (self.card_w + self.card_gap);
                let r = Rect { x, y, w: self.card_w, h: self.card_h };
                if r.y < self.list_area.y + self.list_area.h {
                    out.push((i + col, r));
                }
            }
            y += step;
            if y >= self.list_area.y + self.list_area.h {
                break;
            }
            i += 2;
        }
        out
    }

    /// Rect of an open list popup together with its row rects.
    pub fn popup(&self, menu: Menu, sound_tab: bool) -> Option<(Rect, Vec<Rect>)> {
        let s = self.scale;
        let (anchor, w, n, sep_at): (Rect, f32, usize, usize) = match menu {
            Menu::None | Menu::Settings => return None,
            Menu::Speed => (self.speed, 158.0 * s, 8, usize::MAX),
            Menu::Loop => (self.loop_btn, 236.0 * s, 7, 4),
            Menu::Subs => (self.subtitle, 176.0 * s, 5, usize::MAX),
            Menu::SubsStyle => (self.subtitle, 176.0 * s, 4, usize::MAX),
            Menu::Quality => (self.pill, 292.0 * s, if sound_tab { 6 } else { 2 }, usize::MAX),
        };
        if anchor.w <= 0.0 {
            return None;
        }
        let head = if menu == Menu::Quality { 36.0 * s } else { 8.0 * s };
        let rh = if menu == Menu::Quality { 33.0 * s } else { 37.0 * s };
        let sep = if sep_at == usize::MAX { 0.0 } else { 10.0 * s };
        let h = head + rh * n as f32 + sep + 8.0 * s;
        let lo = self.stage.x + 4.0 * s;
        let hi = (self.stage.x + self.stage.w - w - 6.0 * s).max(lo);
        let x = (anchor.x + anchor.w - w).clamp(lo, hi);
        let y = (self.bar.y - 4.0 * s - h).max(4.0 * s);
        let r = Rect { x, y, w, h };
        let mut rows = Vec::with_capacity(n);
        for i in 0..n {
            let extra = if i >= sep_at { sep } else { 0.0 };
            rows.push(Rect { x: r.x + 5.0 * s, y: r.y + head + rh * i as f32 + extra, w: r.w - 10.0 * s, h: rh - 2.0 * s });
        }
        Some((r, rows))
    }

    /// The two half-width tabs on top of the quality/sound popup.
    pub fn popup_tabs(&self, r: Rect) -> [Rect; 2] {
        let s = self.scale;
        let w = (r.w - 16.0 * s) / 2.0;
        [
            Rect { x: r.x + 8.0 * s, y: r.y + 7.0 * s, w, h: 27.0 * s },
            Rect { x: r.x + 8.0 * s + w, y: r.y + 7.0 * s, w, h: 27.0 * s },
        ]
    }

    /// The settings dialog.
    pub fn dialog(&self) -> Rect {
        let s = self.scale;
        let w = (620.0 * s).min(self.stage.w - 36.0 * s).max(340.0 * s);
        let h = (520.0 * s).min(self.height as f32 - 28.0 * s).max(280.0 * s);
        Rect {
            x: self.stage.x + (self.stage.w - w) / 2.0,
            y: ((self.height as f32 - h) / 2.0).max(6.0 * s),
            w,
            h,
        }
    }

    pub fn dialog_tab(&self, i: usize) -> Rect {
        let (d, s) = (self.dialog(), self.scale);
        Rect { x: d.x + 12.0 * s, y: d.y + 52.0 * s + i as f32 * 41.0 * s, w: 118.0 * s, h: 35.0 * s }
    }

    pub fn dialog_close(&self) -> Rect {
        let (d, s) = (self.dialog(), self.scale);
        Rect { x: d.x + d.w - 40.0 * s, y: d.y + 10.0 * s, w: 28.0 * s, h: 28.0 * s }
    }

    pub fn dialog_reset(&self) -> Rect {
        let (d, s) = (self.dialog(), self.scale);
        Rect { x: d.x + 12.0 * s, y: d.y + d.h - 42.0 * s, w: 118.0 * s, h: 30.0 * s }
    }

    /// Rows of one settings tab: `(row id, block rect, option rects)`.
    pub fn dialog_rows(&self, tab: SettingsTab) -> Vec<(usize, Rect, Vec<Rect>)> {
        let (d, s) = (self.dialog(), self.scale);
        let x = d.x + 146.0 * s;
        let w = d.w - 146.0 * s - 20.0 * s;
        let mut y = d.y + 50.0 * s;
        let mut prev = "\u{0}";
        let mut out = Vec::new();
        for (i, row) in ROWS.iter().enumerate().filter(|(_, r)| r.tab == tab) {
            let mut head = 0.0;
            if !row.group.is_empty() && row.group != prev && row.group != row.label {
                head = 25.0 * s;
            }
            prev = row.group;
            let n = match row.kind {
                Kind::Choice(c) => c.len(),
                _ => 0,
            };
            let per = if n <= 4 { 4 } else { 3 };
            let lines = if n == 0 { 0 } else { n.div_ceil(per) };
            let opt_h = lines as f32 * 25.0 * s;
            let body = match (&row.kind, row.desc.is_empty()) {
                (Kind::Choice(_), _) => 21.0 * s + opt_h + if row.desc.is_empty() { 0.0 } else { 15.0 * s } + 5.0 * s,
                (_, true) => 25.0 * s,
                (_, false) => 40.0 * s,
            };
            let rect = Rect { x, y: y + head, w, h: body };
            let mut opts = Vec::with_capacity(n);
            if n > 0 {
                let ow = w / per as f32;
                for k in 0..n {
                    let line = k / per;
                    let col = k % per;
                    opts.push(Rect {
                        x: x + col as f32 * ow,
                        y: rect.y + 21.0 * s + line as f32 * 25.0 * s,
                        w: ow,
                        h: 24.0 * s,
                    });
                }
            }
            out.push((i, rect, opts));
            y += head + body + 2.0 * s;
        }
        out
    }

    /// Rows of the playlist that are visible, as `(index, rect)`.
    pub fn rows(&self, count: usize, scroll: f32, row_h: f32) -> Vec<(usize, Rect)> {
        let mut out = Vec::new();
        if self.panel.w <= 0.0 || count == 0 {
            return out;
        }
        let first = (scroll / row_h).floor().max(0.0) as usize;
        let mut y = self.list_area.y - scroll % row_h;
        for i in first..count {
            if y >= self.list_area.y + self.list_area.h {
                break;
            }
            out.push((i, Rect { x: self.panel.x + 6.0 * self.scale, y, w: self.panel.w - 12.0 * self.scale, h: row_h }));
            y += row_h;
        }
        out
    }

    /// The entry context menu at `pos`, plus its four rows.
    pub fn context_menu(&self, pos: (f32, f32)) -> (Rect, Vec<Rect>) {
        let s = self.scale;
        let w = 182.0 * s;
        let rh = 34.0 * s;
        // A hair of padding so the first row does not touch the border.
        let head = 6.0 * s;
        let h = head * 2.0 + rh * 4.0;
        let (px, py) = pos;
        let x = px.min((self.panel.x + self.panel.w - w - 6.0 * s).max(self.panel.x + 6.0 * s));
        let y = py.min((self.height as f32 - h - 6.0 * s).max(6.0 * s)).max(6.0 * s);
        let r = Rect { x, y, w, h };
        let mut rows = Vec::with_capacity(4);
        for i in 0..4 {
            rows.push(Rect { x: r.x + 5.0 * s, y: r.y + head + rh * i as f32, w: r.w - 10.0 * s, h: rh - 2.0 * s });
        }
        (r, rows)
    }

    /// The AI module context menu at `pos`, plus its two rows.
    pub fn ai_menu(&self, pos: (f32, f32)) -> (Rect, Vec<Rect>) {
        let s = self.scale;
        let w = 190.0 * s;
        let rh = 34.0 * s;
        let head = 6.0 * s;
        let h = head * 2.0 + rh * 2.0;
        let (px, py) = pos;
        // Anchored inside the strip it was opened from.
        let host = if self.ai.w > 0.0 { self.ai } else { self.panel };
        let lo = host.x + 6.0 * s;
        let hi = (host.x + host.w - w - 6.0 * s).max(lo);
        let x = px.clamp(lo, hi);
        let y = py.min((self.height as f32 - h - 6.0 * s).max(6.0 * s)).max(6.0 * s);
        let r = Rect { x, y, w, h };
        let mut rows = Vec::with_capacity(2);
        for i in 0..2 {
            rows.push(Rect { x: r.x + 5.0 * s, y: r.y + head + rh * i as f32, w: r.w - 10.0 * s, h: rh - 2.0 * s });
        }
        (r, rows)
    }

    /// What the pointer at (x, y) would act on.
    pub fn hit(&self, x: f32, y: f32, state: &State) -> Option<Target> {
        let popup_open = state.menu.is_open();

        // An open context menu is modal for the panel.
        if state.ctx.is_some() {
            let (m, rows) = self.context_menu(state.ctx_pos);
            if m.contains(x, y) {
                for (i, row) in rows.iter().enumerate() {
                    if row.contains(x, y) {
                        return Some(Target::CtxRow(i));
                    }
                }
                return None;
            }
            return Some(Target::CtxClose);
        }

        // So is the module menu inside the AI strip.
        if state.ai_ctx.is_some() {
            let (m, rows) = self.ai_menu(state.ctx_pos);
            if m.contains(x, y) {
                for (i, row) in rows.iter().enumerate() {
                    if row.contains(x, y) {
                        return Some(Target::AiMenuRow(i));
                    }
                }
                return None;
            }
            return Some(Target::AiMenuClose);
        }

        // The settings dialog owns the whole window while it is open.
        if state.menu == Menu::Settings {
            let d = self.dialog();
            if d.contains(x, y) {
                if self.dialog_close().contains(x, y) {
                    return Some(Target::SettingsClose);
                }
                if self.dialog_reset().contains(x, y) {
                    return Some(Target::SettingsReset);
                }
                for i in 0..SettingsTab::ALL.len() {
                    if self.dialog_tab(i).contains(x, y) {
                        return Some(Target::SettingsTabSel(i));
                    }
                }
                for (idx, r, opts) in self.dialog_rows(state.settings_tab) {
                    if !r.contains(x, y) {
                        continue;
                    }
                    for (k, o) in opts.iter().enumerate() {
                        if o.contains(x, y) {
                            return Some(Target::Opt(idx, k));
                        }
                    }
                    return match ROWS[idx].kind {
                        Kind::Choice(_) => None,
                        Kind::Toggle => Some(Target::OptSwitch(idx)),
                        Kind::Action(_) | Kind::Folder => Some(Target::OptAction(idx)),
                        Kind::Info(_) => None,
                    };
                }
                return None;
            }
            return Some(Target::MenuClose);
        }

        // Popup lists sit above the controls.
        if popup_open {
            if let Some((r, rows)) = self.popup(state.menu, state.sound_tab) {
                if r.contains(x, y) {
                    if state.menu == Menu::Quality {
                        for (i, t) in self.popup_tabs(r).iter().enumerate() {
                            if t.contains(x, y) {
                                return Some(Target::QualityTab(i));
                            }
                        }
                    }
                    for (i, row) in rows.iter().enumerate() {
                        if row.contains(x, y) {
                            return Some(Target::MenuRow(i));
                        }
                    }
                    return None;
                }
            }
        }

        if self.ai.w > 0.0 && self.ai.contains(x, y) {
            if self.ai_reload.contains(x, y) {
                return Some(Target::AiReload);
            }
            if self.ai_add.contains(x, y) {
                return Some(Target::AiAdd);
            }
            // The foot of the strip is the path of the module list: clicking it
            // opens that file in the editor.
            if y >= self.ai.y + self.ai.h - 34.0 * self.scale {
                return Some(Target::AiEdit);
            }
            if self.ai_list.contains(x, y) {
                let i = ((y - self.ai_list.y) / self.ai_row_h).max(0.0) as usize;
                return Some(Target::AiTool(i));
            }
            return None;
        }

        if self.in_panel(x) {
            // An open sort menu takes the click that lands outside it, so it
            // closes on the first click anywhere else.
            if state.sort_open {
                if let Some((m, rows)) = self.sort_menu()
                    && m.contains(x, y)
                {
                    for (i, r) in rows.iter().enumerate() {
                        if r.contains(x, y) {
                            return Some(Target::SortRow(i));
                        }
                    }
                    return None;
                }
                return Some(Target::SortClose);
            }
            // The empty-state links only exist while the list really is empty;
            // otherwise they would swallow clicks meant for the entries behind
            // them. 我的播单 never uses them — it has its own empty state.
            let empty = state.tab == Tab::Local && state.visible().is_empty();
            let mut buttons = vec![
                (self.panel_view, Target::PanelView),
                (self.panel_sort, Target::PanelSort),
                (self.panel_history, Target::PanelHistory),
                (self.panel_incognito, Target::PanelIncognito),
            ];
            if state.tab == Tab::History {
                buttons.push((self.hist_close, Target::HistoryClose));
                buttons.push((self.hist_clear, Target::HistoryClear));
            } else {
                buttons.push((self.tab_local, Target::TabLocal));
                buttons.push((self.tab_fav, Target::TabFav));
            }
            if empty {
                buttons.push((self.empty_video, Target::EmptyVideo));
                buttons.push((self.empty_folder, Target::EmptyFolder));
            }
            for (r, t) in buttons {
                if r.contains(x, y) {
                    return Some(t);
                }
            }
            // 我的播单: lists, their entries, and the menus of a single list.
            if state.tab == Tab::Fav {
                if let Some(i) = state.pl_sort
                    && let Some(row) = self.fav_row_rect(state, FavRow::List(i))
                {
                    let (m, rows) = self.list_menu(row, Playlist::SORT.len(), 176.0 * self.scale, 5);
                    if m.contains(x, y) {
                        for (k, r) in rows.iter().enumerate() {
                            if r.contains(x, y) {
                                return Some(Target::ListSortRow(i, k));
                            }
                        }
                        return None;
                    }
                    return Some(Target::SortClose);
                }
                if let Some(i) = state.pl_add
                    && let Some(row) = self.fav_row_rect(state, FavRow::List(i))
                {
                    let (m, rows) = self.list_menu(row, 2, 148.0 * self.scale, usize::MAX);
                    if m.contains(x, y) {
                        for (k, r) in rows.iter().enumerate() {
                            if r.contains(x, y) {
                                return Some(if k == 0 {
                                    Target::ListAddVideo(i)
                                } else {
                                    Target::ListAddFolder(i)
                                });
                            }
                        }
                        return None;
                    }
                    return Some(Target::SortClose);
                }
                if self.new_list.contains(x, y) && self.list_area.contains(x, y) {
                    return Some(Target::NewList);
                }
                if self.list_area.contains(x, y) {
                    for (row, r) in self.fav_layout(state) {
                        if !r.contains(x, y) {
                            continue;
                        }
                        return match row {
                            FavRow::List(li) => {
                                for (k, b) in self.list_row_buttons(r).iter().enumerate() {
                                    if b.contains(x, y) {
                                        return Some(Target::ListMore(li, k));
                                    }
                                }
                                Some(Target::FavList(li))
                            }
                            FavRow::Entry(li, j) => Some(Target::FavEntry(li, j)),
                        };
                    }
                }
                return None;
            }
            // 播放历史: group headings and their rows.
            if state.tab == Tab::History {
                for (group, index, r) in self.hist_layout(state) {
                    if !r.contains(x, y) {
                        continue;
                    }
                    return match (group, index) {
                        (Some(_), _) => None,
                        (None, Some(i)) => Some(Target::Item(i)),
                        _ => None,
                    };
                }
                return None;
            }
            if self.list_area.contains(x, y) {
                let count = state.visible().len();
                let spots = match state.view {
                    ViewMode::Grid => self.cards(count, state.scroll),
                    ViewMode::Preview => self.rows(count, state.scroll, self.row_h),
                    ViewMode::Text => self.rows(count, state.scroll, self.text_row_h),
                };
                for (i, r) in spots {
                    if r.contains(x, y) {
                        if state.view == ViewMode::Preview {
                            let star = Rect {
                                x: r.x + r.w - 26.0 * self.scale,
                                y: r.center_y() - 9.0 * self.scale,
                                w: 18.0 * self.scale,
                                h: 18.0 * self.scale,
                            };
                            if star.contains(x, y) {
                                return Some(Target::Fav(i));
                            }
                        }
                        return Some(Target::Item(i));
                    }
                }
            }
            return None;
        }
        for (r, t) in [
            (self.win_close, Target::WinClose),
            (self.win_max, Target::WinMax),
            (self.win_min, Target::WinMin),
            (self.win_pin, Target::WinPin),
           (self.shot, Target::Shot),
        ] {
            if r.contains(x, y) {
                return Some(t);
            }
        }
        if self.top.contains(x, y) {
            return Some(Target::TitleBar);
        }
        for (r, t) in [
            (self.play, Target::PlayPause),
            (self.prev, Target::Prev),
            (self.next, Target::Next),
            (self.subtitle, Target::Subtitle),
            (self.ai_btn, Target::Ai),
            (self.speed, Target::Speed),
            (self.quality, Target::Quality),
            (self.sound, Target::Sound),
            (self.mute, Target::Mute),
            (self.settings, Target::Settings),
            (self.loop_btn, Target::Loop),
           (self.list_btn, Target::List),
            (self.fullscreen, Target::Fullscreen),
        ] {
            if r.w > 0.0 && r.contains(x, y) {
                return Some(t);
            }
        }
        // The slider only takes clicks while it is showing. It is a 44×120 slab
        // sitting above the speaker, so a standing hit test would swallow every
        // click in that patch of video.
        if (state.volume_open || matches!(state.dragging, Some(Target::Volume(_))))
            && self.vol_pop.contains(x, y)
        {
            return Some(Target::Volume(self.volume_fraction(y)));
        }
        if self.timeline.contains(x, y) {
            return Some(Target::Timeline(self.timeline_fraction(x)));
        }
        if popup_open {
            return Some(Target::MenuClose);
        }
        None
    }

    pub fn timeline_fraction(&self, x: f32) -> f64 {
        fraction(x, self.timeline)
    }

    /// 0 at the bottom of the vertical slider, 1 at the top.
    pub fn volume_fraction(&self, y: f32) -> f64 {
        let r = self.vol_pop;
        if r.h <= 0.0 {
            0.0
        } else {
            (1.0 - (y - r.y) as f64 / r.h as f64).clamp(0.0, 1.0)
        }
    }

    /// x of the playhead for a 0..=1 progress value.
    pub fn progress_x(&self, progress: f32) -> f32 {
        self.timeline.x + progress.clamp(0.0, 1.0) * self.timeline.w
    }

    pub fn over_controls(&self, x: f32, y: f32) -> bool {
        self.bar.contains(x, y)
            || (self.panel.w > 0.0 && self.panel.contains(x, y))
            || self.top.contains(x, y)
    }

    pub fn max_scroll(&self, count: usize) -> f32 {
        (count as f32 * self.row_h - self.list_area.h).max(0.0)
    }

    /// Height of the 我的播单 page in the current view mode, for scrolling.
    pub fn fav_content_height(&self, state: &State) -> f32 {
        let s = self.scale;
        let head = self.fav_row_h();
        let mut y = 0.0;
        for list in &state.playlists {
            y += head;
            if !list.open {
                continue;
            }
            match state.view {
                ViewMode::Text => y += list.items.len() as f32 * self.text_row_h + 4.0 * s,
                ViewMode::Preview => y += list.items.len() as f32 * self.row_h + 4.0 * s,
                ViewMode::Grid => {
                    let gap = 8.0 * s;
                    let w = (self.panel.w - 20.0 * s).max(40.0);
                    let cw = ((w - gap) / 2.0).max(50.0);
                    let ch = cw * 9.0 / 16.0 + 32.0 * s;
                    let rows = list.items.len().div_ceil(2);
                    y += rows as f32 * (ch + gap) + 4.0 * s;
                }
            }
        }
        y
    }

    /// Maximum scroll of the 我的播单 page.
    pub fn fav_max_scroll(&self, state: &State) -> f32 {
        (self.fav_content_height(state) - self.list_area.h).max(0.0)
    }

    /// Height of the 播放历史 page, for scrolling.
    pub fn hist_content_height(&self, state: &State) -> f32 {
        (state.history.len() as f32) * self.row_h + 34.0 * self.scale * 3.0
    }
}

fn fraction(x: f32, r: Rect) -> f64 {
    if r.w <= 0.0 { 0.0 } else { (((x - r.x) / r.w) as f64).clamp(0.0, 1.0) }
}

/// `mm:ss`, or `h:mm:ss` when `hours` is set.
pub fn format_time(seconds: f64, hours: bool) -> String {
    let t = if seconds.is_finite() && seconds > 0.0 { seconds.floor() as u64 } else { 0 };
    let (h, m, s) = (t / 3600, (t / 60) % 60, t % 60);
    if hours { format!("{h}:{m:02}:{s:02}") } else { format!("{m:02}:{s:02}") }
}

/// What a playlist row says under the file name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowStatus {
    Unplayed,
    Playing,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ViewRow {
    pub path: String,
    pub name: String,
    pub badge: String,
    pub status: RowStatus,
    pub active: bool,
    pub fav: bool,
}

/// Everything [`paint`] draws, quantised to what can change pixels.
#[derive(Debug, Clone, PartialEq)]
pub struct View {
    pub layout: Layout,
    pub controls: bool,
    pub remote: bool,
    pub has_file: bool,
    pub paused: bool,
    pub title: String,
    pub cur_text: String,
    pub dur_text: String,
    pub progress_px: u32,
    pub volume_px: u32,
    pub vol_open: bool,
    pub muted: bool,
    pub fullscreen: bool,
    pub panel: bool,
    pub tab: Tab,
    pub rows: Vec<ViewRow>,
    pub scroll_offset: f32,
    pub hover: Option<Target>,
    pub preview: Option<(u32, String)>,
    pub speed_label: String,
    pub speed: f64,
    pub enhance: bool,
    pub cinema: bool,
    pub loop_mode: LoopMode,
   pub pinned: bool,
    pub message: Option<String>,
    pub toast: Option<String>,
    /// Open popup and its contents.
    pub menu: Menu,
    pub settings_tab: SettingsTab,
    pub sound_tab: bool,
    pub quality: u8,
    pub sound: u8,
    pub sub_size: u8,
    pub sub_border: bool,
    pub opts: Vec<u8>,
    pub shot_dir: String,
    pub sub_visible: bool,
    pub resume_last: bool,
    pub speed_custom: bool,
    pub sort: SortKey,
    pub sort_asc: bool,
    pub sort_open: bool,
    pub view: ViewMode,
    pub incognito: bool,
    /// Entry context menu: its rows, when one is open.
    pub ctx_menu: Option<(Rect, Vec<Rect>)>,
    /// The open AI module context menu.
    pub ai_ctx_menu: Option<(Rect, Vec<Rect>)>,
    /// 我的播单: its rows, and the rectangle each one occupies.
    pub fav: Vec<ViewFavRow>,
    pub fav_rects: Vec<Rect>,
    /// The entry being dragged, and where it would land.
    pub pl_drag: Option<(usize, usize)>,
    pub pl_drop: Option<(usize, usize)>,
    /// 播放历史: group headings and their rows, all positioned.
    pub hist: Vec<ViewHistRow>,
    /// A single list's sort menu, and its "add" menu.
    pub pl_sort: Option<(Rect, Vec<Rect>)>,
    pub pl_add: Option<(Rect, Vec<Rect>)>,
    /// Sort row and direction of the list whose menu is open.
    pub pl_sort_row: u8,
    pub pl_asc: bool,
    /// Text being typed while a list is renamed.
    pub pl_editing: bool,
    pub pl_edit_text: String,
    /// The AI strip: open or not, its modules, and where the list file lives.
    pub ai_open: bool,
    pub ai_rows: Vec<AiRow>,
    pub ai_path: String,
    /// Name of the module run last, shown while it may still be working.
    pub ai_last: Option<String>,
}

/// One line of the 播放历史 page: a group heading, or an entry of it.
#[derive(Debug, Clone, PartialEq)]
pub struct ViewHistRow {
    pub group: Option<&'static str>,
    pub index: Option<usize>,
    pub name: String,
    pub path: String,
    pub badge: String,
    /// 已播完 / 已播放 N%.
    pub status: String,
    pub active: bool,
    pub rect: Rect,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ViewFavRow {
    List {
        index: usize,
        name: String,
        count: usize,
        open: bool,
        editing: bool,
    },
    Entry {
        list: usize,
        item: usize,
        row: ViewRow,
    },
}

impl View {
    pub fn new(state: &State, layout: Layout) -> Self {
        let duration = if state.duration.is_finite() && state.duration > 0.0 { state.duration } else { 0.0 };
        let hours = duration >= 3600.0;
        let progress = if duration > 0.0 { (state.position / duration).clamp(0.0, 1.0) } else { 0.0 };
        let visible = state.visible();
        let rows: Vec<ViewRow> = visible
            .iter()
            .filter_map(|&i| state.list().get(i))
            .map(|it| view_row(state, it))
            .collect();
        // 我的播单: rows and their rectangles come from the same walk, so an
        // entry scrolled out of sight can never shift the ones that are visible.
        let (fav, fav_rects): (Vec<ViewFavRow>, Vec<Rect>) = if state.tab == Tab::Fav {
            let mut rows = Vec::new();
            let mut rects = Vec::new();
            for (kind, rect) in layout.fav_layout(state) {
                match kind {
                    FavRow::List(i) => {
                        let Some(list) = state.playlists.get(i) else { continue };
                        let editing = state.pl_edit == Some(i);
                        rows.push(ViewFavRow::List {
                            index: i,
                            name: if editing && !state.pl_edit_text.is_empty() {
                                state.pl_edit_text.clone()
                            } else {
                                list.name.clone()
                            },
                            count: list.items.len(),
                            open: list.open,
                            editing,
                        });
                    }
                    FavRow::Entry(i, j) => {
                        let Some(it) = state.playlists.get(i).and_then(|l| l.items.get(j)) else { continue };
                        rows.push(ViewFavRow::Entry { list: i, item: j, row: view_row(state, it) });
                    }
                }
                rects.push(rect);
            }
            (rows, rects)
        } else {
            (Vec::new(), Vec::new())
        };
        let hist: Vec<ViewHistRow> = if state.tab == Tab::History {
            layout
                .hist_layout(state)
                .into_iter()
                .map(|(group, index, rect)| match index.and_then(|i| state.history.get(i).map(|it| (i, it))) {
                    Some((i, it)) => {
                        let pct = (it.progress * 100.0).round() as i32;
                        ViewHistRow {
                            group,
                            index: Some(i),
                            name: it.name.clone(),
                            path: it.path.clone(),
                            badge: if it.duration > 0.5 { format_time(it.duration, false) } else { String::new() },
                            status: if it.progress >= 0.98 {
                                "已播完".to_owned()
                            } else {
                                format!("已播放 {pct}%")
                            },
                            active: state.current.and_then(|c| state.items.get(c)).is_some_and(|x| x.path == it.path),
                            rect,
                        }
                    }
                    None => ViewHistRow {
                        group,
                        index: None,
                        name: String::new(),
                        path: String::new(),
                        badge: String::new(),
                        status: String::new(),
                        active: false,
                        rect,
                    },
                })
                .collect()
        } else {
            Vec::new()
        };
        let pl_sort = state.pl_sort.and_then(|i| {            let row = layout.fav_row_rect(state, FavRow::List(i))?;
            Some(layout.list_menu(row, Playlist::SORT.len(), 176.0 * layout.scale, 5))
        });
        let pl_add = state.pl_add.and_then(|i| {
            let row = layout.fav_row_rect(state, FavRow::List(i))?;
            Some(layout.list_menu(row, 2, 148.0 * layout.scale, usize::MAX))
        });
        let (pl_sort_row, pl_asc) = state
            .pl_sort
            .and_then(|i| state.playlists.get(i))
            .map(|l| (l.sort_row, l.asc))
            .unwrap_or((0, true));
        let target = state.dragging.or_else(|| state.pointer.and_then(|(x, y)| layout.hit(x, y, state)));
        let hover = match target {
            Some(t) if is_button(t) => Some(t),
            _ => None,
        };
        let preview = match (state.has_file && duration > 0.0, target, state.pointer) {
            (true, Some(Target::Timeline(f)), Some((x, _)))
                if row_index("preview").map(|i| state.opts.get(i).copied().unwrap_or(1) > 0).unwrap_or(true) =>
            {
                let x = x.clamp(layout.timeline.x, layout.timeline.x + layout.timeline.w);
                Some((x.round() as u32, format_time(f * duration, hours)))
            }
            _ => None,
        };
        let controls = state.controls_visible || !state.has_file;
        let progress_x = (layout.progress_x(progress as f32) - layout.timeline.x).max(0.0);
        Self {
            layout,
            controls,
            remote: state.remote,
            has_file: state.has_file,
            paused: state.paused,
            title: state.title.clone(),
            cur_text: format_time(state.position, hours),
            dur_text: format_time(duration, hours),
            progress_px: progress_x.round() as u32,
            volume_px: ((state.volume / 100.0).clamp(0.0, 1.0) * layout.vol_pop.h as f64).round() as u32,
            vol_open: state.volume_open,
            muted: state.muted,
            fullscreen: state.fullscreen,
            panel: state.panel,
            tab: state.tab,
            rows,
            scroll_offset: state.scroll,
            hover,
            preview,
            speed_label: if (state.speed - 1.0).abs() < 0.01 {
                "倍速".to_owned()
            } else {
                format!("{}×", trim_speed(state.speed))
            },
            speed: state.speed,
            enhance: state.enhance,
            cinema: state.cinema,
            loop_mode: state.loop_mode,
           pinned: state.pinned,
            message: state.message.clone(),
            toast: state.toast.clone(),
            menu: state.menu,
            settings_tab: state.settings_tab,
            sound_tab: state.sound_tab,
            quality: state.quality,
            sound: state.sound,
            sub_size: state.sub_size,
            sub_border: state.sub_border,
            opts: state.opts.clone(),
            shot_dir: state.shot_dir.clone(),
            sub_visible: state.sub_visible,
            resume_last: state.resume_last,
            speed_custom: state.speed_custom,
            sort: state.sort,
            sort_asc: state.sort_asc,
            sort_open: state.sort_open,
            view: state.view,
            incognito: state.incognito,
            ctx_menu: state.ctx.map(|_| layout.context_menu(state.ctx_pos)),
            ai_ctx_menu: state.ai_ctx.map(|_| layout.ai_menu(state.ctx_pos)),
            fav,
            fav_rects,
            hist,
            pl_drag: state.pl_drag,
            pl_drop: state.pl_drop,
            pl_sort,
            pl_add,
            pl_sort_row,
            pl_asc,
            pl_editing: state.pl_edit.is_some(),
            pl_edit_text: state.pl_edit_text.clone(),
            ai_open: state.ai_open,
            ai_rows: state.ai_rows.clone(),
            ai_path: state.ai_path.clone(),
            ai_last: state.ai_last.clone(),
        }
    }
}

/// One row of the playlist as [`paint`] wants it.
fn view_row(state: &State, it: &Item) -> ViewRow {
    let active = state.current.is_some_and(|c| state.items.get(c).is_some_and(|x| x.path == it.path));
    ViewRow {
        path: it.path.clone(),
        name: it.name.clone(),
        badge: if it.duration > 0.5 { format_time(it.duration, false) } else { String::new() },
        status: if active { RowStatus::Playing } else { RowStatus::Unplayed },
        active,
        fav: state.favs.iter().any(|f| f == &it.path),
    }
}

fn trim_speed(v: f64) -> String {    format!("{v:.2}").trim_end_matches('0').trim_end_matches('.').to_owned()
}

fn is_button(t: Target) -> bool {
    !matches!(
        t,
        Target::Timeline(_)
            | Target::Volume(_)
            | Target::TitleBar
            | Target::Item(_)
            | Target::Fav(_)
            | Target::CtxRow(_)
            | Target::CtxClose
    )
}

/// A premultiplied RGBA image placed at (x, y) in the window.
#[derive(Debug, Clone, PartialEq)]
pub struct Layer {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Draws the view into layers.
pub fn paint(view: &View, fonts: &Fonts, thumbs: &std::collections::HashMap<String, Thumb>) -> Vec<Layer> {
    draw::paint(view, fonts, thumbs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_times() {
        assert_eq!(format_time(0.0, false), "00:00");
        assert_eq!(format_time(65.9, false), "01:05");
        assert_eq!(format_time(3725.0, true), "1:02:05");
        assert_eq!(format_time(f64::NAN, false), "00:00");
        assert_eq!(format_time(-3.0, false), "00:00");
    }

    #[test]
    fn view_modes_cycle_and_the_entry_menu_hits() {
        assert_eq!(ViewMode::Text.next(), ViewMode::Preview);
        assert_eq!(ViewMode::Preview.next(), ViewMode::Grid);
        assert_eq!(ViewMode::Grid.next(), ViewMode::Text);
        assert_eq!(ViewMode::Text.next_label(), "切换预览视图");
        assert_eq!(ViewMode::Grid.next_label(), "切换列表视图");

        let l = Layout::new(1400, 800, 1.0, true);
        let mut st = State::default();
        st.items = vec![Item::new("C:/a.mp4".to_owned(), "a.mp4".to_owned())];
        st.ctx = Some(0);
        st.ctx_pos = (l.panel.x + 40.0, 200.0);
        let (m, rows) = l.context_menu(st.ctx_pos);
        assert_eq!(rows.len(), 4);
        assert!(m.x >= l.panel.x && m.x + m.w <= l.panel.x + l.panel.w + 0.5);
        for i in 0..4 {
            assert_eq!(l.hit(rows[i].center_x(), rows[i].center_y(), &st), Some(Target::CtxRow(i)));
        }
        assert_eq!(l.hit(10.0, 10.0, &st), Some(Target::CtxClose));
    }

    #[test]
    fn the_empty_state_only_catches_clicks_when_it_is_shown() {
        let l = Layout::new(1400, 800, 1.0, true);
        let mut st = State::default();
        // With a video in the list, its middle must belong to the rows, never
        // to the "add a video" words that sit at the same place.
        st.items = vec![Item::new("C:/a.mp4".to_owned(), "a.mp4".to_owned())];
        let (ex, ey) = (l.empty_video.center_x(), l.empty_video.center_y());
        assert_ne!(l.hit(ex, ey, &st), Some(Target::EmptyVideo));
        assert_ne!(l.hit(l.empty_folder.center_x(), l.empty_folder.center_y(), &st), Some(Target::EmptyFolder));
        // Once the list is empty again the words are clickable.
        st.items.clear();
        assert_eq!(l.hit(ex, ey, &st), Some(Target::EmptyVideo));
        assert_eq!(l.hit(l.empty_folder.center_x(), l.empty_folder.center_y(), &st), Some(Target::EmptyFolder));
        // 我的播单 has its own empty state and must not borrow these words.
        st.tab = Tab::Fav;
        assert_ne!(l.hit(ex, ey, &st), Some(Target::EmptyVideo));
    }

    #[test]
    fn a_playlist_row_counts_and_its_buttons_hit() {
        let l = Layout::new(1400, 800, 1.0, true);
        let mut st = State::default();
        st.tab = Tab::Fav;
        st.playlists = vec![
            Playlist { name: "11".to_owned(), open: true, ..Playlist::default() },
            Playlist { name: "二".to_owned(), ..Playlist::default() },
        ];
        st.playlists[0].items.push(Item::new("C:/a.mp4".to_owned(), "a.mp4".to_owned()));
        // Header, one entry, header.
        assert_eq!(st.fav_rows().len(), 3);
        let rows: Vec<Rect> = l.rows(3, 0.0, l.fav_row_h()).into_iter().map(|r| r.1).collect();
        let head = rows[0];
        assert_eq!(l.hit(head.x + 12.0, head.center_y(), &st), Some(Target::FavList(0)));
        let btns = l.list_row_buttons(head);
        for (k, b) in btns.iter().enumerate() {
            assert_eq!(l.hit(b.center_x(), b.center_y(), &st), Some(Target::ListMore(0, k)), "{k}");
        }
        assert_eq!(l.hit(l.new_list.center_x(), l.new_list.center_y(), &st), Some(Target::NewList));
        // The entry row plays its own file.
        let entry = rows[1];
        assert_eq!(l.hit(entry.x + 40.0, entry.center_y(), &st), Some(Target::FavEntry(0, 0)));
    }

    #[test]
    fn hit_testing_finds_the_buttons() {
        let l = Layout::new(1400, 800, 1.0, true);
        let st = State::default();
        for (r, want) in [
            (l.play, Target::PlayPause),
            (l.prev, Target::Prev),
            (l.next, Target::Next),
            (l.fullscreen, Target::Fullscreen),
            (l.list_btn, Target::List),
            (l.mute, Target::Mute),
            (l.win_close, Target::WinClose),
            (l.panel_view, Target::PanelView),
            (l.panel_sort, Target::PanelSort),
            (l.panel_history, Target::PanelHistory),
            (l.panel_incognito, Target::PanelIncognito),
            (l.tab_fav, Target::TabFav),
        ] {
            assert_eq!(l.hit(r.center_x(), r.center_y(), &st), Some(want), "{r:?}");
        }
        match l.hit(l.timeline.center_x(), l.timeline.center_y(), &st) {
            Some(Target::Timeline(f)) => assert!((f - 0.5).abs() < 0.05, "{f}"),
            other => panic!("{other:?}"),
        }
        assert_eq!(l.hit(400.0, 400.0, &st), None);
    }

    #[test]
    fn controls_do_not_overlap() {
        for (w, hgt, s) in [(960u32, 540u32, 1.0f32), (1280, 720, 1.0), (1920, 1080, 1.5), (3840, 2160, 2.0)] {
            let l = Layout::new(w, hgt, s, true);
            let rects = [
                l.play,
                l.prev,
                l.next,
                l.subtitle,
                l.speed,
                l.pill,
                l.mute,
                l.settings,
                l.loop_btn,
               l.list_btn,
                l.fullscreen,
            ];
            for (i, a) in rects.iter().enumerate() {
                for b in &rects[i + 1..] {
                    // A zero-width rect is a button that did not fit and is not drawn.
                    if a.w <= 0.0 || b.w <= 0.0 {
                        continue;
                    }
                    let overlap = a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h;
                    assert!(!overlap, "{a:?} overlaps {b:?} at {w}x{hgt}@{s}");
                }
            }
            if l.subtitle.w > 0.0 {
                assert!(l.next.x + l.next.w < l.subtitle.x, "the left group must not reach the right one");
            }
            assert!(l.fullscreen.x + l.fullscreen.w <= l.stage.w);
        }
    }

    #[test]
    fn popups_and_dialog_are_hit_testable() {
        let l = Layout::new(1480, 810, 1.0, true);

        // A list popup takes over whatever is under it.
        let st = State { menu: Menu::Speed, ..State::default() };
        let (r, rows) = l.popup(Menu::Speed, false).expect("speed popup");
        assert_eq!(rows.len(), 8);
        for (i, row) in rows.iter().enumerate() {
            assert_eq!(l.hit(row.center_x(), row.center_y(), &st), Some(Target::MenuRow(i)), "row {i}");
        }
        assert_eq!(l.hit(r.x + 2.0, r.y + 2.0, &st), None);

        // The settings dialog: tabs, a choice, a switch, the close button.
        let st = State { menu: Menu::Settings, ..State::default() };
        for i in 0..SettingsTab::ALL.len() {
            let t = l.dialog_tab(i);
            assert_eq!(l.hit(t.center_x(), t.center_y(), &st), Some(Target::SettingsTabSel(i)));
        }
        let c = l.dialog_close();
        assert_eq!(l.hit(c.center_x(), c.center_y(), &st), Some(Target::SettingsClose));
        let aspect = row_index("aspect").expect("aspect row");
        let (_, row, opts) = l
            .dialog_rows(SettingsTab::Picture)
            .into_iter()
            .find(|(i, _, _)| *i == aspect)
            .expect("the aspect row is on the picture tab");
        assert_eq!(opts.len(), 6);
        let o = opts[2];
        assert_eq!(l.hit(o.center_x(), o.center_y(), &st), Some(Target::Opt(aspect, 2)));
        assert_eq!(l.hit(row.x + 2.0, row.y + row.h - 2.0, &st), None);

        let mirror = row_index("mirror_h").expect("mirror row");
        let (_, sw, _) = l
            .dialog_rows(SettingsTab::Picture)
            .into_iter()
            .find(|(i, _, _)| *i == mirror)
            .expect("the mirror row is on the picture tab");
        assert_eq!(l.hit(sw.center_x(), sw.center_y(), &st), Some(Target::OptSwitch(mirror)));

        // Everything outside the dialog closes it instead of acting.
        assert_eq!(l.hit(20.0, 400.0, &st), Some(Target::MenuClose));

        // The volume slider reads bottom-up.
        let st = State { volume_open: true, ..State::default() };
        let v = l.vol_pop;
        assert!(l.volume_fraction(v.y + v.h) < 0.02);
        assert!(l.volume_fraction(v.y) > 0.98);
        match l.hit(v.center_x(), v.y + v.h - 4.0, &st) {
            Some(Target::Volume(f)) => assert!(f < 0.1, "{f}"),
            other => panic!("{other:?}"),
        }

        // While the slider is hidden its slab above the speaker must not eat
        // clicks meant for the video.
        let shut = State::default();
        assert!(!matches!(l.hit(v.center_x(), v.center_y(), &shut), Some(Target::Volume(_))));
        // Dragging keeps the slab live even if the pointer strays off it.
        let drag = State { dragging: Some(Target::Volume(0.0)), ..State::default() };
        assert!(matches!(l.hit(v.center_x(), v.center_y(), &drag), Some(Target::Volume(_))));
    }

    #[test]
    fn hidden_controls_paint_nothing_while_playing() {
        let layout = Layout::new(800, 450, 1.0, false);
        let state = State { has_file: true, duration: 60.0, controls_visible: false, ..State::default() };
        let empty = std::collections::HashMap::new();
        assert!(paint(&View::new(&state, layout), &Fonts::none(), &empty).is_empty());
    }
}
