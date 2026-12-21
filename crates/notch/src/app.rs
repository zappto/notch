//! The island's own state for A4: hover, dwell, spring, and what to draw.
//!
//! Time is a parameter (monotonic seconds); the platform supplies it. Nothing
//! here knows about Wayland.

use crate::services::adzan;
use crate::services::bluetooth;
use crate::services::downloader;
use crate::services::geocode;
use crate::services::lyrics::{self as lyrics_service, TrackQuery};
use crate::services::markets as markets_service;
use crate::services::media::{self as media_service, Artwork, Controls, MediaSession, Playback};
use crate::services::trayhost;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::sync::Arc;

use notch_core::data::audio::Volume;
use notch_core::data::downloads::{self as downloads_data, Job, Mode as DownloadMode, State};
use notch_core::data::notice::{self as notice_data, Notice, Said};
use notch_core::data::tray::{HostItem, MenuRow};
use notch_core::datetime::{days_from_civil, Local};
use notch_core::geom::{palette, Color, Point, Rect};
use notch_core::lrc::{Cue, Lyrics};
use notch_core::markets as markets_data;
use notch_core::pomodoro::{Phase, PhaseEnded, Pomodoro, PomodoroSnapshot};
use notch_core::prayer::{self as prayer_data, Place, PlaceList, Site};
use notch_core::timeline::{LyricClock, PendingSeek, Timeline};
use notch_core::todo::{Task, TaskList, MAX_TASK_LEN};
use notch_diorama::{Badge, Clock, Moment, View};
use notch_render::skia::LayerFit;
use notch_render::SkiaCanvas;
use notch_ui::activities;
use notch_ui::canvas::{Canvas, Image};
use notch_ui::island::{
    Activity, Geom, HitMask, HoverState, HudKind, Mode, Motion, HIT_MARGIN, SHOULDER,
};
use notch_ui::look::{self, Look};
use notch_ui::pages::{
    card_height, downloads as downloads_page, focus as focus_page, header, header_rect,
    markets as markets_page, media as music_page, prayer as prayer_page, settings as settings_page,
    system, tasks as tasks_page, tray as tray_page, PageKind,
};
use notch_ui::settings::{IdleStyle, PrayerSound, Settings};
use notch_ui::text_field::TextField;
use notch_ui::themes::{classic, glass, pill, Theme};
use smithay_client_toolkit::seat::keyboard::{KeyEvent, Keysym};

/// The Downloads page: the link, the mode, and the jobs, newest first.
struct DownloadsUi {
    field: TextField,
    focus: bool,
    mode: DownloadMode,
    jobs: Vec<Job>,
    /// A message under the field until a time (seconds).
    note: Option<(&'static str, f64)>,
    scroll: f32,
    next_id: u64,
    /// The clipboard read when the page opened says nothing: do not nag.
    paste_quiet: bool,
    /// yt-dlp installed? None until the service answers.
    tools: Option<bool>,
    /// The page was opened once (read the clipboard and check the tool).
    shown: bool,
}

/// A finished download's row being dragged out as a file.
#[derive(Clone, Copy)]
struct DownloadDrag {
    index: usize,
    start_y: f32,
    moved: bool,
}

/// A Tray row being dragged to a new place.
#[derive(Clone, Copy)]
struct TrayDrag {
    index: usize,
    start_y: f32,
    moved: bool,
}

/// How far the pointer moves before a press becomes a drag.
const DRAG_SLOP: f32 = 6.0;

/// One tray item's menu while it is open: which level, and its rows.
struct TrayMenu {
    service: String,
    menu: String,
    rows: Vec<MenuRow>,
    /// Parent ids from the root (0) to the level on screen.
    stack: Vec<i32>,
    pending: bool,
}

/// One media reading as the player named it. The clock may run ahead of a
/// stale one, but trust is judged on what the player actually said.
#[derive(Clone, Copy, Debug)]
struct LastReport {
    raw: f64,
    at: f64,
}

/// Classic's resting pill: the clock's 24-hour width with no charge badge
/// (`settings.rs:271`, `activities.rs:266-277`).
pub const REST: Geom = Geom::new(84.0, 30.0, 14.0);
/// Pill's resting capsule (`idle.rs:200-224`): 32 tall, radius 16; the wider
/// one carries the time, the percent and the battery glyph.
pub const PILL_REST: Geom = Geom::new(84.0, 32.0, 16.0);
pub const PILL_REST_BATTERY: Geom = Geom::new(152.0, 32.0, 16.0);
/// The 12-hour clock's slots are wider (`idle.rs:22-33`: `CLOCK_12H_W`,
/// `TIME_12H_SLOT`).
pub const PILL_REST_12H: Geom = Geom::new(104.0, 32.0, 16.0);
pub const PILL_REST_BATTERY_12H: Geom = Geom::new(180.0, 32.0, 16.0);

/// Where the lyrics lookup for the current track is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum LyricsStatus {
    #[default]
    Idle,
    Loading,
    Missing,
    Found,
}

/// Hover feedback on the resting pill: +12 wide, +4 down, +2 radius
/// (`app.rs:605`).
const LIFT: (f32, f32, f32) = (12.0, 4.0, 2.0);
/// A paused player keeps its pill this long so a short pause doesn't morph
/// the island away and back (`activities.rs:64-66`).
const MEDIA_GRACE: f64 = 30.0;

/// The content settles down from the bezel as it fades in (`app.rs:615-616`);
/// a floating island has no bezel, so it only drops 2 (`motion.rs:45-48`).
/// How far the lyric column's eased scroll runs ahead of the words, so the
/// highlight lands on the line's own timestamp (`app.rs`, the scroll block).
/// How long a notice fades before the island shrinks back.
const NOTICE_FADE: f64 = 0.18;

const LYRIC_LEAD_S: f64 = 0.12;
const LYRIC_OMEGA: f32 = 12.0;
const HUD_OMEGA: f32 = 20.94;
const LYRIC_MAX_JUMP: f32 = 3.0;
const LYRIC_LAND_ROWS: f32 = 2.0;
const PILL_FADE_S: f64 = 0.2;
const CONTENT_SCALE_FROM: f32 = 0.95;
const CLASSIC_CONTENT_DROP: f32 = 6.0;
/// The reference holds the old content this long after a close, and waits
/// this long before the new one starts to arrive (`island.rs:26-27`).
const FADE_DELAY_GROW: f64 = 0.17;
const FADE_DELAY_SHRINK: f64 = 0.0;
/// How long the content of the mode being left takes to fade (`app.rs:589-591`).
const OUTGOING_FADE: f32 = 0.035;

/// The Diorama picture (the reference's own renderer), painted once a minute
/// and kept until the minute, the clock's shape, the badge or the scale
/// changes.
struct DioramaCache {
    key: (u32, u8, u8, u32, u32, u32, i32, u32, u32),
    rgba: Vec<u8>,
    w: u32,
    h: u32,
}

/// The open page rasterised once at its own size, so the morph composites it
/// as one picture instead of re-hinting every glyph at every scale.
struct ContentLayer {
    canvas: SkiaCanvas,
    /// Width, height, scale, readings, module, page — and the moment of the
    /// Music page's own motion, so its picture follows the karaoke.
    key: (u32, u32, u32, u64, u8, u8, u64),
}

/// The Diorama glass ball's way across the pane (`pill/diorama.rs:83-113`):
/// from `from` to `to`, started at `t0` (seconds), over `dur` seconds.
#[derive(Clone, Copy)]
struct Ball {
    from: f32,
    to: f32,
    t0: f64,
    dur: f64,
    /// Sent by hand from the place at that moment: the place runs through
    /// the day with it (`Moment::slid`). The sun's own rolls keep the clock.
    hand: Option<Moment>,
    /// Let go while moving: it carries on and comes to rest gently.
    thrown: bool,
}

impl Ball {
    /// Where the ball is at `now`, and whether it is still rolling
    /// (`pill/diorama.rs:97-113`: the sun's smoothstep, a throw's ease-out).
    fn at(self, now: f64) -> (f32, bool) {
        let t = ((now - self.t0) / self.dur.max(1e-3)).clamp(0.0, 1.0) as f32;
        let eased = if self.thrown {
            1.0 - (1.0 - t).powi(3)
        } else {
            t * t * t * (t * (6.0 * t - 15.0) + 10.0)
        };
        (self.from + (self.to - self.from) * eased, t < 1.0)
    }
}

/// The glass ball in someone's hand (`pill/diorama.rs:130-144`).
#[derive(Clone, Copy)]
struct Held {
    from_x: f32,
    from_lens: f32,
    lens: f32,
    travel: f32,
    moved: bool,
    t: f64,
    speed: f32,
    from: Moment,
}

/// Minutes since 1 January 2000 of a moment (`pill/diorama.rs:297-301`).
fn minutes_of(m: &Moment) -> f64 {
    m.day as f64 * 1440.0 + m.minute as f64
}

/// The square end of the pane the ball fills, which takes the pointer
/// (`pill/diorama.rs:433-441`).
fn ball_rect(body: Rect, lens: f32) -> Rect {
    let side = body.h.min(body.w);
    let cx = body.x + side / 2.0 + lens.clamp(0.0, 1.0) * (body.w - side);
    Rect::new(cx - side / 2.0, body.y, side, side)
}

/// The glass ball's roll from one end to the other (seconds).
const BALL_ROLL: f64 = 1.5;
/// A tap rolls it to the other end in this long (seconds).
const BALL_FLIP: f64 = 1.1;
/// How far the pointer goes (DIPs) before a press on the ball is a slide.
const SLIDE_SLOP: f32 = 2.0;
/// Let go at this speed or faster (ends a second), the ball carries on in
/// the direction it was thrown.
const FLING: f32 = 2.5;
/// A pointer that rested this long (seconds) before letting go threw nothing.
const FLING_STALE: f64 = 0.08;

/// The in-app Focus notice's app id: it is ours, so its action starts the
/// timer instead of being sent to a sender over D-Bus.
const FOCUS_APP_ID: &str = "notch.focus";
/// The in-app Prayer notice's app id: its Stop chip ends the adzan and a tap
/// opens the Prayer page.
const PRAYER_APP_ID: &str = "notch.prayer";
/// How long a removed task (or a cleared batch) can be brought back.
const TASKS_UNDO_S: f64 = 8.0;
const TASKS_STALE_S: f64 = 1.0;
const TASKS_MOVE_S: f64 = 0.5;
/// Wait after the last city keystroke before asking Open-Meteo.
const PRAYER_SEARCH_DEBOUNCE: f64 = 0.35;
const MARKETS_SEARCH_DEBOUNCE: f64 = 0.35;

#[derive(Default)]
struct TasksAnim {
    scroll: f32,
    rows: HashMap<u64, f32>,
    move_ids: Vec<u64>,
    move_from: HashMap<u64, f32>,
    move_t0: f64,
    appeared: HashMap<u64, f64>,
    toggled: Option<(u64, f64)>,
    progress: f32,
    progress_from: f32,
    progress_to: f32,
    progress_t0: f64,
    moving: bool,
    last_draw: f64,
}
/// Its id, far from any the notification daemon hands out.
const FOCUS_NOTICE_ID: u32 = u32::MAX - 1;
/// Its id, far from any the notification daemon hands out.
const PRAYER_NOTICE_ID: u32 = u32::MAX - 2;

type PrayerCountdownCache = Option<(i64, Option<(prayer_data::Prayer, i64, i64)>)>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AddonRequest {
    Install,
    Disable,
}

fn internal_notice_page(app_id: &str) -> Option<PageKind> {
    match app_id {
        FOCUS_APP_ID => Some(PageKind::Focus),
        PRAYER_APP_ID => Some(PageKind::Prayer),
        _ => None,
    }
}

/// One entry of the notice history, oldest first: what the Notifications page
/// (milestone Q) will list, and how grouping counts an app's notices.
#[derive(Clone, Debug)]
pub struct NoticeRecord {
    pub notice: Notice,
    pub at: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImeField {
    Tasks,
    Downloads,
}

pub struct App {
    settings: Settings,
    mode: Mode,
    page: PageKind,
    stats: system::Data,
    selected: system::Module,
    motion: Motion,
    hover: HoverState,
    /// The live activity the closed island follows (`activities.rs:232-234`).
    activity: Option<Activity>,
    /// The player MPRIS reported last; the collapsed music pill draws it.
    media: Option<MediaSession>,
    /// How playing the music pill looks: 0 paused, 1 playing (0.2 s ease).
    media_level: f32,
    /// When the current pause began, for the 30 s lingering pill.
    media_paused_at: Option<f64>,
    /// The width the music pill measured from its words.
    media_width: Option<f32>,
    /// The collapsed pill's width as drawn: eased from the old line's width
    /// to the new one's instead of jumping with the target.
    media_width_shown: Option<f32>,
    media_width_from: f32,
    media_width_at: f64,
    /// The player's timeline: a position snapshot carried on while it plays
    /// (`notch-core/timeline.rs`, the reference's model).
    timeline: Timeline,
    /// A seek the player hasn't confirmed yet; stale reports are held back.
    pending_seek: Option<PendingSeek>,
    /// The seek bar's fraction while the pointer holds it.
    seek_drag: Option<f32>,
    /// The stabilised lyric position (seconds).
    lyric_clock: LyricClock,
    lyric_position: f64,
    /// The lyrics column's scroll, in rows, eased to the current line.
    lyric_scroll: f32,
    lyric_vel: f32,
    /// The row the column is easing to (the sung line).
    lyric_scroll_target: f32,
    /// New words (or a track): sit on the line at once instead of sweeping
    /// the whole column from the first row.
    lyric_snap: bool,
    pill_row: Option<usize>,
    pill_prev_row: Option<usize>,
    pill_changed_at: f64,
    /// The Music page's controls from the last draw, for the pointer.
    media_layout: Option<music_page::Layout>,
    /// The lyrics lines as drawn (line index and its rect), so a press on a
    /// line can jump to it, the way Apple's own lyrics view does.
    lyric_rows: Vec<(usize, Rect)>,
    /// At least one screen shows the island; when none does, global effects
    /// like the prayer call and the Markets watch keep quiet.
    visible_any: bool,
    /// The output's logical size, for the widest an island may grow.
    screen: (f32, f32),
    /// The last notifications this session showed (in memory, bounded): the
    /// data behind the notice badge and, later, the Notifications page.
    notice_history: VecDeque<NoticeRecord>,
    /// The Focus page's Pomodoro timer.
    pomodoro: Pomodoro,
    /// The ring tween on the Focus page (rewind/colour change).
    focus_ring: focus_page::RingTween,
    focus_ring_shown: (f32, Color),
    focus_ring_moving: bool,
    /// The timer state changed since the last save.
    focus_state_dirty: bool,
    /// Wall-clock UTC seconds, for the Prayer page.
    unix: i64,
    /// The `sholat` add-on's place list and the resolved place.
    prayer_places: Option<Arc<PlaceList>>,
    prayer_place: Option<Place>,
    prayer_suggested: bool,
    /// The place picker is open and its search field's state.
    prayer_picking: bool,
    /// The prayer whose countdown was put away with OK (its UTC second).
    prayer_countdown_ok: Option<i64>,
    /// The countdown shown when leaving the Prayer activity.
    outgoing_prayer: Option<(prayer_data::Prayer, i64)>,
    /// Last UTC second whose prayer times were checked.
    prayer_handled_until: Option<i64>,
    /// The countdown computed for one UTC minute: (minute, (prayer, minutes, at)).
    prayer_countdown_cache: PrayerCountdownCache,
    /// The adzan is playing or was asked to play.
    prayer_adzan_playing: bool,
    /// The platform should play or stop the adzan.
    prayer_adzan_request: Option<adzan::Request>,
    /// The platform should download the add-on or drop its in-flight job.
    addon_request: Option<AddonRequest>,
    /// The Prayer times add-on's files are being downloaded.
    prayer_addon_busy: bool,
    /// The last install failure, shown in the Add-ons section.
    prayer_addon_error: Option<String>,
    prayer_query: TextField,
    prayer_results: Vec<Place>,
    prayer_world_results: Vec<Place>,
    prayer_search_serial: u64,
    prayer_search_query: String,
    prayer_search_due: Option<f64>,
    prayer_search_waiting: bool,
    prayer_world_loading: bool,
    prayer_world_failed: bool,
    geocode_request: Option<geocode::Query>,
    markets_store: markets_data::MarketStore,
    markets_category: markets_data::Category,
    markets_boards: [Option<markets_data::Board>; 3],
    markets_chart: Option<markets_data::History>,
    markets_chart_key: Option<(markets_data::Category, String, markets_data::Range)>,
    markets_adding: bool,
    markets_editing: bool,
    markets_query: TextField,
    markets_results: Vec<markets_data::SearchHit>,
    markets_search_serial: u64,
    markets_search_query: String,
    markets_search_due: Option<f64>,
    markets_search_waiting: bool,
    markets_search_loading: bool,
    markets_scroll: f32,
    markets_scrub: Option<(i64, f64)>,
    markets_scrub_held: bool,
    markets_hover: Option<String>,
    markets_drag: Option<(String, usize, f32, f32)>,
    markets_trouble: Option<markets_service::Trouble>,
    markets_store_dirty: bool,
    markets_watch_dirty: bool,
    markets_watch_open: bool,
    /// A URL pressed on a page (Read Quran), opened by the platform.
    open_url_request: Option<String>,
    /// The last phase end should play the chime once.
    chime_requested: bool,
    /// Completed focus sessions per local day, kept for a year.
    focus_sessions: BTreeMap<String, u32>,
    /// A session was counted since the last save.
    focus_dirty: bool,
    /// The Tasks page's list, text field and view state.
    tasks: TaskList,
    tasks_field: TextField,
    tasks_focus: bool,
    tasks_scroll: f32,
    tasks_hover: Option<u64>,
    /// Removed tasks and when, for "Undo".
    tasks_undo: Option<(Vec<Task>, f64)>,
    /// The list changed since the last save.
    tasks_dirty: bool,
    tasks_hover_delete: bool,
    tasks_hover_input: bool,
    tasks_anim: TasksAnim,
    /// A signed-in Apple Music token is on disk (the Lyrics row's status).
    apple_connected: bool,
    /// The Lyrics row asked for the browser scan (the platform runs it).
    apple_connect_requested: bool,
    apple_disconnect_requested: bool,
    /// The player's own icon for the cover's badge, and the player it belongs
    /// to (so it is decoded once per player).
    media_icon: Option<Artwork>,
    media_icon_label: Option<String>,
    /// The synced lyrics of the current track, and the track they belong to.
    lyrics: Option<Lyrics>,
    lyrics_status: LyricsStatus,
    /// Whether the player's own reports have earned a clock: two that agree
    /// with the extrapolation start it, one pinned in place while the song
    /// should have moved takes it away. No player names — an untested
    /// browser is judged on the stream it sends.
    position_ok: bool,
    position_agrees: u8,
    /// The previous reading, for the stale-report guard, the stuck check and
    /// the playback-rate estimate: the position the player named, the one
    /// the clock used, and when.
    last_report: Option<LastReport>,
    /// When the last media reading arrived; a player silent this long is
    /// read once more instead of waiting for a line that may never come.
    media_report_at: f64,
    lyrics_key: String,
    /// A lookup the platform should hand to the lyrics worker.
    pending_lyrics: Option<TrackQuery>,
    /// The pop-up on show, and its deadline (`app.rs:3590-3594`).
    hud: Option<(HudKind, f64)>,
    /// The volume bar's shown level: it glides to the exact one
    /// (`pill/hud.rs:120-128`).
    hud_level: f32,
    hud_vel: f32,
    /// The content of the mode being left, and how much of it still shows:
    /// a cross-fade instead of a pop (`app.rs:589-626`).
    outgoing: Option<(Mode, Geom, f32)>,
    /// What the leaving mode showed, kept for its fade: the player's last
    /// session and the pop-up's last reading. Without these the fade paints
    /// an empty pill and the state seems to vanish.
    outgoing_media: Option<MediaSession>,
    outgoing_hud: Option<(HudKind, f32)>,
    /// A page switch, fading the new page in (`app.rs:591-592`, 0.26 s).
    /// (The slide waits: icons reset the canvas transform, so a page-wide
    /// translation would move them wrongly.)
    page_fade: Option<f32>,
    tab_from: Option<Rect>,
    /// The notification on show, the two lines it says and its deadline; and
    /// the `NotificationClosed` answer the platform still owes the sender.
    notice: Option<(Notice, Said, f64)>,
    notice_close: Option<(u32, u32)>,
    /// When the notice started fading out; it leaves after `NOTICE_FADE`.
    notice_fade: Option<f64>,
    /// The sender's picture (a chat avatar) and its first action.
    notice_image: Option<Artwork>,
    notice_action: Option<(String, String)>,
    /// The sender's `app_icon` hint, resolved off the UI thread.
    pending_icon: Option<Artwork>,
    /// Handed in just before `set_notice`, consumed there.
    pending_image: Option<Artwork>,
    pending_action: Option<(String, String)>,
    /// An action the person pressed: the platform sends `ActionInvoked`.
    notice_action_request: Option<(u32, String)>,
    /// `gtk-launch` is installed, so a notice can offer Open.
    launcher: bool,
    /// The app a notice's Open asked the platform to start.
    open_request: Option<String>,
    /// When the content should start fading in (true) or out (false).
    content_at: Option<(f64, bool)>,
    layer: Option<ContentLayer>,
    diorama: Option<DioramaCache>,
    /// The header's rects from the last draw, so a press hits what was drawn.
    header: Option<header::Layout>,
    /// The settings changed since the last save.
    settings_dirty: bool,
    /// The Advanced settings row was pressed: the platform opens the window
    /// (or falls back to the card's page when there is no xdg-shell).
    window_requested: bool,
    /// A fan preset pressed on the Fan page; the platform owns the helper.
    fan_request: Option<&'static str>,
    /// Other apps' tray items, and one of their menus while it is open.
    tray_items: Vec<HostItem>,
    tray_menu: Option<TrayMenu>,
    /// Requests for the tray host worker, taken by the platform.
    tray_requests: Vec<trayhost::Request>,
    /// A list request is on its way; do not ask again yet.
    tray_list_pending: bool,
    /// When the visible Tray page asks for a fresh list.
    tray_refresh_at: f64,
    /// How far the Tray page is scrolled, in DIP.
    tray_scroll: f32,
    /// The Tray row under the pointer, for its tooltip.
    tray_hover: Option<usize>,
    /// A Tray row being dragged to a new place.
    tray_drag: Option<TrayDrag>,
    /// A finished download being dragged out; the platform starts the DnD.
    download_drag: Option<DownloadDrag>,
    download_drag_request: Option<String>,
    /// "Keep island open": the pointer leaving does not close the card.
    pinned: bool,
    /// The Downloads page and its requests for the yt-dlp worker.
    downloads: DownloadsUi,
    download_requests: Vec<downloader::Request>,
    /// The icon of the app the notice came from, and a small cache of them
    /// (`services::appicon`).
    notice_icon: Option<Artwork>,
    icon_cache: HashMap<String, Option<Artwork>>,
    /// Bumped when the readings (or the shown module) change.
    generation: u64,
    /// The local wall clock the pill and the header show.
    clock: Option<Local>,
    /// The Diorama ball's way, where it is now, and whether it rolls.
    ball: Option<Ball>,
    ball_lens: f32,
    ball_rolling: bool,
    /// The theme was just picked: the ball rolls in from the far end.
    ball_picked: bool,
    /// The ball in hand, the side of the day a hand left it on (until the
    /// clock comes round, `pill/diorama.rs:115-128`), and the night it shows.
    held: Option<Held>,
    left: Option<(bool, f64)>,
    /// The battery the resting pill shows: (percent, charging/plugged).
    battery: Option<(u8, bool)>,
    /// The default sink's level, for the Status look.
    volume: Volume,
    /// The width the Status bar measured when it last drew (`status.rs:60-66`).
    status_width: Option<f32>,
    last: f64,
}

impl App {
    pub fn with_settings(now: f64, settings: Settings) -> Self {
        let settings = settings.sanitized();
        let theme = settings.theme;
        let clock = Local::now();
        let rest = if settings.idle_style.shown(theme) == IdleStyle::Status {
            Geom::new(
                activities::status_estimate(clock.as_ref(), None, false, settings.use_24h),
                activities::STATUS_H,
                activities::STATUS_H / 2.0,
            )
            .below(theme.top_gap())
        } else {
            Self::rest_for(theme, None, settings.use_24h, settings.idle_style)
        };
        Self {
            settings: settings.clone(),
            mode: Mode::Idle,
            page: PageKind::default(),
            stats: system::Data::default(),
            selected: system::Module::default(),
            motion: Motion::new(rest, theme.tunings(), theme.floating()),
            hover: HoverState::new(settings.hover_delay_secs(), settings.collapse_delay_secs()),
            activity: None,
            media: None,
            media_level: 0.0,
            media_paused_at: None,
            media_width: None,
            media_width_shown: None,
            media_width_from: 0.0,
            media_width_at: 0.0,
            timeline: Timeline::default(),
            pending_seek: None,
            seek_drag: None,
            lyric_clock: LyricClock::default(),
            lyric_position: 0.0,
            lyric_scroll: 0.0,
            lyric_vel: 0.0,
            lyric_scroll_target: 0.0,
            lyric_snap: false,
            pill_row: None,
            pill_prev_row: None,
            pill_changed_at: 0.0,
            media_layout: None,
            lyric_rows: Vec::new(),
            visible_any: true,
            screen: (1440.0, 900.0),
            notice_history: VecDeque::new(),
            pomodoro: Pomodoro::new(settings.pomodoro.clone()),
            focus_ring: focus_page::RingTween::new(),
            focus_ring_shown: (0.0, focus_page::phase_color(Phase::Focus)),
            focus_ring_moving: false,
            focus_state_dirty: false,
            unix: unix_now(),
            prayer_places: None,
            prayer_place: None,
            prayer_suggested: false,
            prayer_picking: false,
            prayer_countdown_ok: None,
            outgoing_prayer: None,
            prayer_handled_until: None,
            prayer_countdown_cache: None,
            prayer_adzan_playing: false,
            prayer_adzan_request: None,
            addon_request: None,
            prayer_addon_busy: false,
            prayer_addon_error: None,
            prayer_query: TextField::new(40),
            prayer_results: Vec::new(),
            prayer_world_results: Vec::new(),
            prayer_search_serial: 1,
            prayer_search_query: String::new(),
            prayer_search_due: None,
            prayer_search_waiting: false,
            prayer_world_loading: false,
            prayer_world_failed: false,
            geocode_request: None,
            markets_store: markets_data::MarketStore::default(),
            markets_category: markets_data::Category::Stocks,
            markets_boards: [None, None, None],
            markets_chart: None,
            markets_chart_key: None,
            markets_adding: false,
            markets_editing: false,
            markets_query: TextField::new(40),
            markets_results: Vec::new(),
            markets_search_serial: 1,
            markets_search_query: String::new(),
            markets_search_due: None,
            markets_search_waiting: false,
            markets_search_loading: false,
            markets_scroll: 0.0,
            markets_scrub: None,
            markets_scrub_held: false,
            markets_hover: None,
            markets_drag: None,
            markets_trouble: None,
            markets_store_dirty: false,
            markets_watch_dirty: false,
            markets_watch_open: false,
            open_url_request: None,
            chime_requested: false,
            focus_sessions: BTreeMap::new(),
            focus_dirty: false,
            tasks: TaskList::default(),
            tasks_field: TextField::new(MAX_TASK_LEN),
            tasks_focus: false,
            tasks_scroll: 0.0,
            tasks_hover: None,
            tasks_undo: None,
            tasks_dirty: false,
            tasks_hover_delete: false,
            tasks_hover_input: false,
            tasks_anim: TasksAnim::default(),
            apple_connected: crate::services::apple::token().is_some(),
            apple_connect_requested: false,
            apple_disconnect_requested: false,
            media_icon: None,
            media_icon_label: None,
            lyrics: None,
            lyrics_status: LyricsStatus::Idle,
            position_ok: false,
            position_agrees: 0,
            last_report: None,
            media_report_at: 0.0,
            lyrics_key: String::new(),
            pending_lyrics: None,
            hud: None,
            hud_level: 0.0,
            hud_vel: 0.0,
            outgoing: None,
            outgoing_media: None,
            outgoing_hud: None,
            page_fade: None,
            tab_from: None,
            notice: None,
            notice_close: None,
            notice_fade: None,
            notice_image: None,
            notice_action: None,
            pending_image: None,
            pending_action: None,
            pending_icon: None,
            notice_action_request: None,
            launcher: false,
            open_request: None,
            content_at: None,
            layer: None,
            diorama: None,
            header: None,
            settings_dirty: false,
            window_requested: false,
            fan_request: None,
            tray_items: Vec::new(),
            tray_menu: None,
            tray_requests: Vec::new(),
            tray_list_pending: false,
            tray_refresh_at: 0.0,
            tray_scroll: 0.0,
            tray_hover: None,
            tray_drag: None,
            download_drag: None,
            download_drag_request: None,
            pinned: false,
            downloads: DownloadsUi {
                field: TextField::new(downloads_data::LINK_MAX),
                focus: false,
                mode: DownloadMode::Video,
                jobs: Vec::new(),
                note: None,
                scroll: 0.0,
                next_id: 1,
                paste_quiet: true,
                tools: None,
                shown: false,
            },
            download_requests: Vec::new(),
            notice_icon: None,
            icon_cache: HashMap::new(),
            generation: 0,
            clock,
            volume: Volume::default(),
            status_width: None,
            ball: None,
            ball_lens: 0.0,
            ball_rolling: false,
            ball_picked: false,
            held: None,
            left: None,
            battery: None,
            last: now,
        }
    }

    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    /// Whether the sampler records the minute now: the setting, or the card
    /// being open (`settings.rs:117-118`).
    pub fn keeps_history(&self) -> bool {
        self.settings.system_history || self.is_open()
    }

    /// True once after the settings changed, so the platform saves them.
    pub fn take_settings_dirty(&mut self) -> bool {
        std::mem::take(&mut self.settings_dirty)
    }

    /// True once after the island's Advanced row asked for the window.
    pub fn take_window_request(&mut self) -> bool {
        std::mem::take(&mut self.window_requested)
    }

    /// An item changed its own icon or title: re-read the list now, if the
    /// Tray page is on screen. Nothing runs while it is closed.
    pub fn tray_changed(&mut self) -> bool {
        if !self.is_open()
            || self.page != PageKind::Tray
            || self.tray_list_pending
            || self.tray_menu.is_some()
        {
            return false;
        }
        self.tray_list_pending = true;
        self.tray_requests.push(trayhost::Request::List);
        true
    }

    /// The tray host worker's answer: the items it found. An unchanged
    /// answer paints nothing, so the two-second refresh costs no frame.
    pub fn set_tray_items(&mut self, items: Vec<HostItem>) -> bool {
        self.tray_list_pending = false;
        let order = &self.settings.tray_order;
        let mut items = items;
        items.sort_by_key(|item| {
            order
                .iter()
                .position(|id| id == &item.id)
                .unwrap_or(usize::MAX)
        });
        if same_tray_items(&self.tray_items, &items) {
            return false;
        }
        self.tray_items = items;
        self.tray_hover = None;
        self.clamp_tray_scroll();
        self.generation = self.generation.wrapping_add(1);
        true
    }

    /// One level of an open tray menu arrived.
    pub fn set_tray_menu(
        &mut self,
        service: String,
        menu: String,
        parent: i32,
        rows: Vec<MenuRow>,
    ) -> bool {
        let Some(view) = self.tray_menu.as_mut() else {
            return false;
        };
        if view.service != service || view.menu != menu || view.stack.last() != Some(&parent) {
            return false;
        }
        view.rows = rows;
        view.pending = false;
        self.clamp_tray_scroll();
        self.generation = self.generation.wrapping_add(1);
        true
    }

    /// Requests for the tray host worker; the platform sends them.
    pub fn take_tray_requests(&mut self) -> Vec<trayhost::Request> {
        std::mem::take(&mut self.tray_requests)
    }

    /// A wheel/touchpad scroll over the card; only the Tray page uses it.
    pub fn pointer_scrolled(&mut self, delta: f32) -> bool {
        if !self.is_open() {
            return false;
        }
        match self.page {
            PageKind::Tray => {
                if self.tray_drag.is_some() {
                    return false;
                }
                self.tray_scroll = (self.tray_scroll + delta * 16.0).max(0.0);
                self.clamp_tray_scroll();
                // The row under the pointer changed; wait for a new motion.
                self.tray_hover = None;
            }
            PageKind::Tasks => {
                self.tasks_scroll = (self.tasks_scroll + delta * tasks_page::ROW_H * 1.5).max(0.0);
                self.clamp_tasks_scroll();
            }
            PageKind::Downloads => {
                self.downloads.scroll = (self.downloads.scroll + delta * 16.0).max(0.0);
                let max = {
                    let view = self.downloads_view();
                    downloads_page::max_scroll(&view)
                };
                self.downloads.scroll = self.downloads.scroll.min(max);
            }
            PageKind::Markets => {
                self.markets_scroll = (self.markets_scroll + delta * markets_page::ROW_H).max(0.0);
                self.clamp_markets_scroll();
            }
            _ => return false,
        }
        self.generation = self.generation.wrapping_add(1);
        true
    }

    fn clamp_tray_scroll(&mut self) {
        let max = tray_page::max_scroll(
            &self.tray_items,
            self.tray_menu.as_ref().map(|menu| menu.rows.as_slice()),
        );
        self.tray_scroll = self.tray_scroll.clamp(0.0, max);
    }

    /// The Downloads page as it draws: the live note only while it lasts.
    fn downloads_view(&self) -> downloads_page::View<'_> {
        downloads_page::View {
            field: &self.downloads.field,
            focus: self.downloads.focus,
            mode: self.downloads.mode,
            jobs: &self.downloads.jobs,
            note: self
                .downloads
                .note
                .filter(|(_, until)| *until > self.last)
                .map(|(text, _)| text),
            scroll: self.downloads.scroll,
            tools: self.downloads.tools != Some(false),
        }
    }

    fn download_note(&mut self, text: &'static str) {
        self.downloads.note = Some((text, self.last + 4.0));
    }

    /// The yt-dlp worker's answer.
    pub fn download_event(&mut self, event: downloader::Event) -> bool {
        match event {
            downloader::Event::Link { link, quiet } => match link {
                Some(link) => self.downloads.field.set_text(&link),
                None if !quiet => self.download_note("Copy a link first"),
                None => {}
            },
            downloader::Event::Tools(installed) => {
                self.downloads.tools = Some(installed);
                if !installed {
                    self.download_note("yt-dlp is not installed");
                }
            }
            downloader::Event::Update { id, update } => {
                let Some(job) = self.downloads.jobs.iter_mut().find(|job| job.id == id) else {
                    return false;
                };
                let ended = matches!(
                    &update,
                    downloader::Update::Done { .. }
                        | downloader::Update::Failed(_)
                        | downloader::Update::Stopped
                );
                match update {
                    downloader::Update::Progress {
                        done,
                        total,
                        speed,
                        eta_s,
                    } => {
                        job.state = State::Downloading {
                            done,
                            total,
                            speed,
                            eta_s,
                        }
                    }
                    downloader::Update::Stage => job.state = State::Finishing,
                    downloader::Update::Thumb(art) => job.preview = Some(art),
                    downloader::Update::Done { path } => {
                        job.title = path.rsplit('/').next().map(|name| {
                            name.rsplit_once('.')
                                .map(|(stem, _)| stem.to_string())
                                .unwrap_or_else(|| name.to_string())
                        });
                        job.state = State::Done { path };
                    }
                    downloader::Update::Failed(said) => job.state = State::Failed(said),
                    downloader::Update::Stopped => job.state = State::Stopped,
                }
                if ended {
                    self.download_start_ready();
                }
            }
        }
        self.generation = self.generation.wrapping_add(1);
        true
    }

    /// Requests for the yt-dlp worker; the platform sends them.
    pub fn take_download_requests(&mut self) -> Vec<downloader::Request> {
        std::mem::take(&mut self.download_requests)
    }

    /// Start queued jobs while fewer than two run, oldest first.
    fn download_start_ready(&mut self) {
        let running = self
            .downloads
            .jobs
            .iter()
            .filter(|job| job.state.running())
            .count();
        let mut slots = downloads_data::AT_ONCE.saturating_sub(running);
        for job in self.downloads.jobs.iter_mut().rev() {
            if slots == 0 {
                break;
            }
            if job.state == State::Queued {
                job.state = State::Starting;
                self.download_requests.push(downloader::Request::Start {
                    id: job.id,
                    url: job.url.clone(),
                    mode: job.mode,
                });
                slots -= 1;
            }
        }
    }

    /// A press on a row's body starts a drag when the file is finished.
    fn downloads_row_pressed(&mut self, index: usize, y: f32) {
        let done = self
            .downloads
            .jobs
            .get(index)
            .is_some_and(|job| matches!(job.state, State::Done { .. }));
        if done {
            self.download_drag = Some(DownloadDrag {
                index,
                start_y: y,
                moved: false,
            });
        }
    }

    /// The file being dragged out, for the platform's DnD source.
    pub fn take_drag_request(&mut self) -> Option<String> {
        self.download_drag_request.take()
    }

    fn downloads_action(&mut self, hit: downloads_page::Hit) {
        if !matches!(hit, downloads_page::Hit::Field) {
            self.downloads.focus = false;
        }
        match hit {
            downloads_page::Hit::Field => self.downloads.focus = true,
            downloads_page::Hit::RowBody(_) => {}
            downloads_page::Hit::Paste => {
                self.downloads.paste_quiet = false;
                self.download_requests
                    .push(downloader::Request::Paste { quiet: false });
            }
            downloads_page::Hit::Mode(mode) => self.downloads.mode = mode,
            downloads_page::Hit::Start => {
                if self.downloads.tools == Some(false) {
                    self.download_note("yt-dlp is not installed");
                    return;
                }
                let Some(link) = downloads_data::link_in(self.downloads.field.text()) else {
                    self.download_note("Copy a link first");
                    return;
                };
                if self
                    .downloads
                    .jobs
                    .iter()
                    .any(|job| job.url == link && job.state.live())
                {
                    self.download_note("Already downloading");
                    return;
                }
                let id = self.downloads.next_id;
                self.downloads.next_id = self.downloads.next_id.wrapping_add(1);
                self.downloads
                    .jobs
                    .insert(0, Job::new(id, link, self.downloads.mode));
                self.downloads.field.clear();
                self.downloads.scroll = 0.0;
                self.download_start_ready();
            }
            downloads_page::Hit::Row(index, button) => {
                let Some(job) = self.downloads.jobs.get(index) else {
                    return;
                };
                let id = job.id;
                let live = job.state.live();
                let path = match &job.state {
                    State::Done { path } => Some(path.clone()),
                    _ => None,
                };
                match button {
                    downloads_page::Button::Stop => {
                        self.download_requests
                            .push(downloader::Request::Stop { id });
                        if let Some(job) = self.downloads.jobs.iter_mut().find(|job| job.id == id) {
                            job.state = State::Stopped;
                        }
                        self.download_start_ready();
                    }
                    downloads_page::Button::Remove => {
                        if live {
                            self.download_requests
                                .push(downloader::Request::Stop { id });
                        }
                        self.downloads.jobs.remove(index);
                        self.download_start_ready();
                    }
                    downloads_page::Button::Open => {
                        if let Some(path) = path {
                            self.download_requests
                                .push(downloader::Request::Open { path });
                        }
                    }
                    downloads_page::Button::Folder => {
                        if let Some(path) = path {
                            self.download_requests
                                .push(downloader::Request::Folder { path });
                        }
                    }
                }
            }
            downloads_page::Hit::ClearDone => {
                self.downloads.jobs.retain(|job| job.state.live());
            }
        }
        self.generation = self.generation.wrapping_add(1);
    }

    /// Open one item's menu in the card. `false` when it has none.
    fn tray_open_menu(&mut self, index: usize) -> bool {
        let Some(item) = self.tray_items.get(index) else {
            return false;
        };
        let Some(menu) = item.menu.clone() else {
            return false;
        };
        let service = item.service.clone();
        self.tray_scroll = 0.0;
        self.tray_hover = None;
        self.tray_drag = None;
        self.tray_menu = Some(TrayMenu {
            service: service.clone(),
            menu: menu.clone(),
            rows: Vec::new(),
            stack: vec![0],
            pending: true,
        });
        self.tray_requests.push(trayhost::Request::Menu {
            service,
            menu,
            parent: 0,
        });
        self.generation = self.generation.wrapping_add(1);
        true
    }

    fn tray_activate(&mut self, index: usize) {
        let Some(item) = self.tray_items.get(index) else {
            return;
        };
        self.tray_requests.push(trayhost::Request::Activate {
            service: item.service.clone(),
            path: item.path.clone(),
        });
    }

    /// Move the dragged row to `target`, keeping the pointer on it.
    fn tray_move_to(&mut self, target: usize) {
        let Some(drag) = self.tray_drag else {
            return;
        };
        if target == drag.index || target >= self.tray_items.len() {
            return;
        }
        let item = self.tray_items.remove(drag.index);
        self.tray_items.insert(target, item);
        self.tray_drag = Some(TrayDrag {
            index: target,
            ..drag
        });
        self.generation = self.generation.wrapping_add(1);
    }

    /// The press ended: a drag saves the order, a click activates.
    fn tray_release(&mut self) -> bool {
        let Some(drag) = self.tray_drag.take() else {
            return false;
        };
        if drag.moved {
            self.settings.tray_order = self.tray_items.iter().map(|item| item.id.clone()).collect();
            self.settings_dirty = true;
            self.generation = self.generation.wrapping_add(1);
        } else if self.tray_items.get(drag.index).is_some() {
            let menu_first = self
                .tray_items
                .get(drag.index)
                .is_some_and(|item| item.item_is_menu && item.menu.is_some());
            if menu_first {
                self.tray_open_menu(drag.index);
            } else {
                self.tray_activate(drag.index);
            }
        }
        true
    }

    fn tray_menu_row(&mut self, index: usize) {
        let Some(view) = self.tray_menu.as_mut() else {
            return;
        };
        let Some(row) = view.rows.get(index).cloned() else {
            return;
        };
        if row.separator || !row.enabled {
            return;
        }
        if row.submenu {
            view.stack.push(row.id);
            view.rows.clear();
            view.pending = true;
            self.tray_scroll = 0.0;
            self.tray_hover = None;
            let request = trayhost::Request::Menu {
                service: view.service.clone(),
                menu: view.menu.clone(),
                parent: row.id,
            };
            self.tray_requests.push(request);
        } else {
            let request = trayhost::Request::MenuEvent {
                service: view.service.clone(),
                menu: view.menu.clone(),
                id: row.id,
            };
            self.tray_requests.push(request);
            self.tray_menu = None;
        }
        self.generation = self.generation.wrapping_add(1);
    }

    fn tray_back(&mut self) {
        let Some(view) = self.tray_menu.as_mut() else {
            return;
        };
        view.stack.pop();
        self.tray_scroll = 0.0;
        self.tray_hover = None;
        match view.stack.last().copied() {
            Some(parent) => {
                view.rows.clear();
                view.pending = true;
                let request = trayhost::Request::Menu {
                    service: view.service.clone(),
                    menu: view.menu.clone(),
                    parent,
                };
                self.tray_requests.push(request);
            }
            None => self.tray_menu = None,
        }
        self.generation = self.generation.wrapping_add(1);
    }

    /// "Keep island open" is on.
    pub fn pinned(&self) -> bool {
        self.pinned
    }

    /// Flip "Keep island open". Like the reference it only changes the flag:
    /// it does not open the card, and a click on the tray still closes it.
    pub fn toggle_pinned(&mut self) {
        self.pinned = !self.pinned;
    }

    /// Open or close the card from the tray. The pointer is over the bar, not
    /// the island, so the hover clock is cleared; a later enter and leave
    /// closes it again like any other open card.
    pub fn toggle_open(&mut self, now: f64) {
        if self.mode.is_open() {
            self.collapse(now);
            return;
        }
        self.set_mode(Mode::Expanded);
        self.hover.cancel();
        self.fade_content(now, true);
        self.retarget();
    }

    /// Close the card at once (the reference closes it as the window opens).
    pub fn collapse(&mut self, now: f64) {
        if self.mode == Mode::Idle {
            return;
        }
        self.set_mode(Mode::Idle);
        self.hover.cancel();
        self.fade_content(now, false);
        if let Some((_, _, until)) = self.notice.as_mut() {
            *until = until.max(now + 4.0);
        }
        self.retarget();
    }

    /// Open the card on the Tray page (the `--tray` diagnostic and tests).
    pub fn show_tray_page(&mut self, now: f64) {
        self.set_page(PageKind::Tray);
        if !self.mode.is_open() {
            self.toggle_open(now);
        }
    }

    /// Open the card on the Downloads page (the `--downloads` diagnostic).
    pub fn show_downloads_page(&mut self, now: f64) {
        self.set_page(PageKind::Downloads);
        if !self.mode.is_open() {
            self.toggle_open(now);
        }
    }

    /// Open the card on the Focus page (the `--focus` diagnostic).
    pub fn show_focus_page(&mut self, now: f64) {
        self.set_page(PageKind::Focus);
        if !self.mode.is_open() {
            self.toggle_open(now);
        }
    }

    /// Start a download at launch (the `--download <url>` diagnostic). The
    /// page is shown so its progress and buttons can be seen.
    pub fn start_download(&mut self, url: String) {
        self.show_downloads_page(self.last);
        self.downloads.field.set_text(&url);
        self.downloads_action(downloads_page::Hit::Start);
    }

    /// Show the Island settings in the card: the fallback when the compositor
    /// has no xdg-shell to open the window with.
    pub fn show_advanced_page(&mut self) {
        self.set_page(PageKind::SettingsAdvanced);
    }

    /// Switch the open card's page and slide the new one in.
    /// Show a notification now, replacing whichever one was up. The sender's
    /// timeout is honoured between 3 and 30 seconds (-1 is the 8 s default,
    /// 0 "never" is capped so the island cannot get stuck).
    /// The sender's picture and first action, handed in before `set_notice`.
    pub fn set_notice_extras(
        &mut self,
        image: Option<Artwork>,
        action: Option<(String, String)>,
        icon: Option<Artwork>,
    ) {
        self.pending_image = image;
        self.pending_action = action;
        self.pending_icon = icon;
    }

    pub fn set_notice(&mut self, notice: Notice, timeout_ms: i32, now: f64) -> bool {
        let seconds = if timeout_ms == 0 {
            30.0
        } else if timeout_ms < 0 {
            8.0
        } else {
            (f64::from(timeout_ms) / 1000.0).clamp(3.0, 30.0)
        };
        self.show_notice(notice, seconds, now)
    }

    fn show_notice(&mut self, mut notice: Notice, seconds: f64, now: f64) -> bool {
        // Taken before the words are checked, so a notice with nothing to say
        // cannot leave its icon for the next one.
        let hint_icon = self.pending_icon.take();
        let Some(said) = notice_data::compose(&notice) else {
            self.notice_close = Some((notice.id, 2));
            return false;
        };
        // Grouping: this app's notices within the window stack, and the newest
        // is the one shown (iOS does the same in its island). The count is the
        // badge; the history waits for the Notifications page.
        notice.count = self.remember_notice(&notice, now);
        if let Some((old, _, _)) = self.notice.take() {
            if old.id != notice.id {
                self.notice_close = Some((old.id, 2));
            }
        }
        self.notice_icon = hint_icon.or_else(|| self.app_icon(&notice.app_id, &notice.app));
        self.notice_image = self.pending_image.take();
        self.notice_action = self.pending_action.take();
        self.notice_fade = None;
        self.notice = Some((notice, said, now + seconds));
        if !self.mode.is_open() {
            self.follow_collapsed();
        }
        self.retarget();
        true
    }

    /// Today's completed focus sessions (local date).
    fn focus_today(&self) -> u32 {
        self.clock
            .as_ref()
            .and_then(|clock| self.focus_sessions.get(&day_key(clock)).copied())
            .unwrap_or(0)
    }

    /// The sessions the store handed in at start.
    pub fn set_focus_sessions(&mut self, sessions: BTreeMap<String, u32>) {
        self.focus_sessions = sessions;
    }

    pub fn focus_sessions(&self) -> &BTreeMap<String, u32> {
        &self.focus_sessions
    }

    /// Restore the timer kept from the last process; `elapsed` is the wall
    /// time the process was down (a running phase keeps counting).
    pub fn restore_focus_state(&mut self, saved: PomodoroSnapshot, elapsed: f64, now: f64) {
        self.pomodoro = Pomodoro::restore(self.settings.pomodoro.clone(), saved, elapsed, now);
        self.focus_state_dirty = false;
    }

    pub fn focus_snapshot(&self, now: f64) -> PomodoroSnapshot {
        self.pomodoro.snapshot(now)
    }

    /// Whether the timer state still needs writing.
    pub fn take_focus_state_dirty(&mut self) -> bool {
        std::mem::take(&mut self.focus_state_dirty)
    }

    /// Whether the last phase end asked for the chime.
    pub fn take_chime_request(&mut self) -> bool {
        std::mem::take(&mut self.chime_requested)
    }

    pub fn prayer_on(&self) -> bool {
        self.settings.addon_on(notch_core::addons::PRAYER_TIMES.id) && self.prayer_places.is_some()
    }

    pub fn set_prayer_places(&mut self, places: PlaceList) {
        self.prayer_places = Some(Arc::new(places));
        self.prayer_handled_until = Some(self.unix);
        self.prayer_countdown_cache = None;
        self.prayer_addon_busy = false;
        self.prayer_addon_error = None;
        self.resolve_prayer_place();
    }

    pub fn prayer_addon_installing(&self) -> bool {
        self.prayer_addon_busy
    }

    pub fn prayer_addon_error(&self) -> Option<&str> {
        self.prayer_addon_error.as_deref()
    }

    pub fn prayer_addon_pending(&mut self) {
        self.prayer_addon_busy = true;
        self.prayer_addon_error = None;
    }

    pub fn prayer_addon_failed(&mut self, error: String) {
        self.prayer_addon_busy = false;
        self.prayer_addon_error = Some(error);
    }

    pub fn take_addon_request(&mut self) -> Option<AddonRequest> {
        self.addon_request.take()
    }

    fn clear_prayer_state(&mut self) {
        self.stop_prayer_adzan();
        self.prayer_places = None;
        self.prayer_place = None;
        self.prayer_suggested = false;
        self.reset_prayer_search();
        self.prayer_countdown_ok = None;
        self.outgoing_prayer = None;
        self.prayer_handled_until = None;
        self.prayer_countdown_cache = None;
        self.prayer_addon_busy = false;
        self.prayer_addon_error = None;
        if self.page == PageKind::Prayer {
            self.set_page(PageKind::System);
        }
    }

    fn resolve_prayer_place(&mut self) {
        self.prayer_countdown_cache = None;
        let Some(list) = self.prayer_places.clone() else {
            return;
        };
        let chosen = self.settings.prayer.place.as_deref().and_then(|id| {
            prayer_data::find_saved(&list, self.settings.prayer.world_place.as_deref(), id)
        });
        self.prayer_suggested = chosen.is_none();
        self.prayer_place = chosen.or_else(|| {
            let offset = notch_core::datetime::local_offset_minutes()?;
            prayer_data::suggested_place_id(offset).and_then(|id| list.find(id).cloned())
        });
    }

    fn prayer_site(&self) -> Option<Site> {
        self.prayer_place
            .as_ref()
            .and_then(|place| place.site_for(self.settings.prayer.follow))
    }

    fn prayer_place_line(&self) -> String {
        if self.prayer_suggested {
            "From your time zone".into()
        } else if self.settings.prayer.follow_location {
            "Your last location".into()
        } else {
            "Picked by you".into()
        }
    }

    fn prayer_view(&self) -> prayer_page::View<'_> {
        if self.page != PageKind::Prayer || self.prayer_picking {
            return prayer_page::View {
                site: None,
                place_label: String::new(),
                place_line: String::new(),
                times: None,
                next: None,
                day: 0,
                now: self.unix,
                hijri: None,
                sound: self.settings.prayer.sound,
                remind_before: self.settings.prayer.remind_before_min > 0,
                picking: self.prayer_picking,
                query: &self.prayer_query,
                results: &self.prayer_results,
                follow: self.settings.prayer.follow,
                world_searching: self.prayer_world_loading || self.prayer_search_waiting,
                world_failed: self.prayer_world_failed,
            };
        }
        let site = self.prayer_site();
        let now = self.unix;
        let day = site.as_ref().map_or(0, |site| site.local_day(now));
        let times = site
            .as_ref()
            .and_then(|site| prayer_data::day_times(site, day));
        let next = site
            .as_ref()
            .and_then(|site| prayer_data::next_prayer(site, now));
        let hijri = site
            .as_ref()
            .map(|_| notch_core::hijri::date(self.settings.prayer.follow.calendar(), day));
        prayer_page::View {
            site,
            place_label: self
                .prayer_place
                .as_ref()
                .map(|place| place.label.clone())
                .unwrap_or_default(),
            place_line: self.prayer_place_line(),
            times,
            next,
            day,
            now,
            hijri,
            sound: self.settings.prayer.sound,
            remind_before: self.settings.prayer.remind_before_min > 0,
            picking: self.prayer_picking,
            query: &self.prayer_query,
            results: &self.prayer_results,
            follow: self.settings.prayer.follow,
            world_searching: self.prayer_world_loading || self.prayer_search_waiting,
            world_failed: self.prayer_world_failed,
        }
    }

    fn reset_prayer_search(&mut self) {
        self.prayer_picking = false;
        self.prayer_query.clear();
        self.prayer_results.clear();
        self.prayer_world_results.clear();
        self.prayer_search_serial = self.prayer_search_serial.wrapping_add(1);
        self.prayer_search_query.clear();
        self.prayer_search_due = None;
        self.prayer_search_waiting = false;
        self.prayer_world_loading = false;
        self.prayer_world_failed = false;
        self.geocode_request = None;
    }

    fn open_prayer_picker(&mut self) {
        self.reset_prayer_search();
        self.prayer_picking = true;
    }

    fn refresh_prayer_results(&mut self) {
        let query = self.prayer_query.text().trim().to_string();
        if query == self.prayer_search_query {
            return;
        }
        self.prayer_search_query = query;
        self.prayer_search_serial = self.prayer_search_serial.wrapping_add(1);
        self.prayer_world_results.clear();
        self.prayer_search_due = None;
        self.prayer_search_waiting = false;
        self.prayer_world_loading = false;
        self.prayer_world_failed = false;
        self.geocode_request = None;
        self.merge_prayer_results();
        let letters = self
            .prayer_search_query
            .chars()
            .filter(|c| c.is_alphanumeric())
            .count();
        if self.prayer_picking && letters >= 2 {
            self.prayer_search_waiting = true;
        }
    }

    fn merge_prayer_results(&mut self) {
        let mut combined = Vec::new();
        if let Some(list) = self.prayer_places.as_ref() {
            combined.extend(
                list.search(&self.prayer_search_query, 8)
                    .into_iter()
                    .cloned(),
            );
        }
        for place in &self.prayer_world_results {
            if combined.len() >= 8 {
                break;
            }
            if combined.iter().any(|p| p.id == place.id) {
                continue;
            }
            if self.prayer_places.as_ref().is_some_and(|list| {
                list.nearest(place.lat, place.lng)
                    .is_some_and(|(_, km)| km < 15.0)
            }) {
                continue;
            }
            combined.push(place.clone());
        }
        self.prayer_results = combined;
    }

    fn prayer_search_tick(&mut self, now: f64) {
        if !self.prayer_picking || self.prayer_search_query.is_empty() {
            self.prayer_search_waiting = false;
            self.prayer_search_due = None;
            return;
        }
        if self.prayer_search_waiting && self.prayer_search_due.is_none() {
            self.prayer_search_due = Some(now + PRAYER_SEARCH_DEBOUNCE);
            self.generation = self.generation.wrapping_add(1);
        }
        if self.prayer_search_due.is_some_and(|at| now >= at) {
            self.prayer_search_due = None;
            self.prayer_search_waiting = false;
            self.prayer_world_loading = true;
            self.prayer_world_failed = false;
            self.geocode_request = Some(geocode::Query {
                id: self.prayer_search_serial,
                text: self.prayer_search_query.clone(),
            });
            self.generation = self.generation.wrapping_add(1);
        }
    }

    pub fn take_geocode_request(&mut self) -> Option<geocode::Query> {
        self.geocode_request.take()
    }

    pub fn set_geocode_result(&mut self, event: geocode::Event) -> bool {
        if !self.prayer_picking
            || event.id != self.prayer_search_serial
            || event.text != self.prayer_search_query
        {
            return false;
        }
        self.prayer_world_loading = false;
        match event.result {
            Ok(places) => {
                self.prayer_world_failed = false;
                self.prayer_world_results = places;
            }
            Err(_) => {
                self.prayer_world_failed = true;
                self.prayer_world_results.clear();
            }
        }
        self.merge_prayer_results();
        self.generation = self.generation.wrapping_add(1);
        true
    }

    fn choose_prayer_place(&mut self, id: &str) {
        let chosen = if id.starts_with(prayer_data::world::ID_PREFIX) {
            self.prayer_results
                .iter()
                .find(|place| place.id == id)
                .cloned()
                .or_else(|| {
                    self.settings
                        .prayer
                        .world_place
                        .as_deref()
                        .and_then(prayer_data::geocode::saved_place)
                })
        } else {
            self.prayer_places
                .as_ref()
                .and_then(|list| list.find(id))
                .cloned()
        };
        let Some(place) = chosen else {
            return;
        };
        self.settings.prayer.place = Some(place.id.clone());
        self.settings.prayer.world_place = place.world_lines.clone().filter(|_| place.is_world());
        self.settings.prayer.follow_location = false;
        self.settings_dirty = true;
        self.prayer_suggested = false;
        self.prayer_place = Some(place);
        self.reset_prayer_search();
        self.prayer_countdown_cache = None;
    }

    pub fn show_prayer_page(&mut self, now: f64) {
        self.set_page(PageKind::Prayer);
        if !self.mode.is_open() {
            self.toggle_open(now);
        }
    }

    pub fn take_open_url(&mut self) -> Option<String> {
        self.open_url_request.take()
    }

    fn prayer_countdown(&mut self) -> Option<(prayer_data::Prayer, i64)> {
        if !self.prayer_on() {
            return None;
        }
        let minute = self.unix.div_euclid(60);
        let (prayer, left, at) = match self.prayer_countdown_cache {
            Some((bucket, value)) if bucket == minute => value?,
            _ => {
                let value = self.prayer_site().and_then(|site| {
                    let (moment, left) = prayer_data::countdown(
                        &site,
                        self.unix,
                        self.settings.prayer.remind_before_min,
                    )?;
                    Some((moment.prayer, left, moment.at))
                });
                self.prayer_countdown_cache = Some((minute, value));
                value?
            }
        };
        if self.prayer_countdown_ok == Some(at) {
            return None;
        }
        Some((prayer, left))
    }

    pub fn prayer_countdown_active(&mut self) -> bool {
        self.prayer_countdown().is_some()
    }

    pub fn notice_active(&self) -> bool {
        self.notice.is_some() || self.notice_fade.is_some()
    }

    fn put_prayer_countdown_away(&mut self) {
        let Some(site) = self.prayer_site() else {
            return;
        };
        if let Some((moment, _)) =
            prayer_data::countdown(&site, self.unix, self.settings.prayer.remind_before_min)
        {
            self.prayer_countdown_ok = Some(moment.at);
            self.prayer_countdown_cache = None;
            self.follow_collapsed();
            self.retarget();
        }
    }

    fn prayer_tick(&mut self) {
        if !self.prayer_on() {
            return;
        }
        let Some(from) = self.prayer_handled_until else {
            self.prayer_handled_until = Some(self.unix);
            return;
        };
        // Prayer moments fall on whole minutes: checking once a minute still
        // catches every one (and any missed after sleep) without recomputing
        // the day's schedule on every one-second tick.
        if self.unix.div_euclid(60) <= from.div_euclid(60) {
            return;
        }
        let Some(site) = self.prayer_site() else {
            self.prayer_handled_until = Some(self.unix);
            return;
        };
        self.prayer_handled_until = Some(self.unix);
        for moment in prayer_data::prayers_between(&site, from, self.unix) {
            match prayer_data::due(moment.at, self.unix) {
                prayer_data::Due::Ring => self.prayer_moment(&site, moment, true),
                prayer_data::Due::Quiet => self.prayer_moment(&site, moment, false),
                prayer_data::Due::Skip => {}
            }
        }
    }

    fn prayer_moment(&mut self, site: &Site, moment: prayer_data::PrayerMoment, ring: bool) {
        let place = self
            .prayer_place
            .as_ref()
            .map_or(String::new(), |place| place.label.clone());
        let quiet = !ring || !self.visible_any;
        let sound = if quiet {
            PrayerSound::Silent
        } else {
            self.settings.prayer.sound
        };
        let mut adzan = false;
        match sound {
            // The recording is not Subuh's adzan: Subuh gets the tone.
            PrayerSound::Adzan if moment.prayer != prayer_data::Prayer::Subuh => {
                adzan = true;
                self.prayer_adzan_playing = true;
                self.prayer_adzan_request = Some(adzan::Request::Play);
            }
            PrayerSound::Adzan | PrayerSound::Tone => self.chime_requested = true,
            PrayerSound::Silent => {}
        }
        let notice = Notice {
            id: PRAYER_NOTICE_ID,
            app: "Prayer".into(),
            app_id: PRAYER_APP_ID.into(),
            summary: prayer_page::moment_title(moment.prayer),
            body: format!("{} \u{b7} {place}", site.hhmm(moment.at)),
            urgency: 1,
            launch: None,
            count: 1,
        };
        let action = adzan.then(|| ("stop".to_string(), "Stop".to_string()));
        self.set_notice_extras(None, action, None);
        let seconds = if adzan { 200.0 } else { 60.0 };
        self.show_notice(notice, seconds, self.last);
    }

    pub fn adzan_started(&mut self) {
        if let Some(player) = self.adzan_pause_player() {
            media_service::send(Some(&player), media_service::MediaCommand::PlayPause);
        }
    }

    fn adzan_pause_player(&self) -> Option<String> {
        if !self.settings.prayer.pause_music || !self.song_playing() {
            return None;
        }
        self.media.as_ref().map(|media| media.player.clone())
    }

    pub fn adzan_failed(&mut self, now: f64) {
        if !self.prayer_adzan_playing {
            return;
        }
        self.prayer_adzan_playing = false;
        self.chime_requested = true;
        if self
            .notice_action
            .as_ref()
            .is_some_and(|(key, _)| key == "stop")
        {
            self.notice_action = None;
            if let Some((_, _, until)) = self.notice.as_mut() {
                *until = until.min(now + 60.0);
            }
            self.retarget();
        }
    }

    pub fn adzan_ended(&mut self, now: f64) {
        if !self.prayer_adzan_playing {
            return;
        }
        self.prayer_adzan_playing = false;
        if self
            .notice_action
            .as_ref()
            .is_some_and(|(key, _)| key == "stop")
        {
            if let Some((_, _, until)) = self.notice.as_mut() {
                *until = until.min(now + 4.0);
            }
        }
    }

    pub fn take_adzan_request(&mut self) -> Option<adzan::Request> {
        self.prayer_adzan_request.take()
    }

    fn stop_prayer_adzan(&mut self) {
        if self.prayer_adzan_playing {
            self.prayer_adzan_playing = false;
            self.prayer_adzan_request = Some(adzan::Request::Stop);
        }
    }

    fn market_slot(category: markets_data::Category) -> usize {
        match category {
            markets_data::Category::Stocks => 0,
            markets_data::Category::Currency => 1,
            markets_data::Category::Crypto => 2,
        }
    }

    pub fn markets_on(&self) -> bool {
        self.settings.addon_on("markets")
    }

    pub fn set_markets(&mut self, store: markets_data::MarketStore) {
        self.markets_store = store;
        self.markets_store.tidy();
        self.markets_store_dirty = false;
        self.markets_watch_dirty = true;
        self.generation = self.generation.wrapping_add(1);
    }

    pub fn markets_store(&self) -> &markets_data::MarketStore {
        &self.markets_store
    }

    pub fn take_markets_dirty(&mut self) -> bool {
        std::mem::take(&mut self.markets_store_dirty)
    }

    fn markets_view(&self) -> markets_page::View<'_> {
        let category = self.markets_category;
        let list = self.markets_store.list(category);
        let slot = Self::market_slot(category);
        let board = self.markets_boards[slot].as_ref();
        let quote = board.and_then(|b| b.quote(&list.pick));
        let kind = quote
            .map(|q| q.kind)
            .unwrap_or_else(|| markets_data::kind_for(category, &list.pick));
        let phase = markets_data::session_phase(self.unix);
        let status = match quote {
            Some(q) => markets_data::status(q.kind, q.delayed, &q.source, phase),
            None => match board {
                Some(b) => markets_data::status(kind, b.delayed, &b.source, phase),
                None if self.markets_trouble.is_some() => "Offline".into(),
                None => "Getting prices…".into(),
            },
        };
        let error = self.markets_trouble.map(|t| match t {
            markets_service::Trouble::Offline => "Offline".to_string(),
            markets_service::Trouble::Server => "Server error".to_string(),
        });
        let chart = self.markets_chart.as_ref().filter(|_| {
            self.markets_chart_key
                .as_ref()
                .is_some_and(|(cat, code, range)| {
                    *cat == category && code == &list.pick && *range == list.range
                })
        });
        markets_page::View {
            category,
            store: &self.markets_store,
            board,
            chart,
            adding: self.markets_adding,
            editing: self.markets_editing,
            query: &self.markets_query,
            results: &self.markets_results,
            hover: self.markets_hover.as_deref(),
            drag: self
                .markets_drag
                .as_ref()
                .map(|(code, _, _, dy)| (code.as_str(), *dy)),
            scroll: self.markets_scroll,
            now: self.unix,
            status,
            error,
            scrub: self.markets_scrub,
        }
    }

    fn markets_watch_now(&self) -> bool {
        self.markets_on()
            && self.mode.is_open()
            && self.page == PageKind::Markets
            && self.visible_any
    }

    pub fn take_markets_watch(&mut self) -> Option<markets_service::Watch> {
        let open = self.markets_watch_now();
        if !self.markets_watch_dirty && open == self.markets_watch_open {
            return None;
        }
        if !open && !self.markets_watch_open {
            self.markets_watch_dirty = false;
            return None;
        }
        self.markets_watch_dirty = false;
        self.markets_watch_open = open;
        let category = self.markets_category;
        let list = self.markets_store.list(category);
        let chart = if open && !list.pick.is_empty() {
            Some(markets_service::ChartWant {
                code: list.pick.clone(),
                range: list.range,
            })
        } else {
            None
        };
        let query_letters = self
            .markets_search_query
            .chars()
            .filter(|c| c.is_alphanumeric())
            .count();
        let search = if open
            && self.markets_adding
            && query_letters >= 2
            && !self.markets_search_waiting
            && self.markets_search_due.is_none()
        {
            Some(markets_service::SearchWant {
                serial: self.markets_search_serial,
                category,
                query: self.markets_search_query.clone(),
                skip: list.codes.clone(),
            })
        } else {
            None
        };
        Some(markets_service::Watch {
            open,
            category,
            codes: list.codes.clone(),
            chart,
            search,
        })
    }

    fn markets_watch_sync(&mut self) {
        if self.markets_watch_now() != self.markets_watch_open {
            self.markets_watch_dirty = true;
        }
    }

    fn clear_markets_search(&mut self) {
        self.markets_adding = false;
        self.markets_query.clear();
        self.markets_results.clear();
        self.markets_search_serial = self.markets_search_serial.wrapping_add(1);
        self.markets_search_query.clear();
        self.markets_search_due = None;
        self.markets_search_waiting = false;
        self.markets_search_loading = false;
    }

    fn open_markets_search(&mut self) {
        self.markets_editing = false;
        self.markets_adding = true;
        self.markets_query.clear();
        self.markets_results.clear();
        self.markets_search_serial = self.markets_search_serial.wrapping_add(1);
        self.markets_search_query.clear();
        self.markets_search_due = None;
        self.markets_search_waiting = false;
        self.markets_search_loading = false;
        self.generation = self.generation.wrapping_add(1);
    }

    fn markets_query_changed(&mut self) {
        let query = self.markets_query.text().trim().to_string();
        if query == self.markets_search_query {
            return;
        }
        self.markets_search_query = query;
        self.markets_search_serial = self.markets_search_serial.wrapping_add(1);
        self.markets_results.clear();
        self.markets_search_due = None;
        self.markets_search_loading = false;
        let letters = self
            .markets_search_query
            .chars()
            .filter(|c| c.is_alphanumeric())
            .count();
        self.markets_search_waiting =
            self.markets_adding && letters >= 2 && !self.markets_search_query.is_empty();
        self.generation = self.generation.wrapping_add(1);
    }

    fn markets_search_tick(&mut self, now: f64) {
        if !self.markets_on()
            || self.page != PageKind::Markets
            || !self.markets_adding
            || self.markets_search_query.is_empty()
        {
            self.markets_search_waiting = false;
            self.markets_search_due = None;
            return;
        }
        if self.markets_search_waiting && self.markets_search_due.is_none() {
            self.markets_search_due = Some(now + MARKETS_SEARCH_DEBOUNCE);
            self.generation = self.generation.wrapping_add(1);
        }
        if self.markets_search_due.is_some_and(|at| now >= at) {
            self.markets_search_due = None;
            self.markets_search_waiting = false;
            self.markets_search_loading = true;
            self.markets_watch_dirty = true;
            self.generation = self.generation.wrapping_add(1);
        }
    }

    fn set_markets_category(&mut self, category: markets_data::Category) {
        if category == self.markets_category {
            return;
        }
        self.markets_category = category;
        self.clear_markets_search();
        self.markets_editing = false;
        self.markets_scroll = 0.0;
        self.markets_scrub = None;
        self.markets_scrub_held = false;
        self.markets_chart = None;
        self.markets_chart_key = None;
        self.markets_drag = None;
        self.markets_trouble = None;
        self.markets_watch_dirty = true;
        self.generation = self.generation.wrapping_add(1);
    }

    fn select_markets_row(&mut self, code: &str) {
        let list = self.markets_store.list_mut(self.markets_category);
        if list.pick == code {
            return;
        }
        list.pick = code.to_string();
        self.markets_chart = None;
        self.markets_chart_key = None;
        self.markets_scrub = None;
        self.markets_scrub_held = false;
        self.markets_store_dirty = true;
        self.markets_watch_dirty = true;
        self.generation = self.generation.wrapping_add(1);
    }

    fn cycle_markets_show(&mut self) {
        let list = self.markets_store.list_mut(self.markets_category);
        list.show = list.show.next();
        self.markets_store_dirty = true;
        self.generation = self.generation.wrapping_add(1);
    }

    fn set_markets_range(&mut self, range: markets_data::Range) {
        let list = self.markets_store.list_mut(self.markets_category);
        if list.range == range {
            return;
        }
        list.range = range;
        self.markets_chart = None;
        self.markets_chart_key = None;
        self.markets_scrub = None;
        self.markets_scrub_held = false;
        self.markets_store_dirty = true;
        self.markets_watch_dirty = true;
        self.generation = self.generation.wrapping_add(1);
    }

    fn toggle_markets_edit(&mut self) {
        self.markets_editing = !self.markets_editing;
        if self.markets_editing {
            self.clear_markets_search();
        }
        self.markets_drag = None;
        self.generation = self.generation.wrapping_add(1);
    }

    fn markets_scroll_max(&self) -> f32 {
        let list = self.markets_store.list(self.markets_category);
        let rows =
            list.codes.len() + usize::from(self.markets_category == markets_data::Category::Stocks);
        (rows as f32 * markets_page::ROW_H + markets_page::ADD_H - markets_page::WORKSPACE_H)
            .max(0.0)
    }

    fn clamp_markets_scroll(&mut self) {
        self.markets_scroll = self.markets_scroll.clamp(0.0, self.markets_scroll_max());
    }

    fn delete_markets_code(&mut self, code: &str) {
        let list = self.markets_store.list_mut(self.markets_category);
        if !list.remove(code) {
            return;
        }
        self.markets_store_dirty = true;
        self.markets_chart = None;
        self.markets_chart_key = None;
        self.markets_scrub = None;
        self.markets_scrub_held = false;
        self.clamp_markets_scroll();
        self.markets_watch_dirty = true;
        self.generation = self.generation.wrapping_add(1);
    }

    fn choose_markets_code(&mut self, code: &str) {
        let Some(code) = markets_data::normalize(self.markets_category, code) else {
            return;
        };
        let added = {
            let list = self.markets_store.list_mut(self.markets_category);
            list.add(&code)
        };
        if !added {
            return;
        }
        self.markets_store_dirty = true;
        self.clear_markets_search();
        self.markets_watch_dirty = true;
        self.clamp_markets_scroll();
        self.generation = self.generation.wrapping_add(1);
    }

    fn scrub_markets_at(&mut self, permille: u64) -> bool {
        let list = self.markets_store.list(self.markets_category);
        let points: Vec<(i64, f64)> = self
            .markets_chart
            .as_ref()
            .filter(|_| {
                self.markets_chart_key
                    .as_ref()
                    .is_some_and(|(cat, code, range)| {
                        *cat == self.markets_category && code == &list.pick && *range == list.range
                    })
            })
            .map(|h| h.points.clone())
            .or_else(|| {
                (list.range == markets_data::Range::Day)
                    .then(|| {
                        self.markets_boards[Self::market_slot(self.markets_category)]
                            .as_ref()
                            .and_then(|b| b.quote(&list.pick))
                            .map(|q| q.spark.clone())
                    })
                    .flatten()
            })
            .unwrap_or_default();
        let Some(first) = points.first() else {
            if self.markets_scrub.take().is_some() {
                self.generation = self.generation.wrapping_add(1);
                return true;
            }
            return false;
        };
        let last = points.last().copied().unwrap_or(*first);
        let f = permille as f64 / 1000.0;
        let target = first.0 as f64 + (last.0 - first.0) as f64 * f;
        let nearest = points
            .iter()
            .min_by(|a, b| {
                (a.0 as f64 - target)
                    .abs()
                    .total_cmp(&(b.0 as f64 - target).abs())
            })
            .copied();
        if self.markets_scrub == nearest {
            return false;
        }
        self.markets_scrub = nearest;
        self.generation = self.generation.wrapping_add(1);
        true
    }

    fn markets_click(&mut self, hit: markets_page::Hit, at: Point) {
        match hit {
            markets_page::Hit::Category(category) => self.set_markets_category(category),
            markets_page::Hit::Row(code) => self.select_markets_row(&code),
            markets_page::Hit::Cycle(_) => self.cycle_markets_show(),
            markets_page::Hit::Range(range) => self.set_markets_range(range),
            markets_page::Hit::Add => {
                if !self.markets_store.list(self.markets_category).full() {
                    self.open_markets_search();
                }
            }
            markets_page::Hit::AddResult(index) => {
                if let Some(hit) = self.markets_results.get(index).cloned() {
                    self.choose_markets_code(&hit.code);
                }
            }
            markets_page::Hit::Edit => self.toggle_markets_edit(),
            markets_page::Hit::Delete(code) => self.delete_markets_code(&code),
            markets_page::Hit::Drag(code) => {
                if code == markets_data::INDEX {
                    return;
                }
                let index = self
                    .markets_store
                    .list(self.markets_category)
                    .codes
                    .iter()
                    .position(|c| c == &code)
                    .unwrap_or(0);
                self.markets_drag = Some((code, index, at.y, 0.0));
                self.generation = self.generation.wrapping_add(1);
            }
            markets_page::Hit::Scrub(permille) => {
                self.markets_scrub_held = true;
                let _ = self.scrub_markets_at(permille);
            }
            markets_page::Hit::CloseSearch => {
                self.clear_markets_search();
                self.generation = self.generation.wrapping_add(1);
            }
        }
    }

    fn clear_markets_state(&mut self) {
        self.markets_boards = [None, None, None];
        self.markets_chart = None;
        self.markets_chart_key = None;
        self.markets_scrub = None;
        self.markets_scrub_held = false;
        self.markets_hover = None;
        self.markets_drag = None;
        self.markets_editing = false;
        self.markets_trouble = None;
        self.markets_scroll = 0.0;
        self.clear_markets_search();
        self.markets_watch_dirty = true;
        if self.page == PageKind::Markets {
            self.set_page(PageKind::System);
        }
        self.generation = self.generation.wrapping_add(1);
    }

    pub fn markets_event(&mut self, event: markets_service::Event) -> bool {
        match event {
            markets_service::Event::Board { category, board } => {
                let slot = Self::market_slot(category);
                self.markets_boards[slot] = Some(board);
                if category == self.markets_category {
                    self.markets_trouble = None;
                }
                self.generation = self.generation.wrapping_add(1);
                true
            }
            markets_service::Event::Spark {
                category,
                code,
                points,
            } => {
                let slot = Self::market_slot(category);
                let Some(board) = self.markets_boards[slot].as_mut() else {
                    return false;
                };
                let Some(q) = board.rows.iter_mut().find(|q| q.code == code) else {
                    return false;
                };
                q.spark = points;
                self.generation = self.generation.wrapping_add(1);
                true
            }
            markets_service::Event::Chart {
                code,
                range,
                result,
            } => {
                let list = self.markets_store.list(self.markets_category);
                if list.pick != code || list.range != range {
                    return false;
                }
                match result {
                    Ok(history) => {
                        self.markets_chart_key = Some((self.markets_category, code, range));
                        self.markets_chart = Some(history);
                        self.markets_trouble = None;
                    }
                    Err(trouble) => self.markets_trouble = Some(trouble),
                }
                self.generation = self.generation.wrapping_add(1);
                true
            }
            markets_service::Event::Search {
                serial,
                category,
                result,
            } => {
                if category != self.markets_category
                    || serial != self.markets_search_serial
                    || !self.markets_adding
                    || self.markets_search_query.is_empty()
                {
                    return false;
                }
                self.markets_search_loading = false;
                match result {
                    Ok(hits) => {
                        self.markets_results = hits;
                        self.markets_trouble = None;
                    }
                    Err(trouble) => {
                        self.markets_results.clear();
                        self.markets_trouble = Some(trouble);
                    }
                }
                self.generation = self.generation.wrapping_add(1);
                true
            }
            markets_service::Event::Failed { category, trouble } => {
                if category != self.markets_category {
                    return false;
                }
                self.markets_trouble = Some(trouble);
                self.generation = self.generation.wrapping_add(1);
                true
            }
        }
    }

    /// Whether a completed session still needs writing.
    pub fn take_focus_dirty(&mut self) -> bool {
        std::mem::take(&mut self.focus_dirty)
    }

    /// The local day's first Unix second, for "done today".
    fn tasks_day_start(&self) -> i64 {
        self.clock
            .as_ref()
            .and_then(|clock| clock.day_start_unix())
            .unwrap_or(0)
    }

    fn tasks_view(&self) -> tasks_page::View<'_> {
        tasks_page::View {
            field: &self.tasks_field,
            focus: self.tasks_focus,
            tasks: &self.tasks,
            scroll: self.tasks_anim.scroll,
            hover: self.tasks_hover,
            hover_delete: self.tasks_hover_delete,
            hover_input: self.tasks_hover_input,
            undo: self
                .tasks_undo
                .as_ref()
                .is_some_and(|(_, t0)| self.last - *t0 < TASKS_UNDO_S),
            day_start: self.tasks_day_start(),
            progress: self.tasks_anim.progress,
            rows_y: Some(&self.tasks_anim.rows),
            appeared: Some(&self.tasks_anim.appeared),
            toggled: self.tasks_anim.toggled,
            now: self.last,
        }
    }

    fn tasks_display_ids(&self) -> Vec<u64> {
        self.tasks
            .display_order(self.tasks_day_start())
            .iter()
            .map(|task| task.id)
            .collect()
    }

    /// Keep the scroll inside the list after it shrinks.
    fn clamp_tasks_scroll(&mut self) {
        let count = self.tasks.display_order(self.tasks_day_start()).len() as f32;
        let max = (count * tasks_page::ROW_H - tasks_page::LIST_H).max(0.0);
        self.tasks_scroll = self.tasks_scroll.clamp(0.0, max);
    }

    /// Add what the field holds; the field is cleared and keeps focus for a
    /// quick next entry. A blank field clears itself without touching the list.
    fn tick_tasks(&mut self, now: f64, dt: f32) {
        let visible = self.mode.is_open() && self.page == PageKind::Tasks;
        let stale = !visible || now - self.tasks_anim.last_draw > TASKS_STALE_S;
        let ids = self.tasks_display_ids();
        let (done, total) = self.tasks.today_progress(self.tasks_day_start());
        let progress_target = if total > 0 {
            done as f32 / total as f32
        } else {
            0.0
        };
        if stale {
            self.tasks_anim.scroll = self.tasks_scroll;
            self.tasks_anim.rows.clear();
            for (i, id) in ids.iter().enumerate() {
                self.tasks_anim
                    .rows
                    .insert(*id, i as f32 * tasks_page::ROW_H);
            }
            self.tasks_anim.move_ids = ids;
            self.tasks_anim.move_from.clear();
            self.tasks_anim.move_t0 = now;
            self.tasks_anim.progress = progress_target;
            self.tasks_anim.progress_from = progress_target;
            self.tasks_anim.progress_to = progress_target;
            self.tasks_anim.progress_t0 = now;
            self.tasks_anim.appeared.clear();
            self.tasks_anim.toggled = None;
            self.tasks_anim.moving = false;
            return;
        }
        let mut moving = false;
        let smooth = 1.0 - (-tasks_page::GLIDE_RATE * dt).exp();
        let dy = self.tasks_scroll - self.tasks_anim.scroll;
        if dy.abs() > 0.3 {
            let next = self.tasks_anim.scroll + dy * smooth;
            if (self.tasks_scroll - next).abs() < 0.3 {
                self.tasks_anim.scroll = self.tasks_scroll;
            } else {
                self.tasks_anim.scroll = next;
                moving = true;
            }
        }
        if self.tasks_anim.move_ids != ids {
            self.tasks_anim.move_from = self.tasks_anim.rows.clone();
            self.tasks_anim.move_ids = ids.clone();
            self.tasks_anim.move_t0 = now;
        }
        let move_elapsed = (now - self.tasks_anim.move_t0).max(0.0);
        let mt = (move_elapsed / TASKS_MOVE_S).clamp(0.0, 1.0) as f32;
        let me = if mt >= 1.0 {
            1.0
        } else {
            tasks_page::spring_curve(move_elapsed as f32, 0.38, 0.80).clamp(0.0, 1.08)
        };
        let keep: HashSet<u64> = ids.iter().copied().collect();
        self.tasks_anim.rows.retain(|id, _| keep.contains(id));
        self.tasks_anim.move_from.retain(|id, _| keep.contains(id));
        for (i, id) in ids.iter().enumerate() {
            let target = i as f32 * tasks_page::ROW_H;
            let from = self.tasks_anim.move_from.get(id).copied().unwrap_or(target);
            let y = if mt >= 1.0 {
                target
            } else {
                from + (target - from) * me
            };
            if (target - y).abs() > 0.05 {
                moving = true;
            }
            self.tasks_anim.rows.insert(*id, y);
        }
        if (self.tasks_anim.progress_to - progress_target).abs() > 1e-4 {
            self.tasks_anim.progress_from = self.tasks_anim.progress;
            self.tasks_anim.progress_to = progress_target;
            self.tasks_anim.progress_t0 = now;
        }
        let prog_elapsed = (now - self.tasks_anim.progress_t0).max(0.0);
        let pt = (prog_elapsed / TASKS_MOVE_S).clamp(0.0, 1.0) as f32;
        let pe = if pt >= 1.0 {
            1.0
        } else {
            tasks_page::spring_curve(prog_elapsed as f32, 0.38, 0.90).clamp(0.0, 1.0)
        };
        let pv = self.tasks_anim.progress_from
            + (self.tasks_anim.progress_to - self.tasks_anim.progress_from) * pe;
        if (self.tasks_anim.progress_to - pv).abs() > 0.001 {
            moving = true;
        }
        self.tasks_anim.progress = if pt >= 1.0 {
            self.tasks_anim.progress_to
        } else {
            pv
        };
        self.tasks_anim
            .appeared
            .retain(|_, t0| now - *t0 < tasks_page::APPEAR_S);
        if !self.tasks_anim.appeared.is_empty() {
            moving = true;
        }
        if let Some((_, t0)) = self.tasks_anim.toggled {
            if now - t0 >= tasks_page::POP_S {
                self.tasks_anim.toggled = None;
            } else {
                moving = true;
            }
        }
        self.tasks_anim.moving = moving;
    }

    fn tasks_add(&mut self) {
        let text = self.tasks_field.text().to_string();
        if text.trim().is_empty() {
            self.tasks_field.clear();
            return;
        }
        if self.tasks.make_room(self.tasks_day_start()) > 0 {
            self.tasks_dirty = true;
        }
        let Some(id) = self.tasks.add(&text, unix_now()) else {
            return;
        };
        self.tasks_field.clear();
        self.tasks_dirty = true;
        self.tasks_anim.appeared.insert(id, self.last);
        self.tasks_hover = None;
        self.tasks_hover_delete = false;
        self.tasks_hover_input = false;
        let idx = self
            .tasks
            .display_order(self.tasks_day_start())
            .iter()
            .position(|task| task.id == id)
            .unwrap_or(0) as f32;
        let y = idx * tasks_page::ROW_H;
        if y + tasks_page::ROW_H > self.tasks_scroll + tasks_page::LIST_H {
            self.tasks_scroll = y + tasks_page::ROW_H - tasks_page::LIST_H;
        }
        self.clamp_tasks_scroll();
    }

    fn tasks_delete(&mut self, id: u64, now: f64) {
        let Some(task) = self.tasks.tasks.iter().find(|t| t.id == id).cloned() else {
            return;
        };
        if self.tasks.remove(id) {
            self.tasks_dirty = true;
            self.offer_tasks_undo(vec![task], now);
            self.tasks_hover = None;
            self.tasks_hover_delete = false;
            self.tasks_hover_input = false;
            self.tasks_hover_input = false;
            self.clamp_tasks_scroll();
        }
    }

    fn tasks_clear_done(&mut self, now: f64) {
        let removed: Vec<Task> = self
            .tasks
            .tasks
            .iter()
            .filter(|t| t.done)
            .cloned()
            .collect();
        if self.tasks.clear_done() > 0 {
            self.tasks_dirty = true;
            self.offer_tasks_undo(removed, now);
            self.tasks_hover = None;
            self.tasks_hover_delete = false;
            self.tasks_hover_input = false;
            self.tasks_hover_input = false;
            self.clamp_tasks_scroll();
        }
    }

    /// Remember removed tasks for Undo; a removal while it is still offered
    /// joins the same snapshot.
    fn offer_tasks_undo(&mut self, removed: Vec<Task>, now: f64) {
        if removed.is_empty() {
            return;
        }
        match self.tasks_undo.as_mut() {
            Some((tasks, t0)) if now - *t0 < TASKS_UNDO_S => {
                tasks.extend(removed);
                *t0 = now;
            }
            _ => self.tasks_undo = Some((removed, now)),
        }
    }

    fn tasks_restore(&mut self) {
        let Some((mut tasks, _)) = self.tasks_undo.take() else {
            return;
        };
        tasks.sort_by_key(|task| (task.done, std::cmp::Reverse(task.done_unix)));
        let restored = self.tasks.restore(tasks);
        for id in restored {
            self.tasks_anim.appeared.insert(id, self.last);
        }
        self.tasks_dirty = true;
        self.tasks_hover = None;
        self.tasks_hover_delete = false;
        self.tasks_hover_input = false;
        self.clamp_tasks_scroll();
    }

    /// The list the store handed in at start.
    pub fn set_tasks(&mut self, tasks: TaskList) {
        self.tasks = tasks;
    }

    pub fn tasks(&self) -> &TaskList {
        &self.tasks
    }

    /// Whether the list still needs writing.
    pub fn take_tasks_dirty(&mut self) -> bool {
        std::mem::take(&mut self.tasks_dirty)
    }

    /// Open the card on the Tasks page (the `--tasks` diagnostic).
    pub fn show_tasks_page(&mut self, now: f64) {
        self.set_page(PageKind::Tasks);
        if !self.mode.is_open() {
            self.toggle_open(now);
        }
    }

    /// A Pomodoro phase finished on its own: count a completed focus session,
    /// then say what comes next (the reference's notice, with Start when the
    /// next phase waits for a press).
    fn focus_ended(&mut self, ended: PhaseEnded, now: f64) {
        if ended.ended == Phase::Focus {
            if let Some(clock) = self.clock {
                *self.focus_sessions.entry(day_key(&clock)).or_insert(0) += 1;
                self.focus_dirty = true;
            }
        }
        self.focus_state_dirty = true;
        let minutes = (self.pomodoro.phase_duration(ended.next) / 60.0).round() as u32;
        let today = self.focus_today();
        let (app, title, body) = match ended.next {
            Phase::Focus => (
                "Focus",
                "Break's over".to_string(),
                if ended.auto_started {
                    format!("{minutes} min focus started")
                } else {
                    "Click to start the next focus".to_string()
                },
            ),
            Phase::ShortBreak | Phase::LongBreak => {
                let title = if ended.next == Phase::LongBreak {
                    format!("Cycle done — {minutes} min long break")
                } else {
                    format!("Focus done — {minutes} min break")
                };
                let body = format!(
                    "{} today · {}",
                    focus_page::sessions_text(today),
                    if ended.auto_started {
                        "break started"
                    } else {
                        "click to start your break"
                    }
                );
                ("Break", title, body)
            }
        };
        let notice = Notice {
            id: FOCUS_NOTICE_ID,
            app: app.into(),
            app_id: FOCUS_APP_ID.into(),
            summary: title,
            body,
            urgency: 1,
            launch: None,
            count: 1,
        };
        let action = (!ended.auto_started).then(|| ("start".to_string(), "Start".to_string()));
        self.set_notice_extras(None, action, None);
        self.set_notice(notice, 6000, now);
        if self.settings.sounds {
            self.chime_requested = true;
        }
    }

    /// Record `notice` in the history and return how many of its app's
    /// notices are still in the grouping window (this one included).
    fn remember_notice(&mut self, notice: &Notice, now: f64) -> u32 {
        if internal_notice_page(&notice.app_id).is_some() {
            // Our own notices are not desktop notifications: they do not
            // belong in the list Q10 will draw.
            return notice.count;
        }
        /// Notices from one app this close together read as one stack.
        const GROUP_S: f64 = 30.0;
        /// The history's bound: a notification list, not a log.
        const MAX: usize = 20;
        let count = self
            .notice_history
            .iter()
            .rev()
            .take_while(|r| now - r.at <= GROUP_S)
            .filter(|r| r.notice.app_id == notice.app_id)
            .count() as u32
            + 1;
        // A replacement takes its own slot, not a second one.
        self.notice_history.retain(|r| r.notice.id != notice.id);
        self.notice_history.push_back(NoticeRecord {
            notice: notice.clone(),
            at: now,
        });
        while self.notice_history.len() > MAX {
            self.notice_history.pop_front();
        }
        count
    }

    /// A click on the notice puts it away; it fades before the island shrinks.
    fn dismiss_notice(&mut self) {
        self.begin_notice_fade(self.last, 2);
    }

    /// Start the fade-out once; the notice data stays for `NOTICE_FADE` so
    /// the words can leave smoothly.
    fn begin_notice_fade(&mut self, now: f64, reason: u32) {
        if self.notice_fade.is_some() {
            return;
        }
        let Some((notice, _, _)) = self.notice.as_ref() else {
            return;
        };
        self.notice_close = Some((notice.id, reason));
        self.notice_fade = Some(now);
        // Under a song the capsule can shrink while the words fade; a notice
        // standing alone keeps its shape until the fade ends (its own layout
        // is the island's, not the clock's).
        if matches!(self.mode, Mode::Activity(Activity::Media) | Mode::Expanded) {
            self.retarget();
        }
    }

    /// The sender asked for it back (`CloseNotification`).
    pub fn close_notice(&mut self, id: u32) -> bool {
        let showing = self
            .notice
            .as_ref()
            .is_some_and(|(notice, _, _)| notice.id == id);
        if !showing {
            return false;
        }
        self.begin_notice_fade(self.last, 3);
        true
    }

    /// A fan preset the platform should apply, if one was pressed.
    pub fn take_fan_request(&mut self) -> Option<&'static str> {
        self.fan_request.take()
    }

    /// The `NotificationClosed` the platform should send, if any.
    pub fn take_notice_close(&mut self) -> Option<(u32, u32)> {
        self.notice_close.take()
    }

    /// The sender's icon, decoded once per app (the cache keeps a handful).
    fn app_icon(&mut self, app_id: &str, app: &str) -> Option<Artwork> {
        let key = if app_id.trim().is_empty() {
            app.trim()
        } else {
            app_id.trim()
        };
        if let Some(hit) = self.icon_cache.get(key) {
            return hit.clone();
        }
        let art = crate::services::appicon::load(app_id, app);
        if self.icon_cache.len() >= 32 {
            self.icon_cache.clear();
        }
        self.icon_cache.insert(key.to_string(), art.clone());
        art
    }

    /// Whether `gtk-launch` is installed, so a notice can offer Open.
    pub fn set_launcher(&mut self, available: bool) {
        self.launcher = available;
    }

    /// The app a notice's Open asked the platform to start.
    pub fn take_open_request(&mut self) -> Option<String> {
        self.open_request.take()
    }

    /// The sender action the person pressed, for `ActionInvoked`.
    pub fn take_notice_action(&mut self) -> Option<(u32, String)> {
        self.notice_action_request.take()
    }

    fn set_page(&mut self, page: PageKind) {
        if page == self.page {
            return;
        }
        self.seek_drag = None;
        if self.page == PageKind::Tasks && page != PageKind::Tasks {
            self.tasks_hover = None;
            self.tasks_hover_delete = false;
            self.tasks_hover_input = false;
            self.tasks_hover_input = false;
        }
        if page == PageKind::Tray {
            // Ask on the next tick, not on a timer that may be far away.
            self.tray_refresh_at = 0.0;
            self.tray_scroll = 0.0;
            self.tray_hover = None;
            self.tray_drag = None;
        }
        if page == PageKind::Downloads {
            self.downloads.scroll = 0.0;
            if !self.downloads.shown {
                self.downloads.shown = true;
                self.downloads.paste_quiet = true;
                self.download_requests.push(downloader::Request::Check);
                self.download_requests
                    .push(downloader::Request::Paste { quiet: true });
            }
        }
        let old = self.page;
        self.tab_from = self.header.as_ref().and_then(|h| {
            PageKind::ALL
                .iter()
                .position(|p| *p == old)
                .map(|i| h.tabs[i])
        });
        self.page = page;
        if page != PageKind::Downloads {
            self.downloads.focus = false;
            self.download_drag = None;
        }
        if page != PageKind::Prayer {
            self.reset_prayer_search();
        }
        if page != PageKind::Markets {
            self.clear_markets_search();
            self.markets_editing = false;
            self.markets_scrub = None;
            self.markets_scrub_held = false;
            self.markets_drag = None;
            self.markets_watch_dirty = true;
        }
        self.page_fade = Some(0.0);
        self.retarget();
    }

    /// The resting size for a theme and battery state (`idle.rs:200-224`).
    fn rest_for(theme: Theme, battery: Option<(u8, bool)>, use_24h: bool, idle: IdleStyle) -> Geom {
        if idle == IdleStyle::Hidden {
            // The reference's invisible strip at the edge (`activities.rs:325`).
            return Geom::new(150.0, 5.0, 2.5);
        }
        if theme == Theme::Diorama {
            // The picture's width follows the clock (12-hour times need room)
            // and the badge (`studio-diorama/src/lib.rs:161-171`).
            let clock = (idle == IdleStyle::Clock).then_some(Clock {
                hour: 0,
                minute: 0,
                h24: use_24h,
            });
            return Geom::new(
                notch_diorama::width(clock, badge_of(battery)),
                notch_diorama::H,
                notch_diorama::H / 2.0,
            )
            .below(theme.top_gap());
        }
        if idle == IdleStyle::Minimal {
            return if theme.floating() {
                Geom::new(96.0, 24.0, 12.0).below(theme.top_gap())
            } else {
                Geom::new(150.0, 26.0, 12.0)
            };
        }
        if theme.floating() {
            let base = match (battery.is_some(), use_24h) {
                (true, true) => PILL_REST_BATTERY,
                (true, false) => PILL_REST_BATTERY_12H,
                (false, true) => PILL_REST,
                (false, false) => PILL_REST_12H,
            };
            Geom::new(base.w, base.h, base.r).below(theme.top_gap())
        } else {
            REST
        }
    }

    pub fn set_screen(&mut self, w: f32, h: f32) {
        if w.is_finite() && h.is_finite() && w >= 240.0 && h >= 200.0 {
            self.screen = (w, h);
        }
    }

    fn max_body_w(&self) -> f32 {
        (self.screen.0 - 2.0 * (SHOULDER + HIT_MARGIN)).max(240.0)
    }

    fn notice_width(&self) -> f32 {
        let Some((notice, said, _)) = self.notice.as_ref() else {
            return activities::NOTICE_W;
        };
        activities::notice::width(
            notice,
            said,
            self.notice_action.as_ref().map(|(_, l)| l.as_str()),
        )
    }

    fn notice_body_w(&self) -> f32 {
        self.notice_width().min(self.max_body_w())
    }

    pub fn surface_need(&self) -> (f32, f32) {
        let top = self.settings.theme.top_gap();
        let mut max_w = self.settings.expanded_width;
        let mut max_bottom = top + card_height(PageKind::System) + activities::NOTICE_H;
        let mut consider = |g: Geom| {
            max_w = max_w.max(g.w);
            max_bottom = max_bottom.max(g.dy + g.h);
        };
        consider(self.motion.geom());
        consider(self.motion.target());
        if let Some((_, g, _)) = self.outgoing {
            consider(g);
        }
        if self.mode.is_open() {
            consider(self.open_geom_full());
        } else {
            consider(self.rest_geom());
            if self.settings.theme.floating() {
                consider(pill::hover_geom(self.rest_geom()));
            }
        }
        let max_w = max_w.min(self.max_body_w());
        (
            max_w + 2.0 * (SHOULDER + HIT_MARGIN),
            max_bottom + self.settings.theme.margin(),
        )
    }

    pub fn shrink_ok(&self) -> bool {
        self.motion.settled() && self.outgoing.is_none() && self.content_at.is_none()
    }

    pub fn rest_geom(&self) -> Geom {
        if self.mode == Mode::Activity(Activity::Media) {
            return self.media_geom();
        }
        if self.mode == Mode::Notice {
            return Geom::new(
                self.notice_body_w(),
                activities::NOTICE_H,
                activities::NOTICE_R,
            )
            .below(self.settings.theme.top_gap());
        }
        if self.mode == Mode::Activity(Activity::Focus) {
            let (w, h, r) = activities::focus::size(self.settings.theme.floating());
            return Geom::new(w, h, r).below(self.settings.theme.top_gap());
        }
        if self.mode == Mode::Activity(Activity::Prayer) {
            let (w, h, r) = activities::prayer::size(self.settings.theme.floating());
            return Geom::new(w, h, r).below(self.settings.theme.top_gap());
        }
        let style = self.settings.idle_style.shown(self.settings.theme);
        if style == IdleStyle::Status {
            let w = self.status_width.unwrap_or_else(|| {
                activities::status_estimate(
                    self.clock.as_ref(),
                    self.battery,
                    self.volume.known,
                    self.settings.use_24h,
                )
            });
            return Geom::new(w, activities::STATUS_H, activities::STATUS_H / 2.0)
                .below(self.settings.theme.top_gap());
        }
        Self::rest_for(
            self.settings.theme,
            self.battery,
            self.settings.use_24h,
            self.settings.idle_style,
        )
    }

    fn song_playing(&self) -> bool {
        self.media
            .as_ref()
            .is_some_and(|m| m.status == Playback::Playing)
    }

    fn pill_bg_now(&self) -> bool {
        if !self.settings.lyrics || !self.has_timeline() {
            return false;
        }
        let Some(lyrics) = self.lyrics.as_ref() else {
            return false;
        };
        matches!(
            lyrics.cue_at(self.lyric_position + LYRIC_LEAD_S),
            Some(Cue::Line(i)) if !lyrics.lines[i].bg.is_empty()
        )
    }

    fn media_pill_h(&self) -> f32 {
        if self.pill_bg_now() {
            activities::MEDIA_H_TWO
        } else {
            activities::MEDIA_H
        }
    }

    fn media_geom(&self) -> Geom {
        let floating = self.settings.theme.floating();
        let pill_h = self.media_pill_h();
        // Every theme names the song, so every theme is as wide as its words.
        let r = if floating { pill_h / 2.0 } else { 15.0 };
        let w = self
            .media_width_shown
            .or(self.media_width)
            .unwrap_or(activities::MEDIA_MIN_W);
        // A notice expands the pill downward into one shape: the song keeps
        // the top row and the message sits under it, no gap between them.
        let (w, h, r) = if self.notice.is_some() && self.notice_fade.is_none() {
            (
                w.max(self.notice_body_w()).min(self.max_body_w()),
                pill_h + activities::NOTICE_H,
                activities::NOTICE_R,
            )
        } else {
            (w, pill_h, r)
        };
        let g = Geom::new(w, h, r);
        if floating {
            g.below(self.settings.theme.top_gap())
        } else {
            g
        }
    }

    fn open_notice_visible(&self) -> bool {
        self.mode.is_open() && self.notice.is_some()
    }

    fn open_geom_full(&self) -> Geom {
        let g = self.open_geom();
        if self.open_notice_visible() {
            Geom::new(g.w, g.h + activities::NOTICE_H, g.r).below(self.settings.theme.top_gap())
        } else {
            g
        }
    }

    /// Where the notice sits: the whole island when it stands alone, the
    /// lower part when it rides under the song.
    fn notice_rect(&self, surface_w: f32) -> Option<Rect> {
        self.notice.as_ref()?;
        let body = body_rect(self.motion.geom(), surface_w);
        if self.mode.is_open() {
            if self.notice_fade.is_some() {
                return None;
            }
            let body = body_rect(self.open_geom_full(), surface_w);
            let h = (body.h - activities::NOTICE_H).max(0.0);
            return Some(Rect::new(body.x, body.y + h, body.w, activities::NOTICE_H));
        }
        Some(match self.mode {
            Mode::Activity(Activity::Media) => {
                let w = self.notice_body_w();
                Rect::new(
                    body.center().x - w / 2.0,
                    body.y + self.media_pill_h(),
                    w,
                    activities::NOTICE_H,
                )
            }
            _ => body,
        })
    }

    /// The sink's level changed (the platform's volume service). The first
    /// read only starts the state; later changes raise the pop-up
    /// (`app.rs:2599-2603`).
    pub fn set_volume(&mut self, volume: Volume, now: f64) {
        let first = !self.volume.known;
        // A sink event with the same level (a held key at its end, a device
        // connecting) only refreshes the pop-up already on screen; it does
        // not raise one.
        let changed = volume.level != self.volume.level || volume.muted != self.volume.muted;
        let showing = matches!(self.hud, Some((HudKind::Volume { .. }, _)));
        self.volume = volume;
        // Whether a sink answered changes the bar's left end (and its width,
        // when every word is unknown).
        if self.settings.idle_style.shown(self.settings.theme) == IdleStyle::Status {
            self.retarget();
        }
        // Any sink event while the key is held refreshes the pop-up, even if
        // the level has reached its end (the value no longer changes then).
        if !first && self.settings.hud_volume && (changed || showing) {
            self.show_hud(
                HudKind::Volume {
                    level: volume.level,
                    muted: volume.muted,
                },
                1.6,
                now,
            );
        }
    }

    /// A Bluetooth device arrived or left (the platform's BlueZ service).
    /// The reference shows it for 2.6 s and only when the setting is on
    /// (`app.rs:2615-2618`).
    pub fn set_bluetooth(&mut self, event: bluetooth::Event, now: f64) {
        if !self.settings.hud_bluetooth {
            return;
        }
        self.show_hud(
            HudKind::Bluetooth {
                name: event.name,
                connected: event.connected,
                battery: event.battery,
                audio: event.audio,
            },
            2.6,
            now,
        );
    }

    /// Update the battery the resting pill shows; true when something the
    /// pill paints changed.
    /// The Apple account's token appeared or went away.
    pub fn set_apple_connected(&mut self, on: bool) {
        self.apple_connected = on;
    }

    /// The platform runs the browser scan after a press asked for it.
    pub fn take_apple_connect(&mut self) -> bool {
        std::mem::take(&mut self.apple_connect_requested)
    }

    pub fn take_apple_disconnect(&mut self) -> bool {
        std::mem::take(&mut self.apple_disconnect_requested)
    }

    pub fn set_battery(&mut self, battery: Option<(u8, bool)>, now: f64) -> bool {
        let old = self.battery;
        let changed = match (battery, old) {
            (Some((p, c)), Some((op, oc))) => p != op || c != oc,
            (None, None) => false,
            _ => true,
        };
        if changed {
            self.battery = battery;
            if !self.mode.is_open() {
                self.retarget();
            }
            // A plug or unplug, and the two low marks on battery
            // (`app.rs:2606-2612`). The first reading raises nothing.
            if self.settings.hud_power {
                if let (Some((percent, charging)), Some((old_percent, old_charging))) =
                    (battery, old)
                {
                    if charging != old_charging {
                        self.show_hud(
                            HudKind::Charging {
                                percent,
                                plugged: charging,
                            },
                            2.2,
                            now,
                        );
                    } else if !charging
                        && ((old_percent > 20 && percent <= 20)
                            || (old_percent > 10 && percent <= 10))
                    {
                        self.show_hud(HudKind::LowBattery { percent }, 4.0, now);
                    }
                }
            }
        }
        changed
    }

    /// Re-read the wall clock; true when the minute (or the clock's presence)
    /// changed, which is the only time the resting pill needs a repaint.
    pub fn refresh_clock(&mut self) -> bool {
        self.unix = unix_now();
        let now = Local::now();
        let changed = now.map(|n| n.minute_key()) != self.clock.map(|c| c.minute_key());
        if changed {
            self.clock = now;
        }
        changed
    }

    /// Show a module by name (used by the capture hook and the chips).
    pub fn select_module(&mut self, module: system::Module) {
        self.selected = module;
    }

    /// The latest System readings.
    pub fn set_stats(&mut self, data: system::Data) {
        self.stats = data;
        self.generation = self.generation.wrapping_add(1);
    }

    /// Whether the card is open (and so wants a one-second reading).
    pub fn is_open(&self) -> bool {
        self.mode == Mode::Expanded
    }

    /// The mode on screen, as the state machine chose it.
    pub fn mode(&self) -> Mode {
        self.mode
    }

    pub fn focus_running(&self) -> bool {
        self.pomodoro.is_running()
    }

    /// What the closed island shows (`activities.rs:211-228`): a notice,
    /// else a pop-up, else a live activity, else the idle look. `Aside` is
    /// not used here: this build has no hide-in-full-screen mode yet.
    fn collapsed_mode(&mut self) -> Mode {
        // A notice with no song to keep on top takes the island itself; with
        // a song it rides under it (see `media_geom`).
        if self.notice.is_some() && !self.song_playing() {
            return Mode::Notice;
        }
        if let Some((kind, _)) = &self.hud {
            return Mode::Hud(kind.tag());
        }
        // The few minutes before a prayer come before music and the timer:
        // they don't come back (`activities.rs:183-186`).
        if self.prayer_countdown().is_some() {
            return Mode::Activity(Activity::Prayer);
        }
        // A player is a live activity: it waits under a pop-up (`activities.rs:211-228`).
        if let Some(media) = &self.media {
            let lingering = media.status == Playback::Paused
                && self
                    .media_paused_at
                    .is_some_and(|at| self.last - at < MEDIA_GRACE);
            if media.status == Playback::Playing || lingering {
                return Mode::Activity(Activity::Media);
            }
        }
        if let Some(activity) = self.activity {
            return Mode::Activity(activity);
        }
        if self.pomodoro.is_active() {
            return Mode::Activity(Activity::Focus);
        }
        Mode::Idle
    }

    /// Change the shown mode, keeping the one it leaves for a short
    /// cross-fade (`app.rs:589-626`). An open card's page fades on its own.
    fn set_mode(&mut self, mode: Mode) {
        if mode == self.mode {
            return;
        }
        // A seek drag belongs to the Music page; leaving it drops the drag.
        self.seek_drag = None;
        let old = self.mode;
        if !old.is_open() && self.outgoing.as_ref().is_none_or(|(m, _, _)| *m != old) {
            self.begin_leaving(old);
        }
        self.mode = mode;
        if !mode.is_open() {
            // A menu belongs to the open card; closing it drops the drill-in.
            self.tray_menu = None;
            self.downloads.focus = false;
            self.download_drag = None;
        }
    }

    /// Keep what the mode being left shows, so the cross-fade still paints it
    /// after its data is gone (a player exiting, a pop-up expiring).
    fn begin_leaving(&mut self, old: Mode) {
        self.outgoing = Some((old, self.motion.geom(), 1.0));
        self.outgoing_media = if old == Mode::Activity(Activity::Media) {
            self.media.clone()
        } else {
            None
        };
        self.outgoing_hud = match old {
            Mode::Hud(tag) => self
                .hud
                .as_ref()
                .filter(|(kind, _)| kind.tag() == tag)
                .map(|(kind, _)| (kind.clone(), self.hud_level)),
            _ => None,
        };
        self.outgoing_prayer = if old == Mode::Activity(Activity::Prayer) {
            self.prayer_countdown()
        } else {
            None
        };
    }

    /// Follow a change in the closed state's data; an open card is left alone.
    fn follow_collapsed(&mut self) {
        if self.mode.is_open() {
            return;
        }
        let want = self.collapsed_mode();
        if want != self.mode {
            self.set_mode(want);
            self.retarget();
        }
    }

    /// Where the track is now: the player's own report, carried on at 1×
    /// while it plays (MPRIS sends no position signal between changes).
    pub fn media_position(&self, now: f64) -> i64 {
        if self.media.is_none() {
            return 0;
        }
        (self.timeline.position_at(now) * 1_000_000.0).round() as i64
    }

    /// The lyrics lookup the platform should start, if a track is waiting.
    pub fn take_lyrics_request(&mut self) -> Option<TrackQuery> {
        self.pending_lyrics.take()
    }

    /// Lyrics arrived; keep them only if the track is still the shown one.
    /// Whether the person asked the island to hide over a fullscreen window.
    pub fn hide_in_fullscreen(&self) -> bool {
        self.settings.hide_in_fullscreen
    }

    pub fn set_visible_any(&mut self, visible: bool) {
        self.visible_any = visible;
    }

    pub fn set_lyrics(&mut self, result: lyrics_service::LyricsResult) -> bool {
        let current = self
            .media
            .as_ref()
            .is_some_and(|m| lyrics_service::track_key(m) == result.key);
        if !current {
            return false;
        }
        self.lyrics_status = if result.lyrics.is_some() {
            LyricsStatus::Found
        } else {
            LyricsStatus::Missing
        };
        // A better sheet for the *same* track (LRCLIB first, then a timed
        // catalog) replaces the words under the same clock: the column keeps
        // its place and eases to the new line, instead of snapping to the top
        // and restarting the karaoke.
        let upgrade = self.lyrics.is_some();
        self.lyrics = result.lyrics;
        if let Some(lyrics) = &mut self.lyrics {
            lyrics.romanize(self.settings.lyrics_romanize);
        }
        if upgrade {
            self.lyric_snap = false;
        } else {
            self.lyric_clock.reset();
            self.lyric_position = 0.0;
            self.lyric_scroll = 0.0;
            self.lyric_vel = 0.0;
            self.lyric_scroll_target = 0.0;
            self.lyric_snap = true;
            self.pill_row = None;
            self.pill_prev_row = None;
            self.pill_changed_at = self.last;
        }
        true
    }

    /// Whether the player reports a timeline good enough to sync against.
    /// A duration is the reference's gate and the honest one. A Linux browser
    /// may send an unknown length (a sentinel the media service rejects) with
    /// a real position; that stream earns a clock by agreeing with the
    /// extrapolation (`set_media`), so a player is judged on what it sends,
    /// not on its name.
    pub fn has_timeline(&self) -> bool {
        self.media.is_some() && (self.timeline.has_duration() || self.position_ok)
    }

    /// Whether the player has gone quiet long enough to be read once more.
    /// A chatty player never asks: the follow stream already reports it.
    pub fn media_refresh_due(&self, now: f64) -> bool {
        self.media
            .as_ref()
            .is_some_and(|m| m.status == Playback::Playing)
            && now - self.media_report_at >= 10.0
    }

    /// Whether the Music page has a lyrics column to paint (a loading or
    /// missing lookup shows its state there instead of vanishing).
    /// Whether the Music page has words to paint. A trusted clock is not
    /// required: a track that just changed shows its cached lyrics at once,
    /// and the highlight starts once the position is earned.
    pub fn shows_lyrics(&self) -> bool {
        self.settings.lyrics && self.has_track() && self.lyrics.is_some()
    }

    /// A session with a title, whatever its clock is doing.
    fn has_track(&self) -> bool {
        self.media
            .as_ref()
            .is_some_and(|m| !m.title.trim().is_empty() && m.status != Playback::Stopped)
    }

    /// What the column says while the words aren't there yet (or at all).
    pub fn lyrics_note(&self) -> Option<&'static str> {
        if !self.settings.lyrics || !self.has_track() || self.lyrics.is_some() {
            return None;
        }
        match self.lyrics_status {
            LyricsStatus::Loading => Some("Looking for lyrics\u{2026}"),
            LyricsStatus::Missing => Some("No synced lyrics for this song"),
            _ => None,
        }
    }

    /// The column is painted for words, a lookup or a miss.
    pub fn wants_lyrics_column(&self) -> bool {
        self.settings.lyrics
            && self.has_track()
            && (self.lyrics.is_some() || self.lyrics_note().is_some())
    }

    /// The line being sung now, kept for the tests (the pill builds a
    /// [`LyricView`] instead).
    #[cfg(test)]
    pub fn current_lyric(&self) -> Option<&str> {
        if !self.settings.lyrics || !self.has_timeline() {
            return None;
        }
        let lyrics = self.lyrics.as_ref()?;
        let i = lyrics.display_index_at(self.lyric_position + LYRIC_LEAD_S)?;
        let text = lyrics.lines[i].text.trim();
        (!text.is_empty()).then_some(text)
    }

    /// The pill's one lyric line with the page's karaoke: the current line's
    /// word fill and the previous line gliding out. Only the current line is
    /// visible at rest.
    fn pill_lyric(&self) -> Option<activities::LyricView> {
        if !self.settings.lyrics || !self.has_timeline() {
            return None;
        }
        let lyrics = self.lyrics.as_ref()?;
        let t = self.lyric_position + LYRIC_LEAD_S;
        let cue = lyrics.cue_at(t)?;
        let k = ((self.last - self.pill_changed_at) / PILL_FADE_S).clamp(0.0, 1.0) as f32;
        let cur = match cue {
            Cue::Line(i) => i,
            Cue::Break(i) => {
                return Some(activities::LyricView {
                    text: String::new(),
                    words: Vec::new(),
                    bg: Vec::new(),
                    prev_words: Vec::new(),
                    prev_bg: Vec::new(),
                    transition: 1.0,
                    progress: 1.0,
                    dots: Some(lyrics.line_progress(i, t)),
                });
            }
        };
        let text = lyrics.lines.get(cur)?.text.trim().to_string();
        if text.is_empty() {
            return None;
        }
        let words_for = |i: usize| -> Vec<(String, f32)> {
            lyrics.sung(i, t).unwrap_or_else(|| {
                lyrics.lines[i]
                    .text
                    .split_whitespace()
                    .map(|word| (word.to_string(), 1.0))
                    .collect()
            })
        };
        let bg_for = |i: usize| -> Vec<(String, f32)> {
            if lyrics.lines[i].bg.is_empty() {
                return Vec::new();
            }
            let words: Vec<String> = lyrics.lines[i].bg.iter().map(|w| w.text.clone()).collect();
            let fills: Vec<f32> = lyrics
                .sung_bg(i, t)
                .map(|w| w.into_iter().map(|(_, fill)| fill).collect())
                .unwrap_or_else(|| vec![0.0; words.len()]);
            words.into_iter().zip(fills).collect()
        };
        let previous_at = (0..cur)
            .rev()
            .find(|&i| !lyrics.lines[i].text.trim().is_empty());
        let progress = previous_at.map_or(1.0, |p| (self.lyric_scroll - p as f32).clamp(0.0, 1.0));
        let (prev_words, prev_bg) = if k < 1.0 {
            match self.pill_prev_row.filter(|&p| {
                p != cur && p < lyrics.lines.len() && !lyrics.lines[p].text.trim().is_empty()
            }) {
                Some(p) => (words_for(p), bg_for(p)),
                None => (Vec::new(), Vec::new()),
            }
        } else {
            (Vec::new(), Vec::new())
        };
        Some(activities::LyricView {
            text,
            words: words_for(cur),
            bg: bg_for(cur),
            prev_words,
            prev_bg,
            transition: k,
            progress,
            dots: None,
        })
    }

    /// The player's last report (the platform's media service).
    pub fn set_media(&mut self, mut media: Option<MediaSession>) -> bool {
        // The platform ticks before it hands a reading over; this is when the
        // player last spoke, so a silent one can be asked again (`on_timer`).
        if media.is_some() {
            self.media_report_at = self.last;
        }
        // A player re-announces its track on a seek or a skip, sometimes with
        // the length, the cover or the words missing for a moment. While it
        // is the same track, keep what the last full reading knew: otherwise
        // the page loses its duration and the bar freezes at 0:00.
        if let (Some(new), Some(old)) = (media.as_mut(), self.media.as_ref()) {
            let same_track = new.status != Playback::Stopped
                && new.player == old.player
                && (new.title.is_empty() || new.title == old.title);
            if same_track {
                if new.title.is_empty() {
                    new.title = old.title.clone();
                    new.artist = old.artist.clone();
                    new.album = old.album.clone();
                }
                if new.length_us <= 0 {
                    new.length_us = old.length_us;
                }
                if new.art.is_none() {
                    new.art = old.art.clone();
                    if new.art_url.is_none() {
                        new.art_url = old.art_url.clone();
                    }
                }
            }
        }
        // Even an identical reading is evidence: a player that keeps
        // claiming to play at the same spot must be able to lose its clock,
        // and an equality shortcut here would hide exactly that.
        // The platform ticks before it hands a reading over, so `last` is
        // this instant (the grace and the peek run from it).
        let now = self.last;
        // A new track: drop the old lyrics and queue its lookup. Position
        // lines and churn readings keep the key, so nothing is fetched twice.
        let key = media
            .as_ref()
            .map(lyrics_service::track_key)
            .unwrap_or_default();
        if key != self.lyrics_key {
            self.lyrics_key = key;
            self.lyrics = None;
            self.pending_lyrics = match &media {
                Some(m) if self.settings.lyrics && !m.title.trim().is_empty() => {
                    Some(query_for(m, self.settings.lyrics_youtube))
                }
                _ => None,
            };
            self.lyrics_status = if self.pending_lyrics.is_some() {
                LyricsStatus::Loading
            } else {
                LyricsStatus::Idle
            };
        }
        let was = self.media.as_ref();
        let playing = media
            .as_ref()
            .is_some_and(|m| m.status == Playback::Playing);
        let same_player = match (&media, was) {
            (Some(new), Some(old)) => new.player == old.player,
            _ => false,
        };
        let was_playing = was.is_some_and(|m| m.status == Playback::Playing);
        if playing {
            self.media_paused_at = None;
        } else if !same_player {
            // A paused session we never saw play: no pill, no grace.
            self.media_paused_at = None;
        } else if was_playing {
            self.media_paused_at = Some(now);
        }
        // The player left: keep its last session for the cross-fade, or the
        // pill would vanish instead of fading back to the clock.
        if media.is_none() && self.mode == Mode::Activity(Activity::Media) {
            self.begin_leaving(Mode::Activity(Activity::Media));
        }
        if let Some(m) = media.as_ref() {
            let same_song = self.media.as_ref().is_some_and(|old| {
                old.player == m.player
                    && old.title == m.title
                    && old.artist == m.artist
                    && old.album == m.album
            });
            let playing = m.status == Playback::Playing;
            let mut report = Timeline::new(
                m.position_us.max(0) as f64 / 1_000_000.0,
                m.length_us.max(0) as f64 / 1_000_000.0,
                now,
                playing,
            );
            // A browser dropping the length/position mid-track keeps the last
            // timeline's duration and place (`Timeline::or_length_of`).
            if same_song {
                report = report.or_length_of(&self.timeline, now);
            } else {
                self.pending_seek = None;
                self.position_ok = false;
                self.position_agrees = 0;
                self.last_report = None;
                self.lyric_clock.reset();
                self.lyric_position = 0.0;
                self.lyric_scroll = 0.0;
                self.lyric_vel = 0.0;
            }
            // Judge the player by how its own position moves, before this
            // report becomes the timeline: two intervals that advance at a
            // playing rate earn a clock, an interval that doesn't move while
            // the player claims to play loses it. This is the whole
            // per-player policy — an untested browser is measured the same
            // way, and a seek merely fails to earn (it is not evidence).
            let raw = report.position_s;
            if playing && same_song {
                if let Some(last) = self.last_report {
                    // A player that keeps naming the same spot while it
                    // claims to play (Chromium does while its tab is
                    // stopped, at ~7 s forever) must not tug the clock back
                    // every second. A real seek moves the position by more
                    // than the jitter, so it still passes.
                    let stale = (raw - last.raw).abs() < 0.5;
                    let behind = self.timeline.position_at(now) - raw;
                    // Only a few seconds: past that the player really is
                    // stopped and the clock must wait for it, not invent
                    // minutes (a tab left paused for an hour).
                    if stale && (0.5..=5.0).contains(&behind) {
                        report.position_s = self.timeline.position_at(now);
                        report.sampled_at = now;
                    }
                    let dt = now - last.at;
                    if dt >= 1.0 {
                        let slope = (raw - last.raw) / dt;
                        if (0.5..=3.5).contains(&slope) {
                            self.position_agrees = self.position_agrees.saturating_add(1);
                            if self.position_agrees >= 2 {
                                self.position_ok = true;
                            }
                        } else if slope < 0.25 {
                            self.position_agrees = 0;
                            self.position_ok = false;
                        }
                    }
                }
            }
            self.last_report = playing.then_some(LastReport { raw, at: now });
            // Whole-second reports (Spotify sends the floor) pull the clock
            // back up to a second on every reading; while playing, the earlier
            // estimate is the better one unless the player really seeked. This
            // is what made the highlight jump early and late.
            if same_song && playing && self.pending_seek.is_none() {
                let ahead = self.timeline.position_at(now);
                let behind = ahead - report.position_s;
                if behind > 0.0 && behind < 1.6 {
                    report.position_s = ahead;
                    report.sampled_at = now;
                }
            }
            if let Some(seek) = self.pending_seek {
                if seek.expired(now) {
                    self.pending_seek = None;
                } else if seek.holds(&report, now) {
                    report.position_s = self.timeline.position_at(now);
                    report.sampled_at = now;
                } else {
                    self.pending_seek = None;
                }
            }
            self.timeline = report;
        }
        let label = media
            .as_ref()
            .map(|m| m.player.split('.').next().unwrap_or("").trim().to_string())
            .unwrap_or_default();
        if self.media_icon_label.as_deref() != Some(label.as_str()) {
            self.media_icon_label = Some(label.clone());
            self.media_icon = if label.is_empty() {
                None
            } else {
                self.app_icon(&label, &label)
            };
        }
        self.media = media;
        self.follow_collapsed();
        true
    }

    /// Raise a pop-up for `seconds` (`state.rs:1277`).
    fn show_hud(&mut self, kind: HudKind, seconds: f64, now: f64) {
        self.hud = Some((kind, now + seconds.max(0.0)));
        self.follow_collapsed();
    }

    /// When the pop-up disappears.
    pub fn hud_until(&self) -> Option<f64> {
        self.hud.as_ref().map(|(_, until)| *until)
    }

    /// The next moment the closed island changes on its own: a pop-up's
    /// end, a paused pill's grace, Classic's peek. The platform wakes the
    /// loop then so they land on time, not on the next one-second tick.
    pub fn next_wake(&self) -> Option<f64> {
        let mut wake = self.hud_until();
        let consider = |at: f64, wake: &mut Option<f64>| {
            if at > self.last {
                *wake = Some(wake.map_or(at, |n| n.min(at)));
            }
        };
        if let Some((_, _, until)) = &self.notice {
            consider(*until, &mut wake);
        }
        if let Some(at) = self.notice_fade {
            consider(at + NOTICE_FADE, &mut wake);
        }
        if let Some(at) = self.prayer_search_due {
            consider(at, &mut wake);
        }
        if let Some(at) = self.markets_search_due {
            consider(at, &mut wake);
        }
        if let Some((_, until)) = self.downloads.note {
            consider(until, &mut wake);
        }
        if self
            .media
            .as_ref()
            .is_some_and(|m| m.status == Playback::Paused)
        {
            if let Some(at) = self.media_paused_at {
                consider(at + MEDIA_GRACE, &mut wake);
            }
        }
        let hover = if self.mode.is_open() {
            self.hover.collapse_at()
        } else {
            self.hover.expand_at()
        };
        if let Some(at) = hover {
            consider(at, &mut wake);
        }
        if self.mode.is_open() && self.page == PageKind::Tasks && self.tasks_focus {
            let next = ((self.last / 0.5).floor() + 1.0) * 0.5;
            consider(next, &mut wake);
        }
        wake
    }

    /// Whether the page on screen lists processes (the costly sample).
    pub fn wants_processes(&self) -> bool {
        self.is_open() && matches!(self.selected, system::Module::Cpu | system::Module::Memory)
    }

    /// Whether those rows need resident memory too (only the Memory page).
    pub fn wants_process_memory(&self) -> bool {
        self.is_open() && self.selected == system::Module::Memory
    }

    /// Whether the Drives page wants per-process disk counters (they cost a
    /// file per process and another user's are unreadable).
    pub fn wants_io(&self) -> bool {
        self.is_open() && self.selected == system::Module::Drives
    }

    /// Whether any page needs the process sampler: the CPU and Memory lists,
    /// or the Drives page's per-process counters.
    pub fn wants_process_sampler(&self) -> bool {
        self.wants_processes() || self.wants_io()
    }

    /// Whether the Network page wants the interface's address (one `ip`
    /// process, so only while that page is open).
    pub fn wants_ip(&self) -> bool {
        self.is_open() && self.selected == system::Module::Network
    }

    /// A key press from the compositor's keyboard. Returns whether the island
    /// changed and needs a frame.
    pub fn key_pressed(&mut self, event: &KeyEvent, ctrl: bool) -> bool {
        if !self.is_open() {
            return false;
        }
        if self.page == PageKind::Prayer && self.prayer_picking {
            let changed = match event.keysym {
                Keysym::Escape => {
                    self.reset_prayer_search();
                    true
                }
                Keysym::Return | Keysym::KP_Enter => {
                    if let Some(place) = self.prayer_results.first().cloned() {
                        self.choose_prayer_place(&place.id);
                    }
                    true
                }
                Keysym::BackSpace => {
                    if ctrl {
                        self.prayer_query.backspace_word()
                    } else {
                        self.prayer_query.backspace()
                    }
                }
                Keysym::Delete => self.prayer_query.delete(),
                Keysym::Left => self.prayer_query.left(),
                Keysym::Right => self.prayer_query.right(),
                Keysym::Home => self.prayer_query.home(),
                Keysym::End => self.prayer_query.end(),
                _ => match event.utf8.as_deref() {
                    Some(text) if !text.is_empty() => self.prayer_query.insert(text),
                    _ => false,
                },
            };
            if changed {
                self.refresh_prayer_results();
                self.generation = self.generation.wrapping_add(1);
            }
            return changed;
        }
        if self.page == PageKind::Markets && self.markets_adding {
            let changed = match event.keysym {
                Keysym::Escape => {
                    self.clear_markets_search();
                    true
                }
                Keysym::Return | Keysym::KP_Enter => {
                    if let Some(hit) = self.markets_results.first().cloned() {
                        self.choose_markets_code(&hit.code);
                    } else {
                        let query = self.markets_query.text().to_string();
                        self.choose_markets_code(&query);
                    }
                    true
                }
                Keysym::BackSpace => {
                    if ctrl {
                        self.markets_query.backspace_word()
                    } else {
                        self.markets_query.backspace()
                    }
                }
                Keysym::Delete => self.markets_query.delete(),
                Keysym::Left => self.markets_query.left(),
                Keysym::Right => self.markets_query.right(),
                Keysym::Home => self.markets_query.home(),
                Keysym::End => self.markets_query.end(),
                _ => match event.utf8.as_deref() {
                    Some(text) if !text.is_empty() => self.markets_query.insert(text),
                    _ => false,
                },
            };
            if changed {
                self.markets_query_changed();
                self.generation = self.generation.wrapping_add(1);
            }
            return changed;
        }
        if self.page == PageKind::Tasks && self.tasks_focus {
            if self.tasks_field.is_composing() {
                return false;
            }
            let changed = match event.keysym {
                Keysym::Escape => {
                    self.tasks_focus = false;
                    true
                }
                Keysym::Return | Keysym::KP_Enter => {
                    self.tasks_add();
                    true
                }
                Keysym::BackSpace => {
                    if ctrl {
                        self.tasks_field.backspace_word()
                    } else {
                        self.tasks_field.backspace()
                    }
                }
                Keysym::Delete => self.tasks_field.delete(),
                Keysym::Left => self.tasks_field.left(),
                Keysym::Right => self.tasks_field.right(),
                Keysym::Home => self.tasks_field.home(),
                Keysym::End => self.tasks_field.end(),
                _ => match event.utf8.as_deref() {
                    Some(text) if !text.is_empty() => {
                        self.tasks_field.insert(text);
                        true
                    }
                    _ => false,
                },
            };
            if changed {
                self.generation = self.generation.wrapping_add(1);
            }
            return changed;
        }
        if self.page != PageKind::Downloads || !self.downloads.focus {
            if event.keysym == Keysym::Escape {
                self.collapse(self.last);
                return true;
            }
            return false;
        }
        if self.downloads.field.is_composing() {
            return false;
        }
        let changed = match event.keysym {
            Keysym::Escape => {
                self.downloads.focus = false;
                true
            }
            Keysym::Return | Keysym::KP_Enter => {
                self.downloads_action(downloads_page::Hit::Start);
                true
            }
            Keysym::BackSpace => {
                if ctrl {
                    self.downloads.field.backspace_word()
                } else {
                    self.downloads.field.backspace()
                }
            }
            Keysym::Delete => self.downloads.field.delete(),
            Keysym::Left => self.downloads.field.left(),
            Keysym::Right => self.downloads.field.right(),
            Keysym::Home => self.downloads.field.home(),
            Keysym::End => self.downloads.field.end(),
            _ => {
                let Some(text) = event.utf8.as_deref() else {
                    return false;
                };
                if text.is_empty() {
                    false
                } else {
                    self.downloads.field.insert(text);
                    true
                }
            }
        };
        if changed {
            self.generation = self.generation.wrapping_add(1);
        }
        changed
    }

    /// The text field that the compositor's input method should type into.
    pub fn ime_target(&self) -> Option<ImeField> {
        if !self.mode.is_open() {
            return None;
        }
        if self.page == PageKind::Tasks && self.tasks_focus {
            Some(ImeField::Tasks)
        } else if self.page == PageKind::Downloads && self.downloads.focus {
            Some(ImeField::Downloads)
        } else {
            None
        }
    }

    fn ime_field(&self) -> Option<&TextField> {
        match self.ime_target()? {
            ImeField::Tasks => Some(&self.tasks_field),
            ImeField::Downloads => Some(&self.downloads.field),
        }
    }

    /// The focused field's text and cursor, in UTF-8 bytes, trimmed to the
    /// text-input protocol's 4000-byte limit.
    pub fn ime_surrounding(&self) -> Option<(String, i32, i32)> {
        let field = self.ime_field()?;
        let text = field.text();
        let cursor = field.cursor_byte().min(text.len());
        if text.len() <= 4000 {
            return Some((text.to_string(), cursor as i32, cursor as i32));
        }
        let mut start = cursor.saturating_sub(2000);
        while start > 0 && !text.is_char_boundary(start) {
            start += 1;
        }
        let mut end = (start + 4000).min(text.len());
        while end > start && !text.is_char_boundary(end) {
            end -= 1;
        }
        let cursor = cursor.clamp(start, end) - start;
        Some((text[start..end].to_string(), cursor as i32, cursor as i32))
    }

    /// The focused field's rectangle in surface-local DIPs, for the input
    /// method's candidate popup.
    pub fn ime_cursor_rect(&self, surface: (f32, f32)) -> Option<Rect> {
        let target = self.ime_target()?;
        let body = body_rect(self.open_geom(), surface.0);
        Some(match target {
            ImeField::Tasks => {
                let view = self.tasks_view();
                tasks_page::layout(body, &view).input
            }
            ImeField::Downloads => {
                let view = self.downloads_view();
                downloads_page::layout(body, &view).field
            }
        })
    }

    pub fn ime_set_preedit(&mut self, text: &str, begin: i32, end: i32) -> bool {
        let changed = match self.ime_target() {
            Some(ImeField::Tasks) => self.tasks_field.set_preedit(text, begin, end),
            Some(ImeField::Downloads) => self.downloads.field.set_preedit(text, begin, end),
            None => false,
        };
        if changed {
            self.generation = self.generation.wrapping_add(1);
        }
        changed
    }

    pub fn ime_clear_preedit(&mut self) -> bool {
        let tasks = self.tasks_field.clear_preedit();
        let downloads = self.downloads.field.clear_preedit();
        let changed = tasks || downloads;
        if changed {
            self.generation = self.generation.wrapping_add(1);
        }
        changed
    }

    pub fn ime_commit(&mut self, text: &str) -> bool {
        let changed = match self.ime_target() {
            Some(ImeField::Tasks) => self.tasks_field.insert(text),
            Some(ImeField::Downloads) => self.downloads.field.insert(text),
            None => false,
        };
        if changed {
            self.generation = self.generation.wrapping_add(1);
        }
        changed
    }

    pub fn ime_delete_surrounding(&mut self, before: u32, after: u32) -> bool {
        let changed = match self.ime_target() {
            Some(ImeField::Tasks) => self.tasks_field.delete_surrounding(before, after),
            Some(ImeField::Downloads) => self.downloads.field.delete_surrounding(before, after),
            None => false,
        };
        if changed {
            self.generation = self.generation.wrapping_add(1);
        }
        changed
    }

    /// The keyboard left the island: no field keeps the focus.
    pub fn keyboard_left(&mut self) -> bool {
        if self.downloads.focus || self.tasks_focus {
            self.downloads.focus = false;
            self.tasks_focus = false;
            self.generation = self.generation.wrapping_add(1);
            return true;
        }
        false
    }

    pub fn pointer_entered(&mut self, now: f64) {
        self.hover.enter(now);
        self.retarget();
    }

    /// Track the Tray row under the pointer, so its tooltip can show.
    pub fn pointer_hover(&mut self, at: Point, surface: (f32, f32)) -> bool {
        if !self.is_open() {
            return false;
        }
        if self.page == PageKind::Tasks {
            let body = body_rect(self.open_geom(), surface.0);
            let (hover, hover_delete, hover_input) = {
                let view = self.tasks_view();
                let layout = tasks_page::layout(body, &view);
                let hover_input = layout.input.contains(at);
                if layout.view.contains(at) {
                    let hover = layout
                        .rows
                        .iter()
                        .find(|(_, row)| at.y >= row.y && at.y < row.bottom())
                        .map(|(id, _)| *id);
                    let hover_delete = hover.is_some_and(|id| {
                        layout
                            .rows
                            .iter()
                            .find(|(row_id, _)| *row_id == id)
                            .is_some_and(|(_, row)| {
                                let fully_visible =
                                    row.y >= layout.view.y && row.bottom() <= layout.view.bottom();
                                fully_visible && tasks_page::delete_rect(*row).contains(at)
                            })
                    });
                    (hover, hover_delete, hover_input)
                } else {
                    (None, false, hover_input)
                }
            };
            let mut changed = false;
            if hover != self.tasks_hover {
                self.tasks_hover = hover;
                changed = true;
            }
            if hover_delete != self.tasks_hover_delete {
                self.tasks_hover_delete = hover_delete;
                changed = true;
            }
            if hover_input != self.tasks_hover_input {
                self.tasks_hover_input = hover_input;
                changed = true;
            }
            if changed {
                self.generation = self.generation.wrapping_add(1);
                return true;
            }
            return false;
        }
        if self.page == PageKind::Downloads {
            if let Some(mut drag) = self.download_drag {
                if !drag.moved && (at.y - drag.start_y).abs() > DRAG_SLOP {
                    drag.moved = true;
                    if let Some(State::Done { path }) =
                        self.downloads.jobs.get(drag.index).map(|job| &job.state)
                    {
                        self.download_drag_request = Some(path.clone());
                    }
                    self.download_drag = None;
                    self.generation = self.generation.wrapping_add(1);
                    return true;
                }
                self.download_drag = Some(drag);
            }
            return false;
        }
        if self.page == PageKind::Markets {
            let body = body_rect(self.open_geom(), surface.0);
            let (chart, rows, list) = {
                let view = self.markets_view();
                let layout = markets_page::layout(body, &view);
                (layout.chart, layout.rows, layout.list)
            };
            let mut changed = false;
            let over_chart = chart.contains(at);
            if over_chart || self.markets_scrub_held {
                let f = ((at.x - chart.x) / chart.w.max(1.0)).clamp(0.0, 1.0);
                let permille = (f * 1000.0).round() as u64;
                if self.scrub_markets_at(permille) {
                    changed = true;
                }
            } else if self.markets_scrub.take().is_some() {
                changed = true;
            }
            let hover = if self.markets_adding
                || at.y < list.y
                || at.y > list.bottom()
                || at.x < list.x
                || at.x > list.right()
            {
                None
            } else {
                rows.iter()
                    .find(|(_, r)| r.contains(at))
                    .map(|(code, _)| code.clone())
            };
            if hover != self.markets_hover {
                self.markets_hover = hover;
                changed = true;
            }
            if changed {
                self.generation = self.generation.wrapping_add(1);
                return true;
            }
            return false;
        }
        if self.page != PageKind::Tray || self.tray_menu.is_some() {
            return false;
        }
        if let Some(mut drag) = self.tray_drag {
            if !drag.moved && (at.y - drag.start_y).abs() > DRAG_SLOP {
                drag.moved = true;
            }
            self.tray_drag = Some(drag);
            if drag.moved {
                let body = body_rect(self.open_geom(), surface.0);
                let target = {
                    let layout = tray_page::layout(body, &self.tray_items, None, self.tray_scroll);
                    tray_page::row_near(&layout, at)
                };
                if let Some(target) = target {
                    self.tray_move_to(target);
                }
                self.tray_hover = None;
                self.generation = self.generation.wrapping_add(1);
            }
            return true;
        }
        let body = body_rect(self.open_geom(), surface.0);
        let layout = tray_page::layout(body, &self.tray_items, None, self.tray_scroll);
        let hover = tray_page::row_at(&layout, at);
        if hover == self.tray_hover {
            return false;
        }
        self.tray_hover = hover;
        self.generation = self.generation.wrapping_add(1);
        true
    }

    pub fn pointer_left(&mut self, now: f64) {
        self.tray_drag = None;
        let mut changed = self.markets_scrub.take().is_some();
        self.markets_scrub_held = false;
        if self.markets_hover.take().is_some() {
            changed = true;
        }
        if self.tray_hover.take().is_some() {
            changed = true;
        }
        if changed {
            self.generation = self.generation.wrapping_add(1);
        }
        // A Leave with no Enter before it is a stale event (the island opened
        // under the pointer): it must not close a card opened from the tray.
        if !self.hover.is_hovering() {
            return;
        }
        self.hover.leave(now);
        self.retarget();
    }

    /// A press on the surface: a chip under it becomes the shown module, and a
    /// press on the shoulder margin closes the card (the request's "click
    /// outside"). Returns whether the open card used the press.
    pub fn pointer_pressed(&mut self, now: f64, at: Point, surface: (f32, f32)) -> bool {
        if let Some(rect) = self.notice_rect(surface.0) {
            if rect.contains(at) {
                let internal = self
                    .notice
                    .as_ref()
                    .and_then(|(notice, _, _)| internal_notice_page(&notice.app_id));
                if self.notice_action.is_some() && activities::notice::action_at(rect, true, at) {
                    let id = self
                        .notice
                        .as_ref()
                        .map(|(notice, _, _)| notice.id)
                        .unwrap_or(0);
                    if let Some((key, _)) = self.notice_action.clone() {
                        match internal {
                            Some(PageKind::Focus) => {
                                // Our own Focus notice: the chip starts the
                                // next phase; there is no sender to tell.
                                if key == "start" {
                                    self.pomodoro.start(now);
                                    self.focus_state_dirty = true;
                                }
                            }
                            Some(PageKind::Prayer) => {
                                if key == "stop" {
                                    self.stop_prayer_adzan();
                                }
                            }
                            _ => self.notice_action_request = Some((id, key)),
                        }
                    }
                    self.dismiss_notice();
                    return true;
                }
                // iOS: a tap on the notification opens the app; without a
                // desktop entry to start, it just goes away. Our own notices
                // open their page.
                if let Some(page) = internal {
                    self.set_page(page);
                    if page == PageKind::Prayer && !self.mode.is_open() {
                        self.toggle_open(now);
                    }
                    self.dismiss_notice();
                    return true;
                }
                let launch = self
                    .notice
                    .as_ref()
                    .and_then(|(notice, _, _)| notice.launch.clone())
                    .filter(|_| self.launcher);
                if let Some(id) = launch {
                    self.open_request = Some(id);
                }
                self.dismiss_notice();
                return true;
            }
        }
        if self.mode == Mode::Idle
            && self.settings.theme == Theme::Diorama
            && self.settings.idle_style != IdleStyle::Hidden
        {
            let body = body_rect(self.rest_geom(), surface.0);
            if ball_rect(body, self.ball_lens).contains(at) {
                let Some(from) = self.moment_now() else {
                    return false;
                };
                let lens = self.ball_lens;
                self.held = Some(Held {
                    from_x: at.x,
                    from_lens: lens,
                    lens,
                    travel: (body.w - body.h).max(1.0),
                    moved: false,
                    t: now,
                    speed: 0.0,
                    from,
                });
                self.ball = None;
                self.ball_picked = false;
                self.ball_rolling = false;
                self.hover.cancel();
                return true;
            }
        }
        if self.mode == Mode::Activity(Activity::Focus) {
            let body = body_rect(self.motion.geom(), surface.0);
            if body.contains(at) {
                if activities::focus::ring_hit(body, at) {
                    self.pomodoro.toggle(now);
                    self.focus_state_dirty = true;
                } else {
                    self.set_page(PageKind::Focus);
                    self.toggle_open(now);
                }
                return true;
            }
        }
        if self.mode == Mode::Activity(Activity::Prayer) {
            let body = body_rect(self.motion.geom(), surface.0);
            if body.contains(at) {
                if activities::prayer::ok_hit(body, at) {
                    self.put_prayer_countdown_away();
                } else {
                    self.set_page(PageKind::Prayer);
                    self.toggle_open(now);
                }
                return true;
            }
        }
        if self.mode != Mode::Expanded {
            return false;
        }
        let body = body_rect(self.open_geom(), surface.0);

        // The header first: the gear shows the settings, a tab returns to its
        // page (`pages/settings.rs:271-290` opens it the same way).
        if let Some(layout) = self.header {
            if layout.gear.contains(at) {
                let page = if matches!(self.page, PageKind::Settings | PageKind::SettingsAdvanced) {
                    PageKind::System
                } else {
                    PageKind::Settings
                };
                self.set_page(page);
                return true;
            }
            for (tab, page) in layout.tabs.iter().zip(PageKind::ALL) {
                if tab.contains(at) {
                    self.set_page(*page);
                    return true;
                }
            }
        }

        if !body.contains(at) {
            self.set_mode(Mode::Idle);
            self.hover.cancel();
            self.fade_content(now, false);
            self.retarget();
            return true;
        }

        match self.page {
            PageKind::System => {
                if let Some(preset) = system::fan_preset_at(body, &self.stats, at) {
                    self.fan_request = Some(preset);
                    return true;
                }
                if let Some(module) = system::chip_at(body, &self.stats, at) {
                    self.select_module(module);
                }
            }
            PageKind::Settings => {
                if let Some(control) =
                    settings_page::hit(body, &self.settings, self.apple_connected, at)
                {
                    self.apply_control(control);
                }
            }
            PageKind::SettingsAdvanced => {
                if let Some(control) = settings_page::hit_advanced(body, at) {
                    self.apply_control(control);
                }
            }
            PageKind::Tasks => {
                let hit = {
                    let view = self.tasks_view();
                    tasks_page::hit(body, &view, at)
                };
                match hit {
                    Some(tasks_page::Hit::Input) => self.tasks_focus = true,
                    Some(tasks_page::Hit::Paste) => {
                        if let Some(text) = crate::services::clipboard::read() {
                            let text: String =
                                text.split_whitespace().collect::<Vec<_>>().join(" ");
                            if !text.is_empty() {
                                self.tasks_field.set_text(&text);
                                self.tasks_focus = true;
                            }
                        }
                    }
                    Some(tasks_page::Hit::Toggle(id)) => {
                        if self.tasks.toggle(id, unix_now()) {
                            self.tasks_dirty = true;
                            self.tasks_anim.toggled = Some((id, now));
                            self.clamp_tasks_scroll();
                        }
                    }
                    Some(tasks_page::Hit::Delete(id)) => self.tasks_delete(id, now),
                    Some(tasks_page::Hit::ClearDone) => self.tasks_clear_done(now),
                    Some(tasks_page::Hit::Undo) => self.tasks_restore(),
                    None => self.tasks_focus = false,
                }
                self.generation = self.generation.wrapping_add(1);
            }
            PageKind::Focus => {
                if let Some(hit) = focus_page::hit(body, at, self.pomodoro.is_active()) {
                    match hit {
                        focus_page::Hit::Toggle => self.pomodoro.toggle(now),
                        focus_page::Hit::Reset => self.pomodoro.reset(),
                        focus_page::Hit::Skip => {
                            let _ = self.pomodoro.skip(now);
                        }
                        focus_page::Hit::Phase(phase) => self.pomodoro.set_phase(phase),
                    }
                    self.focus_state_dirty = true;
                    self.generation = self.generation.wrapping_add(1);
                }
            }
            PageKind::Prayer => {
                let hit = {
                    let view = self.prayer_view();
                    prayer_page::hit(body, &view, at)
                };
                if let Some(hit) = hit {
                    match hit {
                        prayer_page::Hit::ChangePlace | prayer_page::Hit::PickPlace => {
                            self.open_prayer_picker();
                        }
                        prayer_page::Hit::Done => {
                            self.reset_prayer_search();
                        }
                        prayer_page::Hit::Result(index) => {
                            if let Some(place) = self.prayer_results.get(index).cloned() {
                                self.choose_prayer_place(&place.id);
                            }
                        }
                        prayer_page::Hit::Sound(index) => {
                            self.settings.prayer.sound = prayer_page::sound_at(index);
                            self.settings_dirty = true;
                        }
                        prayer_page::Hit::RemindBefore => {
                            self.settings.prayer.remind_before_min =
                                if self.settings.prayer.remind_before_min > 0 {
                                    0
                                } else {
                                    10
                                };
                            self.prayer_countdown_cache = None;
                            self.settings_dirty = true;
                        }
                        prayer_page::Hit::Follow(index) => {
                            self.settings.prayer.follow = prayer_page::follow_at(index);
                            self.prayer_countdown_cache = None;
                            self.settings_dirty = true;
                        }
                        prayer_page::Hit::ReadQuran => {
                            self.open_url_request = Some("https://quran.com".into());
                        }
                    }
                    self.generation = self.generation.wrapping_add(1);
                }
            }
            PageKind::Markets => {
                let hit = {
                    let view = self.markets_view();
                    markets_page::hit(body, &view, at)
                };
                if let Some(hit) = hit {
                    self.markets_click(hit, at);
                }
            }
            PageKind::Downloads => {
                let hit = {
                    let view = self.downloads_view();
                    let layout = downloads_page::layout(body, &view);
                    downloads_page::hit(&layout, at)
                };
                if let Some(hit) = hit {
                    match hit {
                        downloads_page::Hit::RowBody(index) => {
                            self.downloads_row_pressed(index, at.y)
                        }
                        other => self.downloads_action(other),
                    }
                }
            }
            PageKind::Tray => {
                let layout = tray_page::layout(
                    body,
                    &self.tray_items,
                    self.tray_menu.as_ref().map(|menu| menu.rows.as_slice()),
                    self.tray_scroll,
                );
                match tray_page::hit(&layout, at) {
                    Some(tray_page::Hit::Back) => self.tray_back(),
                    Some(tray_page::Hit::Row(index)) => self.tray_menu_row(index),
                    Some(tray_page::Hit::Menu(index)) => {
                        self.tray_open_menu(index);
                    }
                    Some(tray_page::Hit::Item(index)) => {
                        self.tray_hover = None;
                        self.tray_drag = Some(TrayDrag {
                            index,
                            start_y: at.y,
                            moved: false,
                        });
                        self.generation = self.generation.wrapping_add(1);
                    }
                    None => {}
                }
            }
            PageKind::Media => {
                // A press on a lyric line jumps there, as Apple's own lyrics
                // view does (the `amp-lyrics` line click).
                if let Some(line) = self.lyric_at(at) {
                    if let Some(lyrics) = &self.lyrics {
                        if lyrics.synced {
                            if let Some(l) = lyrics.lines.get(line) {
                                self.seek_to(now, l.time_s);
                            }
                        }
                    }
                    return true;
                }
                let player = self.media.as_ref().map(|m| m.player.clone());
                let controls = self
                    .media
                    .as_ref()
                    .map_or(Controls::default(), |m| m.controls);
                match music_page::hit(body, at, self.wants_lyrics_column(), controls) {
                    Some(music_page::Hit::Seek(fraction)) => self.seek_drag = Some(fraction),
                    Some(music_page::Hit::Prev) => {
                        media_service::send(player.as_deref(), media_service::MediaCommand::Prev)
                    }
                    Some(music_page::Hit::PlayPause) => media_service::send(
                        player.as_deref(),
                        media_service::MediaCommand::PlayPause,
                    ),
                    Some(music_page::Hit::Next) => {
                        media_service::send(player.as_deref(), media_service::MediaCommand::Next)
                    }
                    None => {}
                }
            }
        }
        true
    }

    /// The lyric line under `at`, from the rows the last draw laid out.
    fn lyric_at(&self, at: Point) -> Option<usize> {
        self.lyric_rows
            .iter()
            .find(|(_, r)| r.contains(at))
            .map(|(i, _)| *i)
    }

    /// Ask the player to move to `target_s`, and show it there at once.
    fn seek_to(&mut self, now: f64, target_s: f64) {
        let Some(media) = &self.media else {
            return;
        };
        if !media.controls.seek {
            return;
        }
        let length_s = if self.timeline.has_duration() {
            self.timeline.duration_s
        } else {
            media.length_us as f64 / 1_000_000.0
        };
        if length_s <= 0.0 {
            return;
        }
        let target_s = target_s.clamp(0.0, length_s);
        let target_us = (target_s * 1_000_000.0).round() as i64;
        media_service::send(
            Some(media.player.as_str()),
            media_service::MediaCommand::Seek(target_us),
        );
        self.timeline.position_s = target_s;
        self.timeline.sampled_at = now;
        self.pending_seek = Some(PendingSeek::new(target_s, now));
    }

    /// The pointer with the ball in hand (`pill/diorama.rs:360-404`): it
    /// follows along the pane, and the place runs through the day with it.
    /// `false` = no ball in hand.
    pub fn pointer_moved(&mut self, now: f64, at: Point) -> bool {
        if self.page == PageKind::Markets {
            if let Some((code, start_index, start_y, _)) = self.markets_drag.clone() {
                let dy = at.y - start_y;
                self.markets_drag = Some((code.clone(), start_index, start_y, dy));
                let len = self.markets_store.list(self.markets_category).codes.len();
                if len > 0 {
                    let target = (start_index as f32 + dy / markets_page::ROW_H)
                        .round()
                        .clamp(0.0, (len - 1) as f32) as usize;
                    self.markets_store
                        .list_mut(self.markets_category)
                        .move_to(&code, target);
                }
                self.generation = self.generation.wrapping_add(1);
                return true;
            }
        }
        if self.seek_drag.is_some() {
            if let Some(layout) = self.media_layout {
                let f = ((at.x - layout.bar.x) / layout.bar.w.max(1.0)).clamp(0.0, 1.0);
                self.seek_drag = Some(f);
            }
            return true;
        }
        let Some(mut held) = self.held else {
            return false;
        };
        let dx = at.x - held.from_x;
        if !held.moved && dx.abs() < SLIDE_SLOP {
            return true;
        }
        held.moved = true;
        let lens = (held.from_lens + dx / held.travel).clamp(0.0, 1.0);
        let dt = (now - held.t) as f32;
        if dt > 1e-3 {
            let v = (lens - held.lens) / dt;
            // A move after a rest starts the speed afresh; quick ones even it out.
            held.speed = if dt > 0.1 {
                v
            } else {
                0.6 * held.speed + 0.4 * v
            };
            held.t = now;
        }
        held.lens = lens;
        self.ball_lens = lens;
        self.held = Some(held);
        true
    }

    /// Let go (`pill/diorama.rs:407-441`): a tap sends the ball to the other
    /// end, a throw carries on, else it rolls to the nearer end; left on the
    /// far side of the day, the theme keeps that side until the clock comes
    /// round to it. `false` = no ball in hand.
    pub fn pointer_released(&mut self, now: f64) -> bool {
        if self.page == PageKind::Markets && self.markets_scrub_held {
            self.markets_scrub_held = false;
            return true;
        }
        if self.page == PageKind::Markets && self.markets_drag.take().is_some() {
            self.markets_store_dirty = true;
            self.markets_watch_dirty = true;
            self.generation = self.generation.wrapping_add(1);
            return true;
        }
        if self.page == PageKind::Downloads && self.download_drag.take().is_some() {
            return true;
        }
        if self.page == PageKind::Tray && self.tray_release() {
            return true;
        }
        if let Some(fraction) = self.seek_drag.take() {
            let length_s = if self.timeline.has_duration() {
                self.timeline.duration_s
            } else {
                self.media
                    .as_ref()
                    .map_or(0.0, |m| m.length_us as f64 / 1_000_000.0)
            };
            self.seek_to(now, f64::from(fraction) * length_s);
            return true;
        }
        let Some(held) = self.held.take() else {
            return false;
        };
        let speed = if now - held.t > FLING_STALE {
            0.0
        } else {
            held.speed
        };
        let to = if !held.moved {
            if held.from_lens >= 0.5 {
                0.0
            } else {
                1.0
            }
        } else if speed.abs() >= FLING {
            if speed > 0.0 {
                1.0
            } else {
                0.0
            }
        } else if held.lens >= 0.5 {
            1.0
        } else {
            0.0
        };
        let (dur, thrown) = if held.moved {
            (0.16 + 0.44 * (to - held.lens).abs() as f64, true)
        } else {
            (BALL_FLIP, false)
        };
        self.ball = Some(Ball {
            from: held.lens,
            to,
            t0: now,
            dur,
            hand: Some(held.from),
            thrown,
        });
        let night = to >= 0.5;
        let sun_night = held.from.night();
        self.left = (night != sun_night).then(|| (night, minutes_of(&held.from.slid(to))));
        self.ball_lens = held.lens;
        self.ball_rolling = true;
        true
    }

    /// Change one setting and let the island follow it at once.
    pub fn apply_control(&mut self, control: settings_page::Control) {
        match control {
            settings_page::Control::OpenAdvanced => {
                self.window_requested = true;
                return;
            }
            settings_page::Control::Back => {
                self.set_page(PageKind::Settings);
                return;
            }
            _ => {}
        }
        if matches!(control, settings_page::Control::AppleConnect) {
            self.apple_connect_requested = true;
            return;
        }
        if matches!(control, settings_page::Control::AppleDisconnect) {
            self.apple_disconnect_requested = true;
            return;
        }
        if matches!(control, settings_page::Control::ReadQuran) {
            self.open_url_request = Some("https://quran.com".into());
            return;
        }
        let lyrics_before = self.settings.lyrics;
        let before = (
            self.settings.theme,
            self.settings.idle_style,
            self.settings.use_24h,
            self.settings.system_history,
            self.settings.hover_delay_ms,
            self.settings.collapse_delay_ms,
            self.settings.expanded_width,
            self.settings.hud_volume,
            self.settings.hud_power,
            self.settings.hud_bluetooth,
            self.settings.lyrics_romanize,
            self.settings.hide_in_fullscreen,
        );
        let romanize_before = self.settings.lyrics_romanize;
        let pomodoro_before = self.settings.pomodoro.clone();
        let prayer_before = self.settings.prayer.clone();
        let addon_before = self.settings.addon_on(notch_core::addons::PRAYER_TIMES.id);
        let markets_before = self.settings.addon_on("markets");
        settings_page::apply(&mut self.settings, control);
        self.settings = self.settings.clone().sanitized();
        self.pomodoro.cfg = self.settings.pomodoro.clone();
        let after = (
            self.settings.theme,
            self.settings.idle_style,
            self.settings.use_24h,
            self.settings.system_history,
            self.settings.hover_delay_ms,
            self.settings.collapse_delay_ms,
            self.settings.expanded_width,
            self.settings.hud_volume,
            self.settings.hud_power,
            self.settings.hud_bluetooth,
            self.settings.lyrics_romanize,
            self.settings.hide_in_fullscreen,
        );
        let lyrics_changed = self.settings.lyrics != lyrics_before;
        let pomodoro_changed = pomodoro_before != self.settings.pomodoro;
        let prayer_changed = prayer_before != self.settings.prayer;
        let addon_on = self.settings.addon_on(notch_core::addons::PRAYER_TIMES.id);
        let addon_changed = addon_before != addon_on;
        let markets_on = self.settings.addon_on("markets");
        let markets_changed = markets_before != markets_on;
        if markets_changed {
            if markets_on {
                self.markets_watch_dirty = true;
            } else {
                self.clear_markets_state();
            }
        }
        if prayer_changed {
            self.prayer_countdown_cache = None;
        }
        if addon_changed {
            if addon_on {
                self.prayer_addon_pending();
                self.addon_request = Some(AddonRequest::Install);
            } else {
                self.clear_prayer_state();
                self.addon_request = Some(AddonRequest::Disable);
            }
        }
        if romanize_before != self.settings.lyrics_romanize {
            if let Some(lyrics) = &mut self.lyrics {
                lyrics.romanize(self.settings.lyrics_romanize);
            }
        }
        if before == after
            && !lyrics_changed
            && !pomodoro_changed
            && !prayer_changed
            && !addon_changed
            && !markets_changed
        {
            return;
        }
        // Turning the words on for the song already playing asks for them
        // now; waiting for the next track would leave the column empty.
        if lyrics_changed && self.settings.lyrics && self.lyrics.is_none() {
            if let Some(media) = self
                .media
                .as_ref()
                .filter(|m| !m.title.trim().is_empty() && m.status != Playback::Stopped)
            {
                self.pending_lyrics = Some(query_for(media, self.settings.lyrics_youtube));
                self.lyrics_status = LyricsStatus::Loading;
            }
        }
        if before.0 != after.0 || before.1 != after.1 {
            // A new look measures its own words.
            self.status_width = None;
        }
        if before.0 != after.0 {
            let theme = self.settings.theme;
            self.motion.set_tunings(theme.tunings(), theme.floating());
            // Picking Diorama rolls the ball in from the far end
            // (`pill/diorama.rs:334-336`).
            self.ball = None;
            self.ball_picked = theme == Theme::Diorama;
        }
        self.hover.set_dwell(self.settings.hover_delay_secs());
        self.hover
            .set_collapse_delay(self.settings.collapse_delay_secs());
        self.retarget();
        // The content layer paints the page's controls and header; new
        // values must rebuild it.
        self.generation = self.generation.wrapping_add(1);
        self.settings_dirty = true;
    }

    pub fn tick(&mut self, now: f64) {
        // A parked app gets one 60 Hz frame on its first frame back, not the
        // whole idle time: the old 0.1 s clamp skipped six frames of every
        // morph and swallowed its start and bounce. Real frames keep their
        // own time, so 30, 60 and 144 Hz all play at the same speed.
        let elapsed = (now - self.last).max(0.0) as f32;
        let dt = if elapsed > 0.1 { 1.0 / 60.0 } else { elapsed };
        self.last = now;
        // The Pomodoro timer runs wherever the island is; a finished phase
        // starts the next one or waits with a notice.
        if let Some(ended) = self.pomodoro.tick(now) {
            self.focus_ended(ended, now);
        }
        self.tick_tasks(now, dt);
        self.prayer_tick();
        self.prayer_search_tick(now);
        self.markets_search_tick(now);
        self.markets_watch_sync();

        // The lyric clock: the player's estimate plus its known lag and the
        // user's shift, eased so jittery reports do not stutter the line
        // (`poni-core/timeline.rs`'s `LyricClock`). A clock earned from the
        // position (or a known duration) may sing.
        let playing = self
            .media
            .as_ref()
            .is_some_and(|m| m.status == Playback::Playing);
        let can_sync = self.has_timeline();
        let lead = self
            .media
            .as_ref()
            .map_or(0.0, |m| lyrics_lead_s(&m.player))
            + f64::from(self.settings.lyrics_offset_ms) / 1000.0;
        let position = self.timeline.position_at(now) + lead;
        self.lyric_position =
            self.lyric_clock
                .tick(now, position, playing && can_sync, self.timeline.rate);
        let display_t = self.lyric_position + LYRIC_LEAD_S;
        if self.settings.lyrics && self.lyrics.is_some() {
            let row = match self.lyrics.as_ref().and_then(|l| l.cue_at(display_t)) {
                Some(Cue::Line(i)) => Some(i),
                _ => None,
            };
            if row != self.pill_row {
                self.pill_prev_row = self.pill_row;
                self.pill_row = row;
                self.pill_changed_at = now;
            }
            let target = match self.lyrics.as_ref() {
                Some(l) if l.synced => l.scroll_index_at(display_t).map_or(0.0, |i| i as f32),
                Some(l) if !l.lines.is_empty() => {
                    let n = (l.lines.len() - 1) as f64;
                    if self.timeline.has_duration() {
                        let frac = (self.lyric_position / self.timeline.duration_s).clamp(0.0, 1.0);
                        (frac * n) as f32
                    } else {
                        0.0
                    }
                }
                _ => 0.0,
            };
            self.lyric_scroll_target = target;
            if self.lyric_snap {
                self.lyric_scroll = target;
                self.lyric_vel = 0.0;
                self.lyric_snap = false;
            } else {
                let diff = target - self.lyric_scroll;
                if diff.abs() > LYRIC_MAX_JUMP {
                    self.lyric_scroll = target - LYRIC_LAND_ROWS * diff.signum();
                    self.lyric_vel = 0.0;
                }
                let start = self.lyric_vel == 0.0 && (self.lyric_scroll - target).abs() > 1e-6;
                let step_dt = if start { dt.min(1.0 / 120.0) } else { dt };
                follow_lyric(
                    &mut self.lyric_scroll,
                    &mut self.lyric_vel,
                    target,
                    LYRIC_OMEGA,
                    step_dt,
                );
                if (self.lyric_scroll - target).abs() < 0.006 && self.lyric_vel.abs() < 0.03 {
                    self.lyric_scroll = target;
                    self.lyric_vel = 0.0;
                }
            }
        }

        self.sync_target();

        // The collapsed pill's width glides between the lines' widths on the
        // same smooth easing as the lyric scroll: no spring overshoot, no
        // jump on a short-to-long line.
        if let (Some(target), Some(shown)) = (self.media_width, self.media_width_shown) {
            let elapsed = (now - self.media_width_at).max(0.0);
            let ease = if elapsed >= 0.42 {
                1.0
            } else {
                tasks_page::spring_curve(elapsed as f32, 0.30, 0.86).clamp(0.0, 1.0)
            };
            let next = self.media_width_from + (target - self.media_width_from) * ease;
            if (next - shown).abs() > 0.01 {
                self.media_width_shown = Some(next);
                self.retarget();
            }
        }

        // A pop-up or notice whose time is up gives way at once
        // (`app.rs:3590-3597`); the closed island then falls back by priority.
        if self.hud.as_ref().is_some_and(|(_, until)| now >= *until) {
            if matches!(self.mode, Mode::Hud(_)) {
                self.begin_leaving(self.mode);
            }
            self.hud = None;
        }
        if self
            .notice
            .as_ref()
            .is_some_and(|(_, _, until)| now >= *until)
        {
            self.begin_notice_fade(now, 1);
        }
        if let Some(at) = self.notice_fade {
            if now - at >= NOTICE_FADE {
                self.notice_fade = None;
                self.notice = None;
                self.follow_collapsed();
                self.retarget();
            }
        }
        let target = match &self.hud {
            Some((HudKind::Volume { level, muted }, _)) => {
                if *muted {
                    0.0
                } else {
                    *level
                }
            }
            _ => self.hud_level,
        };
        if (self.hud_level - target).abs() > 0.0005 || self.hud_vel.abs() > 0.002 {
            let start = self.hud_vel == 0.0 && (self.hud_level - target).abs() > 1e-5;
            let step_dt = if start { dt.min(1.0 / 120.0) } else { dt };
            follow_lyric(
                &mut self.hud_level,
                &mut self.hud_vel,
                target,
                HUD_OMEGA,
                step_dt,
            );
            if (self.hud_level - target).abs() < 0.002 && self.hud_vel.abs() < 0.01 {
                self.hud_level = target;
                self.hud_vel = 0.0;
            }
        }
        let media_target = if self
            .media
            .as_ref()
            .is_some_and(|m| m.status == Playback::Playing)
        {
            1.0
        } else {
            0.0
        };
        if (self.media_level - media_target).abs() > 0.002 {
            let step = 1.0 - (-f64::from(dt) / 0.07).exp();
            self.media_level += (media_target - self.media_level) * step as f32;
            if (self.media_level - media_target).abs() <= 0.002 {
                self.media_level = media_target;
            }
        }
        if let Some((_, _, alpha)) = &mut self.outgoing {
            *alpha -= dt.max(0.0) / OUTGOING_FADE;
            if *alpha <= 0.0 {
                self.outgoing = None;
                self.outgoing_media = None;
                self.outgoing_hud = None;
                self.outgoing_prayer = None;
            }
        }
        if let Some(progress) = &mut self.page_fade {
            *progress += dt.max(0.0) / 0.35;
            if *progress >= 1.0 {
                self.page_fade = None;
                self.tab_from = None;
            }
            self.generation = self.generation.wrapping_add(1);
        }
        self.follow_collapsed();

        // The Tray page keeps its list fresh while it is on screen; nothing
        // runs while the card is closed or a menu is open.
        if self.is_open()
            && self.page == PageKind::Tray
            && self.tray_menu.is_none()
            && !self.tray_list_pending
            && now >= self.tray_refresh_at
        {
            self.tray_list_pending = true;
            self.tray_refresh_at = now + 2.0;
            self.tray_requests.push(trayhost::Request::List);
        }

        if !self.mode.is_open() && self.hover.dwell_due(now) {
            self.set_mode(Mode::Expanded);
            self.fade_content(now, true);
            self.retarget();
        }
        if self.mode.is_open() && !self.pinned && self.hover.collapse_due(now) {
            // Back to whatever the closed island shows now, not always Idle.
            let closed = self.collapsed_mode();
            self.set_mode(closed);
            self.hover.cancel();
            self.fade_content(now, false);
            if let Some((_, _, until)) = self.notice.as_mut() {
                *until = until.max(now + 4.0);
            }
            self.retarget();
        }

        // The fade waits out its short delay, then runs on its own spring.
        if self.content_at.is_some_and(|(at, _)| now >= at) {
            if let Some((_, visible)) = self.content_at.take() {
                self.motion.set_visible(visible);
            }
        }

        self.motion.step(dt);
        self.advance_ball(now);
    }

    /// The side of the day a hand left the ball on, while the clock has not
    /// come round to it (`pill/diorama.rs:115-128`).
    fn left_holds(&self) -> Option<bool> {
        let (night, until) = self.left?;
        let now = self.minutes_now()?;
        (now < until && until - now <= 1440.0).then_some(night)
    }

    /// Where the ball rests (`pill/diorama.rs:314-322`): the side a hand
    /// left it on while that holds, else the house by day and the tree at
    /// night.
    fn rest_lens(&self) -> Option<f32> {
        if let Some(night) = self.left_holds() {
            return Some(if night { 1.0 } else { 0.0 });
        }
        let clock = self.clock?;
        let minute = clock.hour as f32 * 60.0 + clock.minute as f32;
        Some(if minute < 360.0 || minute >= 1080.0 {
            1.0
        } else {
            0.0
        })
    }

    /// Roll the ball when the sun sets or rises, and when the theme is picked
    /// (`pill/diorama.rs:328-345`); nothing rolls when the picture isn't shown.
    fn advance_ball(&mut self, now: f64) {
        if self.settings.theme != Theme::Diorama || self.settings.idle_style == IdleStyle::Hidden {
            self.ball = None;
            self.ball_rolling = false;
            self.held = None;
            self.left = None;
            return;
        }
        if self.held.is_some() {
            self.ball_rolling = false;
            return;
        }
        // The clock came round to where a hand left the ball: it follows the
        // sun again (`pill/diorama.rs:466-472`).
        if self.left.is_some() && self.left_holds().is_none() {
            self.left = None;
        }
        let Some(rest) = self.rest_lens() else { return };
        if self.ball_picked {
            self.ball_picked = false;
            self.ball = Some(Ball {
                from: 1.0 - rest,
                to: rest,
                t0: now,
                dur: BALL_ROLL,
                hand: None,
                thrown: false,
            });
        }
        match self.ball {
            None => {
                self.ball = Some(Ball {
                    from: rest,
                    to: rest,
                    t0: now,
                    dur: BALL_ROLL,
                    hand: None,
                    thrown: false,
                });
                self.ball_lens = rest;
                self.ball_rolling = false;
            }
            // Sent by hand: the place runs with it, and it rests where it
            // was let go (the hand-left side keeps it there).
            Some(ball) if ball.hand.is_some() => {
                let (lens, rolling) = ball.at(now);
                self.ball_lens = lens;
                self.ball_rolling = rolling;
                if !rolling {
                    self.ball = Some(Ball {
                        from: lens,
                        to: lens,
                        t0: now,
                        dur: BALL_ROLL,
                        hand: None,
                        thrown: false,
                    });
                }
            }
            Some(ball) if ball.to != rest => {
                // The sun set or rose: on its way from wherever it is.
                let (from, _) = ball.at(now);
                self.ball = Some(Ball {
                    from,
                    to: rest,
                    t0: now,
                    dur: BALL_ROLL,
                    hand: None,
                    thrown: false,
                });
                self.ball_lens = from;
                self.ball_rolling = true;
            }
            Some(ball) => {
                let (lens, rolling) = ball.at(now);
                self.ball_lens = lens;
                self.ball_rolling = rolling;
            }
        }
    }

    /// Start (or stop) the page's fade, after the reference's short delay.
    fn fade_content(&mut self, now: f64, visible: bool) {
        let delay = if visible {
            FADE_DELAY_GROW
        } else {
            FADE_DELAY_SHRINK
        };
        self.content_at = Some((now + delay, visible));
    }

    /// The shortest gap between two presented frames. Transitions keep the
    /// 72 Hz budget; a settled lyrics page only advances the word fill, where
    /// 30 Hz is indistinguishable and costs less than half.
    pub fn frame_interval(&self) -> f64 {
        let moving = !self.motion.settled()
            || self.outgoing.is_some()
            || self.page_fade.is_some()
            || self.content_at.is_some()
            || (self.lyric_scroll - self.lyric_scroll_target).abs() > 0.002
            || self.lyric_vel.abs() > 0.02
            || self
                .media_width
                .zip(self.media_width_shown)
                .is_some_and(|(target, shown)| (target - shown).abs() > 0.5);
        let karaoke = !moving
            && self.mode.is_open()
            && self.page == PageKind::Media
            && self.shows_lyrics()
            && self.has_timeline()
            && self
                .media
                .as_ref()
                .is_some_and(|m| m.status == Playback::Playing);
        if karaoke {
            1.0 / 30.0
        } else {
            1.0 / 72.0
        }
    }

    /// Whether another frame is needed: something is moving, or a dwell or a
    /// close is still pending.
    pub fn needs_frames(&self) -> bool {
        if self.mode.is_open() && self.page == PageKind::Tasks && self.tasks_anim.moving {
            return true;
        }
        if self.mode.is_open() && self.page == PageKind::Focus && self.focus_ring_moving {
            return true;
        }
        if self.mode.is_open()
            && self.page == PageKind::Media
            && ((self.lyric_scroll - self.lyric_scroll_target).abs() > 0.002
                || self.lyric_vel.abs() > 0.02
                || self
                    .media_width
                    .zip(self.media_width_shown)
                    .is_some_and(|(target, shown)| (target - shown).abs() > 0.5))
        {
            return true;
        }
        // The sung-word fill moves every frame while the page plays; that is
        // what keeps the highlight on the word being heard.
        if self.mode.is_open()
            && self.page == PageKind::Media
            && self.shows_lyrics()
            && self.has_timeline()
            && self
                .media
                .as_ref()
                .is_some_and(|m| m.status == Playback::Playing)
        {
            return true;
        }
        if !self.motion.settled()
            || self.content_at.is_some()
            || self.ball_rolling
            || self.held.is_some()
            || self.outgoing.is_some()
            || self.page_fade.is_some()
        {
            return true;
        }
        if self.mode == Mode::Activity(Activity::Media) {
            let playing = self
                .media
                .as_ref()
                .is_some_and(|m| m.status == Playback::Playing);
            let target = if playing { 1.0 } else { 0.0 };
            if playing || (self.media_level - target).abs() > 0.002 {
                return true;
            }
        }
        if let Some((HudKind::Volume { level, muted }, _)) = &self.hud {
            let target = if *muted { 0.0 } else { *level };
            if (self.hud_level - target).abs() > 0.002 || self.hud_vel.abs() > 0.01 {
                return true;
            }
        }
        // The Music page's bar and times move while the track plays.
        if self.mode.is_open() && self.page == PageKind::Media {
            let playing = self
                .media
                .as_ref()
                .is_some_and(|m| m.status == Playback::Playing);
            if playing && self.has_timeline() {
                return true;
            }
        }
        if self.notice_fade.is_some() {
            return true;
        }
        // A hover's dwell or close is a deadline, not motion: the platform
        // wakes the loop for it (`next_wake`), so waiting draws no frames.
        false
    }

    /// The card's size for the page on screen: height comes from the page,
    /// never from a constant.
    fn open_geom(&self) -> Geom {
        let base = self.settings.expanded_width;
        let w = if self.open_notice_visible() {
            base.max(self.notice_body_w())
        } else {
            base
        }
        .min(self.max_body_w());
        Geom::new(w, card_height(self.page), self.settings.theme.open_radius())
            .below(self.settings.theme.top_gap())
    }

    fn target_geom(&self) -> Geom {
        match self.mode {
            Mode::Expanded => self.open_geom_full(),
            Mode::Activity(Activity::Media) => self.media_geom(),
            Mode::Notice => self.rest_geom(),
            Mode::Hud(tag) => {
                let floating = self.settings.theme.floating();
                // A Bluetooth pop-up is as wide as its name; the others keep
                // their fixed size (`pill/hud.rs:238-244`).
                let (mut w, mut h, mut r) = match self.hud.as_ref() {
                    Some((kind, _)) => activities::hud_size(kind, floating),
                    None => activities::hud_size_tag(tag, floating),
                };
                if self.hover.is_hovering() {
                    w += 12.0;
                    h += 8.0;
                    r += 4.0;
                }
                let g = Geom::new(w, h, r);
                if floating {
                    g.below(self.settings.theme.top_gap())
                } else {
                    g
                }
            }
            // A notice and an activity still rest in the idle pill's place.
            _ => {
                let rest = self.rest_geom();
                if self.hover.is_hovering() {
                    if self.settings.theme.floating() {
                        pill::hover_geom(rest)
                    } else {
                        Geom::new(rest.w + LIFT.0, rest.h + LIFT.1, rest.r + LIFT.2)
                    }
                } else {
                    rest
                }
            }
        }
    }

    fn retarget(&mut self) {
        let g = self.target_geom();
        self.motion.set_target(g);
    }

    fn sync_target(&mut self) {
        let g = self.target_geom();
        if g != self.motion.target() {
            self.motion.set_target(g);
        }
    }

    /// The colour mapping the theme paints through: Diorama turns cream by
    /// day and indigo once the sun sets (`look.rs`).
    fn look(&self) -> &'static Look {
        look::of(self.settings.theme, self.night())
    }

    /// The theme shows its night: the ball held past halfway, the side a
    /// hand left it on, or where the clock has the sun (`pill/diorama.rs:200-207`).
    fn night(&self) -> bool {
        if let Some(held) = self.held {
            return held.lens >= 0.5;
        }
        if let Some(night) = self.left_holds() {
            return night;
        }
        self.clock.is_some_and(|clock| {
            let minute = clock.hour as f32 * 60.0 + clock.minute as f32;
            minute < 360.0 || minute >= 1080.0
        })
    }

    /// The clock's moment in minutes since 1 January 2000 (`minutes` of the
    /// reference), for the ball's hand-left side.
    fn minutes_now(&self) -> Option<f64> {
        let clock = self.clock?;
        let day = days_from_civil(clock.year, clock.month, clock.day) as f64 - 10_957.0;
        Some(day * 1440.0 + clock.hour as f64 * 60.0 + clock.minute as f64)
    }

    /// The place at the clock's minute (`pill/diorama.rs:279-296`).
    fn moment_now(&self) -> Option<Moment> {
        let clock = self.clock?;
        Some(Moment {
            minute: clock.hour as f32 * 60.0 + clock.minute as f32,
            sunrise: 360.0,
            sunset: 1080.0,
            day: days_from_civil(clock.year, clock.month, clock.day) as i32 - 10_957,
            lens: 0.0,
            clock: None,
            badge: None,
            dark: None,
        })
    }

    /// What the picture shows (`pill/diorama.rs:474-508`): the ball in hand
    /// (the place runs with it), a hand's roll, the side a hand left it on,
    /// or the clock's minute with the sun's roll.
    fn shown_moment(&self) -> Option<Moment> {
        if let Some(held) = self.held {
            return Some(held.from.slid(held.lens));
        }
        if let Some(ball) = self.ball {
            if let Some(hand) = ball.hand {
                let (lens, _) = ball.at(self.last);
                return Some(hand.slid(lens));
            }
        }
        let mut m = self.moment_now()?;
        if let Some((night, until)) = self.left {
            if self.left_holds().is_some() {
                // The side a hand left it on: the place shows that moment,
                // not the clock's (`pill/diorama.rs:491-497`).
                let day = (until / 1440.0).floor();
                m.day = day as i32;
                m.minute = (until - day * 1440.0) as f32;
                m.lens = if night { 1.0 } else { 0.0 };
                m.dark = None;
                return Some(m);
            }
        }
        m.lens = self.ball_lens;
        Some(m)
    }

    /// The content of a closed mode, faded by `alpha`: the clock, the status
    /// bar, a pop-up, or the Diorama picture. Shared by the live mode and the
    /// one being left (`app.rs:589-626`).
    /// How much of the notice shows: it fades in as the island grows (the
    /// geometry's own progress), and fades out over `NOTICE_FADE`.
    fn notice_alpha(&self, now: f64) -> f32 {
        if let Some(at) = self.notice_fade {
            let k = ((now - at) / NOTICE_FADE).clamp(0.0, 1.0) as f32;
            return 1.0 - k * k * (3.0 - 2.0 * k);
        }
        let h = self.motion.geom().h;
        match self.mode {
            Mode::Expanded => 1.0,
            Mode::Activity(Activity::Media) => {
                ((h - self.media_pill_h()) / activities::NOTICE_H).clamp(0.0, 1.0)
            }
            _ => ((h - activities::MEDIA_H) / (activities::NOTICE_H - activities::MEDIA_H))
                .clamp(0.0, 1.0),
        }
    }

    /// The notice widget in `body`: its icon, words and Show chip.
    fn draw_notice_content(&self, c: &mut SkiaCanvas, body: Rect) {
        let Some((notice, said, _)) = self.notice.as_ref() else {
            return;
        };
        let icon = self.notice_icon.as_ref().map(|art| Image {
            w: art.w,
            h: art.h,
            rgba: art.rgba.as_slice(),
        });
        let image = self.notice_image.as_ref().map(|art| Image {
            w: art.w,
            h: art.h,
            rgba: art.rgba.as_slice(),
        });
        let action = self.notice_action.as_ref().map(|(_, label)| label.as_str());
        let alpha = self.notice_alpha(self.last);
        if alpha <= 0.004 {
            return;
        }
        c.with_alpha(alpha, |c| {
            activities::draw_notice(c, body, notice, said, icon, image, action);
        });
    }

    fn draw_collapsed(&mut self, c: &mut SkiaCanvas, body: Rect, mode: Mode, alpha: f32) -> f32 {
        if alpha <= 0.004 {
            return 0.0;
        }
        let style = self.settings.idle_style.shown(self.settings.theme);
        let mut want = 0.0;
        // A leaving mode paints the snapshot taken as it left, not data that
        // may already be gone.
        let showing = mode == self.mode;
        // The line is built before the drawing closure: that closure also
        // needs `&mut self` for the Diorama picture.
        let view = if showing && mode == Mode::Activity(Activity::Media) {
            self.pill_lyric()
        } else {
            None
        };
        c.with_alpha(alpha, |c| match mode {
            Mode::Hud(_) => {
                let hud = if showing {
                    self.hud.as_ref().map(|(kind, _)| kind)
                } else {
                    self.outgoing_hud.as_ref().map(|(kind, _)| kind)
                };
                let hud_level = if showing {
                    self.hud_level
                } else {
                    self.outgoing_hud
                        .as_ref()
                        .map_or(self.hud_level, |(_, level)| *level)
                };
                if let Some(kind) = hud {
                    activities::draw_hud(c, body, kind, hud_level, self.settings.theme.floating());
                }
            }
            Mode::Notice => {
                if showing {
                    self.draw_notice_content(c, body);
                }
            }
            Mode::Activity(Activity::Focus) => {
                activities::focus::draw(c, body, &self.pomodoro, self.last);
            }
            Mode::Activity(Activity::Prayer) => {
                let data = if showing {
                    self.prayer_countdown()
                } else {
                    self.outgoing_prayer
                };
                if let Some((prayer, left)) = data {
                    activities::prayer::draw(c, body, prayer, left);
                }
            }
            Mode::Activity(Activity::Media) => {
                // A notice under the song: one shape, the song on its top row.
                if showing && self.notice.is_some() {
                    let top_h = self.media_pill_h();
                    let top = Rect::new(body.x, body.y, body.w, top_h);
                    let nw = self.notice_body_w();
                    let bottom = Rect::new(
                        body.center().x - nw / 2.0,
                        body.y + top_h,
                        nw,
                        activities::NOTICE_H,
                    );
                    let media = self.media.as_ref();
                    if let Some(media) = media {
                        let accent = media
                            .art
                            .as_ref()
                            .map(|art| art.accent)
                            .unwrap_or_else(|| self.look().accent.unwrap_or(palette::ACCENT));
                        want = activities::draw_media(
                            c,
                            top,
                            media,
                            self.media_level,
                            true,
                            self.last,
                            accent,
                            self.settings.theme.floating(),
                            view.as_ref(),
                            self.max_body_w(),
                        );
                    }
                    self.draw_notice_content(c, bottom);
                    // The song was drawn in its own row; the plain pill below
                    // would paint a second copy.
                    return;
                }
                let media = if showing {
                    self.media.as_ref()
                } else {
                    self.outgoing_media.as_ref()
                };
                if let Some(media) = media {
                    let accent = media
                        .art
                        .as_ref()
                        .map(|art| art.accent)
                        .unwrap_or_else(|| self.look().accent.unwrap_or(palette::ACCENT));
                    let capsule = self.settings.theme.floating();
                    let playing = media.status == Playback::Playing;
                    want = activities::draw_media(
                        c,
                        body,
                        media,
                        self.media_level,
                        playing,
                        self.last,
                        accent,
                        capsule,
                        view.as_ref(),
                        self.max_body_w(),
                    );
                }
            }
            _ if self.settings.theme == Theme::Diorama => {
                self.draw_diorama(c, body, style == IdleStyle::Clock);
            }
            _ if style == IdleStyle::Status => {
                want = activities::draw_status(
                    c,
                    body,
                    self.clock.as_ref(),
                    self.battery,
                    self.volume,
                    self.settings.use_24h,
                );
            }
            _ if style == IdleStyle::Clock => {
                activities::draw_resting(
                    c,
                    body,
                    self.clock.as_ref(),
                    self.battery,
                    self.settings.theme,
                    self.settings.use_24h,
                );
            }
            _ => {}
        });
        // The music pill follows the line being sung: a short line makes a
        // short capsule and a long one widens it, animating in both themes.
        if showing
            && mode == Mode::Activity(Activity::Media)
            && want > 0.0
            && self.media_width.is_none_or(|w| (w - want).abs() > 0.5)
        {
            self.media_width = Some(want);
            if self.media_width_shown.is_none() {
                self.media_width_shown = Some(want);
            }
            self.media_width_from = self.media_width_shown.unwrap_or(want);
            self.media_width_at = self.last;
            self.retarget();
        }
        // Hug the measured words from the next frame on (`status.rs:178-183`).
        if mode == self.mode
            && style == IdleStyle::Status
            && want > 0.0
            && self.status_width.is_none_or(|w| (w - want).abs() > 0.5)
        {
            self.status_width = Some(want);
            self.retarget();
        }
        want
    }

    /// Draw the content being left under the new one, clipped to the outline
    /// that is growing/shrinking around it (`app.rs:589-626`).
    fn draw_outgoing(&mut self, c: &mut SkiaCanvas, body: Rect, g: Geom, surface_w: f32) {
        let Some((mode, geom, alpha)) = self.outgoing else {
            return;
        };
        if alpha <= 0.004 || mode.is_open() {
            return;
        }
        let old = body_rect(geom, surface_w);
        if self.settings.theme.floating() {
            c.push_outline_mask(&pill::segments(body, (body.h / 2.0).min(body.w / 2.0)));
        } else {
            c.push_shape_mask(body, g.r, SHOULDER);
        }
        let _ = self.draw_collapsed(c, old, mode, alpha);
        c.pop_mask();
    }

    /// The content of the closed mode being entered, clipped to the outline
    /// growing around it: while a notice's capsule widens, its words and chip
    /// are uncovered instead of painting past the capsule's edge.
    fn draw_incoming(
        &mut self,
        c: &mut SkiaCanvas,
        body: Rect,
        g: Geom,
        surface_w: f32,
        alpha: f32,
    ) -> f32 {
        let rest = body_rect(self.motion.target(), surface_w);
        if self.settings.theme.floating() {
            c.push_outline_mask(&pill::segments(body, (body.h / 2.0).min(body.w / 2.0)));
        } else {
            c.push_shape_mask(body, g.r, SHOULDER);
        }
        let want = self.draw_collapsed(c, rest, self.mode, alpha);
        c.pop_mask();
        want
    }

    /// How much of the current closed content shows while the old one fades.
    fn collapsed_alpha(&self) -> f32 {
        match self.outgoing {
            Some((_, _, alpha)) if !self.mode.is_open() => (1.0 - alpha).clamp(0.0, 1.0),
            _ => 1.0,
        }
    }

    /// Draw the island into a canvas of `surface` DIPs, body centred at the
    /// top edge.
    pub fn draw(&mut self, c: &mut SkiaCanvas, surface: (f32, f32), frost: Option<&glass::Frost>) {
        if self.mode.is_open() && self.page == PageKind::Focus {
            let (progress, color, moving) = self.focus_ring.state(
                self.last,
                self.pomodoro.progress(self.last),
                focus_page::phase_color(self.pomodoro.phase),
            );
            self.focus_ring_shown = (progress, color);
            self.focus_ring_moving = moving;
        } else {
            self.focus_ring_moving = false;
        }
        self.draw_island(c, surface, frost);
        self.sync_target();
    }

    fn draw_island(
        &mut self,
        c: &mut SkiaCanvas,
        surface: (f32, f32),
        frost: Option<&glass::Frost>,
    ) {
        if self.mode.is_open() && self.page == PageKind::Tasks {
            self.tasks_anim.last_draw = self.last;
        }
        let look = self.look();
        c.set_look(look);
        if self.layer.is_none() && !self.mode.is_open() {
            let page = self.open_geom();
            let s = c.scale().max(1.0);
            let (lw, lh) = (
                (page.w * s).round().max(1.0) as u32,
                (page.h * s).round().max(1.0) as u32,
            );
            if let Some(mut canvas) = SkiaCanvas::with_text(lw, lh, s, c.text_handle()) {
                canvas.set_look(look);
                self.layer = Some(ContentLayer {
                    canvas,
                    key: (0, 0, 0, 0, 0, 0, 0),
                });
            }
        }
        let g = self.motion.geom();
        let body = body_rect(g, surface.0);
        let page_body = if self.mode.is_open() {
            Rect::new(body.x, body.y, body.w, body.h.min(self.open_geom().h))
        } else {
            body
        };
        // The Music page's controls as drawn, so the pointer hits the same
        // rectangles during a press, a drag and its release.
        self.media_layout = (self.mode.is_open() && self.page == PageKind::Media)
            .then(|| music_page::layout(page_body, self.wants_lyrics_column()));
        // The Hidden idle look draws nothing at rest: only its strip takes the
        // pointer (`activities.rs:476`).
        let hidden = !self.mode.is_open() && self.settings.idle_style == IdleStyle::Hidden;
        if hidden {
            return;
        }
        if self.settings.theme == Theme::Glass {
            glass::draw_body(
                c,
                body,
                g.r,
                // At rest the copy holds the island itself, so only a body
                // that has left the resting shape shows it.
                frost.filter(|_| body.h > 40.0),
                Rect::new(0.0, 0.0, surface.0, surface.1),
            );
        } else if self.settings.theme.floating() {
            pill::draw_body(c, body, g.r, self.motion.settled(), c.scale());
        } else {
            classic::draw_body(c, body, g.r, self.motion.settled());
        }
        self.draw_outgoing(c, body, g, surface.0);

        // The page is drawn on every frame, like the reference: it settles
        // down from the bezel (0.94 → 1, 6 DIP) and fades on its own spring,
        // clipped to the island while it moves. Drawing it only after the
        // grow was what left the card black for half a second.
        let alpha = self.motion.content();
        if alpha <= 0.004 {
            // The resting island shows the clock and nothing else. While the
            // card is opening there is a 30 ms delay before the page starts;
            // the pill clock must not flash inside the growing card.
            if !self.mode.is_open() {
                let current = self.collapsed_alpha();
                // The resting content is laid out where it will rest, not
                // in the shrinking card, and clipped to the outline that is
                // still morphing around it.
                self.draw_incoming(c, body, g, surface.0, current);
            }
            self.draw_focus_border(c, body, g);
            return;
        }
        // Only the open card draws its page in place: a closed island whose
        // content has not faded yet would lay the page out past its body.
        if self.mode.is_open() && self.motion.size_settled() && alpha >= 0.9999 {
            let fade = self
                .page_fade
                .map(|progress| progress * progress * (3.0 - 2.0 * progress));
            let layout = draw_card(
                c,
                page_body,
                Card {
                    page: self.page,
                    stats: &self.stats,
                    selected: self.selected,
                    settings: &self.settings,
                    clock: self.clock.as_ref(),
                    media: self.media.as_ref(),
                    media_icon: self.media_icon.as_ref(),
                    lyrics: self
                        .shows_lyrics()
                        .then_some(self.lyrics.as_ref())
                        .flatten(),
                    lyrics_note: self.lyrics_note(),
                    lyric_scroll: self.lyric_scroll,
                    lyric_time: self.lyric_position + LYRIC_LEAD_S,
                    position_us: self.media_position(self.last),
                    seek: self.seek_drag,
                    tray: &self.tray_items,
                    tray_menu: self.tray_menu.as_ref().map(|menu| menu.rows.as_slice()),
                    tray_scroll: self.tray_scroll,
                    tray_hover: self.tray_hover,
                    tray_drag: self.tray_drag.map(|drag| drag.index),
                    downloads: downloads_page::View {
                        field: &self.downloads.field,
                        focus: self.downloads.focus,
                        mode: self.downloads.mode,
                        jobs: &self.downloads.jobs,
                        note: self
                            .downloads
                            .note
                            .filter(|(_, until)| *until > self.last)
                            .map(|(text, _)| text),
                        scroll: self.downloads.scroll,
                        tools: self.downloads.tools != Some(false),
                    },
                    pomodoro: &self.pomodoro,
                    focus_ring: self.focus_ring_shown,
                    prayer: self.prayer_view(),
                    markets: self.markets_view(),
                    show_prayer: self.prayer_on(),
                    show_markets: self.markets_on(),
                    focus_today: self.focus_today(),
                    now: self.last,
                    tasks: self.tasks_view(),
                    apple: self.apple_connected,
                    fade,
                    tab_anim: self
                        .tab_from
                        .map(|from| (from, self.page_fade.unwrap_or(1.0))),
                },
            );
            let (layout, rows) = layout;
            self.header = Some(layout);
            self.lyric_rows = rows;
            if self.open_notice_visible() {
                let band = Rect::new(
                    body.x,
                    body.y + (body.h - activities::NOTICE_H).max(0.0),
                    body.w,
                    activities::NOTICE_H,
                );
                self.draw_notice_content(c, band);
            }
            self.draw_focus_border(c, body, g);
            return;
        }

        // While the card moves, the page is a picture: rendered once at its
        // own size (text rasterised at one size only, so the glyph cache
        // can't grow per frame), then scaled, dropped and faded as a whole.
        let s = c.scale().max(1.0);
        let page = self.open_geom();
        let (lw, lh) = (
            (page.w * s).round().max(1.0) as u32,
            (page.h * s).round().max(1.0) as u32,
        );
        // A new size needs a new canvas; new readings only need a repaint.
        // Rebuilding the canvas would rebuild the whole text shaper and its
        // glyph cache every second.
        // The Music page keeps moving while the card morphs: its karaoke fill
        // and progress bar advance with the clock. Its picture is stamped with
        // the moment, so the layer is painted again every frame instead of
        // freezing the words and jumping when the morph ends (`layer true`
        // once, then a stale picture, was the "berhenti dan patah").
        let moving = if self.page == PageKind::Media {
            self.lyric_position.to_bits()
        } else if self.page == PageKind::Focus && self.focus_ring_moving {
            let (progress, color) = self.focus_ring_shown;
            u64::from(progress.to_bits())
                ^ (u64::from(color.r) << 40)
                ^ (u64::from(color.g) << 32)
                ^ (u64::from(color.b) << 24)
                ^ (u64::from(color.a) << 16)
                ^ 1
        } else {
            0
        };
        let key = (
            lw,
            lh,
            s.to_bits(),
            self.generation,
            self.selected as u8,
            self.page as u8,
            moving,
        );
        let fresh = self
            .layer
            .as_ref()
            .is_none_or(|l| l.key.0 != key.0 || l.key.1 != key.1 || l.key.2 != key.2);
        if fresh {
            let Some(mut canvas) = SkiaCanvas::with_text(lw, lh, s, c.text_handle()) else {
                return;
            };
            canvas.set_look(look);
            self.layer = Some(ContentLayer {
                canvas,
                key: (0, 0, 0, 0, 0, 0, 0),
            });
        }
        let page_rect = Rect::new(0.0, 0.0, page.w, page.h);
        let position = self.media_position(self.last);
        let seek = self.seek_drag;
        let lyrics_shown = self.shows_lyrics();
        let lyrics_note = self.lyrics_note();
        let lyric_scroll = self.lyric_scroll;
        let lyric_time = self.lyric_position;
        let focus_today = self.focus_today();
        let tasks_undo = self
            .tasks_undo
            .as_ref()
            .is_some_and(|(_, t0)| self.last - *t0 < TASKS_UNDO_S);
        let tasks_day_start = self.tasks_day_start();
        let mut hits = None;
        if self.layer.as_ref().is_some_and(|layer| layer.key != key) {
            let Some(mut layer) = self.layer.take() else {
                return;
            };
            layer.canvas.clear();
            hits = Some(draw_card(
                &mut layer.canvas,
                page_rect,
                Card {
                    page: self.page,
                    stats: &self.stats,
                    selected: self.selected,
                    settings: &self.settings,
                    clock: self.clock.as_ref(),
                    media: self.media.as_ref(),
                    media_icon: self.media_icon.as_ref(),
                    lyrics: lyrics_shown.then_some(self.lyrics.as_ref()).flatten(),
                    lyrics_note,
                    lyric_scroll,
                    lyric_time,
                    position_us: position,
                    seek,
                    tray: &self.tray_items,
                    tray_menu: self.tray_menu.as_ref().map(|menu| menu.rows.as_slice()),
                    tray_scroll: self.tray_scroll,
                    tray_hover: self.tray_hover,
                    tray_drag: self.tray_drag.map(|drag| drag.index),
                    downloads: downloads_page::View {
                        field: &self.downloads.field,
                        focus: self.downloads.focus,
                        mode: self.downloads.mode,
                        jobs: &self.downloads.jobs,
                        note: self
                            .downloads
                            .note
                            .filter(|(_, until)| *until > self.last)
                            .map(|(text, _)| text),
                        scroll: self.downloads.scroll,
                        tools: self.downloads.tools != Some(false),
                    },
                    pomodoro: &self.pomodoro,
                    focus_ring: self.focus_ring_shown,
                    prayer: self.prayer_view(),
                    markets: self.markets_view(),
                    show_prayer: self.prayer_on(),
                    show_markets: self.markets_on(),
                    focus_today,
                    now: self.last,
                    tasks: tasks_page::View {
                        field: &self.tasks_field,
                        focus: self.tasks_focus,
                        tasks: &self.tasks,
                        scroll: self.tasks_anim.scroll,
                        hover: self.tasks_hover,
                        hover_delete: self.tasks_hover_delete,
                        hover_input: self.tasks_hover_input,
                        undo: tasks_undo,
                        day_start: tasks_day_start,
                        progress: self.tasks_anim.progress,
                        rows_y: Some(&self.tasks_anim.rows),
                        appeared: Some(&self.tasks_anim.appeared),
                        toggled: self.tasks_anim.toggled,
                        now: self.last,
                    },
                    apple: self.apple_connected,
                    fade: self.page_fade,
                    tab_anim: self
                        .tab_from
                        .map(|from| (from, self.page_fade.unwrap_or(1.0))),
                },
            ));
            if let Some((layout, rows)) = hits.take() {
                hits = Some((
                    layout.offset(page_body.x, page_body.y),
                    rows.into_iter()
                        .map(|(i, r)| (i, r.offset(page_body.x, page_body.y)))
                        .collect(),
                ));
            }
            layer.key = key;
            self.layer = Some(layer);
        }
        if let Some((layout, rows)) = hits {
            self.header = Some(layout);
            self.lyric_rows = rows;
        }
        // Closing, the clock/status gathers in under the page while the page
        // fades out (`app.rs:589-626`).
        if !self.mode.is_open() {
            let current = self.collapsed_alpha();
            self.draw_incoming(c, body, g, surface.0, current);
        }
        let Some(layer) = self.layer.as_ref() else {
            return;
        };
        // Closing, the page gathers into the pill as it fades, never below
        // 0.6 of its size (`pill/motion.rs:100-106`).
        let k = if self.mode == Mode::Idle {
            (page_body.w / page.w.max(1.0))
                .min(page_body.h / page.h.max(1.0))
                .clamp(0.6, 1.0)
        } else {
            CONTENT_SCALE_FROM + (1.0 - CONTENT_SCALE_FROM) * alpha
        };
        let target = self.motion.target();
        // A floating island's content blooms out of the middle of its small
        // end; Classic's out of the top edge it hangs from (`motion.rs:68-78`).
        let pivot = if self.settings.theme.floating() {
            Point::new(
                page_body.center().x,
                page_body.y + page_body.h.min(target.h) / 2.0,
            )
        } else {
            Point::new(page_body.center().x, page_body.y)
        };
        let drop = if self.settings.theme.floating() {
            pill::CONTENT_DROP
        } else {
            CLASSIC_CONTENT_DROP
        };
        c.draw_layer(
            layer.canvas.pixmap(),
            &LayerFit {
                body: page_body,
                radius: g.r,
                shoulder: SHOULDER,
                floating: self.settings.theme.floating(),
                pivot,
                scale: k,
                drop: -drop * (1.0 - alpha),
                opacity: alpha,
            },
        );
        if self.open_notice_visible() {
            let band = Rect::new(
                body.x,
                body.y + (body.h - activities::NOTICE_H).max(0.0),
                body.w,
                activities::NOTICE_H,
            );
            self.draw_notice_content(c, band);
        }
        self.draw_focus_border(c, body, g);
    }

    fn draw_focus_border(&self, c: &mut SkiaCanvas, body: Rect, g: Geom) {
        activities::focus::draw_border(
            c,
            body,
            g.r,
            self.settings.theme.floating(),
            &self.pomodoro,
            self.last,
        );
    }

    /// What takes the pointer, in surface-local DIPs.
    /// What takes the pointer. It follows the *mode*, not the animated
    /// geometry: rebuilding it every frame cost a full mask rasterisation
    /// (hundreds of thousands of point tests) and made the compositor send
    /// leave/enter pairs as the region moved under a resting pointer.
    /// The body as drawn on this surface and its corner radius, for the
    /// compositor's blur region: it follows the morph instead of jumping to
    /// the card's size.
    pub fn body_shape(&self, surface: (f32, f32)) -> (Rect, f32) {
        let g = self.motion.geom();
        (body_rect(g, surface.0), g.r)
    }

    pub fn mask(&self, surface: (f32, f32)) -> HitMask {
        if self.mode.is_open() {
            // A forgiving edge for the open panel, kept inside the surface.
            let body = body_rect(self.open_geom_full(), surface.0);
            let r = body.outset(HIT_MARGIN);
            let clipped = Rect::new(
                r.x.max(0.0),
                r.y.max(0.0),
                r.w.min(surface.0 - r.x.max(0.0)),
                r.h.min(surface.1),
            );
            HitMask {
                rect: Some(clipped),
                ..Default::default()
            }
        } else {
            // A floating island takes the pointer in its hovered extent too,
            // so moving to its outer edge never drops the hover.
            let rest = if self.settings.theme.floating() {
                pill::hover_geom(self.rest_geom())
            } else {
                self.rest_geom()
            };
            let body = body_rect(rest, surface.0);
            if self.settings.idle_style == IdleStyle::Hidden {
                // Only the invisible strip takes the pointer.
                HitMask {
                    rect: Some(Rect::new(body.x, 0.0, body.w, body.bottom())),
                    ..Default::default()
                }
            } else if self.settings.theme.floating() {
                // The reference's hover rect: the pill and the gap above it,
                // so moving down from the edge never drops the hover
                // (`shape.rs:192-196`).
                HitMask {
                    rect: Some(Rect::new(body.x, 0.0, body.w, body.bottom())),
                    ..Default::default()
                }
            } else {
                HitMask {
                    notch: Some((body, REST.r, SHOULDER)),
                    ..Default::default()
                }
            }
        }
    }
}

impl App {
    /// The Diorama picture for the current minute (the reference's own
    /// renderer), blitted clipped to the capsule.
    fn draw_diorama(&mut self, c: &mut SkiaCanvas, body: Rect, with_clock: bool) {
        let Some(clock) = self.clock else { return };
        let badge = badge_of(self.battery);
        let clock_value = Clock {
            hour: clock.hour,
            minute: clock.minute,
            h24: self.settings.use_24h,
        };
        let rest_w = notch_diorama::width(with_clock.then_some(clock_value), badge);
        let s = c.scale().max(1.0);
        let Some(mut moment) = self.shown_moment() else {
            return;
        };
        // The time in the sky (and the badge) are the clock's, now, whatever
        // side of the day the place shows (`pill/diorama.rs:509-512`).
        moment.clock = with_clock.then_some(clock_value);
        moment.badge = badge;
        let key = (
            clock.minute_key(),
            self.settings.use_24h as u8,
            badge_key(badge),
            s.to_bits(),
            rest_w.to_bits(),
            // The place shows a minute that a hand can take across the day,
            // and how far it has gone over (`pill/diorama.rs:428-431`).
            moment.minute.to_bits(),
            moment.day,
            (moment.lens * 1000.0).round() as u32,
            moment
                .dark
                .map(|dark| (dark * 1000.0).round() as u32 + 1)
                .unwrap_or(0),
        );
        if self.diorama.as_ref().is_none_or(|d| d.key != key) {
            let view = View {
                w: rest_w,
                h: notch_diorama::H,
                rest_w,
                rest_h: notch_diorama::H,
                scale: s,
            };
            let picture = notch_diorama::render(&moment, &view);
            // The reference paints premultiplied BGRA, opaque; the canvas
            // wants straight RGBA, so swap red and blue.
            let mut rgba = Vec::with_capacity(picture.bgra.len());
            for px in picture.bgra.chunks_exact(4) {
                rgba.extend_from_slice(&[px[2], px[1], px[0], px[3]]);
            }
            self.diorama = Some(DioramaCache {
                key,
                rgba,
                w: picture.w,
                h: picture.h,
            });
        }
        let Some(cache) = self.diorama.as_ref() else {
            return;
        };
        // The picture is opaque; the capsule's corners come from its outline.
        c.push_outline_mask(&pill::segments(body, (body.h / 2.0).min(body.w / 2.0)));
        c.image(
            &notch_ui::canvas::Image {
                w: cache.w,
                h: cache.h,
                rgba: &cache.rgba,
            },
            body,
        );
        c.pop_mask();
    }
}

/// The badge the Diorama picture draws beside its clock, from the battery
/// this build already reads (`studio-diorama/src/lib.rs:70-76`).
fn badge_of(battery: Option<(u8, bool)>) -> Option<Badge> {
    match battery {
        Some((_, true)) => Some(Badge::Charging),
        Some((percent, false)) if percent <= 20 => Some(Badge::Low(percent)),
        _ => None,
    }
}

fn badge_key(badge: Option<Badge>) -> u8 {
    match badge {
        None => 0,
        Some(Badge::Charging) => 1,
        Some(Badge::Low(_)) => 2,
    }
}

/// Draw the open card: the page, then its header. Returns the header's rects
/// so the press can hit them.
struct Card<'a> {
    page: PageKind,
    stats: &'a system::Data,
    selected: system::Module,
    settings: &'a Settings,
    clock: Option<&'a Local>,
    /// The player the Music page draws, where its bar is now, and its lyrics.
    media: Option<&'a MediaSession>,
    media_icon: Option<&'a Artwork>,
    lyrics: Option<&'a Lyrics>,
    lyrics_note: Option<&'static str>,
    lyric_scroll: f32,
    /// The smoothed lyric time, for the sung-word fill.
    lyric_time: f64,
    position_us: i64,
    /// The seek bar's fraction while the pointer holds it.
    seek: Option<f32>,
    /// Other apps' tray items and the open menu's rows.
    tray: &'a [HostItem],
    tray_menu: Option<&'a [MenuRow]>,
    tray_scroll: f32,
    tray_hover: Option<usize>,
    tray_drag: Option<usize>,
    downloads: downloads_page::View<'a>,
    /// The Focus page's timer, its ring tween, the day it counts, and the
    /// frame's time.
    pomodoro: &'a Pomodoro,
    focus_ring: (f32, Color),
    focus_today: u32,
    now: f64,
    /// The Tasks page's list, field and view state.
    tasks: tasks_page::View<'a>,
    prayer: prayer_page::View<'a>,
    markets: markets_page::View<'a>,
    show_prayer: bool,
    show_markets: bool,
    /// A signed-in Apple Music token is on disk (the Lyrics row).
    apple: bool,
    fade: Option<f32>,
    tab_anim: Option<(Rect, f32)>,
}

fn draw_card(
    c: &mut SkiaCanvas,
    body: Rect,
    card: Card<'_>,
) -> (header::Layout, Vec<(usize, Rect)>) {
    let mut lyric_rows = Vec::new();
    let page = |c: &mut SkiaCanvas, rows: &mut Vec<(usize, Rect)>| {
        *rows = draw_page(
            c,
            body,
            card.page,
            card.stats,
            card.selected,
            card.settings,
            card.clock,
            card.pomodoro,
            card.focus_ring,
            card.now,
            card.focus_today,
            &card.tasks,
            card.media,
            card.media_icon,
            card.lyrics,
            card.lyrics_note,
            card.lyric_scroll,
            card.lyric_time,
            card.position_us,
            card.seek,
            card.tray,
            card.tray_menu,
            card.tray_scroll,
            card.tray_hover,
            card.tray_drag,
            &card.downloads,
            card.apple,
            &card.prayer,
            &card.markets,
        )
    };
    match card.fade {
        Some(progress) if progress < 0.999 => {
            let ease = progress * progress * (3.0 - 2.0 * progress);
            c.with_alpha(ease, |c| {
                c.scale_about(Point::new(body.center().x, body.y + 56.0), 0.8 + 0.2 * ease);
                page(c, &mut lyric_rows);
                c.reset_transform();
            });
        }
        _ => page(c, &mut lyric_rows),
    }
    let r = header_rect(body);
    let inset = card.settings.theme.header_inset();
    let rect = Rect::new(r.x + inset, r.y, (r.w - inset).max(0.0), r.h);
    let active = match card.page {
        PageKind::System => Some(PageKind::System),
        PageKind::Media => Some(PageKind::Media),
        PageKind::Tray => Some(PageKind::Tray),
        PageKind::Downloads => Some(PageKind::Downloads),
        PageKind::Focus => Some(PageKind::Focus),
        PageKind::Prayer => Some(PageKind::Prayer),
        PageKind::Markets => Some(PageKind::Markets),
        PageKind::Tasks => Some(PageKind::Tasks),
        PageKind::Settings | PageKind::SettingsAdvanced => None,
    };
    let layout = header::layout_with_addons(
        c,
        rect,
        active,
        card.clock,
        card.settings.use_24h,
        card.show_prayer,
        card.show_markets,
    );
    let highlight = card.tab_anim.and_then(|(from, progress)| {
        let to = PageKind::ALL
            .iter()
            .position(|p| *p == card.page)
            .map(|i| layout.tabs[i])?;
        let k = progress.clamp(0.0, 1.0);
        let e = k * k * (3.0 - 2.0 * k);
        Some(Rect::new(
            from.x + (to.x - from.x) * e,
            from.y + (to.y - from.y) * e,
            from.w + (to.w - from.w) * e,
            from.h + (to.h - from.h) * e,
        ))
    });
    header::draw(
        c,
        &layout,
        active,
        card.clock,
        card.settings.use_24h,
        matches!(card.page, PageKind::Settings | PageKind::SettingsAdvanced),
        highlight,
    );
    (layout, lyric_rows)
}

#[allow(clippy::too_many_arguments)]
fn draw_page(
    c: &mut SkiaCanvas,
    body: Rect,
    page: PageKind,
    stats: &system::Data,
    selected: system::Module,
    settings: &Settings,
    clock: Option<&Local>,
    pomodoro: &Pomodoro,
    focus_ring: (f32, Color),
    now: f64,
    focus_today: u32,
    tasks: &tasks_page::View<'_>,
    media: Option<&MediaSession>,
    media_icon: Option<&Artwork>,
    lyrics: Option<&Lyrics>,
    lyrics_note: Option<&'static str>,
    lyric_scroll: f32,
    lyric_time: f64,
    position_us: i64,
    seek: Option<f32>,
    tray: &[HostItem],
    tray_menu: Option<&[MenuRow]>,
    tray_scroll: f32,
    tray_hover: Option<usize>,
    tray_drag: Option<usize>,
    downloads: &downloads_page::View<'_>,
    apple: bool,
    prayer: &prayer_page::View<'_>,
    markets: &markets_page::View<'_>,
) -> Vec<(usize, Rect)> {
    match page {
        PageKind::System => {
            system::draw(c, body, stats, selected, 1.0);
            Vec::new()
        }
        PageKind::Media => music_page::draw(
            c,
            body,
            media,
            position_us,
            seek,
            lyrics,
            lyrics_note,
            media_icon,
            lyric_scroll,
            lyric_time,
        ),
        PageKind::Focus => {
            focus_page::draw(
                c,
                body,
                pomodoro,
                focus_ring,
                now,
                settings.use_24h,
                clock,
                focus_today,
            );
            Vec::new()
        }
        PageKind::Prayer => {
            prayer_page::draw(c, body, prayer);
            Vec::new()
        }
        PageKind::Markets => {
            markets_page::draw(c, body, markets);
            Vec::new()
        }
        PageKind::Tasks => {
            tasks_page::draw(c, body, tasks);
            Vec::new()
        }
        PageKind::Settings => {
            settings_page::draw(c, body, settings, apple);
            Vec::new()
        }
        PageKind::SettingsAdvanced => {
            settings_page::draw_advanced(c, body, settings);
            Vec::new()
        }
        PageKind::Tray => {
            tray_page::draw(c, body, tray, tray_menu, tray_scroll, tray_hover, tray_drag);
            Vec::new()
        }
        PageKind::Downloads => {
            downloads_page::draw(c, body, downloads);
            Vec::new()
        }
    }
}

/// The Unix second now, for task timestamps and "done today".
fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// The local day a session is counted under ("2026-12-14").
fn day_key(clock: &Local) -> String {
    format!("{:04}-{:02}-{:02}", clock.year, clock.month, clock.day)
}

/// Apple Music reports its position about half a second behind what is heard
/// (the reference measured 0.45 s on Windows); its Linux clients drive the
/// same engine.
const APPLE_LYRICS_LEAD_S: f64 = 0.45;

/// How far ahead of the player's report its lyrics run. Only Apple Music is
/// known to lag; every player measured on Linux so far reports the position
/// it is playing, so the rest get zero. `lyrics_offset_ms` is the person's
/// own fine-tune on top.
fn lyrics_lead_s(player: &str) -> f64 {
    if player.to_ascii_lowercase().contains("applemusic") {
        APPLE_LYRICS_LEAD_S
    } else {
        0.0
    }
}

/// Whether a fresh list says the same as the one on screen. Icons are
/// compared by their shared buffer: the worker's cache hands back the same
/// `Arc` until the item's icon actually changes.
fn same_tray_items(old: &[HostItem], new: &[HostItem]) -> bool {
    old.len() == new.len()
        && old.iter().zip(new).all(|(old, new)| {
            old.service == new.service
                && old.path == new.path
                && old.title == new.title
                && old.status == new.status
                && old.menu == new.menu
                && old.item_is_menu == new.item_is_menu
                && match (&old.icon, &new.icon) {
                    (None, None) => true,
                    (Some(old), Some(new)) => {
                        old.w == new.w && old.h == new.h && Arc::ptr_eq(&old.rgba, &new.rgba)
                    }
                    _ => false,
                }
        })
}

fn query_for(media: &MediaSession, youtube: bool) -> TrackQuery {
    TrackQuery {
        key: lyrics_service::track_key(media),
        title: media.title.trim().to_string(),
        artist: media.artist.trim().to_string(),
        album: media.album.trim().to_string(),
        duration_s: (media.length_us.max(0) / 1_000_000) as u32,
        youtube,
    }
}

fn follow_lyric(pos: &mut f32, vel: &mut f32, target: f32, omega: f32, dt: f32) {
    if !pos.is_finite() || !vel.is_finite() {
        *pos = target;
        *vel = 0.0;
        return;
    }
    let x = *pos - target;
    let e = (-omega * dt).exp();
    let k = (*vel + omega * x) * dt;
    *pos = target + (x + k) * e;
    *vel = (*vel - omega * k) * e;
}

fn body_rect(g: Geom, surface_w: f32) -> Rect {
    Rect::new((surface_w - g.w) / 2.0, g.dy, g.w, g.h)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The default theme's app, as the platform builds it.
    fn app(now: f64) -> App {
        App::with_settings(now, Settings::default())
    }

    /// Classic's app, for the tests about the hanging island.
    fn classic(now: f64) -> App {
        App::with_settings(now, Settings::with_theme(Theme::Classic))
    }

    #[test]
    fn the_drives_page_keeps_the_process_sampler_running() {
        let mut app = app(0.0);
        app.set_mode(Mode::Expanded);
        app.select_module(system::Module::Drives);
        assert!(app.wants_io());
        assert!(app.wants_process_sampler());
        app.select_module(system::Module::Cpu);
        assert!(app.wants_process_sampler());
        app.select_module(system::Module::Network);
        assert!(!app.wants_process_sampler(), "neither list nor counters");
    }

    #[test]
    fn hovering_opens_after_the_dwell() {
        let mut app = app(0.0);
        app.pointer_entered(0.0);
        app.tick(0.21);
        assert_eq!(app.mode, Mode::Idle, "too early");

        app.tick(0.23);
        assert_eq!(app.mode, Mode::Expanded);
        assert!(app.needs_frames(), "the card is still growing");

        for i in 0..120 {
            app.tick(0.23 + i as f64 / 60.0);
        }
        assert!(!app.needs_frames(), "settled and no close pending");
    }

    #[test]
    fn changing_the_idle_look_applies_and_saves_at_once() {
        let mut app = App::with_settings(0.0, Settings::with_theme(Theme::Pill));
        app.set_battery(Some((84, false)), 0.0);
        app.set_volume(
            Volume {
                known: true,
                level: 0.3,
                muted: false,
            },
            0.0,
        );
        app.apply_control(settings_page::Control::IdleStyle(IdleStyle::Status));
        assert_eq!(app.settings().idle_style, IdleStyle::Status);
        assert!(app.take_settings_dirty(), "the change must be saved");
        assert_eq!(app.rest_geom().h, activities::STATUS_H);
        assert!(
            app.rest_geom().w > 180.0,
            "the status bar makes room for its ends: {}",
            app.rest_geom().w
        );
    }

    #[test]
    fn choosing_status_paints_the_status_bar_after_the_card_closes() {
        let mut app = App::with_settings(0.0, Settings::with_theme(Theme::Pill));
        app.set_battery(Some((84, false)), 0.0);
        app.set_volume(
            Volume {
                known: true,
                level: 0.3,
                muted: false,
            },
            0.0,
        );
        app.apply_control(settings_page::Control::IdleStyle(IdleStyle::Status));
        // Let the island grow to the bar's measured size.
        let mut now = 0.0;
        for _ in 0..120 {
            now += 1.0 / 60.0;
            app.tick(now);
        }
        let geom = app.motion.geom();
        let surface = (
            geom.w + 2.0 * (SHOULDER + HIT_MARGIN),
            geom.dy + geom.h + Theme::Pill.margin(),
        );
        let mut c =
            SkiaCanvas::new(surface.0.round() as u32, surface.1.round() as u32, 1.0).unwrap();
        app.draw(&mut c, surface, None);
        // The inner pill's lighter fill (white 14 % on black) is the bar's
        // signature; the clock pill has no such band.
        let chip = c
            .pixmap()
            .pixels()
            .iter()
            .any(|p| p.red() == 36 && p.green() == 36 && p.blue() == 36 && p.alpha() == 255);
        assert!(chip, "the Status bar should be painted");
    }

    #[test]
    fn the_first_volume_reading_raises_no_popup_but_a_change_does() {
        let mut app = app(0.0);
        app.set_volume(
            Volume {
                known: true,
                level: 0.3,
                muted: false,
            },
            0.0,
        );
        assert_eq!(app.mode(), Mode::Idle, "starting up shows nothing");
        app.set_volume(
            Volume {
                known: true,
                level: 0.6,
                muted: false,
            },
            1.0,
        );
        assert_eq!(app.mode(), Mode::Hud(notch_ui::island::HudTag::Volume));
        assert_eq!(app.hud_until(), Some(2.6), "1.6 s from the change");
        // The one-shot wake is exact; a tick at the deadline ends it.
        app.tick(2.6);
        assert_eq!(app.mode(), Mode::Idle);
    }

    #[test]
    fn plugging_in_and_a_low_battery_raise_their_own_popups() {
        let mut app = app(0.0);
        app.set_battery(Some((80, false)), 0.0);
        // Plugged in.
        app.set_battery(Some((80, true)), 1.0);
        assert_eq!(app.mode(), Mode::Hud(notch_ui::island::HudTag::Charging));
        app.tick(3.3);
        // Unplugged again, then down through 20 %.
        app.set_battery(Some((21, false)), 4.0);
        assert_eq!(
            app.mode(),
            Mode::Hud(notch_ui::island::HudTag::Charging),
            "unplugging counts as on battery"
        );
        app.tick(6.3);
        app.set_battery(Some((20, false)), 7.0);
        assert_eq!(app.mode(), Mode::Hud(notch_ui::island::HudTag::LowBattery));
        assert_eq!(app.hud_until(), Some(11.0), "4 s for the low battery");
    }

    #[test]
    fn a_page_switch_fades_in() {
        let mut app = app(0.0);
        app.set_mode(Mode::Expanded);
        app.set_page(PageKind::Settings);
        assert_eq!(app.page, PageKind::Settings);
        assert!(app.page_fade.is_some());
        app.tick(0.10);
        let progress = app.page_fade.expect("still fading");
        assert!(progress > 0.0 && progress < 1.0, "mid-fade {progress}");
        assert!(app.needs_frames());
        for i in 0..20 {
            app.tick(0.10 + (i as f64 + 1.0) * 0.02);
        }
        assert!(app.page_fade.is_none(), "the fade ended");
    }

    #[test]
    fn the_card_content_waits_for_the_shell_and_leaves_fast_on_close() {
        let mut app = app(0.0);
        app.set_stats(two_chips());
        app.pointer_entered(0.0);
        app.tick(0.25);
        assert_eq!(app.mode(), Mode::Expanded);
        for i in 1..=9 {
            app.tick(0.25 + i as f64 / 60.0);
        }
        assert!(
            app.motion.content() <= 0.001,
            "content waits ~0.17 s for the shell: {}",
            app.motion.content()
        );
        app.tick(0.45);
        let mid = app.motion.content();
        assert!(mid > 0.0 && mid < 1.0, "content is fading in: {mid}");
        for i in 0..30 {
            app.tick(0.45 + f64::from(i) / 60.0);
        }
        assert!(app.motion.content() > 0.999);
        app.collapse(1.0);
        app.tick(1.0167);
        app.tick(1.0334);
        assert!(
            app.motion.content() < 0.15,
            "closing clears the content in ~35 ms: {}",
            app.motion.content()
        );
    }

    #[test]
    fn switching_tabs_keeps_the_old_capsule_and_animates_it() {
        let mut app = app(0.0);
        app.pointer_entered(0.0);
        app.tick(0.25);
        for i in 0..=150 {
            app.tick(0.25 + f64::from(i) / 60.0);
        }
        let mut c = SkiaCanvas::new(660, 400, 1.0).unwrap();
        app.draw(&mut c, (660.0, 400.0), None);
        assert!(app.header.is_some());
        let now = app.last;
        app.set_page(PageKind::Tasks);
        assert!(app.tab_from.is_some(), "the old tab capsule is kept");
        assert!(app.page_fade.is_some());
        app.tick(now + 0.10);
        let progress = app.page_fade.expect("still animating");
        assert!(progress > 0.0 && progress < 1.0, "{progress}");
        assert!(app.tab_from.is_some());
        for i in 0..20 {
            app.tick(now + 0.10 + (i as f64 + 1.0) * 0.02);
        }
        assert!(app.page_fade.is_none());
        assert!(app.tab_from.is_none());
    }

    #[test]
    fn the_volume_bar_follows_with_a_spring() {
        let mut app = app(0.0);
        app.set_volume(
            Volume {
                known: true,
                level: 0.2,
                muted: false,
            },
            0.0,
        );
        app.tick(0.0);
        app.show_hud(
            HudKind::Volume {
                level: 1.0,
                muted: false,
            },
            3.0,
            0.1,
        );
        app.tick(0.1167);
        let early = app.hud_level;
        assert!(app.hud_vel > 0.0, "bar starts moving");
        app.tick(0.2);
        let mid = app.hud_level;
        assert!(mid > early && mid < 1.0, "mid {mid} early {early}");
        for i in 0..60 {
            app.tick(0.2 + f64::from(i) / 60.0);
        }
        assert!((app.hud_level - 1.0).abs() < 0.01, "{}", app.hud_level);
        let mut vel_max: f32 = 0.0;
        app.show_hud(
            HudKind::Volume {
                level: 0.2,
                muted: false,
            },
            3.0,
            2.5,
        );
        for i in 0..60 {
            app.tick(2.5 + f64::from(i) / 60.0);
            vel_max = vel_max.max(app.hud_vel.abs());
        }
        assert!(vel_max > 0.05, "a spring moves the bar: {vel_max}");
        assert!((app.hud_level - 0.2).abs() < 0.01);
    }

    #[test]
    fn a_closed_mode_change_cross_fades_instead_of_popping() {
        let mut app = app(0.0);
        app.show_hud(
            HudKind::Volume {
                level: 0.5,
                muted: false,
            },
            1.0,
            0.0,
        );
        assert!(app.outgoing.is_some(), "the old clock is kept to fade");
        app.tick(0.01);
        let alpha = app.outgoing.expect("still fading").2;
        assert!(alpha > 0.0 && alpha < 1.0, "mid-fade alpha {alpha}");
        assert!(app.needs_frames(), "the cross-fade asks for frames");
        for i in 0..4 {
            app.tick(0.01 + (i as f64 + 1.0) * 0.01);
        }
        assert!(app.outgoing.is_none(), "the fade ended");
    }

    fn session(status: Playback) -> MediaSession {
        MediaSession {
            player: "test".into(),
            status,
            title: "Title".into(),
            artist: "Artist".into(),
            album: "Album".into(),
            art_url: None,
            position_us: 0,
            length_us: 1_000_000,
            controls: Controls::default(),
            art: None,
        }
    }

    #[test]
    fn a_volume_popup_still_shows_while_a_player_is_open() {
        let mut app = app(0.0);
        // The pill only lingers for a player seen playing first; the pop-up
        // still outranks it while paused.
        app.set_media(Some(session(Playback::Playing)));
        app.set_media(Some(session(Playback::Paused)));
        assert_eq!(app.mode(), Mode::Activity(Activity::Media));
        app.show_hud(
            HudKind::Volume {
                level: 0.4,
                muted: false,
            },
            1.6,
            0.0,
        );
        assert_eq!(
            app.mode(),
            Mode::Hud(notch_ui::island::HudTag::Volume),
            "the pop-up outranks the player"
        );
        app.tick(1.7);
        assert_eq!(app.mode(), Mode::Activity(Activity::Media));
    }

    #[test]
    fn media_sets_the_collapsed_activity_and_stopped_clears_it() {
        let mut app = app(0.0);
        app.set_media(Some(session(Playback::Playing)));
        assert_eq!(app.mode(), Mode::Activity(Activity::Media));
        // Playing bars animate ambiently.
        for i in 0..12 {
            app.tick((i as f64 + 1.0) * 0.02);
        }
        assert!(app.needs_frames(), "the equalizer moves while playing");
        // Paused, the ease settles and the frames stop.
        app.set_media(Some(session(Playback::Paused)));
        for i in 0..60 {
            app.tick(0.24 + (i as f64 + 1.0) * 0.02);
        }
        assert!(!app.needs_frames(), "a paused pill rests");
        app.set_media(Some(session(Playback::Stopped)));
        assert_eq!(app.mode(), Mode::Idle);
    }

    #[test]
    fn a_player_never_seen_playing_leaves_the_island_idle() {
        let mut app = app(0.0);
        app.set_media(Some(session(Playback::Paused)));
        assert_eq!(app.mode(), Mode::Idle, "no pill without a played track");
    }

    #[test]
    fn a_paused_pill_lingers_thirty_seconds() {
        let mut app = app(0.0);
        app.set_media(Some(session(Playback::Playing)));
        app.set_media(Some(session(Playback::Paused)));
        assert_eq!(app.mode(), Mode::Activity(Activity::Media));
        app.tick(29.0);
        assert_eq!(app.mode(), Mode::Activity(Activity::Media));
        app.tick(31.0);
        assert_eq!(app.mode(), Mode::Idle, "the grace ran out");
    }

    #[test]
    fn a_leaving_player_keeps_its_pill_for_the_fade() {
        let mut app = app(0.0);
        app.set_media(Some(session(Playback::Playing)));
        app.tick(0.1);
        app.set_media(None);
        assert_eq!(app.mode(), Mode::Idle);
        assert!(app.outgoing.is_some(), "the pill fades out");
        assert!(
            app.outgoing_media.is_some(),
            "the fade still has a pill to paint, not an empty one"
        );
        for i in 0..12 {
            app.tick(0.2 + i as f64 * 0.02);
        }
        assert!(app.outgoing.is_none());
        assert!(app.outgoing_media.is_none(), "the snapshot is freed");
    }

    #[test]
    fn an_expiring_popup_keeps_its_kind_for_the_fade() {
        let mut app = app(0.0);
        app.show_hud(
            HudKind::Volume {
                level: 0.5,
                muted: false,
            },
            1.0,
            0.0,
        );
        app.tick(1.1);
        assert_eq!(app.mode(), Mode::Idle);
        assert!(matches!(
            app.outgoing_hud,
            Some((HudKind::Volume { .. }, _))
        ));
        assert!(app.needs_frames(), "the pop-up fades back to the clock");
    }

    #[test]
    fn the_classic_music_pill_takes_its_words_width() {
        let mut app = app(0.0);
        app.set_media(Some(session(Playback::Playing)));
        app.media_width = Some(288.0);
        assert_eq!(app.rest_geom().w, 288.0);
        assert_eq!(app.rest_geom().r, 15.0, "Classic keeps its corner");
    }

    #[test]
    fn capsule_themes_take_the_width_their_words_measured() {
        let mut app = App::with_settings(0.0, Settings::with_theme(Theme::Pill));
        app.set_media(Some(session(Playback::Playing)));
        assert_eq!(
            app.rest_geom().w,
            activities::MEDIA_MIN_W,
            "the first frame is the narrow one"
        );
        app.media_width = Some(280.0);
        assert_eq!(app.rest_geom().w, 280.0);
    }

    #[test]
    fn media_opened_before_the_card_closes_waits_its_turn() {
        let mut app = app(0.0);
        app.set_mode(Mode::Expanded);
        app.set_media(Some(session(Playback::Playing)));
        assert!(app.mode().is_open());
        let closed = app.collapsed_mode();
        app.set_mode(closed);
        assert_eq!(app.mode(), Mode::Activity(Activity::Media));
    }

    fn notification(id: u32) -> Notice {
        Notice {
            id,
            app: "App".into(),
            app_id: "app".into(),
            summary: "Hi".into(),
            body: "there".into(),
            urgency: 1,
            launch: None,
            count: 1,
        }
    }

    fn focus_border_pixel(c: &SkiaCanvas, w: u32, body: Rect) -> (u8, u8, u8) {
        let x = body.center().x.floor() as u32;
        let y = (body.bottom() - 1.5).floor() as u32;
        let p = c.pixmap().pixels()[(y * w + x) as usize];
        (p.red(), p.green(), p.blue())
    }

    #[test]
    fn a_running_focus_shows_a_live_pill_and_opens_the_page() {
        let mut app = app(0.0);
        app.settings.pomodoro.focus_min = 5;
        app.pomodoro.cfg = app.settings.pomodoro.clone();
        app.pomodoro.start(0.0);
        app.tick(0.01);
        assert_eq!(app.mode(), Mode::Activity(Activity::Focus));
        assert_eq!(app.rest_geom().w, 104.0);
        let surface = (400.0, 120.0);
        let body = body_rect(app.motion.geom(), surface.0);
        let mut c = SkiaCanvas::new(400, 120, 1.0).unwrap();
        app.draw(&mut c, surface, None);
        let (r, g, b) = focus_border_pixel(&c, 400, body);
        assert!(
            r > 180 && g > 100 && b < 90,
            "focus border is orange: {r},{g},{b}"
        );
        let ring = Point::new(body.x + 21.0, body.center().y);
        assert!(app.pointer_pressed(0.02, ring, surface));
        assert!(!app.pomodoro.is_running() && app.pomodoro.is_active());
        assert_eq!(app.mode(), Mode::Activity(Activity::Focus));
        let mut c = SkiaCanvas::new(400, 120, 1.0).unwrap();
        app.draw(&mut c, surface, None);
        let (r, g, b) = focus_border_pixel(&c, 400, body);
        assert!(
            r > 100 && g < 120 && b < 90,
            "paused border is dimmed: {r},{g},{b}"
        );
        assert!(app.pointer_pressed(0.03, body.center(), surface));
        assert_eq!(app.mode(), Mode::Expanded);
        assert_eq!(app.page, PageKind::Focus);
    }

    #[test]
    fn a_break_border_is_green_and_the_border_surrounds_the_media_pill() {
        let mut break_app = app(0.0);
        break_app.pomodoro.set_phase(Phase::ShortBreak);
        break_app.pomodoro.start(0.0);
        break_app.tick(0.01);
        assert_eq!(break_app.mode(), Mode::Activity(Activity::Focus));
        let surface = (400.0, 120.0);
        let body = body_rect(break_app.motion.geom(), surface.0);
        let mut c = SkiaCanvas::new(400, 120, 1.0).unwrap();
        break_app.draw(&mut c, surface, None);
        let (r, g, b) = focus_border_pixel(&c, 400, body);
        assert!(
            g > 150 && r < 110 && b < 120,
            "break border is green: {r},{g},{b}"
        );

        let mut media_app = app(0.0);
        media_app.set_media(Some(session(Playback::Playing)));
        media_app.pomodoro.start(0.0);
        media_app.tick(0.0);
        for i in 1..=30 {
            media_app.tick(f64::from(i) / 60.0);
        }
        assert_eq!(media_app.mode(), Mode::Activity(Activity::Media));
        let (sw, sh) = media_app.surface_need();
        let w = sw.ceil() as u32;
        let mut c = SkiaCanvas::new(w, sh.ceil() as u32, 1.0).unwrap();
        media_app.draw(&mut c, (sw, sh), None);
        let body = body_rect(media_app.motion.geom(), sw);
        let (r, g, b) = focus_border_pixel(&c, w, body);
        assert!(
            r > 180 && g > 100 && b < 90,
            "media pill keeps the focus border: {r},{g},{b}"
        );
    }

    #[test]
    fn focus_running_and_the_open_card_carry_the_border() {
        let mut app = app(0.0);
        app.pomodoro.start(0.0);
        app.tick(0.01);
        assert!(app.focus_running());
        app.pomodoro.pause(0.02);
        assert!(!app.focus_running());
        assert!(app.pomodoro.is_active());
        app.pomodoro.start(0.03);
        app.mode = Mode::Expanded;
        app.set_page(PageKind::Focus);
        app.motion.snap(app.open_geom());
        app.motion.set_visible(true);
        let (sw, sh) = app.surface_need();
        let w = sw.ceil() as u32;
        let mut c = SkiaCanvas::new(w, sh.ceil() as u32, 1.0).unwrap();
        app.draw(&mut c, (sw, sh), None);
        let body = body_rect(app.motion.geom(), sw);
        let (r, g, b) = focus_border_pixel(&c, w, body);
        assert!(
            r > 180 && g > 100 && b < 90,
            "open card border: {r},{g},{b}"
        );
    }

    #[test]
    fn a_finished_focus_phase_counts_a_session_and_notices_the_break() {
        let mut app = app(0.0);
        app.clock = Some(Local {
            year: 2026,
            month: 12,
            day: 14,
            hour: 10,
            minute: 0,
        });
        app.settings.pomodoro.focus_min = 1;
        app.pomodoro.cfg = app.settings.pomodoro.clone();
        app.pomodoro.start(0.0);
        app.tick(61.0);
        assert_eq!(app.focus_today(), 1);
        assert!(app.take_focus_dirty());
        assert!(app.take_focus_state_dirty());
        assert!(app.take_chime_request());
        let (notice, said, _) = app.notice.as_ref().expect("a notice is up");
        assert_eq!(notice.app_id, FOCUS_APP_ID);
        assert!(said.title.starts_with("Focus done"));
        // Breaks auto-start by default, so no Start chip is offered.
        assert!(app.notice_action.is_none());
        // A break finishing does not count another session.
        app.tick(61.0 + 5.0 * 60.0);
        assert_eq!(app.focus_today(), 1);
    }

    #[test]
    fn a_saved_focus_timer_keeps_counting_through_the_restart() {
        let mut first = app(0.0);
        first.settings.pomodoro.focus_min = 5;
        first.pomodoro.cfg = first.settings.pomodoro.clone();
        first.pomodoro.start(0.0);
        let snapshot = first.focus_snapshot(100.0);
        let mut restored = app(0.0);
        restored.settings.pomodoro.focus_min = 5;
        restored.restore_focus_state(snapshot, 50.0, 0.0);
        assert!(restored.pomodoro.is_running());
        assert!((restored.pomodoro.remaining(0.0) - 150.0).abs() < 1e-6);
        assert!(!restored.take_focus_state_dirty());
    }

    fn prayer_app() -> App {
        let mut app = app(0.0);
        let list = notch_core::prayer::PlaceList::parse(include_str!(
            "../../notch-core/tests/fixtures/prayer/places.json"
        ))
        .unwrap();
        app.settings.set_addon("sholat", true);
        app.settings.prayer.place = Some("semarang".into());
        app.settings.prayer.follow_location = false;
        app.set_prayer_places(list);
        app.mode = Mode::Expanded;
        app.set_page(PageKind::Prayer);
        app.motion.snap(app.open_geom());
        app.motion.set_visible(true);
        for _ in 0..120 {
            app.motion.step(1.0 / 60.0);
        }
        app.unix = 1_797_000_000;
        app
    }

    #[test]
    fn the_prayer_page_has_a_tab_and_switches_places_with_the_keyboard() {
        let mut app = prayer_app();
        assert!(app.prayer_on());
        assert_eq!(app.page, PageKind::Prayer);
        let view = app.prayer_view();
        assert!(view.site.is_some() && view.times.is_some() && view.next.is_some());
        let (w, h) = (660u32, 300u32);
        let mut c = SkiaCanvas::new(w, h, 1.0).unwrap();
        app.draw(&mut c, (w as f32, h as f32), None);
        let layout = app.header.as_ref().expect("header");
        let prayer = PageKind::ALL
            .iter()
            .position(|page| *page == PageKind::Prayer)
            .unwrap();
        assert!(layout.tabs[prayer].w > 0.0, "Prayer tab is shown");
        app.prayer_picking = true;
        app.prayer_query.set_text("bandung");
        app.refresh_prayer_results();
        assert!(!app.prayer_results.is_empty());
        assert!(app.key_pressed(&key(Keysym::Return, None), false));
        assert_eq!(app.settings.prayer.place.as_deref(), Some("kab-bandung"));
        assert!(!app.prayer_picking);
        app.settings.set_addon("sholat", false);
        assert!(!app.prayer_on());
    }

    #[test]
    fn the_prayer_countdown_takes_the_closed_pill_and_ok_puts_it_away() {
        let mut app = prayer_app();
        app.mode = Mode::Idle;
        app.follow_collapsed();
        let site = app.prayer_site().unwrap();
        let next = prayer_data::next_prayer(&site, app.unix).unwrap();
        app.unix = next.at - 8 * 60;
        app.follow_collapsed();
        assert_eq!(app.mode(), Mode::Activity(Activity::Prayer));
        assert_eq!(app.rest_geom().w, activities::prayer::W);
        app.motion.snap(app.rest_geom());
        let surface = (400.0, 80.0);
        let body = body_rect(app.motion.geom(), surface.0);
        let mut c = SkiaCanvas::new(400, 80, 1.0).unwrap();
        app.draw(&mut c, surface, None);
        let ok = activities::prayer::ok_rect(body).center();
        assert!(app.pointer_pressed(0.1, ok, surface));
        assert_eq!(app.prayer_countdown_ok, Some(next.at));
        assert_ne!(app.mode(), Mode::Activity(Activity::Prayer));
        assert!(!app.prayer_countdown_active());
    }

    #[test]
    fn prayer_countdown_outranks_music_and_opens_the_page_from_its_body() {
        let mut app = prayer_app();
        app.mode = Mode::Idle;
        app.set_media(Some(session(Playback::Playing)));
        let site = app.prayer_site().unwrap();
        let next = prayer_data::next_prayer(&site, app.unix).unwrap();
        app.unix = next.at - 4 * 60;
        app.follow_collapsed();
        assert_eq!(app.mode(), Mode::Activity(Activity::Prayer));
        app.motion.snap(app.rest_geom());
        let surface = (400.0, 80.0);
        let body = body_rect(app.motion.geom(), surface.0);
        let at = Point::new(body.x + 30.0, body.center().y);
        assert!(app.pointer_pressed(0.1, at, surface));
        assert_eq!(app.mode(), Mode::Expanded);
        assert_eq!(app.page, PageKind::Prayer);
    }

    #[test]
    fn a_prayer_time_rings_with_the_adzan_and_failure_falls_back_to_the_tone() {
        let mut app = prayer_app();
        app.mode = Mode::Idle;
        app.settings.prayer.sound = PrayerSound::Adzan;
        let site = app.prayer_site().unwrap();
        let day = site.local_day(app.unix);
        let times = prayer_data::day_times(&site, day).unwrap();
        let at = times.ashar;
        app.unix = at - 1;
        app.prayer_handled_until = Some(at - 1);
        app.unix = at;
        app.tick(1.0);
        assert_eq!(app.mode(), Mode::Notice);
        let (notice, said, until) = app.notice.as_ref().unwrap();
        assert_eq!(said.title, "It's time for Ashar");
        assert!(said.subtitle.starts_with(&site.hhmm(at)));
        assert!(said.subtitle.contains("Kota Semarang"));
        assert_eq!(notice.app_id, PRAYER_APP_ID);
        assert_eq!(*until, 201.0);
        assert_eq!(
            app.notice_action
                .as_ref()
                .map(|(k, l)| (k.as_str(), l.as_str())),
            Some(("stop", "Stop"))
        );
        assert!(matches!(
            app.take_adzan_request(),
            Some(adzan::Request::Play)
        ));
        assert!(app.prayer_adzan_playing);
        assert!(!app.take_chime_request());

        app.adzan_failed(1.0);
        assert!(!app.prayer_adzan_playing);
        assert!(app.take_chime_request());
        assert!(app.notice_action.is_none());
        assert_eq!(app.notice.as_ref().unwrap().2, 61.0);
    }

    #[test]
    fn subuh_and_a_late_prayer_stay_silent() {
        let mut app = prayer_app();
        app.mode = Mode::Idle;
        app.settings.prayer.sound = PrayerSound::Adzan;
        let site = app.prayer_site().unwrap();
        let day = site.local_day(app.unix) + 1;
        let times = prayer_data::day_times(&site, day).unwrap();
        let subuh = times.subuh;
        app.unix = subuh - 1;
        app.prayer_handled_until = Some(subuh - 1);
        app.unix = subuh;
        app.tick(1.0);
        assert_eq!(app.mode(), Mode::Notice);
        assert_eq!(app.notice.as_ref().unwrap().1.title, "It's time for Subuh");
        assert!(app.notice_action.is_none());
        assert!(app.take_adzan_request().is_none());
        assert!(app.take_chime_request());
        assert_eq!(app.notice.as_ref().unwrap().2, 61.0);

        let mut late = prayer_app();
        late.mode = Mode::Idle;
        late.settings.prayer.sound = PrayerSound::Adzan;
        late.unix = subuh + 10 * 60;
        late.prayer_handled_until = Some(subuh - 1);
        late.tick(1.0);
        assert_eq!(late.mode(), Mode::Notice);
        assert!(late.notice_action.is_none());
        assert!(late.take_adzan_request().is_none());
        assert!(!late.take_chime_request());
        assert_eq!(late.notice.as_ref().unwrap().2, 61.0);

        let mut skipped = prayer_app();
        skipped.mode = Mode::Idle;
        skipped.unix = subuh + 31 * 60;
        skipped.prayer_handled_until = Some(subuh - 1);
        skipped.tick(1.0);
        assert!(skipped.notice.is_none());
        assert!(skipped.take_adzan_request().is_none());
        assert!(!skipped.take_chime_request());
    }

    #[test]
    fn a_hidden_island_keeps_the_prayer_quiet_and_the_first_tick_only_arms() {
        let mut app = prayer_app();
        app.mode = Mode::Idle;
        app.settings.prayer.sound = PrayerSound::Adzan;
        let site = app.prayer_site().unwrap();
        let day = site.local_day(app.unix);
        let times = prayer_data::day_times(&site, day).unwrap();
        let at = times.ashar;
        app.unix = at;
        app.prayer_handled_until = None;
        app.tick(1.0);
        assert!(app.notice.is_none());
        assert_eq!(app.prayer_handled_until, Some(at));

        app.unix = at - 1;
        app.prayer_handled_until = Some(at - 1);
        app.unix = at;
        app.set_visible_any(false);
        app.tick(2.0);
        assert_eq!(app.mode(), Mode::Notice);
        assert!(app.notice_action.is_none());
        assert!(app.take_adzan_request().is_none());
        assert!(!app.take_chime_request());
    }

    #[test]
    fn the_adzan_ending_shortens_the_notice_and_music_pauses_once() {
        let mut app = prayer_app();
        app.mode = Mode::Idle;
        app.settings.prayer.sound = PrayerSound::Adzan;
        let site = app.prayer_site().unwrap();
        let day = site.local_day(app.unix);
        let times = prayer_data::day_times(&site, day).unwrap();
        let at = times.ashar;
        app.unix = at - 1;
        app.prayer_handled_until = Some(at - 1);
        app.unix = at;
        app.tick(1.0);
        let _ = app.take_adzan_request();
        app.adzan_ended(50.0);
        assert!(!app.prayer_adzan_playing);
        assert_eq!(app.notice.as_ref().unwrap().2, 54.0);

        app.set_media(Some(session(Playback::Playing)));
        assert_eq!(app.adzan_pause_player(), Some("test".into()));
        app.settings.prayer.pause_music = false;
        assert_eq!(app.adzan_pause_player(), None);
        app.settings.prayer.pause_music = true;
        app.set_media(None);
        assert_eq!(app.adzan_pause_player(), None);
    }

    #[test]
    fn the_prayer_notice_stops_the_adzan_or_opens_the_prayer_page() {
        let mut app = prayer_app();
        app.mode = Mode::Idle;
        app.settings.prayer.sound = PrayerSound::Adzan;
        let site = app.prayer_site().unwrap();
        let day = site.local_day(app.unix);
        let times = prayer_data::day_times(&site, day).unwrap();
        let at = times.ashar;
        app.unix = at - 1;
        app.prayer_handled_until = Some(at - 1);
        app.unix = at;
        app.tick(1.0);
        let _ = app.take_adzan_request();
        app.motion.snap(app.rest_geom());
        let surface = (660.0, 324.0);
        let body = app.notice_rect(surface.0).unwrap();
        let chip = activities::notice::action_chip(body).center();
        assert!(app.pointer_pressed(1.1, chip, surface));
        assert!(matches!(
            app.take_adzan_request(),
            Some(adzan::Request::Stop)
        ));
        assert!(!app.prayer_adzan_playing);
        assert!(app.notice_fade.is_some());

        let mut open = prayer_app();
        open.mode = Mode::Idle;
        open.unix = at - 1;
        open.prayer_handled_until = Some(at - 1);
        open.unix = at;
        open.tick(1.0);
        assert_eq!(open.mode(), Mode::Notice);
        open.motion.snap(open.rest_geom());
        let body = open.notice_rect(surface.0).unwrap();
        let at_body = Point::new(body.x + 80.0, body.center().y);
        assert!(open.pointer_pressed(1.1, at_body, surface));
        assert_eq!(open.mode(), Mode::Expanded);
        assert_eq!(open.page, PageKind::Prayer);
    }

    #[test]
    fn prayer_controls_clear_the_countdown_cache_and_mark_settings_dirty() {
        let mut app = prayer_app();
        let site = app.prayer_site().unwrap();
        let next = prayer_data::next_prayer(&site, app.unix).unwrap();
        app.unix = next.at - 8 * 60;
        app.follow_collapsed();
        assert!(app.prayer_countdown_active());
        assert!(app.prayer_countdown_cache.is_some());
        let _ = app.take_settings_dirty();

        app.apply_control(settings_page::Control::PrayerSound(PrayerSound::Silent));
        assert_eq!(app.settings.prayer.sound, PrayerSound::Silent);
        assert!(app.prayer_countdown_cache.is_none());
        assert!(app.take_settings_dirty());

        app.apply_control(settings_page::Control::PrayerPause(false));
        assert!(!app.settings.prayer.pause_music);
        app.apply_control(settings_page::Control::PrayerFollow(
            notch_core::prayer::PrayerFollow::Muhammadiyah,
        ));
        assert_eq!(
            app.settings.prayer.follow,
            notch_core::prayer::PrayerFollow::Muhammadiyah
        );
        app.apply_control(settings_page::Control::PrayerCountdown(-1));
        assert_eq!(app.settings.prayer.remind_before_min, 5);
        app.apply_control(settings_page::Control::PrayerCountdown(1));
        assert_eq!(app.settings.prayer.remind_before_min, 10);
    }

    #[test]
    fn read_quran_from_settings_opens_the_quran() {
        let mut app = app(0.0);
        app.apply_control(settings_page::Control::ReadQuran);
        assert_eq!(app.take_open_url().as_deref(), Some("https://quran.com"));
        assert!(!app.take_settings_dirty());
    }

    #[test]
    fn enabling_the_prayer_addon_requests_files_and_disabling_clears_it() {
        let mut app = app(0.0);
        app.mode = Mode::Expanded;
        app.set_page(PageKind::Prayer);
        let _ = app.take_settings_dirty();
        app.apply_control(settings_page::Control::AddonSholat(true));
        assert!(app.settings.addon_on("sholat"));
        assert_eq!(app.take_addon_request(), Some(AddonRequest::Install));
        assert!(app.prayer_addon_installing());
        assert!(!app.prayer_on());
        assert!(app.take_settings_dirty());

        let list = notch_core::prayer::PlaceList::parse(include_str!(
            "../../notch-core/tests/fixtures/prayer/places.json"
        ))
        .unwrap();
        app.set_prayer_places(list);
        assert!(app.prayer_on());
        assert!(!app.prayer_addon_installing());
        assert!(app.prayer_addon_error().is_none());

        app.prayer_adzan_playing = true;
        app.apply_control(settings_page::Control::AddonSholat(false));
        assert!(!app.settings.addon_on("sholat"));
        assert_eq!(app.take_addon_request(), Some(AddonRequest::Disable));
        assert!(matches!(
            app.take_adzan_request(),
            Some(adzan::Request::Stop)
        ));
        assert!(!app.prayer_on());
        assert_eq!(app.page, PageKind::System);

        app.apply_control(settings_page::Control::AddonSholat(true));
        assert_eq!(app.take_addon_request(), Some(AddonRequest::Install));
        app.prayer_addon_failed("network".into());
        assert!(!app.prayer_addon_installing());
        assert_eq!(app.prayer_addon_error(), Some("network"));
        let _ = app.take_addon_request();
        app.apply_control(settings_page::Control::AddonSholat(false));
        let _ = app.take_addon_request();
        app.apply_control(settings_page::Control::AddonSholat(true));
        assert!(app.prayer_addon_installing());
        assert!(app.prayer_addon_error().is_none());
    }

    #[test]
    fn prayer_tick_and_countdown_work_on_whole_minutes() {
        let mut app = prayer_app();
        app.mode = Mode::Idle;
        app.settings.prayer.sound = PrayerSound::Tone;
        let site = app.prayer_site().unwrap();
        let day = site.local_day(app.unix);
        let times = prayer_data::day_times(&site, day).unwrap();
        let at = times.ashar;
        app.unix = at;
        app.prayer_handled_until = Some(at);
        app.tick(1.0);
        assert!(app.notice.is_none());
        app.unix = at + 59;
        app.tick(2.0);
        assert!(app.notice.is_none());
        app.unix = at + 60;
        app.tick(3.0);
        assert!(app.notice.is_none());

        let next = prayer_data::next_prayer(&site, app.unix).unwrap();
        app.unix = next.at - 8 * 60;
        app.follow_collapsed();
        assert!(app.prayer_countdown_active());
        let bucket = app.unix.div_euclid(60);
        let shown = app.prayer_countdown();
        app.unix += 30;
        assert_eq!(app.prayer_countdown(), shown);
        assert_eq!(app.prayer_countdown_cache.as_ref().unwrap().0, bucket);
    }

    #[test]
    fn world_picker_search_is_debounced_merged_and_saved() {
        let mut app = prayer_app();
        app.open_prayer_picker();
        app.prayer_query.set_text("edin");
        app.refresh_prayer_results();
        assert!(app.prayer_search_waiting);
        assert!(app.prayer_results.is_empty());
        app.tick(10.0);
        assert!(app.prayer_search_due.is_some());
        assert!(app.take_geocode_request().is_none());
        app.tick(10.34);
        assert!(app.take_geocode_request().is_none());
        app.tick(10.36);
        let query = app.take_geocode_request().unwrap();
        assert_eq!(query.text, "edin");
        assert_eq!(query.id, app.prayer_search_serial);

        let snapshot = "v1\tEdinburgh\tScotland, United Kingdom\t55.95206\t-3.19648\tEurope/London\tmoonsighting\t0\t0\t-";
        let place = prayer_data::geocode::saved_place(snapshot).unwrap();
        assert!(app.set_geocode_result(geocode::Event {
            id: query.id,
            text: "edin".into(),
            result: Ok(vec![place]),
        }));
        assert_eq!(app.prayer_results.len(), 1);
        assert_eq!(app.prayer_results[0].label, "Edinburgh");
        assert!(!app.prayer_world_loading);
        let view = app.prayer_view();
        assert!(!view.world_searching && !view.world_failed);
        assert_eq!(view.results[0].prov, "Scotland, United Kingdom");

        assert!(app.key_pressed(&key(Keysym::Return, None), false));
        assert_eq!(
            app.settings.prayer.place.as_deref(),
            Some("w:55.95206,-3.19648")
        );
        assert_eq!(app.settings.prayer.world_place.as_deref(), Some(snapshot));
        assert_eq!(
            app.prayer_place.as_ref().map(|p| p.label.as_str()),
            Some("Edinburgh")
        );
        assert!(!app.prayer_picking);
        assert!(app.prayer_site().is_some());
        assert!(app.take_settings_dirty());

        let list = PlaceList::parse(include_str!(
            "../../notch-core/tests/fixtures/prayer/places.json"
        ))
        .unwrap();
        let mut restart = App::with_settings(0.0, Settings::default());
        restart.settings.set_addon("sholat", true);
        restart.settings.prayer.place = Some("w:55.95206,-3.19648".into());
        restart.settings.prayer.world_place = Some(snapshot.into());
        restart.set_prayer_places(list);
        assert_eq!(
            restart.prayer_place.as_ref().map(|p| p.label.as_str()),
            Some("Edinburgh")
        );
        assert!(restart.prayer_site().is_some());
    }

    #[test]
    fn world_search_ignores_short_queries_and_stale_answers() {
        let mut app = prayer_app();
        app.open_prayer_picker();
        app.prayer_query.set_text("e");
        app.refresh_prayer_results();
        assert!(!app.prayer_search_waiting);
        app.tick(10.0);
        assert!(app.take_geocode_request().is_none());

        app.prayer_query.set_text("lond");
        app.refresh_prayer_results();
        app.tick(10.1);
        app.tick(10.5);
        let first = app.take_geocode_request().unwrap();
        assert_eq!(first.text, "lond");

        app.prayer_query.set_text("londo");
        app.refresh_prayer_results();
        app.tick(10.6);
        assert!(!app.set_geocode_result(geocode::Event {
            id: first.id,
            text: "lond".into(),
            result: Ok(Vec::new()),
        }));
        app.tick(10.96);
        let second = app.take_geocode_request().unwrap();
        assert_eq!(second.text, "londo");
        assert!(app.set_geocode_result(geocode::Event {
            id: second.id,
            text: "londo".into(),
            result: Err("offline".into()),
        }));
        assert!(app.prayer_world_failed);
        let view = app.prayer_view();
        assert!(view.world_failed);
        assert!(!view.world_searching);
        assert!(view.results.is_empty());
    }

    #[test]
    fn markets_watch_tracks_the_page_and_addon_and_events_update_the_view() {
        let mut app = app(0.0);
        assert!(!app.markets_on());
        assert!(app.take_markets_watch().is_none());
        app.apply_control(settings_page::Control::AddonMarkets(true));
        assert!(app.markets_on());
        app.mode = Mode::Expanded;
        app.set_page(PageKind::Markets);
        app.tick(1.0);
        let watch = app.take_markets_watch().unwrap();
        assert!(watch.open);
        assert_eq!(watch.category, markets_data::Category::Stocks);
        assert_eq!(watch.codes, vec!["BBCA", "BBRI", "BMRI", "TLKM", "ASII"]);
        assert!(watch.chart.is_some());
        let q = markets_data::Quote {
            code: "IHSG".into(),
            name: "IDX Composite".into(),
            kind: markets_data::AssetKind::Index,
            currency: "IDR".into(),
            price: 5167.367,
            prev: 5076.0,
            open: Some(5094.385),
            high: Some(5175.888),
            low: Some(5094.385),
            volume: None,
            value: None,
            w52: Some((4824.364, 9174.474)),
            mcap: None,
            spark: vec![(1, 5090.0), (2, 5167.0)],
            delayed: true,
            source: "Delayed Quote".into(),
        };
        let board = markets_data::Board {
            rows: vec![q],
            at: 1,
            delayed: true,
            source: "Delayed Quote".into(),
            phase: markets_data::Phase::Open,
            stale: false,
        };
        assert!(app.markets_event(markets_service::Event::Board {
            category: markets_data::Category::Stocks,
            board: board.clone(),
        }));
        assert_eq!(
            app.markets_view()
                .board
                .and_then(|b| b.quote("IHSG"))
                .map(|q| q.price),
            Some(5167.367)
        );
        app.set_markets_category(markets_data::Category::Currency);
        app.tick(2.0);
        let watch = app.take_markets_watch().unwrap();
        assert_eq!(watch.category, markets_data::Category::Currency);
        assert_eq!(watch.codes[0], "USD/IDR");
        app.mode = Mode::Idle;
        app.tick(3.0);
        let watch = app.take_markets_watch().unwrap();
        assert!(!watch.open);
        app.mode = Mode::Expanded;
        app.set_page(PageKind::Markets);
        app.tick(4.0);
        let _ = app.take_markets_watch();
        app.apply_control(settings_page::Control::AddonMarkets(false));
        assert!(!app.markets_on());
        assert_eq!(app.page, PageKind::System);
        assert!(app.markets_boards[0].is_none());
    }

    #[test]
    fn markets_search_add_cycle_range_delete_and_persist() {
        let mut app = app(0.0);
        app.apply_control(settings_page::Control::AddonMarkets(true));
        app.mode = Mode::Expanded;
        app.set_page(PageKind::Markets);
        app.tick(1.0);
        let _ = app.take_markets_watch();
        app.open_markets_search();
        app.markets_query.set_text("adro");
        app.markets_query_changed();
        assert!(app.markets_search_waiting);
        app.tick(1.1);
        app.tick(1.5);
        let watch = app.take_markets_watch().unwrap();
        let search = watch.search.unwrap();
        assert_eq!(search.query, "adro");
        assert!(app.markets_event(markets_service::Event::Search {
            serial: search.serial,
            category: markets_data::Category::Stocks,
            result: Ok(vec![markets_data::SearchHit {
                code: "ADRO".into(),
                name: "Alamtri".into(),
            }]),
        }));
        assert_eq!(app.markets_results.len(), 1);
        assert!(app.key_pressed(&key(Keysym::Return, None), false));
        assert!(app
            .markets_store
            .list(markets_data::Category::Stocks)
            .has("ADRO"));
        assert!(!app.markets_adding);
        assert!(app.take_markets_dirty());
        let before = app.markets_store.list(markets_data::Category::Stocks).show;
        app.cycle_markets_show();
        assert_eq!(
            app.markets_store.list(markets_data::Category::Stocks).show,
            before.next()
        );
        app.set_markets_range(markets_data::Range::Year);
        assert_eq!(
            app.markets_store.list(markets_data::Category::Stocks).range,
            markets_data::Range::Year
        );
        let watch = app.take_markets_watch().unwrap();
        assert_eq!(watch.chart.unwrap().range, markets_data::Range::Year);
        app.toggle_markets_edit();
        assert!(app.markets_editing);
        app.delete_markets_code("ADRO");
        assert!(!app
            .markets_store
            .list(markets_data::Category::Stocks)
            .has("ADRO"));
        assert!(app.take_markets_dirty());
        let _ = app.take_markets_watch();
        // A short query does not ask the network.
        app.open_markets_search();
        app.markets_query.set_text("a");
        app.markets_query_changed();
        assert!(!app.markets_search_waiting);
        app.tick(2.0);
        assert!(app.take_markets_watch().is_none());
    }

    #[test]
    fn markets_chart_scrub_follows_hover_and_drag_and_row_hover_tracks_the_pointer() {
        let mut app = app(0.0);
        app.apply_control(settings_page::Control::AddonMarkets(true));
        app.mode = Mode::Expanded;
        app.set_page(PageKind::Markets);
        app.tick(1.0);
        let _ = app.take_markets_watch();
        let q = markets_data::Quote {
            code: "IHSG".into(),
            name: "IDX Composite".into(),
            kind: markets_data::AssetKind::Index,
            currency: "IDR".into(),
            price: 5167.367,
            prev: 5076.0,
            open: Some(5094.385),
            high: Some(5175.888),
            low: Some(5094.385),
            volume: None,
            value: None,
            w52: Some((4824.364, 9174.474)),
            mcap: None,
            spark: vec![(10, 5090.0), (20, 5167.0), (30, 5200.0)],
            delayed: true,
            source: "Delayed Quote".into(),
        };
        let board = markets_data::Board {
            rows: vec![q],
            at: 1,
            delayed: true,
            source: "Delayed Quote".into(),
            phase: markets_data::Phase::Open,
            stale: false,
        };
        assert!(app.markets_event(markets_service::Event::Board {
            category: markets_data::Category::Stocks,
            board,
        }));
        let surface = (660.0, 620.0);
        let body = body_rect(app.open_geom(), surface.0);
        let (chart, rows, list) = {
            let v = app.markets_view();
            let l = markets_page::layout(body, &v);
            (l.chart, l.rows, l.list)
        };
        let near_left = Point::new(chart.x + chart.w * 0.12, chart.center().y);
        assert!(app.pointer_hover(near_left, surface));
        assert_eq!(app.markets_scrub.map(|s| s.0), Some(10));
        let near_right = Point::new(chart.x + chart.w * 0.92, chart.center().y);
        assert!(app.pointer_hover(near_right, surface));
        assert_eq!(app.markets_scrub.map(|s| s.0), Some(30));
        let start = Point::new(chart.x + chart.w * 0.12, chart.center().y);
        assert!(app.pointer_pressed(1.0, start, surface));
        assert!(app.markets_scrub_held);
        assert!(app.pointer_hover(near_right, surface));
        assert_eq!(app.markets_scrub.map(|s| s.0), Some(30));
        assert!(app.pointer_released(1.1));
        assert!(!app.markets_scrub_held);
        let above = Point::new(chart.x + 4.0, chart.y - 12.0);
        assert!(app.pointer_hover(above, surface));
        assert!(app.markets_scrub.is_none());
        let row = rows[1].1.center();
        assert!(app.pointer_hover(row, surface));
        assert_eq!(app.markets_hover.as_deref(), Some("BBCA"));
        assert!(list.contains(row));
        assert!(app.pointer_hover(above, surface));
        assert!(app.markets_hover.is_none());
    }

    #[test]
    fn the_prayer_page_empty_state_opens_the_picker() {
        let mut app = app(0.0);
        app.mode = Mode::Expanded;
        app.set_page(PageKind::Prayer);
        let view = app.prayer_view();
        assert!(view.site.is_none());
        let body = Rect::new(20.0, 0.0, 620.0, 214.0);
        let area = notch_ui::pages::content_rect(body);
        let button = Point::new(area.center().x, area.center().y + 58.0);
        assert_eq!(
            notch_ui::pages::prayer::hit(body, &view, button),
            Some(notch_ui::pages::prayer::Hit::PickPlace)
        );
        assert!(app.pointer_pressed(0.1, button, (660.0, 300.0)));
        assert!(app.prayer_picking);
    }

    #[test]
    fn typing_a_task_and_enter_adds_it_and_marks_it_dirty() {
        let mut app = app(0.0);
        app.set_mode(Mode::Expanded);
        app.set_page(PageKind::Tasks);
        app.tasks_focus = true;
        assert!(app.key_pressed(&key(Keysym::a, Some("a")), false));
        assert_eq!(app.tasks_field.text(), "a");
        app.tasks_field.set_text("buy milk");
        assert!(app.key_pressed(&key(Keysym::Return, None), false));
        assert_eq!(app.tasks.tasks.len(), 1);
        assert_eq!(app.tasks.tasks[0].text, "buy milk");
        assert!(app.tasks_field.is_empty());
        assert!(app.tasks_focus);
        assert!(app.take_tasks_dirty());
        assert!(app.key_pressed(&key(Keysym::Escape, None), false));
        assert!(!app.tasks_focus);
    }

    #[test]
    fn rows_move_to_their_new_place_in_half_a_second() {
        let mut app = app(0.0);
        app.set_mode(Mode::Expanded);
        app.set_page(PageKind::Tasks);
        app.tasks_field.set_text("a");
        app.tasks_add();
        app.tasks_field.set_text("b");
        app.tasks_add();
        let ids: Vec<u64> = app.tasks.tasks.iter().map(|t| t.id).collect();
        let mut t = 1.0;
        for _ in 0..40 {
            app.tasks_anim.last_draw = t;
            app.tick(t);
            t += 1.0 / 60.0;
        }
        assert_eq!(app.tasks_anim.rows.get(&ids[0]), Some(&0.0));
        assert_eq!(app.tasks_anim.rows.get(&ids[1]), Some(&tasks_page::ROW_H));
        assert!(app.tasks.toggle(ids[0], unix_now()));
        app.tasks_anim.last_draw = t;
        app.tick(t);
        assert_eq!(app.tasks_anim.rows.get(&ids[0]), Some(&0.0));
        for _ in 0..17 {
            t += 1.0 / 60.0;
            app.tasks_anim.last_draw = t;
            app.tick(t);
        }
        let mid = *app.tasks_anim.rows.get(&ids[0]).unwrap();
        assert!(mid > 0.0 && mid < tasks_page::ROW_H + 1.5, "{mid}");
        assert!(app.tasks_anim.moving);
        for _ in 0..16 {
            t += 1.0 / 60.0;
            app.tasks_anim.last_draw = t;
            app.tick(t);
        }
        assert_eq!(app.tasks_anim.rows.get(&ids[0]), Some(&tasks_page::ROW_H));
        assert_eq!(app.tasks_anim.rows.get(&ids[1]), Some(&0.0));
        assert!(!app.tasks_anim.moving);
    }

    #[test]
    fn ctrl_backspace_deletes_a_word_in_both_fields() {
        let mut app = app(0.0);
        app.set_mode(Mode::Expanded);
        app.set_page(PageKind::Tasks);
        app.tasks_focus = true;
        app.tasks_field.set_text("buy milk please");
        assert!(app.key_pressed(&key(Keysym::BackSpace, None), true));
        assert_eq!(app.tasks_field.text(), "buy milk ");
        assert!(app.key_pressed(&key(Keysym::BackSpace, None), false));
        assert_eq!(app.tasks_field.text(), "buy milk");
        app.set_page(PageKind::Downloads);
        app.downloads.focus = true;
        app.downloads
            .field
            .set_text("open https://example.org/video");
        assert!(app.key_pressed(&key(Keysym::BackSpace, None), true));
        assert_eq!(app.downloads.field.text(), "open ");
    }

    #[test]
    fn the_tasks_input_blinks_only_while_focused() {
        let mut app = app(0.0);
        app.set_mode(Mode::Expanded);
        app.set_page(PageKind::Tasks);
        app.last = 1.0;
        assert_ne!(app.next_wake(), Some(1.5));
        app.tasks_focus = true;
        assert_eq!(app.next_wake(), Some(1.5));
        app.tasks_field.set_text("a");
        assert_eq!(app.next_wake(), Some(1.5));
        app.tasks_focus = false;
        assert_ne!(app.next_wake(), Some(1.5));
    }

    #[test]
    fn the_footer_progress_fills_over_half_a_second() {
        let mut app = app(0.0);
        app.set_mode(Mode::Expanded);
        app.set_page(PageKind::Tasks);
        for name in ["a", "b", "c"] {
            app.tasks_field.set_text(name);
            app.tasks_add();
        }
        let ids: Vec<u64> = app.tasks.tasks.iter().map(|t| t.id).collect();
        let mut t = 1.0;
        for _ in 0..40 {
            app.tasks_anim.last_draw = t;
            app.tick(t);
            t += 1.0 / 60.0;
        }
        assert_eq!(app.tasks_anim.progress, 0.0);
        assert!(app.tasks.toggle(ids[0], unix_now()));
        app.tasks_anim.last_draw = t;
        app.tick(t);
        t += 1.0 / 60.0;
        app.tasks_anim.last_draw = t;
        app.tick(t);
        let early = app.tasks_anim.progress;
        assert!(early > 0.0 && early < 1.0 / 3.0, "{early}");
        t += 0.5;
        app.tasks_anim.last_draw = t;
        app.tick(t);
        assert!(
            (app.tasks_anim.progress - 1.0 / 3.0).abs() < 1e-4,
            "{}",
            app.tasks_anim.progress
        );
    }

    #[test]
    fn adding_when_full_drops_old_done_tasks_first() {
        let mut app = app(0.0);
        app.clock = Some(Local {
            year: 2026,
            month: 12,
            day: 14,
            hour: 10,
            minute: 0,
        });
        for i in 0..notch_core::todo::MAX_TASKS {
            app.tasks.tasks.push(Task {
                id: i as u64 + 1,
                text: format!("old {i}"),
                done: true,
                created_unix: 0,
                done_unix: Some(0),
            });
        }
        app.tasks.next_id = notch_core::todo::MAX_TASKS as u64 + 1;
        app.tasks_field.set_text("fresh");
        app.tasks_add();
        assert!(app.tasks.tasks.iter().any(|t| t.text == "fresh"));
        assert_eq!(app.tasks.tasks.len(), 1);
    }

    #[test]
    fn tasks_add_toggle_delete_and_undo() {
        let mut app = app(0.0);
        app.clock = Some(Local {
            year: 2026,
            month: 12,
            day: 14,
            hour: 10,
            minute: 0,
        });
        app.tasks_field.set_text("  buy   milk ");
        app.tasks_add();
        assert_eq!(app.tasks.tasks.len(), 1);
        assert_eq!(app.tasks.tasks[0].text, "buy milk");
        assert!(app.tasks_field.is_empty());
        assert!(app.take_tasks_dirty());
        let id = app.tasks.tasks[0].id;
        app.tasks.toggle(id, unix_now());
        assert!(app.tasks.tasks[0].done);
        app.tasks_delete(id, 1.0);
        assert!(app.tasks.tasks.is_empty());
        assert!(app.tasks_undo.is_some());
        app.tasks_restore();
        assert_eq!(app.tasks.tasks.len(), 1);
        assert!(app.tasks.tasks[0].done);
        // A blank entry clears the field and adds nothing.
        app.tasks_field.set_text("   ");
        app.tasks_add();
        assert_eq!(app.tasks.tasks.len(), 1);
        assert!(app.tasks_field.is_empty());
    }

    #[test]
    fn clearing_done_tasks_is_one_undoable_batch() {
        let mut app = app(0.0);
        for text in ["a", "b", "c"] {
            app.tasks_field.set_text(text);
            app.tasks_add();
        }
        let ids: Vec<u64> = app.tasks.tasks.iter().map(|t| t.id).collect();
        app.tasks.toggle(ids[0], 1);
        app.tasks.toggle(ids[2], 2);
        app.tasks_clear_done(10.0);
        assert_eq!(app.tasks.tasks.len(), 1);
        app.tasks_restore();
        assert_eq!(app.tasks.tasks.len(), 3);
        assert_eq!(app.tasks.open_count(), 1);
    }

    #[test]
    fn notices_from_one_app_count_as_a_stack() {
        let mut app = app(0.0);
        let mut first = notification(1);
        first.app_id = "whatsapp".into();
        assert!(app.set_notice(first, -1, 10.0));
        let mut second = notification(2);
        second.app_id = "whatsapp".into();
        assert!(app.set_notice(second, -1, 12.0));
        assert_eq!(app.notice.as_ref().map(|n| n.0.count), Some(2));
        // Another app starts its own stack.
        let mut other = notification(3);
        other.app_id = "telegram".into();
        assert!(app.set_notice(other, -1, 13.0));
        assert_eq!(app.notice.as_ref().map(|n| n.0.count), Some(1));
        // Past the window the stack starts over.
        let mut later = notification(4);
        later.app_id = "whatsapp".into();
        assert!(app.set_notice(later, -1, 60.0));
        assert_eq!(app.notice.as_ref().map(|n| n.0.count), Some(1));
    }

    #[test]
    fn only_apple_music_runs_its_lyrics_ahead() {
        assert_eq!(lyrics_lead_s("AppleMusic"), APPLE_LYRICS_LEAD_S);
        assert_eq!(lyrics_lead_s("spotify"), 0.0);
        assert_eq!(lyrics_lead_s("chromium.instance53906"), 0.0);
    }

    #[test]
    fn no_visible_view_stops_the_markets_watch() {
        let mut app = app(0.0);
        app.apply_control(settings_page::Control::AddonMarkets(true));
        app.mode = Mode::Expanded;
        app.set_page(PageKind::Markets);
        app.tick(1.0);
        assert!(app.take_markets_watch().unwrap().open);
        app.set_visible_any(false);
        app.tick(2.0);
        assert!(!app.take_markets_watch().unwrap().open);
        app.set_visible_any(true);
        app.tick(3.0);
        assert!(app.take_markets_watch().unwrap().open);
    }

    #[test]
    fn an_expired_notice_answers_the_sender() {
        let mut app = app(0.0);
        app.set_notice(notification(4), 3000, 0.0);
        assert_eq!(
            app.mode(),
            Mode::Notice,
            "no song: the notice takes the island"
        );
        assert!(app.notice.is_some());
        app.tick(1.0);
        assert!(app.take_notice_close().is_none(), "still showing");
        app.tick(3.1);
        assert_eq!(app.take_notice_close(), Some((4, 1)), "answered at expiry");
        assert!(app.notice.is_some(), "the words fade before they leave");
        app.tick(3.3);
        assert!(app.notice.is_none());
        assert_eq!(app.mode(), Mode::Idle);
    }

    #[test]
    fn a_new_notice_puts_the_old_one_away() {
        let mut app = app(0.0);
        app.set_notice(notification(1), 3000, 0.0);
        app.set_notice(notification(2), 3000, 0.1);
        assert_eq!(app.take_notice_close(), Some((1, 2)));
    }

    #[test]
    fn a_senders_close_is_answered() {
        let mut app = app(0.0);
        app.set_notice(notification(7), 8000, 0.0);
        assert!(app.close_notice(7));
        assert_eq!(app.take_notice_close(), Some((7, 3)));
        app.tick(0.2);
        assert_eq!(app.mode(), Mode::Idle);
        assert!(!app.close_notice(9), "an unknown id changes nothing");
    }

    #[test]
    fn a_notices_timeout_is_kept_sensible() {
        let mut app = app(0.0);
        app.set_notice(notification(1), 0, 0.0);
        assert_eq!(app.notice.as_ref().unwrap().2, 30.0);
        app.set_notice(notification(2), -1, 0.0);
        assert_eq!(app.notice.as_ref().unwrap().2, 8.0);
        app.set_notice(notification(3), 1500, 0.0);
        assert_eq!(app.notice.as_ref().unwrap().2, 3.0);
    }

    #[test]
    fn a_notice_with_no_words_is_answered_not_shown() {
        let mut app = app(0.0);
        let mut empty = notification(6);
        empty.summary.clear();
        empty.body.clear();
        assert!(!app.set_notice(empty, 3000, 0.0));
        assert_eq!(app.take_notice_close(), Some((6, 2)));
    }

    #[test]
    fn a_sender_action_press_queues_it_and_closes() {
        let mut app = app(0.0);
        app.set_notice_extras(None, Some(("reply".into(), "Reply".into())), None);
        app.set_notice(notification(3), 8000, 0.0);
        let body = app.notice_rect(660.0).unwrap();
        let chip = activities::notice::action_chip(body).center();
        assert!(app.pointer_pressed(0.0, chip, (660.0, 324.0)));
        assert_eq!(app.take_notice_action(), Some((3, "reply".to_string())));
        assert_eq!(app.take_notice_close(), Some((3, 2)));
    }

    #[test]
    fn open_queues_the_app_the_notice_came_from() {
        let mut app = app(0.0);
        app.launcher = true;
        let mut notice = notification(2);
        notice.launch = Some("telegramdesktop".into());
        app.set_notice(notice, 8000, 0.0);
        let body = app.notice_rect(660.0).unwrap();
        assert!(app.pointer_pressed(0.0, body.center(), (660.0, 324.0)));
        assert_eq!(app.take_open_request().as_deref(), Some("telegramdesktop"));
        assert_eq!(app.take_notice_close(), Some((2, 2)));
        app.tick(0.2);
        assert_eq!(app.mode(), Mode::Idle, "the notice leaves after its fade");
    }

    #[test]
    fn a_hud_outranks_an_activity() {
        let mut app = app(0.0);
        app.activity = Some(Activity::Media);
        app.tick(0.0);
        assert_eq!(app.mode(), Mode::Activity(Activity::Media));
        app.hud = Some((
            HudKind::Volume {
                level: 0.5,
                muted: false,
            },
            1.2,
        ));
        app.tick(0.1);
        assert_eq!(app.mode(), Mode::Hud(notch_ui::island::HudTag::Volume));
    }

    #[test]
    fn a_notice_expands_the_song_pill_downward() {
        let mut app = app(0.0);
        app.set_media(Some(session(Playback::Playing)));
        app.tick(0.0);
        assert_eq!(app.mode(), Mode::Activity(Activity::Media));
        let pill = app.rest_geom();
        app.set_notice(notification(1), 8000, 0.0);
        app.tick(0.1);
        assert_eq!(
            app.mode(),
            Mode::Activity(Activity::Media),
            "the song keeps the top row"
        );
        let grown = app.rest_geom();
        assert_eq!(grown.h, pill.h + activities::NOTICE_H, "one shape, no gap");
        assert_eq!(grown.w, activities::NOTICE_W.max(pill.w));
        let body = body_rect(grown, 660.0);
        let notice = app.notice_rect(660.0).unwrap();
        assert_eq!(
            notice.y,
            body.y + activities::MEDIA_H,
            "right under the song"
        );
        assert_eq!(notice.h, activities::NOTICE_H);
    }

    #[test]
    fn a_notice_rides_under_an_open_card() {
        let mut app = app(0.0);
        app.set_mode(Mode::Expanded);
        app.retarget();
        app.tick(0.0);
        app.set_notice(notification(1), 8000, 0.0);
        app.tick(0.1);
        assert!(app.mode().is_open(), "the open card stays open");
        let body = body_rect(app.open_geom(), 660.0);
        let notice = app.notice_rect(660.0).unwrap();
        assert_eq!(notice.y, body.y + body.h);
        assert_eq!(notice.h, activities::NOTICE_H);
    }

    #[test]
    fn a_notice_over_an_open_card_with_a_song_keeps_the_card() {
        let mut app = app(0.0);
        app.set_media(Some(session(Playback::Playing)));
        app.set_mode(Mode::Expanded);
        app.retarget();
        app.tick(0.0);
        app.set_notice(notification(1), 8000, 0.0);
        app.tick(0.1);
        assert_eq!(app.mode(), Mode::Expanded);
        let notice = app.notice_rect(660.0).unwrap();
        let body = body_rect(app.open_geom(), 660.0);
        assert_eq!(notice.y, body.y + body.h);
    }

    #[test]
    fn a_long_notice_grows_past_the_open_width_and_stacks_under_the_card() {
        let mut app = app(0.0);
        app.tick(0.0);
        let mut notice = notification(1);
        notice.summary = "Screenshot captured".into();
        notice.body = "You can paste the image from the clipboard. A long line that must not be clipped at 372 or 620 pixels at all".into();
        assert!(app.set_notice(notice, 8000, 0.0));
        let notice_w = app.rest_geom().w;
        assert!(notice_w > 620.0, "long notice grows: {notice_w}");
        assert!(app.surface_need().0 > 660.0);
        app.set_mode(Mode::Expanded);
        app.tick(0.1);
        let full = app.open_geom_full();
        assert_eq!(full.w, notice_w);
        assert_eq!(full.h, card_height(app.page) + activities::NOTICE_H);
    }

    #[test]
    fn a_notice_stays_drawn_after_the_card_settles_open() {
        let mut app = app(0.0);
        app.tick(0.0);
        assert!(app.set_notice(notification(1), 8000, 0.0));
        app.pointer_entered(0.0);
        for i in 0..=120 {
            app.tick(f64::from(i) / 60.0);
        }
        assert_eq!(app.mode(), Mode::Expanded);
        assert!(app.motion.size_settled() && app.motion.content() > 0.9999);
        let (sw, sh) = app.surface_need();
        let mut c = SkiaCanvas::new(sw.ceil() as u32, sh.ceil() as u32, 1.0).unwrap();
        app.draw(&mut c, (sw, sh), None);
        let band = app.notice_rect(sw).expect("notice band");
        let width = sw.ceil() as u32;
        let lit = c.pixmap().pixels().iter().enumerate().any(|(i, p)| {
            let x = (i as u32) % width;
            let y = (i as u32) / width;
            let xf = x as f32;
            let yf = y as f32;
            xf >= band.x
                && xf <= band.right()
                && yf >= band.y
                && yf <= band.bottom()
                && p.red() > 150
                && p.alpha() > 150
        });
        assert!(lit, "the notice band carries its words even after settling");
    }

    #[test]
    fn a_notice_can_be_hovered_open() {
        let mut app = app(0.0);
        app.tick(0.0);
        app.set_notice(notification(1), 8000, 0.0);
        assert_eq!(app.mode(), Mode::Notice);
        app.pointer_entered(0.1);
        for i in 0..90 {
            app.tick(0.1 + f64::from(i) / 60.0);
        }
        assert_eq!(app.mode(), Mode::Expanded);
        let body = body_rect(app.open_geom(), 660.0);
        let notice = app.notice_rect(660.0).unwrap();
        assert_eq!(notice.y, body.y + body.h);
        assert!(!notice.contains(Point::new(body.center().x, body.center().y)));
        app.tick(8.05);
        app.tick(8.5);
        assert!(
            app.notice.is_none(),
            "a notice times out even while hovered"
        );
        assert_eq!(app.mode(), Mode::Expanded);
        for i in 0..=60 {
            app.tick(8.5 + f64::from(i) / 60.0);
        }
        assert_eq!(app.motion.target().h, body.h);
        assert!((app.motion.geom().h - body.h).abs() < 0.1);
    }

    #[test]
    fn a_notice_after_hover_keeps_its_time_after_close() {
        let mut app = app(0.0);
        app.tick(0.0);
        app.set_notice(notification(1), 8000, 0.0);
        app.pointer_entered(0.1);
        app.tick(1.0);
        assert_eq!(app.mode(), Mode::Expanded);
        assert!(app.notice.is_some());
        app.pointer_left(1.1);
        let mut closed_at = None;
        for i in 0..300 {
            let t = 1.1 + f64::from(i) / 60.0;
            app.tick(t);
            if !app.mode().is_open() {
                closed_at = Some(t);
                break;
            }
        }
        let closed_at = closed_at.expect("the card closes after leaving");
        let until = app.notice.as_ref().unwrap().2;
        assert!(until >= closed_at + 3.99, "{until} vs {closed_at}");
    }

    #[test]
    fn an_expired_hud_falls_back_to_the_activity() {
        let mut app = app(0.0);
        app.activity = Some(Activity::Media);
        app.hud = Some((
            HudKind::Charging {
                percent: 50,
                plugged: true,
            },
            1.2,
        ));
        app.tick(0.1);
        assert_eq!(app.mode(), Mode::Hud(notch_ui::island::HudTag::Charging));
        app.tick(1.3);
        assert_eq!(app.mode(), Mode::Activity(Activity::Media));
        // The song ends: the idle look.
        app.activity = None;
        app.tick(1.4);
        assert_eq!(app.mode(), Mode::Idle);
    }

    #[test]
    fn closing_returns_to_the_activity_not_to_idle() {
        let mut app = app(0.0);
        app.activity = Some(Activity::Media);
        app.tick(0.0);
        app.pointer_entered(0.0);
        app.tick(0.23);
        assert!(app.mode().is_open(), "the card opened");
        app.pointer_left(0.24);
        app.tick(0.32);
        assert!(app.mode().is_open(), "the leave grace holds it briefly");
        app.tick(0.36);
        assert_eq!(app.mode(), Mode::Activity(Activity::Media));
        assert!(!app.mode().is_open());
    }

    #[test]
    fn a_closed_activity_does_not_ask_for_frames() {
        let mut app = app(0.0);
        app.activity = Some(Activity::Media);
        app.tick(0.0);
        for _ in 0..120 {
            app.tick(app.last + 1.0 / 60.0);
        }
        assert!(!app.needs_frames(), "an activity at rest draws no frames");
    }

    #[test]
    fn leaving_closes_after_a_short_grace() {
        let mut app = app(0.0);
        app.pointer_entered(0.0);
        app.tick(0.3);
        assert_eq!(app.mode, Mode::Expanded);
        for i in 0..120 {
            app.tick(0.3 + i as f64 / 60.0);
        }

        app.pointer_left(2.5);
        app.tick(2.58);
        assert_eq!(app.mode, Mode::Expanded, "short grace keeps it open");
        app.tick(2.61);
        assert_eq!(app.mode, Mode::Idle);
    }

    #[test]
    fn the_pointer_lifts_the_pill_before_opening() {
        let mut app = app(0.0);
        app.pointer_entered(0.0);
        // Still inside the 220 ms dwell: the pill swells but has not opened.
        for i in 0..12 {
            app.tick(i as f64 / 60.0);
        }
        assert_eq!(app.mode, Mode::Idle);
        assert!(app.motion.geom().w > REST.w + 1.0, "the pill swells");
    }

    fn tray_item(title: &str, menu: bool) -> HostItem {
        HostItem {
            id: title.into(),
            service: ":1.1".into(),
            path: "/Item".into(),
            title: title.into(),
            status: "Active".into(),
            icon: None,
            menu: menu.then(|| "/Menu".to_string()),
            item_is_menu: false,
        }
    }

    fn menu_row(id: i32, label: &str, submenu: bool) -> MenuRow {
        MenuRow {
            id,
            label: label.into(),
            enabled: true,
            separator: false,
            checked: None,
            submenu,
        }
    }

    fn start_link(app: &mut App, link: &str) {
        app.downloads.tools = Some(true);
        app.downloads.field.set_text(link);
        app.downloads_action(downloads_page::Hit::Start);
    }

    #[test]
    fn a_startup_download_is_added_and_started() {
        let mut app = app(0.0);
        app.start_download("https://e.test/1".into());
        assert_eq!(app.downloads.jobs.len(), 1);
        assert_eq!(app.downloads.jobs[0].state, State::Starting);
        assert!(app
            .take_download_requests()
            .iter()
            .any(|request| matches!(request, downloader::Request::Start { .. })));
    }

    #[test]
    fn only_two_downloads_start_and_the_rest_wait() {
        let mut app = app(0.0);
        start_link(&mut app, "https://e.test/1");
        start_link(&mut app, "https://e.test/2");
        start_link(&mut app, "https://e.test/3");
        assert_eq!(app.downloads.jobs.len(), 3);
        let starts = app
            .take_download_requests()
            .into_iter()
            .filter(|request| matches!(request, downloader::Request::Start { .. }))
            .count();
        assert_eq!(starts, 2);
        assert_eq!(app.downloads.jobs[0].state, State::Queued, "newest waits");
    }

    #[test]
    fn a_finished_download_starts_the_one_waiting() {
        let mut app = app(0.0);
        start_link(&mut app, "https://e.test/1");
        start_link(&mut app, "https://e.test/2");
        start_link(&mut app, "https://e.test/3");
        let _ = app.take_download_requests();
        let id = app.downloads.jobs[2].id; // oldest, running
        app.download_event(downloader::Event::Update {
            id,
            update: downloader::Update::Done {
                path: "/d/one.mp4".into(),
            },
        });
        let requests = app.take_download_requests();
        assert!(requests
            .iter()
            .any(|request| matches!(request, downloader::Request::Start { id: 3, .. })));
        assert_eq!(app.downloads.jobs[2].title.as_deref(), Some("one"));
    }

    #[test]
    fn an_invalid_or_missing_link_is_explained() {
        let mut app = app(0.0);
        app.downloads.tools = Some(true);
        app.downloads.field.set_text("not a link");
        app.downloads_action(downloads_page::Hit::Start);
        assert_eq!(
            app.downloads.note.map(|(text, _)| text),
            Some("Copy a link first")
        );
        app.downloads.tools = Some(false);
        app.downloads.field.set_text("https://e.test/1");
        app.downloads_action(downloads_page::Hit::Start);
        assert_eq!(
            app.downloads.note.map(|(text, _)| text),
            Some("yt-dlp is not installed")
        );
        assert!(app.downloads.jobs.is_empty());
    }

    #[test]
    fn a_stopped_job_leaves_the_running_set() {
        let mut app = app(0.0);
        start_link(&mut app, "https://e.test/1");
        let id = app.downloads.jobs[0].id;
        let _ = app.take_download_requests();
        app.downloads_action(downloads_page::Hit::Row(0, downloads_page::Button::Stop));
        assert_eq!(app.downloads.jobs[0].state, State::Stopped);
        assert!(app
            .take_download_requests()
            .contains(&downloader::Request::Stop { id }));
    }

    #[test]
    fn a_paste_without_a_link_only_nags_when_asked() {
        let mut app = app(0.0);
        app.download_event(downloader::Event::Link {
            link: None,
            quiet: true,
        });
        assert!(app.downloads.note.is_none());
        app.download_event(downloader::Event::Link {
            link: None,
            quiet: false,
        });
        assert_eq!(
            app.downloads.note.map(|(text, _)| text),
            Some("Copy a link first")
        );
        app.download_event(downloader::Event::Link {
            link: Some("https://e.test/9".into()),
            quiet: false,
        });
        assert_eq!(app.downloads.field.text(), "https://e.test/9");
    }

    #[test]
    fn the_saved_tray_order_sorts_new_items() {
        let mut app = app(0.0);
        app.settings.tray_order = vec!["c".into(), "a".into()];
        app.set_tray_items(vec![
            tray_item("a", false),
            tray_item("b", false),
            tray_item("c", false),
        ]);
        let ids: Vec<&str> = app.tray_items.iter().map(|item| item.id.as_str()).collect();
        assert_eq!(ids, vec!["c", "a", "b"]);
    }

    #[test]
    fn a_dragged_row_moves_and_is_saved() {
        let mut app = app(0.0);
        app.set_tray_items(vec![
            tray_item("a", false),
            tray_item("b", false),
            tray_item("c", false),
        ]);
        app.tray_drag = Some(TrayDrag {
            index: 0,
            start_y: 0.0,
            moved: true,
        });
        app.tray_move_to(2);
        assert_eq!(
            app.tray_items
                .iter()
                .map(|item| item.id.as_str())
                .collect::<Vec<_>>(),
            vec!["b", "c", "a"]
        );
        assert!(app.tray_release());
        assert_eq!(app.settings.tray_order, vec!["b", "c", "a"]);
        assert!(app.take_settings_dirty());
    }

    #[test]
    fn a_click_without_a_drag_activates_the_item() {
        let mut app = app(0.0);
        app.set_tray_items(vec![tray_item("a", false)]);
        app.tray_drag = Some(TrayDrag {
            index: 0,
            start_y: 0.0,
            moved: false,
        });
        assert!(app.tray_release());
        assert!(matches!(
            app.take_tray_requests().as_slice(),
            [trayhost::Request::Activate { .. }]
        ));
        assert!(app.settings.tray_order.is_empty(), "a click saves nothing");
    }

    fn key(keysym: Keysym, text: Option<&str>) -> KeyEvent {
        KeyEvent {
            time: 0,
            raw_code: 0,
            keysym,
            utf8: text.map(str::to_string),
        }
    }

    #[test]
    fn a_finished_row_press_starts_a_file_drag() {
        let mut app = app(0.0);
        let mut job = Job::new(1, "https://e.test/1".into(), DownloadMode::Video);
        job.state = State::Done {
            path: "/tmp/a.mp4".into(),
        };
        app.downloads.jobs.push(job);
        app.downloads_row_pressed(0, 10.0);
        assert!(app.download_drag.is_some(), "a done row can be dragged out");
        app.download_drag = None;
        app.downloads.jobs[0].state = State::Downloading {
            done: 1,
            total: Some(2),
            speed: None,
            eta_s: None,
        };
        app.downloads_row_pressed(0, 10.0);
        assert!(app.download_drag.is_none(), "a live row does not drag out");
    }

    #[test]
    fn the_download_field_takes_typed_text() {
        let mut app = app(0.0);
        app.set_mode(Mode::Expanded);
        app.set_page(PageKind::Downloads);
        app.downloads_action(downloads_page::Hit::Field);
        assert!(app.downloads.focus);
        assert!(app.key_pressed(&key(Keysym::a, Some("a")), false));
        assert!(app.key_pressed(&key(Keysym::b, Some("b")), false));
        assert_eq!(app.downloads.field.text(), "ab");
        assert!(app.key_pressed(&key(Keysym::BackSpace, None), false));
        assert_eq!(app.downloads.field.text(), "a");
    }

    #[test]
    fn enter_in_the_field_starts_the_download() {
        let mut app = app(0.0);
        app.set_mode(Mode::Expanded);
        app.set_page(PageKind::Downloads);
        app.downloads.tools = Some(true);
        app.downloads_action(downloads_page::Hit::Field);
        app.downloads.field.set_text("https://e.test/1");
        assert!(app.key_pressed(&key(Keysym::Return, None), false));
        assert_eq!(app.downloads.jobs.len(), 1);
    }

    #[test]
    fn escape_leaves_the_field_then_the_card() {
        let mut app = app(0.0);
        app.set_mode(Mode::Expanded);
        app.set_page(PageKind::Downloads);
        app.downloads_action(downloads_page::Hit::Field);
        assert!(app.key_pressed(&key(Keysym::Escape, None), false));
        assert!(!app.downloads.focus);
        assert_eq!(app.mode, Mode::Expanded);
        assert!(app.key_pressed(&key(Keysym::Escape, None), false));
        assert_eq!(app.mode, Mode::Idle);
    }

    #[test]
    fn an_item_change_asks_for_a_fresh_list_once() {
        let mut app = app(0.0);
        app.set_mode(Mode::Expanded);
        app.set_page(PageKind::Tray);
        assert!(app.tray_changed());
        assert!(!app.tray_changed(), "one list at a time");
        let requests = app.take_tray_requests();
        assert!(matches!(requests.as_slice(), [trayhost::Request::List]));
    }

    #[test]
    fn opening_the_tray_page_asks_for_the_items() {
        let mut app = app(0.0);
        app.set_mode(Mode::Expanded);
        app.set_page(PageKind::Tray);
        app.tick(0.0);
        let requests = app.take_tray_requests();
        assert!(
            matches!(requests.as_slice(), [trayhost::Request::List]),
            "one list request"
        );
    }

    #[test]
    fn a_tray_menu_navigates_in_and_out() {
        let mut app = app(0.0);
        app.set_mode(Mode::Expanded);
        app.set_tray_items(vec![tray_item("Network", true)]);
        assert!(app.tray_open_menu(0));
        assert_eq!(
            app.take_tray_requests().as_slice(),
            &[trayhost::Request::Menu {
                service: ":1.1".into(),
                menu: "/Menu".into(),
                parent: 0
            }]
        );
        app.set_tray_menu(
            ":1.1".into(),
            "/Menu".into(),
            0,
            vec![menu_row(1, "Wi-Fi", false), menu_row(2, "Devices", true)],
        );
        app.tray_menu_row(1);
        assert_eq!(app.tray_menu.as_ref().expect("menu").stack, vec![0, 2]);
        app.set_tray_menu(
            ":1.1".into(),
            "/Menu".into(),
            2,
            vec![menu_row(3, "Mouse", false)],
        );
        app.tray_back();
        assert_eq!(app.tray_menu.as_ref().expect("menu").stack, vec![0]);
        app.set_tray_menu(
            ":1.1".into(),
            "/Menu".into(),
            0,
            vec![menu_row(1, "Wi-Fi", false)],
        );
        app.tray_menu_row(0);
        assert!(app.tray_menu.is_none(), "a leaf click closes the menu");
        assert!(matches!(
            app.take_tray_requests().last(),
            Some(trayhost::Request::MenuEvent { id: 1, .. })
        ));
    }

    #[test]
    fn a_stale_menu_reply_is_ignored() {
        let mut app = app(0.0);
        app.set_tray_items(vec![tray_item("Network", true)]);
        app.tray_open_menu(0);
        assert!(!app.set_tray_menu(":1.9".into(), "/Other".into(), 0, Vec::new()));
        assert!(!app.set_tray_menu(":1.1".into(), "/Menu".into(), 7, Vec::new()));
    }

    #[test]
    fn a_pinned_card_ignores_the_pointer_leaving() {
        let mut app = app(0.0);
        app.pointer_entered(0.0);
        let mut now = 0.0;
        for _ in 0..40 {
            now += 1.0 / 60.0;
            app.tick(now);
        }
        assert_eq!(app.mode, Mode::Expanded, "the dwell opened it");
        app.toggle_pinned();
        assert!(app.pinned());
        app.pointer_left(now);
        now += 1.0;
        app.tick(now);
        assert_eq!(app.mode, Mode::Expanded, "pinned keeps it open");
        app.toggle_pinned();
        assert!(!app.pinned());
        now += 1.0;
        app.tick(now);
        assert_eq!(app.mode, Mode::Idle, "unpinned closes on the next tick");
    }

    #[test]
    fn the_tray_opens_and_closes_the_card() {
        let mut app = app(0.0);
        app.toggle_open(0.0);
        assert_eq!(app.mode, Mode::Expanded, "a left click opens it");
        app.toggle_open(0.1);
        assert_eq!(app.mode, Mode::Idle, "the next click closes it");
    }

    #[test]
    fn turning_the_words_on_asks_for_the_song_playing() {
        let mut app = app(0.0);
        app.settings.lyrics = false;
        app.set_media(Some(session(Playback::Playing)));
        assert!(app.take_lyrics_request().is_none(), "off asks for nothing");
        app.apply_control(settings_page::Control::Lyrics(true));
        let query = app
            .take_lyrics_request()
            .expect("the toggle queues the lookup");
        assert_eq!(query.title, "Title");
        assert_eq!(query.artist, "Artist");
    }

    #[test]
    fn the_body_is_centred_in_the_surface() {
        let app = classic(0.0);
        let m = app.mask((660.0, card_height(PageKind::System)));
        let (body, _, _) = m.notch.unwrap();
        assert!((body.center().x - 330.0).abs() < 0.001);
    }

    #[test]
    fn the_music_pill_asks_for_its_words_width() {
        let mut app = app(0.0);
        let mut media = session(Playback::Playing);
        media.title = "Takkan Terganti".into();
        media.artist = "Kahitna".into();
        app.set_media(Some(media));
        // Let the clock→pill cross-fade finish, then draw the pill itself.
        for i in 0..12 {
            app.tick((i as f64 + 1.0) * 0.02);
        }
        app.motion.snap(app.media_geom());
        let (w, h) = (660u32, 120u32);
        let mut c = SkiaCanvas::new(w, h, 1.0).unwrap();
        app.draw(&mut c, (w as f32, h as f32), None);
        let want = app.media_width.expect("measured");
        assert!(want > 240.0, "two words wider than the minimum: {want}");
        assert!(want <= 300.0, "held to the song's cap: {want}");
    }

    #[test]
    fn a_new_track_asks_for_its_lyrics_once() {
        let mut app = app(0.0);
        let mut media = session(Playback::Playing);
        media.length_us = 200_000_000;
        app.set_media(Some(media));
        let query = app.take_lyrics_request().expect("a lookup was queued");
        assert_eq!(query.title, "Title");
        assert_eq!(query.artist, "Artist");
        assert_eq!(query.duration_s, 200);
        assert!(app.take_lyrics_request().is_none(), "taken only once");
        // A position line is the same track: no second lookup.
        let mut churn = session(Playback::Playing);
        churn.length_us = 200_000_000;
        churn.position_us = 5_000_000;
        app.set_media(Some(churn));
        assert!(app.take_lyrics_request().is_none());
    }

    #[test]
    fn lyrics_wait_for_a_player_with_a_real_timeline() {
        let mut app = app(0.0);
        let mut media = session(Playback::Playing);
        media.length_us = 0;
        app.set_media(Some(media.clone()));
        let key = app.take_lyrics_request().unwrap().key;
        let lyrics =
            notch_core::lrc::parse_lrc("[00:01.00]a\n[00:02.00]b\n[00:03.00]c\n[00:04.00]d");
        assert!(app.set_lyrics(crate::services::lyrics::LyricsResult {
            key: key.clone(),
            lyrics: Some(lyrics.clone()),
        }));
        assert_eq!(app.current_lyric(), None, "no duration, no guessing");
        // The player reports a length later: the key does not carry it, so
        // the fetched lyrics stay and start syncing at once.
        media.length_us = 20_000_000;
        app.set_media(Some(media));
        assert!(app.shows_lyrics());
        app.tick(2.5);
        assert_eq!(app.current_lyric(), Some("b"));
    }

    #[test]
    fn a_press_reads_the_lyric_line_under_it() {
        let mut app = classic(0.0);
        app.lyric_rows = vec![
            (0, Rect::new(0.0, 100.0, 200.0, 22.0)),
            (1, Rect::new(0.0, 122.0, 200.0, 22.0)),
        ];
        assert_eq!(app.lyric_at(Point::new(50.0, 110.0)), Some(0));
        assert_eq!(app.lyric_at(Point::new(50.0, 130.0)), Some(1));
        assert_eq!(app.lyric_at(Point::new(50.0, 90.0)), None);
        assert_eq!(app.lyric_at(Point::new(250.0, 110.0)), None);
    }

    #[test]
    fn an_upgraded_sheet_keeps_the_column_where_it_was() {
        let mut app = app(0.0);
        let media = session(Playback::Playing);
        app.set_media(Some(media));
        let key = app.take_lyrics_request().unwrap().key;
        let first = notch_core::lrc::parse_lrc("[00:01.00]a\n[00:02.00]b\n[00:03.00]c");
        assert!(app.set_lyrics(crate::services::lyrics::LyricsResult {
            key: key.clone(),
            lyrics: Some(first),
        }));
        app.lyric_scroll = 1.0;
        app.lyric_scroll_target = 1.0;
        // The same track's better sheet (a timed catalog): the column stays,
        // it does not snap back to the top.
        let better = notch_core::lrc::parse_lrc("[00:01.00]a\n[00:02.00]b\n[00:03.00]c");
        assert!(app.set_lyrics(crate::services::lyrics::LyricsResult {
            key,
            lyrics: Some(better),
        }));
        assert_eq!(app.lyric_scroll, 1.0);
        assert!(!app.lyric_snap);
    }

    #[test]
    fn a_browser_with_a_real_position_but_no_length_still_sings() {
        let mut app = app(0.0);
        let mut media = session(Playback::Playing);
        media.length_us = 0;
        media.position_us = 139_000_000;
        // Three reports that keep up with the clock: the stream earns one.
        for (i, t) in [(0, 139), (1, 140), (2, 141)] {
            media.position_us = t * 1_000_000;
            app.set_media(Some(media.clone()));
            if i < 2 {
                app.tick((i + 1) as f64);
            }
        }
        assert!(app.has_timeline(), "the position proved itself");
        let key = app.take_lyrics_request().unwrap().key;
        let lyrics =
            notch_core::lrc::parse_lrc("[00:01.00]a\n[00:02.00]b\n[00:03.00]c\n[00:04.00]d");
        assert!(app.set_lyrics(crate::services::lyrics::LyricsResult {
            key,
            lyrics: Some(lyrics),
        }));
        assert!(app.shows_lyrics());
        app.tick(141.5);
        assert_eq!(app.current_lyric(), Some("d"), "a real position is enough");
    }

    #[test]
    fn a_stream_that_stops_moving_loses_its_clock() {
        let mut app = app(0.0);
        let mut media = session(Playback::Playing);
        media.length_us = 0;
        for (i, t) in [(0, 10), (1, 11), (2, 12)] {
            media.position_us = t * 1_000_000;
            app.set_media(Some(media.clone()));
            app.tick((i + 1) as f64);
        }
        assert!(app.has_timeline(), "the stream proved itself first");
        let key = app.take_lyrics_request().unwrap().key;
        let lyrics =
            notch_core::lrc::parse_lrc("[00:01.00]a\n[00:02.00]b\n[00:03.00]c\n[00:04.00]d");
        assert!(app.set_lyrics(crate::services::lyrics::LyricsResult {
            key,
            lyrics: Some(lyrics),
        }));
        // The player now claims to play but keeps reporting the same spot.
        for t in [3.0, 4.0, 5.0] {
            media.position_us = 12_000_000;
            app.set_media(Some(media.clone()));
            app.tick(t);
        }
        assert!(!app.has_timeline(), "a pinned position is not a clock");
        assert!(app.wants_lyrics_column());
        assert_eq!(app.current_lyric(), None);
    }

    #[test]
    fn a_whole_second_report_does_not_pull_the_lyrics_back() {
        let mut app = app(0.0);
        let mut media = session(Playback::Playing);
        media.length_us = 200_000_000;
        media.position_us = 10_000_000;
        app.set_media(Some(media.clone()));
        app.tick(1.0);
        // Spotify reports whole seconds: after a second it still says 10.
        app.set_media(Some(media));
        assert!(
            app.media_position(1.0) >= 10_900_000,
            "the clock kept its own estimate: {}",
            app.media_position(1.0)
        );
        // A real seek back is still believed.
        let mut back = session(Playback::Playing);
        back.length_us = 200_000_000;
        back.position_us = 2_000_000;
        app.tick(2.0);
        app.set_media(Some(back));
        assert!(app.media_position(2.0) <= 2_100_000);
    }

    #[test]
    fn a_stale_report_does_not_pull_the_clock_back() {
        let mut app = app(0.0);
        let mut media = session(Playback::Playing);
        media.length_us = 20_000_000;
        media.position_us = 5_000_000;
        // Chromium naming ~7 s forever while its tab is stopped.
        for i in 0..3 {
            app.set_media(Some(media.clone()));
            if i < 2 {
                app.tick((i + 1) as f64);
            }
        }
        assert!(
            app.media_position(2.0) >= 6_900_000,
            "{}",
            app.media_position(2.0)
        );
    }

    #[test]
    fn a_quiet_player_is_read_again_after_ten_seconds() {
        let mut app = app(0.0);
        let mut media = session(Playback::Playing);
        app.set_media(Some(media.clone()));
        assert!(!app.media_refresh_due(9.0));
        assert!(app.media_refresh_due(10.0));
        media.status = Playback::Paused;
        app.set_media(Some(media));
        assert!(
            !app.media_refresh_due(60.0),
            "a paused player is quiet on purpose"
        );
    }

    #[test]
    fn the_lyrics_column_says_why_it_is_empty() {
        let mut app = app(0.0);
        let mut media = session(Playback::Playing);
        media.length_us = 20_000_000;
        app.set_media(Some(media));
        assert!(app.wants_lyrics_column(), "the column holds its place");
        assert_eq!(app.lyrics_note(), Some("Looking for lyrics\u{2026}"));
        assert!(!app.shows_lyrics());
        let key = app.take_lyrics_request().unwrap().key;
        app.set_lyrics(crate::services::lyrics::LyricsResult { key, lyrics: None });
        assert_eq!(app.lyrics_note(), Some("No synced lyrics for this song"));
        assert!(app.wants_lyrics_column());
    }

    #[test]
    fn a_browser_runs_lyrics_from_the_start_of_the_next_track() {
        let mut app = app(0.0);
        let mut media = session(Playback::Playing);
        media.player = "chromium".into();
        media.length_us = 0;
        // The first song's stream proves itself.
        for (i, t) in [(0, 47), (1, 48), (2, 49)] {
            media.position_us = t * 1_000_000;
            app.set_media(Some(media.clone()));
            app.tick((i + 1) as f64);
        }
        let _ = app.take_lyrics_request();
        // Next: the browser reports the new song at its start, with the same
        // unknown-length sentinel. Its first reports land on zero and its
        // clock is earned again in a couple of seconds, not guessed from the
        // old song.
        let mut next = session(Playback::Playing);
        next.player = "chromium".into();
        next.title = "Next Song".into();
        next.length_us = 0;
        for (i, t) in [(0, 0), (1, 1), (2, 2)] {
            next.position_us = t * 1_000_000;
            app.set_media(Some(next.clone()));
            app.tick(4.0 + i as f64);
        }
        let key = app.take_lyrics_request().unwrap().key;
        let lyrics =
            notch_core::lrc::parse_lrc("[00:01.00]a\n[00:02.00]b\n[00:03.00]c\n[00:04.00]d");
        assert!(app.set_lyrics(crate::services::lyrics::LyricsResult {
            key,
            lyrics: Some(lyrics),
        }));
        assert!(app.shows_lyrics(), "the earned clock is enough");
        app.tick(5.5);
        assert_eq!(app.current_lyric(), Some("b"));
    }

    #[test]
    fn a_player_stuck_at_zero_without_a_length_gets_no_guessed_lyrics() {
        let mut app = app(0.0);
        let mut media = session(Playback::Playing);
        media.length_us = 0;
        media.position_us = 15;
        app.set_media(Some(media));
        let key = app.take_lyrics_request().unwrap().key;
        let lyrics =
            notch_core::lrc::parse_lrc("[00:01.00]a\n[00:02.00]b\n[00:03.00]c\n[00:04.00]d");
        assert!(app.set_lyrics(crate::services::lyrics::LyricsResult {
            key,
            lyrics: Some(lyrics),
        }));
        app.tick(2.0);
        assert!(app.wants_lyrics_column(), "the words are there to read");
        assert_eq!(app.current_lyric(), None, "but no line is guessed");
    }

    #[test]
    fn lyrics_belong_to_the_track_they_were_fetched_for() {
        let mut app = app(0.0);
        let mut media = session(Playback::Playing);
        media.length_us = 20_000_000;
        app.set_media(Some(media));
        let key = app.take_lyrics_request().unwrap().key;
        let lyrics =
            notch_core::lrc::parse_lrc("[00:01.00]a\n[00:02.00]b\n[00:03.00]c\n[00:04.00]d");
        assert!(
            !app.set_lyrics(crate::services::lyrics::LyricsResult {
                key: "another".into(),
                lyrics: Some(lyrics.clone()),
            }),
            "a late result for a skipped track is dropped"
        );
        assert!(app.set_lyrics(crate::services::lyrics::LyricsResult {
            key,
            lyrics: Some(lyrics),
        }));
        app.tick(2.5);
        assert_eq!(app.current_lyric(), Some("b"));
        app.tick(0.5);
        assert_eq!(app.current_lyric(), None, "before the first line");
    }

    #[test]
    fn the_lyrics_column_follows_the_sung_line() {
        let mut app = app(0.0);
        let mut media = session(Playback::Playing);
        media.length_us = 20_000_000;
        app.set_media(Some(media));
        let key = app.take_lyrics_request().unwrap().key;
        let lyrics =
            notch_core::lrc::parse_lrc("[00:01.00]a\n[00:02.00]b\n[00:03.00]c\n[00:04.00]d");
        assert!(app.set_lyrics(crate::services::lyrics::LyricsResult {
            key,
            lyrics: Some(lyrics),
        }));
        // Real frames, so the spring sees their own small steps (a parked
        // app clamps a long gap to one 60 Hz step).
        for i in 0..=210 {
            app.tick(f64::from(i) / 60.0);
        }
        assert!(
            app.lyric_scroll > 1.5,
            "the column eased to the third line: {}",
            app.lyric_scroll
        );
        assert!(
            (app.lyric_scroll_target - 2.0).abs() < 0.01,
            "target {}",
            app.lyric_scroll_target
        );
    }

    #[test]
    fn the_page_highlight_lands_on_the_line_stamp() {
        let mut app = app(0.0);
        let mut media = session(Playback::Playing);
        media.length_us = 20_000_000;
        app.set_media(Some(media));
        let key = app.take_lyrics_request().unwrap().key;
        let lyrics =
            notch_core::lrc::parse_lrc("[00:01.00]a\n[00:02.00]b\n[00:03.00]c\n[00:04.00]d");
        assert!(app.set_lyrics(crate::services::lyrics::LyricsResult {
            key,
            lyrics: Some(lyrics),
        }));
        // Real 60 Hz frames, so the ease runs rather than a parked clamp.
        let mut at_199 = 0.0;
        let mut at_203 = 0.0;
        for i in 0..=122 {
            let t = f64::from(i) / 60.0;
            app.tick(t);
            if (1.99..2.0).contains(&t) {
                at_199 = app.lyric_scroll;
            }
            if t >= 2.03 {
                at_203 = app.lyric_scroll;
                break;
            }
        }
        assert!(
            at_199.round() as usize == 0,
            "still on a just before its stamp: {at_199}"
        );
        assert!(
            at_203.round() as usize == 1,
            "page switched to b on its stamp, not a quarter second late: {at_203}"
        );
    }

    #[test]
    fn support_vocals_expand_the_pill_and_sit_below_the_line() {
        let mut app = app(0.0);
        let mut media = session(Playback::Playing);
        media.length_us = 20_000_000;
        app.set_media(Some(media));
        let key = app.take_lyrics_request().unwrap().key;
        let lyrics = notch_core::lrc::parse_lrc(
            "[00:01.00]hello (soft echo)\n[00:02.00]b\n[00:03.00]c\n[00:04.00]d",
        );
        assert!(app.set_lyrics(crate::services::lyrics::LyricsResult {
            key,
            lyrics: Some(lyrics),
        }));
        for i in 0..=90 {
            app.tick(f64::from(i) / 60.0);
        }
        assert_eq!(app.media_geom().h, activities::MEDIA_H_TWO);
        let view = app.pill_lyric().expect("pill view");
        assert_eq!(view.text, "hello");
        let bg: Vec<&str> = view.bg.iter().map(|(w, _)| w.as_str()).collect();
        assert_eq!(bg, vec!["soft", "echo"]);
        app.tick(2.5);
        let view = app.pill_lyric().expect("pill view");
        assert_eq!(view.text, "b");
        assert!(view.bg.is_empty());
        assert_eq!(app.media_geom().h, activities::MEDIA_H);
    }

    #[test]
    fn the_pill_height_follows_the_active_line_support_voice() {
        let mut app = app(0.0);
        let mut media = session(Playback::Playing);
        media.length_us = 20_000_000;
        app.set_media(Some(media));
        let key = app.take_lyrics_request().unwrap().key;
        let lyrics = notch_core::lrc::parse_lrc(
            "[00:01.00]hello (soft echo)\n[00:03.00]plain\n[00:05.00]c\n[00:06.00]d",
        );
        assert!(app.set_lyrics(crate::services::lyrics::LyricsResult {
            key,
            lyrics: Some(lyrics),
        }));
        let mut grow_mid = false;
        let mut shrink_mid = false;
        let mut tall = 0.0f32;
        let mut flat = 0.0f32;
        for i in 0..=300 {
            let t = f64::from(i) / 60.0;
            app.tick(t);
            let h = app.motion.geom().h;
            if (1.0..2.8).contains(&t) {
                tall = tall.max(h);
                if h > 33.0 && h < 45.0 {
                    grow_mid = true;
                }
            }
            if (3.0..3.8).contains(&t) && h > 33.0 && h < 45.0 {
                shrink_mid = true;
            }
            if (4.2..4.8).contains(&t) {
                flat = flat.max(h);
            }
        }
        assert!(grow_mid, "the pill expands smoothly from 32");
        assert!(
            tall > 45.5 && tall < 48.0,
            "and holds at 46 with a small settle: {tall}"
        );
        assert!(shrink_mid, "and gathers back smoothly");
        assert!(flat < 33.0, "a plain line sits at 32: {flat}");
        assert_eq!(app.motion.target().h, activities::MEDIA_H);
    }

    #[test]
    fn lyric_line_changes_rise_and_fade_then_settle() {
        let mut app = app(0.0);
        let mut media = session(Playback::Playing);
        media.length_us = 20_000_000;
        app.set_media(Some(media));
        let key = app.take_lyrics_request().unwrap().key;
        let lyrics = notch_core::lrc::parse_lrc(
            "[00:01.00]alpha\n[00:03.00]beta\n[00:05.00]gamma\n[00:07.00]delta",
        );
        assert!(app.set_lyrics(crate::services::lyrics::LyricsResult {
            key,
            lyrics: Some(lyrics),
        }));
        let mut mid = false;
        for i in 0..=230 {
            let t = f64::from(i) / 60.0;
            app.tick(t);
            if (2.85..3.1).contains(&t) {
                let view = app.pill_lyric().expect("pill view");
                if !view.prev_words.is_empty() {
                    assert!(view.transition >= 0.0 && view.transition < 1.0);
                    mid = true;
                }
            }
        }
        assert!(mid, "the old line leaves while the new one rises");
        for i in 0..=20 {
            app.tick(3.95 + f64::from(i) / 60.0);
        }
        let view = app.pill_lyric().expect("pill view");
        assert!(view.prev_words.is_empty());
        assert_eq!(view.transition, 1.0);
    }

    #[test]
    fn the_page_and_pill_use_the_same_twelve_hundredths_lead() {
        let mut app = app(0.0);
        let mut media = session(Playback::Playing);
        media.length_us = 20_000_000;
        app.set_media(Some(media));
        let key = app.take_lyrics_request().unwrap().key;
        let lyrics = notch_core::lrc::parse_lrc(
            "[00:01.00]alpha\n[00:03.00]beta\n[00:05.00]gamma\n[00:07.00]delta",
        );
        assert!(app.set_lyrics(crate::services::lyrics::LyricsResult {
            key,
            lyrics: Some(lyrics),
        }));
        app.lyric_position = 2.9;
        let t = app.lyric_position + LYRIC_LEAD_S;
        assert!(t > 3.0);
        let cue = app.lyrics.as_ref().unwrap().cue_at(t);
        assert_eq!(cue, Some(Cue::Line(1)));
        let view = app.pill_lyric().expect("pill view");
        assert_eq!(view.text, "beta");
    }

    #[test]
    fn the_lyric_scroll_keeps_its_momentum_between_close_lines() {
        let (mut pos, mut vel) = (0.0f32, 0.0f32);
        follow_lyric(&mut pos, &mut vel, 5.0, LYRIC_OMEGA, 1.0 / 60.0);
        let moving = vel;
        assert!(moving > 0.0 && pos < 5.0);
        follow_lyric(&mut pos, &mut vel, 6.0, LYRIC_OMEGA, 1.0 / 60.0);
        assert!(vel > 0.0, "the spring keeps momentum on a new target");
        for _ in 0..120 {
            follow_lyric(&mut pos, &mut vel, 6.0, LYRIC_OMEGA, 1.0 / 60.0);
        }
        assert!((pos - 6.0).abs() < 0.02, "{pos}");
    }

    #[test]
    fn the_hover_morph_moves_without_a_jump() {
        let mut app = app(0.0);
        app.tick(0.0);
        app.pointer_entered(0.0);
        let mut prev = app.motion.geom();
        let mut max_step = 0.0f32;
        let mut moved = 0usize;
        for i in 1..=150 {
            let t = f64::from(i) / 60.0;
            app.tick(t);
            let g = app.motion.geom();
            let step = (g.w - prev.w).abs().max((g.h - prev.h).abs());
            max_step = max_step.max(step);
            if !app.motion.settled() {
                assert!(app.needs_frames(), "still moving on frame {i}");
            }
            if step > 0.01 {
                moved += 1;
            }
            prev = g;
        }
        assert!(moved > 5, "the morph actually animated");
        assert!(max_step < 160.0, "no jump between frames: {max_step}");
        assert_eq!(app.mode(), Mode::Expanded);
        assert!(app.motion.settled());
        app.pointer_left(5.0);
        let mut prev = app.motion.geom();
        let mut moved = 0usize;
        for i in 1..=150 {
            let t = 5.0 + f64::from(i) / 60.0;
            app.tick(t);
            let g = app.motion.geom();
            let step = (g.w - prev.w).abs().max((g.h - prev.h).abs());
            max_step = max_step.max(step);
            if !app.motion.settled() {
                assert!(app.needs_frames(), "still closing on frame {i}");
            }
            if step > 0.01 {
                moved += 1;
            }
            prev = g;
        }
        assert!(moved > 5, "the close animated");
        assert!(max_step < 160.0, "no jump while closing: {max_step}");
        assert_eq!(app.mode(), Mode::Idle);
        assert!(app.motion.settled());
    }

    #[test]
    fn the_pill_and_page_pick_the_same_cue_on_lines_and_breaks() {
        let mut app = app(0.0);
        let mut media = session(Playback::Playing);
        media.length_us = 20_000_000;
        app.set_media(Some(media));
        let key = app.take_lyrics_request().unwrap().key;
        let lyrics =
            notch_core::lrc::parse_lrc("[00:01.00]a\n[00:02.00]b two\n[00:12.00]c\n[00:13.00]d");
        assert!(app.set_lyrics(crate::services::lyrics::LyricsResult {
            key,
            lyrics: Some(lyrics),
        }));
        let mut seen_line = false;
        let mut seen_break = false;
        for i in 0..=12 * 60 {
            let t = f64::from(i) / 60.0;
            app.tick(t);
            let Some(lyrics) = app.lyrics.as_ref() else {
                continue;
            };
            let cue = lyrics.cue_at(app.lyric_position);
            if (2.3..3.0).contains(&t) && !seen_line {
                let Some(Cue::Line(cur)) = cue else {
                    continue;
                };
                let pill = app.pill_lyric().expect("pill view");
                assert!(pill.dots.is_none());
                assert_eq!(pill.text, lyrics.lines[cur].text);
                seen_line = true;
            }
            if (6.0..8.0).contains(&t) && !seen_break {
                let pill = app.pill_lyric().expect("pill view");
                assert_eq!(cue, Some(Cue::Break(2)));
                assert!(pill.dots.is_some());
                assert!(pill.text.is_empty());
                seen_break = true;
            }
        }
        assert!(seen_line && seen_break);
    }

    #[test]
    fn a_blank_stanza_keeps_the_last_line_lit() {
        let mut app = app(0.0);
        let mut media = session(Playback::Playing);
        media.length_us = 20_000_000;
        app.set_media(Some(media));
        let key = app.take_lyrics_request().unwrap().key;
        let lyrics = notch_core::lrc::parse_lrc(
            "[00:01.00]a\n[00:02.00]b\n[00:03.00]\n[00:04.00]c\n[00:05.00]d",
        );
        assert!(app.set_lyrics(crate::services::lyrics::LyricsResult {
            key,
            lyrics: Some(lyrics),
        }));
        app.tick(3.2);
        assert_eq!(app.current_lyric(), Some("b"), "the break keeps b lit");
        app.tick(4.2);
        assert_eq!(app.current_lyric(), Some("c"));
    }

    #[test]
    fn the_lyrics_offset_shifts_every_line() {
        let mut settings = Settings::default();
        settings.lyrics_offset_ms = 1000;
        let mut app = App::with_settings(0.0, settings);
        let mut media = session(Playback::Playing);
        media.length_us = 20_000_000;
        app.set_media(Some(media));
        let key = app.take_lyrics_request().unwrap().key;
        let lyrics =
            notch_core::lrc::parse_lrc("[00:01.00]a\n[00:02.00]b\n[00:03.00]c\n[00:04.00]d");
        assert!(app.set_lyrics(crate::services::lyrics::LyricsResult {
            key,
            lyrics: Some(lyrics),
        }));
        app.tick(2.5);
        // 2.5 s + 1 s of lead lands on the line timed 3 s.
        assert_eq!(app.current_lyric(), Some("c"));
    }

    #[test]
    fn no_lyrics_when_the_setting_is_off() {
        let mut settings = Settings::default();
        settings.lyrics = false;
        let mut app = App::with_settings(0.0, settings);
        let mut media = session(Playback::Playing);
        media.length_us = 20_000_000;
        app.set_media(Some(media));
        assert!(app.take_lyrics_request().is_none());
    }

    #[test]
    fn the_header_switches_to_the_music_page() {
        let mut app = app(0.0);
        app.mode = Mode::Expanded;
        let body = Rect::new(20.0, 0.0, 620.0, 324.0);
        let mut c = SkiaCanvas::new(660, 400, 1.0).unwrap();
        let header = header::layout(
            &mut c,
            header_rect(body),
            Some(PageKind::System),
            None,
            false,
        );
        app.header = Some(header);
        // The first tab is Music (`PageKind::ALL`).
        let at = header.tabs[0].center();
        assert!(app.pointer_pressed(0.0, at, (660.0, 324.0)));
        assert_eq!(app.page, PageKind::Media);
        // The card takes the player page's own height.
        app.motion.snap(Geom::new(620.0, 216.0, 36.0));
        assert_eq!(app.open_geom().h, 216.0);
    }

    #[test]
    fn the_music_page_seeks_with_the_pointer() {
        let mut app = app(0.0);
        let mut media = session(Playback::Playing);
        media.length_us = 10_000_000;
        media.position_us = 0;
        app.set_media(Some(media));
        app.mode = Mode::Expanded;
        app.page = PageKind::Media;
        let body = Rect::new(20.0, 0.0, 620.0, 216.0);
        let column = app.wants_lyrics_column();
        app.media_layout = Some(music_page::layout(body, column));
        let bar = app.media_layout.unwrap().bar;
        let at = |f: f32| Point::new(bar.x + bar.w * f, bar.center().y);
        assert!(app.pointer_pressed(0.0, at(0.4), (660.0, 324.0)));
        let held = app.seek_drag.expect("a drag began");
        assert!((held - 0.4).abs() < 0.01);
        assert!(app.pointer_moved(0.1, at(0.7)));
        let moved = app.seek_drag.expect("still dragging");
        assert!((moved - 0.7).abs() < 0.01);
        assert!(app.pointer_released(0.2));
        assert_eq!(app.seek_drag, None);
        assert!(
            (app.media_position(0.2) - 7_000_000).abs() <= 2,
            "the bar moved the player: {}",
            app.media_position(0.2)
        );
    }

    #[test]
    fn a_transient_reading_keeps_the_tracks_length() {
        let mut app = app(0.0);
        let mut media = session(Playback::Playing);
        media.length_us = 205_000_000;
        media.position_us = 0;
        app.set_media(Some(media));
        // The player re-announces the same track with no length for a moment.
        let mut churn = session(Playback::Playing);
        churn.length_us = 0;
        app.set_media(Some(churn));
        assert_eq!(app.media.as_ref().unwrap().length_us, 205_000_000);
        assert!(app.timeline.has_duration(), "the timeline keeps it too");
        assert!(app.media_position(2.0) > 0, "the bar keeps moving");
    }

    #[test]
    fn a_new_track_does_not_inherit_the_old_length() {
        let mut app = app(0.0);
        let mut media = session(Playback::Playing);
        media.length_us = 205_000_000;
        app.set_media(Some(media));
        let mut next = session(Playback::Playing);
        next.title = "Another Song".into();
        next.length_us = 0;
        app.set_media(Some(next));
        assert_eq!(app.media.as_ref().unwrap().length_us, 0);
    }

    #[test]
    fn a_stale_position_after_a_seek_keeps_the_bar_where_it_went() {
        let mut app = app(0.0);
        let mut media = session(Playback::Playing);
        media.length_us = 10_000_000;
        media.position_us = 0;
        app.set_media(Some(media));
        app.mode = Mode::Expanded;
        app.page = PageKind::Media;
        let body = Rect::new(20.0, 0.0, 620.0, 216.0);
        let column = app.wants_lyrics_column();
        app.media_layout = Some(music_page::layout(body, column));
        let bar = app.media_layout.unwrap().bar;
        app.pointer_pressed(
            0.0,
            Point::new(bar.x + bar.w * 0.5, bar.center().y),
            (660.0, 324.0),
        );
        app.pointer_released(0.1);
        assert_eq!(app.media_position(0.1), 5_000_000);
        // The player still reports the pre-seek spot for a moment (the
        // platform ticks before it hands a reading over).
        app.tick(0.1);
        let mut stale = session(Playback::Playing);
        stale.length_us = 10_000_000;
        stale.position_us = 0;
        app.set_media(Some(stale));
        assert_eq!(
            app.media_position(0.1),
            5_000_000,
            "the bar does not jump back to the old spot"
        );
    }

    #[test]
    fn the_position_carries_on_while_playing() {
        let mut app = app(0.0);
        let mut media = session(Playback::Playing);
        media.position_us = 5_000_000;
        media.length_us = 20_000_000;
        app.set_media(Some(media));
        assert_eq!(app.media_position(0.0), 5_000_000);
        assert_eq!(app.media_position(2.0), 7_000_000);
        let mut paused = session(Playback::Paused);
        paused.position_us = 5_000_000;
        paused.length_us = 20_000_000;
        app.set_media(Some(paused));
        assert_eq!(app.media_position(3.0), 5_000_000, "a pause stands still");
    }

    #[test]
    fn the_open_card_draws_its_page() {
        let mut app = app(0.0);
        app.mode = Mode::Expanded;
        app.motion.snap(app.open_geom());
        app.motion.set_visible(true);
        for _ in 0..120 {
            app.motion.step(1.0 / 60.0);
        }

        let (w, h) = (660u32, 324u32);
        let mut c = SkiaCanvas::new(w, h, 1.0).unwrap();
        app.draw(&mut c, (w as f32, h as f32), None);

        let bright = c.pixmap().pixels().iter().enumerate().any(|(i, p)| {
            let x = (i as u32) % w;
            let y = (i as u32) / w;
            y < 50 && x > 38 && x < 622 && p.red() > 200 && p.alpha() > 200
        });
        assert!(bright, "the header should carry the page title");
    }

    #[test]
    fn an_open_island_takes_the_whole_panel_and_its_margin() {
        let mut app = app(0.0);
        app.pointer_entered(0.0);
        app.tick(1.0);
        for i in 0..240 {
            app.tick(1.0 + i as f64 / 60.0);
        }
        let m = app.mask((660.0, card_height(PageKind::System)));
        assert!(m.rect.is_some() && m.notch.is_none());
        assert!(m.contains(notch_core::geom::Point::new(10.0, 10.0)));
    }

    fn two_chips() -> system::Data {
        system::Data {
            cpu: Some(notch_core::data::cpu::Usage {
                load: 0.1,
                user: 0.0,
                system: 0.1,
                cores: Vec::new(),
            }),
            mem: Some(notch_core::data::mem::Reading {
                total: 100,
                available: 50,
                ..Default::default()
            }),
            ..Default::default()
        }
    }

    #[test]
    fn a_press_picks_the_chip_under_it_and_a_press_on_the_margin_closes() {
        let mut app = app(0.0);
        app.stats = two_chips();
        app.mode = Mode::Expanded;
        let surface = (660.0, card_height(PageKind::System));

        let body = body_rect(app.open_geom(), surface.0);
        let content = notch_ui::pages::content_rect(body);
        let strip = Rect::new(content.x, content.y, content.w, 40.0);
        let rects = system::chip_rects(strip, 2);

        assert!(app.pointer_pressed(1.0, rects[1].center(), surface));
        assert_eq!(app.selected, system::Module::Memory);

        // On the shoulder margin, outside the body: the card closes.
        assert!(app.pointer_pressed(2.0, Point::new(10.0, 100.0), surface));
        assert_eq!(app.mode, Mode::Idle);
    }

    #[test]
    fn a_closed_island_ignores_a_press() {
        let mut app = app(0.0);
        assert!(!app.pointer_pressed(0.0, Point::new(330.0, 10.0), (660.0, 324.0)));
        assert_eq!(app.mode, Mode::Idle);
    }

    #[test]
    fn the_page_draws_while_the_card_is_still_growing() {
        let mut app = app(0.0);
        app.set_stats(two_chips());
        app.pointer_entered(0.0);
        app.tick(0.25);
        for i in 0..16 {
            app.tick(0.25 + i as f64 / 60.0);
        }
        assert_eq!(app.mode, Mode::Expanded);
        assert!(!app.motion.size_settled(), "still growing");

        let body = body_rect(app.motion.geom(), 660.0);
        let (w, h) = (660u32, 324u32);
        let mut c = SkiaCanvas::new(w, h, 1.0).unwrap();
        app.draw(&mut c, (w as f32, h as f32), None);
        let ink = c
            .pixmap()
            .pixels()
            .iter()
            .enumerate()
            .filter(|(i, p)| {
                let x = (*i as u32) % w;
                let y = (*i as u32) / w;
                body.contains(Point::new(x as f32, y as f32)) && p.red() > 60 && p.alpha() > 60
            })
            .count();
        assert!(ink > 10, "the page should show while the card grows: {ink}");
    }

    fn fixed_clock() -> Local {
        Local {
            year: 2026,
            month: 10,
            day: 24,
            hour: 13,
            minute: 57,
        }
    }

    fn bright(c: &SkiaCanvas, w: u32, x0: u32, x1: u32, y0: u32, y1: u32) -> bool {
        c.pixmap().pixels().iter().enumerate().any(|(i, p)| {
            let x = i as u32 % w;
            let y = i as u32 / w;
            (x0..x1).contains(&x) && (y0..y1).contains(&y) && p.red() > 200 && p.alpha() > 200
        })
    }

    #[test]
    fn the_pill_widens_for_a_twelve_hour_clock() {
        let mut app = App::with_settings(0.0, Settings::with_theme(Theme::Pill));
        app.set_battery(Some((90, false)), 0.0);
        assert_eq!(app.rest_geom().w, 152.0, "24 h with a battery");
        app.settings.use_24h = false;
        assert_eq!(app.rest_geom().w, 180.0, "12 h with a battery");
        app.set_battery(None, 0.0);
        assert_eq!(app.rest_geom().w, 104.0, "12 h alone");
        app.settings.use_24h = true;
        assert_eq!(app.rest_geom().w, 84.0, "24 h alone");
    }

    #[test]
    fn the_resting_pill_shows_the_clock() {
        let mut app = app(0.0);
        app.clock = Some(fixed_clock());
        let (w, h) = (660u32, 324u32);
        let mut c = SkiaCanvas::new(w, h, 1.0).unwrap();
        app.draw(&mut c, (w as f32, h as f32), None);
        // The 84-wide pill is centred: "13:57" sits around x 313..347, y 8..22.
        assert!(bright(&c, w, 300, 360, 4, 26), "the pill clock is drawn");
        // And nothing else: the surface's far side stays clear.
        assert!(!bright(&c, w, 400, 660, 0, 324), "no page while resting");
    }

    #[test]
    fn diorama_rests_as_its_picture() {
        let mut app = App::with_settings(0.0, Settings::with_theme(Theme::Diorama));
        app.clock = Some(fixed_clock());
        let (w, h) = (660u32, 352u32);
        let mut c = SkiaCanvas::new(w, h, 1.0).unwrap();
        app.draw(&mut c, (w as f32, h as f32), None);
        // The 190-wide pill is centred (x 235..425); its sky is light by day.
        let bright = c.pixmap().pixels().iter().enumerate().any(|(i, p)| {
            let x = i as u32 % w;
            let y = i as u32 / w;
            (260..400).contains(&x)
                && (12..24).contains(&y)
                && p.red() as u32 + p.green() as u32 + p.blue() as u32 > 300
        });
        assert!(bright, "the picture's day sky");
        // And the island ends at 190 DIP: the far side of the surface is clear.
        let far = c.pixmap().pixels()[(60 * w + 80) as usize];
        assert_eq!(far.alpha(), 0);
    }

    #[test]
    fn the_open_header_shows_the_tab_and_the_clock() {
        let mut app = app(0.0);
        app.clock = Some(fixed_clock());
        app.mode = Mode::Expanded;
        app.motion.snap(app.open_geom());
        app.motion.set_visible(true);
        for _ in 0..120 {
            app.motion.step(1.0 / 60.0);
        }
        let (w, h) = (660u32, 324u32);
        let mut c = SkiaCanvas::new(w, h, 1.0).unwrap();
        app.draw(&mut c, (w as f32, h as f32), None);
        // The System tab is lit wherever it sits in the row now.
        let layout = app.header.expect("header layout");
        let system = PageKind::ALL
            .iter()
            .position(|page| *page == PageKind::System)
            .expect("System is a tab");
        let tab = layout.tabs[system];
        assert!(
            bright(
                &c,
                w,
                tab.x.floor() as u32,
                tab.right().ceil() as u32,
                tab.y.floor() as u32,
                tab.bottom().ceil() as u32
            ),
            "the System tab"
        );
        assert!(bright(&c, w, 560, 628, 6, 44), "the clock on the right");
    }

    #[test]
    fn a_full_minute_spans_the_whole_usage_chart() {
        let mut app = classic(0.0);
        app.mode = Mode::Expanded;
        app.motion.snap(app.open_geom());
        app.motion.set_visible(true);
        for _ in 0..120 {
            app.motion.step(1.0 / 60.0);
        }
        let sample = system::Data {
            cpu: Some(notch_core::data::cpu::Usage {
                load: 0.5,
                user: 0.25,
                system: 0.25,
                cores: vec![0.5; 4],
            }),
            ..Default::default()
        };
        let mut data = sample.clone();
        for _ in 0..system::history::HISTORY_LEN {
            data.history.push(&sample);
        }
        app.set_stats(data);

        let (w, h) = (660u32, 324u32);
        let mut c = SkiaCanvas::new(w, h, 1.0).unwrap();
        app.draw(&mut c, (w as f32, h as f32), None);

        // The mid column's chart box: x 236..434, y 120..226; a constant 50 %
        // line sits across its middle. Blue ink must reach both ends.
        let blue_at = |x: u32| {
            (160..185).any(|y| {
                let p = c.pixmap().pixels()[(y * w + x) as usize];
                p.blue() > 180 && p.alpha() > 180
            })
        };
        assert!(blue_at(238), "line starts at the chart's left edge");
        assert!(blue_at(432), "line reaches the right edge");
        // And the area under it is filled, not just a stroke.
        let filled = (180..220).any(|y| {
            let p = c.pixmap().pixels()[(y * w + 300) as usize];
            p.blue() > 20 && p.alpha() > 20
        });
        assert!(filled, "the gradient area should be under the line");
    }

    #[test]
    fn the_diorama_card_turns_cream_by_day_and_indigo_at_night() {
        let mut app = App::with_settings(0.0, Settings::with_theme(Theme::Diorama));
        app.mode = Mode::Expanded;
        app.motion.snap(app.open_geom());
        app.motion.set_visible(true);
        for _ in 0..120 {
            app.motion.step(1.0 / 60.0);
        }
        app.clock = Some(Local {
            hour: 12,
            minute: 0,
            ..Local::default()
        });
        app.advance_ball(0.0);
        let (w, h) = (660u32, 324u32);
        let mut c = SkiaCanvas::new(w, h, 1.0).unwrap();
        app.draw(&mut c, (w as f32, h as f32), None);
        let day = c.pixmap().pixels()[(200 * w + 600) as usize];
        assert_eq!((day.red(), day.green(), day.blue()), (0xF8, 0xF3, 0xE7));

        app.clock = Some(Local {
            hour: 22,
            minute: 0,
            ..Local::default()
        });
        app.advance_ball(10.0);
        let mut c = SkiaCanvas::new(w, h, 1.0).unwrap();
        app.draw(&mut c, (w as f32, h as f32), None);
        let night = c.pixmap().pixels()[(200 * w + 600) as usize];
        assert_eq!(
            (night.red(), night.green(), night.blue()),
            (0x1B, 0x1D, 0x40)
        );
    }

    #[test]
    fn the_ball_sets_off_when_the_sun_sets() {
        let mut app = App::with_settings(0.0, Settings::with_theme(Theme::Diorama));
        app.clock = Some(Local {
            hour: 17,
            minute: 59,
            ..Local::default()
        });
        app.advance_ball(0.0);
        assert_eq!((app.ball_lens, app.ball_rolling), (0.0, false));
        app.clock = Some(Local {
            hour: 18,
            minute: 0,
            ..Local::default()
        });
        app.advance_ball(1.0);
        assert!(app.ball_rolling, "sunset sets the ball off");
        app.advance_ball(1.0 + BALL_ROLL / 2.0);
        assert!((app.ball_lens - 0.5).abs() < 0.01, "{}", app.ball_lens);
        app.advance_ball(1.0 + BALL_ROLL);
        assert_eq!((app.ball_lens, app.ball_rolling), (1.0, false));
    }

    #[test]
    fn the_ball_can_be_slid_by_hand_and_keeps_that_side() {
        let mut app = App::with_settings(0.0, Settings::with_theme(Theme::Diorama));
        app.clock = Some(Local {
            hour: 12,
            minute: 0,
            ..Local::default()
        });
        app.advance_ball(0.0);
        let surface = (400.0, 60.0);
        let body = body_rect(app.rest_geom(), surface.0);
        let ball = ball_rect(body, 0.0);
        assert!(app.pointer_pressed(1.0, ball.center(), surface));
        // Drag it to the tree.
        let travel = (body.w - body.h).max(1.0);
        app.pointer_moved(1.1, Point::new(ball.center().x + travel, ball.center().y));
        assert!((app.ball_lens - 1.0).abs() < 0.001);
        app.pointer_released(1.2);
        assert_eq!(app.left.map(|(night, _)| night), Some(true));
        // The throw finishes on the tree, and the side stays while it holds.
        app.advance_ball(2.0);
        assert_eq!((app.ball_lens, app.ball_rolling), (1.0, false));
        assert!(app.night());
        assert!(!app.look().light, "the island takes its night look");
    }

    #[test]
    fn the_ball_rolls_from_one_end_to_the_other() {
        let ball = Ball {
            from: 0.0,
            to: 1.0,
            t0: 100.0,
            dur: BALL_ROLL,
            hand: None,
            thrown: false,
        };
        assert_eq!(ball.at(100.0), (0.0, true));
        let (mid, rolling) = ball.at(100.0 + BALL_ROLL / 2.0);
        assert!((mid - 0.5).abs() < 1e-4 && rolling);
        assert_eq!(ball.at(100.0 + BALL_ROLL), (1.0, false));
    }

    #[test]
    fn ime_composes_in_the_focused_task_field_and_commits() {
        let mut app = app(0.0);
        app.show_tasks_page(0.0);
        app.tasks_focus = true;
        assert_eq!(app.ime_target(), Some(ImeField::Tasks));
        assert!(app.ime_set_preedit("にほん", 3, 6));
        assert_eq!(app.tasks_field.preedit(), "にほん");
        assert!(!app.key_pressed(&key(Keysym::a, Some("a")), false));
        assert_eq!(app.tasks_field.text(), "");
        let (text, cursor, anchor) = app.ime_surrounding().unwrap();
        assert_eq!((text.as_str(), cursor, anchor), ("", 0, 0));
        let rect = app.ime_cursor_rect((620.0, 400.0)).unwrap();
        assert!(rect.w > 0.0 && rect.h > 0.0);
        assert!(app.ime_clear_preedit());
        assert!(app.ime_commit("日本"));
        assert_eq!(app.tasks_field.text(), "日本");
        assert!(app.ime_delete_surrounding(3, 0));
        assert_eq!(app.tasks_field.text(), "日");
        app.mode = Mode::Idle;
        assert_eq!(app.ime_target(), None);
        assert!(!app.ime_commit("x"));
        assert!(!app.ime_set_preedit("x", -1, -1));
    }

    #[test]
    fn ime_targets_the_downloads_field_and_keeps_its_surrounding() {
        let mut app = app(0.0);
        app.show_downloads_page(0.0);
        app.downloads.focus = true;
        assert_eq!(app.ime_target(), Some(ImeField::Downloads));
        app.downloads.field.set_text("https://e.test/日本");
        let (text, cursor, anchor) = app.ime_surrounding().unwrap();
        assert_eq!(text, "https://e.test/日本");
        assert_eq!(cursor as usize, text.len());
        assert_eq!(anchor, cursor);
        let rect = app.ime_cursor_rect((620.0, 400.0)).unwrap();
        assert!(rect.w > 0.0 && rect.h > 0.0);
        assert!(app.ime_delete_surrounding(3, 0));
        assert_eq!(app.downloads.field.text(), "https://e.test/日");
    }

    #[test]
    fn ime_surrounding_stays_within_the_protocol_limit() {
        let mut app = app(0.0);
        app.show_downloads_page(0.0);
        app.downloads.focus = true;
        let long = "é".repeat(2050);
        app.downloads.field.set_text(&long);
        let (text, cursor, _) = app.ime_surrounding().unwrap();
        assert!(text.len() <= 4000);
        assert!(cursor >= 0);
        assert!(text.is_char_boundary(cursor as usize));
    }
}
