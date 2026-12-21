//! The Wayland layer: one overlay layer-surface, a software buffer, a frame
//! callback only while something moves, and the input region taken from the
//! same hit test the island draws with.
//!
//! This is the third backend of the same contract the reference implements
//! twice (Win32 and AppKit): create, place, show, click-through, frame,
//! redraw, pointer. Nothing here decides what the island looks like.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Rc;
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use notch_core::geom::{Point, Rect};
use notch_render::text::Text;
use notch_render::SkiaCanvas;
use notch_ui::island::{input_rows, HIT_MARGIN, SHOULDER};
use notch_ui::pages::settings as settings_page;
use notch_ui::pages::window as settings_window;
use notch_ui::pages::{card_height, PageKind};
use notch_ui::themes::{glass, Theme};

use crate::services::addons;
use crate::services::adzan::{self, AdzanService};
use crate::services::bluetooth::{self, BluetoothService};
use crate::services::downloader;
use crate::services::fan::{self, FanService};
use crate::services::fullscreen;
use crate::services::geocode::{self, GeocodeService};
use crate::services::lyrics::{self, LyricsService};
use crate::services::markets::{self as markets_service, MarketsService};
use crate::services::media::{self, MediaService};
use crate::services::meter::{self, MeterService};
use crate::services::notifications::{self, NotificationService};
use crate::services::processes::{self, ProcessService};
use crate::services::store;
use crate::services::tray::{self, TrayHandle};
use crate::services::trayhost;
use crate::services::volume::{self, VolumeService};
use smithay_client_toolkit::reexports::calloop::{
    self,
    timer::{TimeoutAction, Timer},
};
use smithay_client_toolkit::reexports::calloop_wayland_source::WaylandSource;
use std::io::Write;

use smithay_client_toolkit::dispatch2::Dispatch2;
use smithay_client_toolkit::reexports::protocols_wlr::screencopy::v1::client::{
    zwlr_screencopy_frame_v1::{self, ZwlrScreencopyFrameV1},
    zwlr_screencopy_manager_v1::ZwlrScreencopyManagerV1,
};
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState, FrameCallbackData, Region},
    data_device_manager::{
        data_device::{DataDevice, DataDeviceHandler},
        data_offer::{DataOfferHandler, DragOffer},
        data_source::{DataSourceHandler, DragSource},
        DataDeviceManagerState, WritePipe,
    },
    output::{OutputHandler, OutputState},
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    seat::{
        keyboard::{KeyEvent, KeyboardHandler, Modifiers, RawModifiers},
        pointer::{PointerEvent, PointerEventKind, PointerHandler},
        Capability, SeatHandler, SeatState,
    },
    shell::{
        wlr_layer::{
            Anchor, KeyboardInteractivity, Layer, LayerShell, LayerShellHandler, LayerSurface,
            LayerSurfaceConfigure,
        },
        xdg::{
            window::{Window, WindowConfigure, WindowDecorations, WindowHandler},
            XdgShell,
        },
        WaylandSurface,
    },
    shm::{
        raw::RawPool,
        slot::{Buffer, SlotPool},
        Shm, ShmHandler,
    },
};
use wayland_client::{
    globals::registry_queue_init,
    protocol::{
        wl_buffer, wl_data_device::WlDataDevice, wl_data_device_manager::DndAction,
        wl_data_source::WlDataSource, wl_keyboard, wl_output, wl_pointer, wl_seat, wl_shm,
        wl_surface,
    },
    Connection, Proxy, QueueHandle, WEnum,
};

use crate::app::{AddonRequest, App, ImeField};
use crate::services::stats::Stats;
use wayland_protocols::wp::text_input::zv3::client::{
    zwp_text_input_manager_v3::{self, ZwpTextInputManagerV3},
    zwp_text_input_v3::{self, ChangeCause, ContentHint, ContentPurpose, ZwpTextInputV3},
};

/// The surface is made for the open card plus its margins once, so growing is
/// a drawing change and never a resize. A floating theme adds its gap and the
/// room its shadow needs below.
fn surface(theme: Theme, width: f32) -> (f32, f32) {
    (
        width + 2.0 * (SHOULDER + HIT_MARGIN),
        theme.top_gap()
            + card_height(PageKind::System)
            + notch_ui::activities::NOTICE_H
            + theme.margin(),
    )
}

/// `BTN_LEFT` from the Linux input event codes.
const BTN_LEFT: u32 = 0x110;

pub fn run(
    open_settings: bool,
    open_tray: bool,
    open_downloads: bool,
    open_focus: bool,
    open_tasks: bool,
    open_prayer: bool,
    download: Option<String>,
) -> Result<(), String> {
    let conn = Connection::connect_to_env().map_err(|e| format!("connect: {e}"))?;
    let (globals, queue) = registry_queue_init(&conn).map_err(|e| format!("registry: {e}"))?;
    let qh = queue.handle();

    // The loop lives for the whole process; leaking it lets `Platform` hold a
    // handle to insert and remove the one-second timer.
    let event_loop: &'static mut calloop::EventLoop<'static, Platform> = Box::leak(Box::new(
        calloop::EventLoop::try_new().map_err(|e| e.to_string())?,
    ));
    let handle = event_loop.handle();
    let signal = event_loop.get_signal();
    // Block SIGTERM/SIGINT before any thread is spawned: every worker inherits
    // the mask, the signalfd below receives them, and the loop stops normally
    // (which drops the volume watcher's child instead of orphaning it).
    let signals = calloop::signals::Signals::new(&[
        calloop::signals::Signal::SIGTERM,
        calloop::signals::Signal::SIGINT,
    ])
    .map_err(|e| format!("signals: {e}"))?;
    WaylandSource::new(conn, queue)
        .insert(handle.clone())
        .map_err(|e| format!("wayland source: {e}"))?;

    let (settings, outcome) = store::load();
    let writable = outcome.writable();
    let compositor =
        CompositorState::bind(&globals, &qh).map_err(|e| format!("compositor: {e}"))?;
    let layer_shell = LayerShell::bind(&globals, &qh).map_err(|e| format!("layer shell: {e}"))?;
    let shm = Shm::bind(&globals, &qh).map_err(|e| format!("wl_shm: {e}"))?;
    // The Settings window needs a desktop window; a compositor without
    // xdg-shell keeps the island's own advanced page instead.
    let xdg = XdgShell::bind(&globals, &qh).ok();

    let data_device_manager = DataDeviceManagerState::bind(&globals, &qh).ok();
    let text_input_manager = globals
        .bind::<ZwpTextInputManagerV3, _, ()>(&qh, 1..=2, ())
        .ok();
    let outputs = OutputState::new(&globals, &qh);
    // The Glass theme frosts its own copy of the screen; a compositor without
    // wlr-screencopy keeps the see-through tint.
    let screencopy = globals
        .bind::<ZwlrScreencopyManagerV1, _, ()>(&qh, 1..=3, ())
        .ok();

    // Three buffers: the compositor may still hold the last one while the next
    // frame is drawn, and with a single slot `create_buffer` would fail and the
    // frame would be dropped.

    let started = Instant::now();
    let mut stats = Stats::default();
    stats.seed();
    let (addon_tx, addon_rx) = addons::start();
    let _ = handle
        .clone()
        .insert_source(addon_rx, |event, _, platform: &mut Platform| {
            if let calloop::channel::Event::Msg(addons::Event::Installed { id, result }) = event {
                platform.addon_event(id, result);
            }
        });
    let mut app = App::with_settings(0.0, settings);
    app.set_battery(stats.battery_state(), 0.0);
    app.set_focus_sessions(store::load_focus());
    if let Some((snapshot, elapsed)) = store::load_focus_state() {
        app.restore_focus_state(snapshot, elapsed, 0.0);
    }
    app.set_tasks(store::load_tasks());
    app.set_markets(store::load_markets());
    let mut addon_job = None;
    let mut addon_next_id = 1u64;
    if app.settings().addon_on(notch_core::addons::PRAYER_TIMES.id) {
        if let Some(list) = crate::services::addons::load_places(&notch_core::addons::PRAYER_TIMES)
        {
            app.set_prayer_places(list);
        } else {
            app.prayer_addon_pending();
            addon_job = Some(addon_next_id);
            addons::install_async(addon_next_id, addon_tx.clone());
            addon_next_id += 1;
        }
    }

    // The sink's level, once now and then only when it changes (the service
    // blocks on WirePlumber/PulseAudio's own events; nothing polls).
    let (media_service, media_rx) = media::start();
    let _ = handle
        .clone()
        .insert_source(media_rx, |event, _, platform: &mut Platform| {
            if let calloop::channel::Event::Msg(session) = event {
                // Tick first: the grace and the peek run from the clock the
                // reading arrives on, not from the frame before it.
                let now = platform.now();
                platform.app.tick(now);
                if platform.app.set_media(session) {
                    if let Some(query) = platform.app.take_lyrics_request() {
                        platform.lyrics.request(query);
                    }
                    platform.schedule_wake();
                    let qh = platform.qh.clone();
                    platform.tick_and_redraw(&qh);
                }
            }
        });

    let (markets_service, markets_rx) = markets_service::start();
    let _ = handle
        .clone()
        .insert_source(markets_rx, |event, _, platform: &mut Platform| {
            if let calloop::channel::Event::Msg(event) = event {
                if platform.app.markets_event(event) {
                    platform.schedule_wake();
                    let qh = platform.qh.clone();
                    platform.tick_and_redraw(&qh);
                }
            }
        });

    let (geocode_service, geocode_rx) = geocode::start();
    let _ = handle
        .clone()
        .insert_source(geocode_rx, |event, _, platform: &mut Platform| {
            if let calloop::channel::Event::Msg(event) = event {
                if platform.app.set_geocode_result(event) {
                    platform.schedule_wake();
                    let qh = platform.qh.clone();
                    platform.tick_and_redraw(&qh);
                }
            }
        });

    let (adzan_service, adzan_rx) = adzan::start();
    let _ = handle
        .clone()
        .insert_source(adzan_rx, |event, _, platform: &mut Platform| {
            if let calloop::channel::Event::Msg(adzan::Event::Ended(id)) = event {
                if platform.adzan.finished(id) {
                    let now = platform.now();
                    platform.app.adzan_ended(now);
                    platform.schedule_wake();
                }
            }
        });

    // The first NVML call costs about twenty milliseconds; off the UI thread
    // the open never stalls on it.
    let (meter_service, meter_rx) = meter::start();
    let _ = handle
        .clone()
        .insert_source(meter_rx, |event, _, platform: &mut Platform| {
            if let calloop::channel::Event::Msg(reading) = event {
                platform.stats.set_meter(reading.gpu, reading.power_w);
                if platform.app.is_open() {
                    platform.app.set_stats(platform.stats.data());
                    let qh = platform.qh.clone();
                    platform.tick_and_redraw(&qh);
                }
            }
        });

    // Reading every process costs ten to eighteen milliseconds; done here it
    // hitched the island once a second while the System page was open.
    let (process_service, process_rx) = processes::start();
    let _ = handle
        .clone()
        .insert_source(process_rx, |event, _, platform: &mut Platform| {
            if let calloop::channel::Event::Msg(reading) = event {
                platform.stats.set_processes(
                    reading.cpu,
                    reading.mem,
                    reading.io,
                    reading.io_sampled,
                );
                if platform.app.is_open() {
                    platform.app.set_stats(platform.stats.data());
                    let qh = platform.qh.clone();
                    platform.tick_and_redraw(&qh);
                }
            }
        });

    let mut notification_server = None;
    if app.settings().notifications {
        if let notifications::Started::Serving(service, rx) = notifications::start() {
            notification_server = Some(service);
            let _ = handle
                .clone()
                .insert_source(rx, |event, _, platform: &mut Platform| {
                    if let calloop::channel::Event::Msg(event) = event {
                        let now = platform.now();
                        let changed = match event {
                            notifications::Event::Show(mut notice, extras, timeout) => {
                                // A hint naming a desktop file that is not
                                // installed must not offer a tap that cannot
                                // start anything.
                                if notice
                                    .launch
                                    .as_deref()
                                    .is_some_and(|id| !desktop_entry_exists(id))
                                {
                                    notice.launch = None;
                                }
                                platform.app.set_notice_extras(
                                    extras.image,
                                    extras.action,
                                    extras.icon,
                                );
                                platform.app.set_notice(*notice, timeout, now)
                            }
                            notifications::Event::Close(id) => platform.app.close_notice(id),
                        };
                        if changed {
                            platform.schedule_wake();
                            let qh = platform.qh.clone();
                            platform.tick_and_redraw(&qh);
                        }
                    }
                });
        }
    }
    app.set_launcher(launcher_available());

    // The tray item and its menu. The connection is made (and retried) on the
    // service's own thread; the app only writes the checked state.
    let (tray_handle, tray_rx) = tray::start();
    let _ = handle
        .clone()
        .insert_source(tray_rx, |event, _, platform: &mut Platform| {
            if let calloop::channel::Event::Msg(action) = event {
                platform.on_tray(action);
            }
        });

    // The other direction: notch as a host for the tray items waybar lists.
    let (tray_host, tray_host_rx) = trayhost::start();
    let _ = handle
        .clone()
        .insert_source(tray_host_rx, |event, _, platform: &mut Platform| {
            if let calloop::channel::Event::Msg(event) = event {
                let changed = match event {
                    trayhost::Event::Items(items) => platform.app.set_tray_items(items),
                    trayhost::Event::Changed => {
                        platform.app.tray_changed();
                        platform.drain_requests();
                        false
                    }
                    trayhost::Event::Menu {
                        service,
                        menu,
                        parent,
                        rows,
                    } => platform.app.set_tray_menu(service, menu, parent, rows),
                };
                if changed {
                    let qh = platform.qh.clone();
                    platform.tick_and_redraw(&qh);
                }
            }
        });

    // yt-dlp for the Downloads page: one worker, a process per download.
    let (download_host, download_rx) = downloader::start();
    let _ = handle
        .clone()
        .insert_source(download_rx, |event, _, platform: &mut Platform| {
            if let calloop::channel::Event::Msg(event) = event {
                if platform.app.download_event(event) {
                    let qh = platform.qh.clone();
                    platform.tick_and_redraw(&qh);
                }
            }
        });

    let (lyrics_service, lyrics_rx) = lyrics::start();
    let _ = handle
        .clone()
        .insert_source(lyrics_rx, |event, _, platform: &mut Platform| {
            if let calloop::channel::Event::Msg(result) = event {
                if platform.app.set_lyrics(result) {
                    let qh = platform.qh.clone();
                    platform.tick_and_redraw(&qh);
                }
            }
        });

    // Fan presets through the machine's helper; `None` when it is absent.
    let fan_service = fan::start();

    // Bluetooth pop-ups. `None` when BlueZ is not on the bus; the app then
    // runs without them.
    let (bluetooth_service, bluetooth_rx) = match bluetooth::start() {
        Some((service, rx)) => (Some(service), Some(rx)),
        None => (None, None),
    };
    if let Some(rx) = bluetooth_rx {
        let _ = handle
            .clone()
            .insert_source(rx, |event, _, platform: &mut Platform| {
                if let calloop::channel::Event::Msg(device) = event {
                    let now = platform.now();
                    platform.app.set_bluetooth(device, now);
                    platform.schedule_wake();
                    let qh = platform.qh.clone();
                    platform.tick_and_redraw(&qh);
                }
            });
    }

    let (volume_service, volume_rx, initial_volume) = volume::start();
    if let Some(volume) = initial_volume {
        app.set_volume(volume, 0.0);
    }
    let _ = handle
        .clone()
        .insert_source(volume_rx, |event, _, platform: &mut Platform| {
            if let calloop::channel::Event::Msg(volume) = event {
                let now = platform.now();
                platform.app.set_volume(volume, now);
                platform.schedule_wake();
                let qh = platform.qh.clone();
                platform.tick_and_redraw(&qh);
            }
        });

    // One cheap reading a second, always: a CPU load needs two samples, and
    // with the meter alive only while the card is open, every open spent a
    // second without a CPU line.
    let timer = Timer::from_duration(Duration::from_secs(1));
    let _ = handle
        .clone()
        .insert_source(timer, |_, _, platform: &mut Platform| {
            platform.on_timer();
            TimeoutAction::ToDuration(Duration::from_secs(1))
        });
    let mut platform = Platform {
        registry: RegistryState::new(&globals),
        seats: SeatState::new(&globals, &qh),
        outputs,
        shm,
        compositor,
        xdg,
        layer_shell,
        views: Vec::new(),
        next_view_id: 1,
        hovered_views: BTreeSet::new(),
        leave_seq: 0,
        keyboard_view: None,
        keyboard_leave_seq: 0,
        settings_window: None,
        adzan: adzan_service,
        geocoder: geocode_service,
        markets: markets_service,
        addon_tx,
        addon_job,
        addon_next_id,
        media: media_service,
        processes: process_service,
        meter: meter_service,
        lyrics: lyrics_service,
        notifications: notification_server,
        ime: text_input_manager.map(Ime::new),
        tray: Some(tray_handle),
        tray_host,
        downloads: download_host,
        _bluetooth: bluetooth_service,
        fan: fan_service,
        text: Rc::new(RefCell::new(Text::new())),
        _volume: volume_service,
        pointer: None,
        keyboard: None,
        ctrl_held: false,
        data_device_manager,
        data_device: None,
        drag_source: None,
        drag_path: None,
        last_press_serial: 0,
        screencopy,
        app,
        last_frame_time: 0,
        media_checked_at: -10.0,
        fullscreen_checked_at: -10.0,
        started,
        qh: qh.clone(),
        handle: handle.clone(),
        signal,
        stats,
        was_open: false,
        closed_unexpected: false,
        wake: None,
        writable,
    };
    platform.sync_outputs(&qh);
    platform.sync_tray();

    let _ = handle
        .clone()
        .insert_source(signals, |_, _, platform: &mut Platform| {
            platform.persist();
            platform.signal.stop();
        });

    // `--tray`: open the card on the Tray page, without a hover.
    if open_tray {
        let now = platform.now();
        platform.app.show_tray_page(now);
    }
    // `--downloads`: the same for the Downloads page.
    if open_downloads {
        let now = platform.now();
        platform.app.show_downloads_page(now);
    }
    // `--focus`: the Focus page.
    if open_focus {
        let now = platform.now();
        platform.app.show_focus_page(now);
    }
    // `--prayer`: the Prayer page (when the sholat add-on's places are loaded).
    if open_prayer {
        let now = platform.now();
        platform.app.show_prayer_page(now);
    }
    // `--tasks`: the Tasks page.
    if open_tasks {
        let now = platform.now();
        platform.app.show_tasks_page(now);
    }
    // `--download <url>`: start one at launch, on the Downloads page.
    if let Some(url) = download {
        platform.app.start_download(url);
    }

    // `--settings`: open the Settings window with the island, instead of
    // waiting for the gear and the Advanced row.
    if open_settings {
        let qh = platform.qh.clone();
        // The first draw waits for the compositor's configure: a buffer
        // attached before it is a protocol error.
        platform.open_settings_window(&qh);
    }

    // `None` here is a busy loop in calloop 0.14 (it polls with a zero
    // timeout); an hour is the "block until something happens" we want, and
    // the reading timer still fires on its own one-second deadline.
    let result = event_loop.run(Some(Duration::from_secs(3600)), &mut platform, |_| {});
    if result.is_ok() && platform.closed_unexpected {
        return Err("layer surface closed by compositor".into());
    }
    // A guarded stop (or an error) still keeps the song's place.
    result.map_err(|e| format!("dispatch: {e}"))
}

fn capture_x(output_logical_w: f32, surface_w: f32) -> i32 {
    ((output_logical_w - surface_w) / 2.0).round() as i32
}

fn capture_len(height: u32, stride: u32) -> usize {
    height as usize * stride as usize
}

fn min_screen(sizes: impl Iterator<Item = (f32, f32)>) -> Option<(f32, f32)> {
    let mut min: Option<(f32, f32)> = None;
    for (w, h) in sizes {
        if !w.is_finite() || !h.is_finite() || w <= 0.0 || h <= 0.0 {
            continue;
        }
        min = Some(match min {
            Some((mw, mh)) => (mw.min(w), mh.min(h)),
            None => (w, h),
        });
    }
    min
}

/// The screen copy in flight: the frame, and the shm pool and buffer it will
/// fill once the compositor says what size and format it wants.
struct Capture {
    frame: ZwlrScreencopyFrameV1,
    width: u32,
    height: u32,
    stride: u32,
    pool: Option<RawPool>,
    buffer: Option<wl_buffer::WlBuffer>,
}

struct Ime {
    manager: ZwpTextInputManagerV3,
    input: Option<ZwpTextInputV3>,
    entered: bool,
    surface: Option<wl_surface::WlSurface>,
    enabled: bool,
    commits: u32,
    target: Option<ImeField>,
    text: String,
    cursor: i32,
    rect: Option<(i32, i32, i32, i32)>,
    cause_from_ime: bool,
    force: bool,
    pending: ImePending,
}

impl Ime {
    fn new(manager: ZwpTextInputManagerV3) -> Self {
        Self {
            manager,
            input: None,
            entered: false,
            surface: None,
            enabled: false,
            commits: 0,
            target: None,
            text: String::new(),
            cursor: i32::MIN,
            rect: None,
            cause_from_ime: false,
            force: true,
            pending: ImePending::default(),
        }
    }
}

#[derive(Default)]
struct ImePending {
    preedit: Option<(String, i32, i32)>,
    commit: Option<String>,
    delete: Option<(u32, u32)>,
}

impl ImePending {
    fn apply(&mut self, app: &mut App) -> bool {
        if self.preedit.is_none() && self.commit.is_none() && self.delete.is_none() {
            return false;
        }
        let mut changed = app.ime_clear_preedit();
        if let Some((before, after)) = self.delete.take() {
            changed |= app.ime_delete_surrounding(before, after);
        }
        if let Some(text) = self.commit.take() {
            if !text.is_empty() {
                changed |= app.ime_commit(&text);
            }
        }
        if let Some((text, begin, end)) = self.preedit.take() {
            changed |= app.ime_set_preedit(&text, begin, end);
        }
        changed
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
struct ViewId(u64);

struct View {
    id: ViewId,
    output: wl_output::WlOutput,
    layer: LayerSurface,
    name: Option<String>,
    surf: (f32, f32),
    size: (u32, u32),
    scale: f32,
    pool: Option<SlotPool>,
    format: wl_shm::Format,
    canvas: Option<SkiaCanvas>,
    region_key: Option<(bool, bool, Option<Rect>)>,
    frame_pending: bool,
    keyboard_mode: KeyboardInteractivity,
    ready: bool,
    hidden: bool,
    cleared_for_hidden: bool,
    capture: Option<Capture>,
    capture_failed: bool,
    capture_hold: bool,
    capture_hold_at: f64,
    frost: Option<glass::Frost>,
}

struct Platform {
    registry: RegistryState,
    seats: SeatState,
    outputs: OutputState,
    shm: Shm,
    compositor: CompositorState,
    xdg: Option<XdgShell>,
    layer_shell: LayerShell,
    views: Vec<View>,
    next_view_id: u64,
    hovered_views: BTreeSet<ViewId>,
    leave_seq: u64,
    keyboard_view: Option<ViewId>,
    keyboard_leave_seq: u64,
    /// The Settings window, open while its row was pressed.
    settings_window: Option<SettingsWindow>,
    /// One font system and shaping cache for the island, its content layer
    /// and the Settings window.
    text: Rc<RefCell<Text>>,
    /// Owns the volume watcher's child and threads; dropped with the app.
    _volume: VolumeService,
    /// The BlueZ watcher (see `services::bluetooth`); `None` without BlueZ.
    _bluetooth: Option<BluetoothService>,
    /// The fan-preset helper (see `services::fan`); `None` without it.
    fan: Option<FanService>,
    /// The adzan player's process group; dropped with the app.
    adzan: AdzanService,
    /// Yahoo Finance markets worker; lazy until the Markets page opens.
    markets: MarketsService,
    /// Open-Meteo lookup worker for the city picker; dropped with the app.
    geocoder: GeocodeService,
    /// Add-on installer events and the job being awaited.
    addon_tx: calloop::channel::Sender<addons::Event>,
    addon_job: Option<u64>,
    addon_next_id: u64,
    /// The MPRIS watcher's child and thread.
    media: MediaService,
    /// The process-list sampler's thread (see `services::processes`).
    processes: ProcessService,
    /// The GPU/power reader's thread (see `services::meter`).
    meter: MeterService,
    /// The lyrics worker (one lookup at a time, cached on disk).
    lyrics: LyricsService,
    /// The session's notification server, when no other daemon owned it.
    notifications: Option<NotificationService>,
    /// The tray item's checked state, when a host was told about us.
    tray: Option<TrayHandle>,
    /// The compositor's text-input-v3 focus, when its manager exists.
    ime: Option<Ime>,
    /// Requests for the tray host worker (the items waybar lists).
    tray_host: Sender<trayhost::Request>,
    /// Requests for the yt-dlp worker (the Downloads page).
    downloads: Sender<downloader::Request>,
    pointer: Option<wl_pointer::WlPointer>,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    ctrl_held: bool,
    data_device_manager: Option<DataDeviceManagerState>,
    data_device: Option<DataDevice>,
    /// The file drag in flight; dropping the source ends it.
    drag_source: Option<DragSource>,
    drag_path: Option<String>,
    /// The press serial a drag starts from.
    last_press_serial: u32,
    screencopy: Option<ZwlrScreencopyManagerV1>,
    app: App,
    /// The compositor frame stamp of the last presented frame, 0 before the
    /// first one.
    last_frame_time: u32,
    /// When the last on-demand media read was asked for, so a player whose
    /// read fails cannot make the timer spawn one every second.
    media_checked_at: f64,
    /// When the fullscreen question was last asked (niri's IPC has no flag,
    /// so it costs a child process and is asked every two seconds).
    fullscreen_checked_at: f64,
    started: Instant,
    qh: QueueHandle<Platform>,
    /// The loop, for the one-shot wake that closes a pop-up on time.
    handle: calloop::LoopHandle<'static, Platform>,
    /// The deadline a wake is already scheduled for (one timer per moment,
    /// not one per event that mentions it).
    wake: Option<f64>,
    signal: calloop::LoopSignal,
    stats: Stats,
    /// Whether the card was open on the previous tick, to push fresh readings
    /// exactly when it opens.
    was_open: bool,
    /// The compositor closed the layer surface; a supervisor should restart us.
    closed_unexpected: bool,
    /// Whether the settings file may be replaced (a file we could not read
    /// is left alone).
    writable: bool,
}

/// The Settings window (`pages/window.rs`): a toplevel with its own buffer.
struct SettingsWindow {
    window: Window,
    pool: SlotPool,
    buffer: Option<Buffer>,
    canvas: Option<SkiaCanvas>,
    /// The compositor's configure, in physical pixels.
    physical: (u32, u32),
    section: settings_window::Section,
    first_configure: bool,
}

impl Platform {
    /// Open the Settings window (`settings_window.rs`), if the compositor has
    /// xdg-shell. `false` = it doesn't, and the island shows its own page.
    fn open_settings_window(&mut self, qh: &QueueHandle<Self>) -> bool {
        if self.settings_window.is_some() {
            return true;
        }
        let Some(xdg) = self.xdg.as_ref() else {
            eprintln!("settings window: no xdg-shell");
            return false;
        };
        let scale = self.primary_scale();
        let physical = (
            (settings_window::CARD_W * scale).round() as u32,
            (settings_window::CARD_H * scale).round() as u32,
        );
        let surface = self.compositor.create_surface(qh);
        let window = xdg.create_window(surface, WindowDecorations::ClientOnly, qh);
        window.set_title("Notch Settings");
        window.set_app_id("notch-settings");
        window.set_min_size(Some((
            settings_window::CARD_W as u32,
            settings_window::CARD_H as u32,
        )));
        // The initial commit without a buffer, so the compositor configures.
        window.commit();
        let Ok(pool) = SlotPool::new((physical.0 * physical.1 * 4) as usize, &self.shm) else {
            return false;
        };
        self.settings_window = Some(SettingsWindow {
            window,
            pool,
            buffer: None,
            canvas: None,
            physical,
            section: settings_window::Section::Appearance,
            first_configure: true,
        });
        true
    }

    /// Draw the Settings window's content into a fresh buffer and present it.
    fn draw_settings_window(&mut self, _qh: &QueueHandle<Self>) {
        let settings = self.app.settings().clone();
        let Some(section) = self.settings_window.as_ref().map(|w| w.section) else {
            return;
        };
        let scale = self.primary_scale();
        let format = self.shm_format();
        let fan_state = self.fan.as_ref().map(|service| service.state());
        let prayer_on = self.app.prayer_on();
        let installing = self.app.prayer_addon_installing();
        let error = self.app.prayer_addon_error().map(str::to_string);
        let Some(w) = self.settings_window.as_mut() else {
            return;
        };
        let (pw, ph) = w.physical;
        if pw == 0 || ph == 0 {
            return;
        }
        let stale = w
            .canvas
            .as_ref()
            .is_none_or(|c| c.pixmap().width() != pw || c.pixmap().height() != ph);
        if stale {
            w.canvas = SkiaCanvas::with_text(pw, ph, scale, Rc::clone(&self.text));
        }
        let Some(canvas) = w.canvas.as_mut() else {
            return;
        };
        canvas.clear();
        let addons = settings_window::AddonView {
            installing,
            error: error.as_deref(),
        };
        settings_window::draw(
            canvas,
            &settings,
            section,
            (pw as f32 / scale, ph as f32 / scale),
            fan_state.as_ref(),
            prayer_on,
            addons,
        );

        let stride = (pw * 4) as i32;
        let (buffer, data) = match w.pool.create_buffer(pw as i32, ph as i32, stride, format) {
            Ok(v) => v,
            Err(e) => {
                eprintln!("settings window buffer: {e}");
                return;
            }
        };
        let src = canvas.pixmap().data();
        // The slot may be a page larger than the frame; only its first
        // `height × stride` bytes are the picture.
        let data = &mut data[..src.len()];
        if format == wl_shm::Format::Abgr8888 {
            data.copy_from_slice(src);
        } else {
            for (dst, src) in data.chunks_exact_mut(4).zip(src.chunks_exact(4)) {
                dst[0] = src[2];
                dst[1] = src[1];
                dst[2] = src[0];
                dst[3] = src[3];
            }
        }
        let surface = w.window.wl_surface().clone();
        surface.damage_buffer(0, 0, pw as i32, ph as i32);
        if buffer.attach_to(&surface).is_err() {
            return;
        }
        w.window.commit();
        w.buffer = Some(buffer);
    }

    /// A press inside the Settings window: a nav row or a setting.
    fn settings_window_press(&mut self, at: Point) {
        let settings = self.app.settings().clone();
        let Some(section) = self.settings_window.as_ref().map(|w| w.section) else {
            return;
        };
        let fan_state = self.fan.as_ref().map(|service| service.state());
        let prayer_on = self.app.prayer_on();
        match settings_window::hit(&settings, section, at, fan_state.as_ref(), prayer_on) {
            Some(settings_window::Control::Section(section)) => {
                if let Some(w) = self.settings_window.as_mut() {
                    w.section = section;
                }
            }
            Some(settings_window::Control::Setting(control)) => {
                self.app.apply_control(control);
                if let Some(query) = self.app.take_lyrics_request() {
                    self.lyrics.request(query);
                }
            }
            Some(settings_window::Control::Fan(preset)) => {
                if let Some(service) = &self.fan {
                    let _ = service.apply(preset);
                }
            }
            None => return,
        }
        if self
            .settings_window
            .as_ref()
            .is_some_and(|w| w.section == settings_window::Section::Prayer)
            && !self.app.prayer_on()
        {
            if let Some(w) = self.settings_window.as_mut() {
                w.section = settings_window::Section::Addons;
            }
        }
        self.drain_requests();
        self.sync_surfaces();
        self.persist();
    }

    fn addon_event(&mut self, id: u64, result: Result<(), String>) {
        if self.addon_job != Some(id) {
            return;
        }
        self.addon_job = None;
        match result {
            Ok(()) => {
                if let Some(list) =
                    crate::services::addons::load_places(&notch_core::addons::PRAYER_TIMES)
                {
                    self.app.set_prayer_places(list);
                } else {
                    self.app
                        .prayer_addon_failed("the add-on files could not be read".into());
                }
            }
            Err(e) => self.app.prayer_addon_failed(e),
        }
        self.sync_surfaces();
        let qh = self.qh.clone();
        self.tick_and_redraw(&qh);
        self.draw_settings_window(&qh);
    }

    /// Wake the loop at the closed island's next own change (a pop-up's end,
    /// a paused pill's grace, Classic's peek), so it lands on time instead of
    /// on the next one-second tick.
    fn schedule_wake(&mut self) {
        let now = self.now();
        let Some(until) = self.app.next_wake() else {
            return;
        };
        if self.wake.is_some_and(|w| (w - until).abs() < 1e-9) {
            return;
        }
        self.wake = Some(until);
        let after = Duration::from_secs_f64((until - now).max(0.0));
        let _ = self.handle.insert_source(
            Timer::from_duration(after),
            move |_, _, platform: &mut Platform| {
                if platform.wake.is_some_and(|w| (w - until).abs() < 1e-9) {
                    platform.wake = None;
                }
                let now = platform.now();
                platform.app.tick(now);
                let qh = platform.qh.clone();
                platform.redraw_all(&qh);
                platform.schedule_wake();
                TimeoutAction::Drop
            },
        );
    }

    fn schedule_pointer_leave(&mut self) {
        self.leave_seq = self.leave_seq.wrapping_add(1);
        let token = self.leave_seq;
        let _ = self.handle.insert_source(
            Timer::from_duration(Duration::ZERO),
            move |_, _, platform: &mut Platform| {
                if platform.leave_seq == token && platform.hovered_views.is_empty() {
                    let now = platform.now();
                    platform.app.pointer_left(now);
                    platform.schedule_wake();
                    let qh = platform.qh.clone();
                    platform.tick_and_redraw(&qh);
                    platform.persist();
                }
                TimeoutAction::Drop
            },
        );
    }

    fn schedule_keyboard_leave(&mut self) {
        self.keyboard_leave_seq = self.keyboard_leave_seq.wrapping_add(1);
        let token = self.keyboard_leave_seq;
        let _ = self.handle.insert_source(
            Timer::from_duration(Duration::ZERO),
            move |_, _, platform: &mut Platform| {
                if platform.keyboard_leave_seq == token
                    && platform.keyboard_view.is_none()
                    && platform.app.keyboard_left()
                {
                    let qh = platform.qh.clone();
                    platform.tick_and_redraw(&qh);
                }
                TimeoutAction::Drop
            },
        );
    }

    fn forget_view_ids(&mut self, id: ViewId) {
        if self.hovered_views.remove(&id) && self.hovered_views.is_empty() {
            self.schedule_pointer_leave();
        }
        if self.keyboard_view == Some(id) {
            self.keyboard_view = None;
            self.schedule_keyboard_leave();
        }
        let ime_surface = self.ime.as_ref().and_then(|ime| ime.surface.clone());
        if let Some(surface) = ime_surface {
            if self.view_index(&surface).is_none() {
                if let Some(ime) = self.ime.as_mut() {
                    ime.surface = None;
                    ime.entered = false;
                    ime.enabled = false;
                    ime.force = true;
                    ime.text.clear();
                    ime.cursor = i32::MIN;
                    ime.rect = None;
                }
            }
        }
    }

    fn now(&self) -> f64 {
        self.started.elapsed().as_secs_f64()
    }

    fn primary_scale(&self) -> f32 {
        self.views.first().map(|v| v.scale).unwrap_or(1.0)
    }

    fn shm_format(&self) -> wl_shm::Format {
        if self.shm.formats().contains(&wl_shm::Format::Abgr8888) {
            wl_shm::Format::Abgr8888
        } else {
            wl_shm::Format::Argb8888
        }
    }

    fn view_index(&self, surface: &wl_surface::WlSurface) -> Option<usize> {
        self.views
            .iter()
            .position(|v| v.layer.wl_surface() == surface)
    }

    fn sync_screen(&mut self) {
        let sizes = self.views.iter().filter_map(|view| {
            self.outputs
                .info(&view.output)
                .and_then(|info| info.logical_size)
                .map(|(w, h)| (w as f32, h as f32))
        });
        if let Some((w, h)) = min_screen(sizes) {
            self.app.set_screen(w, h);
        }
    }

    fn create_view(&mut self, qh: &QueueHandle<Self>, output: wl_output::WlOutput) -> Option<View> {
        let settings = self.app.settings().clone();
        let surf = surface(settings.theme, settings.expanded_width);
        let surface = self.compositor.create_surface(qh);
        let layer = self.layer_shell.create_layer_surface(
            qh,
            surface,
            Layer::Overlay,
            Some("notch"),
            Some(&output),
        );
        layer.set_anchor(Anchor::TOP);
        layer.set_size(surf.0 as u32, surf.1 as u32);
        layer.set_exclusive_zone(-1);
        layer.set_keyboard_interactivity(KeyboardInteractivity::None);
        layer.commit();
        let info = self.outputs.info(&output);
        let id = ViewId(self.next_view_id);
        self.next_view_id = self.next_view_id.wrapping_add(1).max(1);
        Some(View {
            id,
            output,
            layer,
            name: info.as_ref().and_then(|i| i.name.clone()),
            surf,
            size: (surf.0 as u32, surf.1 as u32),
            scale: info
                .as_ref()
                .map(|i| i.scale_factor.max(1) as f32)
                .unwrap_or(1.0),
            pool: None,
            format: wl_shm::Format::Argb8888,
            canvas: None,
            region_key: None,
            frame_pending: false,
            keyboard_mode: KeyboardInteractivity::None,
            ready: false,
            hidden: false,
            cleared_for_hidden: false,
            capture: None,
            capture_failed: false,
            capture_hold: false,
            capture_hold_at: 0.0,
            frost: None,
        })
    }

    fn sync_outputs(&mut self, qh: &QueueHandle<Self>) {
        let outputs: Vec<wl_output::WlOutput> = self.outputs.outputs().collect();
        for output in outputs {
            if let Some(idx) = self.views.iter().position(|v| v.output.id() == output.id()) {
                let Some(info) = self.outputs.info(&output) else {
                    continue;
                };
                let view = &mut self.views[idx];
                view.name = info.name.clone();
                let scale = info.scale_factor.max(1) as f32;
                if (view.scale - scale).abs() > f32::EPSILON {
                    view.scale = scale;
                    view.canvas = None;
                    view.pool = None;
                }
            } else if let Some(view) = self.create_view(qh, output) {
                self.views.push(view);
            }
        }
        self.sync_screen();
        self.sync_visible_any();
        self.redraw_all(qh);
    }

    fn sync_visible_any(&mut self) {
        self.app
            .set_visible_any(self.views.iter().any(|view| !view.hidden));
    }

    fn ensure_pool(&mut self, view: &mut View) {
        if view.pool.is_some() {
            return;
        }
        view.format = self.shm_format();
        let bytes = (view.surf.0 * view.scale * view.surf.1 * view.scale * 4.0 * 3.0)
            .ceil()
            .max(1.0) as usize;
        view.pool = SlotPool::new(bytes, &self.shm).ok();
    }

    fn check_fullscreen(&mut self, _now: f64, qh: &QueueHandle<Self>) {
        let fullscreen_output = if self.app.hide_in_fullscreen() {
            fullscreen::focused_fullscreen_output()
        } else {
            None
        };
        let mut changed = false;
        for view in &mut self.views {
            let hidden = fullscreen_output
                .as_ref()
                .is_some_and(|name| view.name.as_ref() == Some(name));
            if hidden == view.hidden {
                continue;
            }
            view.hidden = hidden;
            changed = true;
            if hidden {
                view.frost = None;
                if let Some(cap) = view.capture.take() {
                    discard_capture(cap);
                }
                view.capture_failed = false;
                view.capture_hold = false;
            } else {
                view.cleared_for_hidden = false;
            }
        }
        self.sync_visible_any();
        if changed {
            self.redraw_all(qh);
        }
    }

    fn sync_surfaces(&mut self) {
        self.sync_screen();
        let mut views = std::mem::take(&mut self.views);
        for view in &mut views {
            self.sync_surface(view);
        }
        self.views = views;
    }

    /// Draw one frame, set the input region, present, and ask for another
    /// frame only if something is still moving.
    fn redraw_all(&mut self, qh: &QueueHandle<Self>) {
        self.drain_requests();
        self.drain_notice_closes();
        self.sync_screen();
        let mut views = std::mem::take(&mut self.views);
        for view in &mut views {
            if view.ready && !view.hidden {
                self.sync_surface(view);
            }
        }
        self.views = views;
        self.sync_text_input();
        let mut views = std::mem::take(&mut self.views);
        for view in &mut views {
            self.redraw_view(view, qh);
        }
        self.views = views;
    }

    fn redraw_view(&mut self, view: &mut View, qh: &QueueHandle<Self>) {
        if view.hidden {
            let want = KeyboardInteractivity::None;
            if want != view.keyboard_mode {
                view.layer.set_keyboard_interactivity(want);
                view.keyboard_mode = want;
            }
            if view.cleared_for_hidden || !view.ready {
                return;
            }
            let (lw, lh) = view.size;
            if lw == 0 || lh == 0 {
                return;
            }
            let scale = view.scale;
            let w = (lw as f32 * scale).round().max(1.0) as u32;
            let h = (lh as f32 * scale).round().max(1.0) as u32;
            self.ensure_pool(view);
            let key = (true, false, None);
            let _region = if view.region_key != Some(key) {
                let region = Region::new(&self.compositor).ok();
                if let Some(region) = region.as_ref() {
                    view.layer.set_input_region(Some(region.wl_region()));
                    view.region_key = Some(key);
                }
                region
            } else {
                None
            };
            let Some(pool) = view.pool.as_mut() else {
                return;
            };
            let stride = (w * 4) as i32;
            let Ok((buffer, data)) = pool.create_buffer(w as i32, h as i32, stride, view.format)
            else {
                return;
            };
            let len = w as usize * h as usize * 4;
            data[..len].fill(0);
            let surface = view.layer.wl_surface().clone();
            surface.damage_buffer(0, 0, w as i32, h as i32);
            let _ = buffer.attach_to(&surface);
            view.layer.commit();
            view.cleared_for_hidden = true;
            return;
        }
        view.cleared_for_hidden = false;
        // The card takes the keyboard only while it is open; a field is
        // focused by a click, and the compositor sends keys from then on.
        let want = if self.app.is_open() {
            KeyboardInteractivity::OnDemand
        } else {
            KeyboardInteractivity::None
        };
        if want != view.keyboard_mode {
            view.layer.set_keyboard_interactivity(want);
            view.keyboard_mode = want;
        }
        self.maybe_capture(view, qh);
        // The card opens on a copy taken before it was drawn: hold the last
        // frame (the closed island) until the copy is in.
        if view.capture_hold {
            return;
        }
        if !view.ready {
            return;
        }
        self.sync_surface(view);
        let (lw, lh) = view.size;
        if lw == 0 || lh == 0 {
            return;
        }
        let scale = view.scale;
        let w = (lw as f32 * scale).round().max(1.0) as u32;
        let h = (lh as f32 * scale).round().max(1.0) as u32;

        self.ensure_pool(view);
        let stale = view
            .canvas
            .as_ref()
            .is_none_or(|c| c.pixmap().width() != w || c.pixmap().height() != h);
        if stale {
            view.canvas = SkiaCanvas::with_text(w, h, scale, Rc::clone(&self.text));
        }
        let Some(canvas) = view.canvas.as_mut() else {
            return;
        };

        canvas.clear();
        self.app
            .draw(canvas, (lw as f32, lh as f32), view.frost.as_ref());

        let Some(pool) = view.pool.as_mut() else {
            return;
        };

        let stride = (w * 4) as i32;
        let (buffer, data) = match pool.create_buffer(w as i32, h as i32, stride, view.format) {
            Ok(v) => v,
            Err(e) => {
                eprintln!("create_buffer failed: {e}");
                return;
            }
        };

        // tiny-skia gives premultiplied RGBA; wl_shm Argb8888 is BGRA in
        // little-endian memory. Swap red and blue on the way in.
        let src = canvas.pixmap().data();
        let data = &mut data[..src.len()];
        if view.format == wl_shm::Format::Abgr8888 {
            data.copy_from_slice(src);
        } else {
            for (dst, src) in data.chunks_exact_mut(4).zip(src.chunks_exact(4)) {
                dst[0] = src[2];
                dst[1] = src[1];
                dst[2] = src[0];
                dst[3] = src[3];
            }
        }

        // The region must stay alive until the commit below: a region
        // destroyed before it is committed leaves the surface with no input
        // area at all, and the pointer never enters. It persists across
        // commits, so only a changed shape needs a new one.
        // The mask follows the mode, so the key does too: one rebuild per
        // open or close, never per animation frame.
        let mask = self.app.mask((lw as f32, lh as f32));
        let key = (false, self.app.is_open(), mask.bounds());
        // Held only so it outlives the commit below.
        let _region = if view.region_key != Some(key) {
            let region = Region::new(&self.compositor).ok();
            if let Some(region) = region.as_ref() {
                for r in &input_rows(&mask, scale) {
                    region.add(
                        (r.x * scale).floor() as i32,
                        (r.y * scale).floor() as i32,
                        (r.w * scale).ceil() as i32,
                        (r.h * scale).ceil() as i32,
                    );
                }
                view.layer.set_input_region(Some(region.wl_region()));
                view.region_key = Some(key);
            }
            region
        } else {
            None
        };

        let surface = view.layer.wl_surface().clone();
        surface.damage_buffer(0, 0, w as i32, h as i32);

        // The frame callback must be part of this commit: asked for after a
        // commit it is only registered by the next one, and at rest there is
        // no next commit.
        if self.app.needs_frames() {
            request_frame(view, qh);
        }

        let _ = buffer.attach_to(&surface);
        view.layer.commit();
    }

    /// Tick the island and present it, which is what actually advances a
    /// hover: a `wl_surface.frame` request only counts once the surface is
    /// committed, and the pointer handler does not commit on its own.
    fn tick_and_redraw(&mut self, qh: &QueueHandle<Self>) {
        let now = self.now();
        self.app.tick(now);
        self.drain_requests();
        if let Some(path) = self.app.take_drag_request() {
            self.start_file_drag(path, qh);
        }
        self.redraw_all(qh);
    }

    /// Send what the app asked its workers for, wherever the request was
    /// made: a pointer, the tick, or a startup flag.
    fn drain_requests(&mut self) {
        if let Some(url) = self.app.take_open_url() {
            if let Ok(mut child) = std::process::Command::new("xdg-open")
                .arg(url)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
            {
                let _ = std::thread::Builder::new()
                    .name("open-url".into())
                    .spawn(move || {
                        let _ = child.wait();
                    });
            }
        }
        if self.app.take_chime_request() {
            crate::services::sound::play();
        }
        if let Some(request) = self.app.take_adzan_request() {
            match request {
                adzan::Request::Play => match crate::services::addons::adzan_path() {
                    Some(path) if self.adzan.play(&path).is_ok() => self.app.adzan_started(),
                    _ => self.app.adzan_failed(self.now()),
                },
                adzan::Request::Stop => self.adzan.stop(),
            }
        }
        if let Some(query) = self.app.take_geocode_request() {
            self.geocoder.request(query);
        }
        if let Some(watch) = self.app.take_markets_watch() {
            self.markets.request(watch);
        }
        if let Some(request) = self.app.take_addon_request() {
            match request {
                AddonRequest::Install => {
                    let id = self.addon_next_id;
                    self.addon_next_id = self.addon_next_id.wrapping_add(1).max(1);
                    self.addon_job = Some(id);
                    addons::install_async(id, self.addon_tx.clone());
                }
                AddonRequest::Disable => self.addon_job = None,
            }
        }
        for request in self.app.take_tray_requests() {
            let _ = self.tray_host.send(request);
        }
        for request in self.app.take_download_requests() {
            let _ = self.downloads.send(request);
        }
    }

    /// Answer the senders whose notification the app took away, expired or
    /// replaced, as `NotificationClosed` asks.
    fn drain_notice_closes(&mut self) {
        let Some(service) = self.notifications.as_ref() else {
            while self.app.take_notice_close().is_some() {}
            return;
        };
        if let Some((id, key)) = self.app.take_notice_action() {
            service.action_invoked(id, &key);
        }
        while let Some((id, reason)) = self.app.take_notice_close() {
            service.close(id, reason);
        }
    }

    /// Give the surface the room the current theme and width ask for. A
    /// floating theme needs its gap and shadow; a wider card needs its
    /// columns. Without this, switching to Diorama (or a wider island) kept
    /// Classic's shorter surface and cut the bottom shadow away.
    fn sync_surface(&mut self, view: &mut View) {
        let want = self.app.surface_need();
        if want == view.surf {
            return;
        }
        if (want.0 < view.surf.0 || want.1 < view.surf.1) && !self.app.shrink_ok() {
            return;
        }
        view.surf = want;
        view.size = (want.0 as u32, want.1 as u32);
        view.canvas = None;
        // The pool was sized for the old surface; the next draw makes a new one.
        view.pool = None;
        view.layer.set_size(want.0 as u32, want.1 as u32);
        view.layer.commit();
    }

    /// Push the latest readings when the card opens, so its first frame has
    /// numbers instead of waiting for the next second.
    fn publish_on_open(&mut self) {
        let open = self.app.is_open();
        if open && !self.was_open {
            self.app.set_stats(self.stats.data());
            // Ask at once, so the page does not wait a second for its rows.
            if self.app.wants_process_sampler() {
                self.processes
                    .request(self.app.wants_process_memory(), self.app.wants_io());
            }
        }
        self.was_open = open;
    }

    /// One second of readings; the card is redrawn only when it is open.
    fn on_timer(&mut self) {
        // A copy that never came must not keep the island shut.
        let capture_now = self.now();
        let timed_out = self
            .views
            .iter()
            .any(|v| v.capture_hold && capture_now - v.capture_hold_at > 0.5);
        if timed_out {
            for view in &mut self.views {
                if view.capture_hold && capture_now - view.capture_hold_at > 0.5 {
                    if let Some(cap) = view.capture.take() {
                        discard_capture(cap);
                    }
                    release_hold(view);
                }
            }
            let qh = self.qh.clone();
            self.redraw_all(&qh);
        }
        // A player that only announces changes (no position updates) would
        // otherwise freeze the bar and the lyrics until the next track. One
        // read after ten quiet seconds covers it; a chatty player never asks.
        // Hide over a fullscreen window, when asked. niri 26.04's IPC has no
        // fullscreen flag, so this asks it for the focused window and output
        // every two seconds; a compositor without niri reads as "not
        // fullscreen".
        let now = self.now();
        if now - self.fullscreen_checked_at >= 2.0 {
            self.fullscreen_checked_at = now;
            let qh = self.qh.clone();
            self.check_fullscreen(now, &qh);
        }
        if self.app.media_refresh_due(now) && now - self.media_checked_at >= 10.0 {
            self.media_checked_at = now;
            self.media.refresh();
        }
        let open = self.app.is_open();
        self.stats
            .tick(open, self.app.keeps_history(), self.app.wants_ip());
        if self.app.wants_process_sampler() {
            self.processes
                .request(self.app.wants_process_memory(), self.app.wants_io());
        }
        if open {
            self.meter.read();
        } else {
            self.meter.release();
        }
        let minute_changed = self.app.refresh_clock();
        let now = self.now();
        let battery_changed = self.app.set_battery(self.stats.battery_state(), now);
        self.schedule_wake();
        if !open {
            // Tick once a second even closed: this is what expires a HUD or a
            // notice at its deadline (`Mode::Hud` and the banner) and what sets
            // the Diorama ball off at sunset. Redraw only when something
            // visible changed: the clock, the battery, or the mode.
            let before = self.app.mode();
            let now = self.now();
            self.app.tick(now);
            if minute_changed
                || battery_changed
                || self.app.mode() != before
                || self.app.focus_running()
                || self.app.prayer_countdown_active()
                || self.app.notice_active()
            {
                let qh = self.qh.clone();
                self.redraw_all(&qh);
            }
            self.persist();
            self.drain_requests();
            return;
        }
        self.app.set_stats(self.stats.data());
        let now = self.now();
        self.app.tick(now);
        self.persist();
        let qh = self.qh.clone();
        self.redraw_all(&qh);
    }

    /// Save the settings when a press changed them.
    fn persist(&mut self) {
        if self.app.take_focus_dirty() && self.writable {
            if let Err(e) = store::save_focus(self.app.focus_sessions()) {
                eprintln!("focus: {e}");
            }
        }
        if self.app.take_focus_state_dirty() && self.writable {
            let snapshot = self.app.focus_snapshot(self.now());
            if let Err(e) = store::save_focus_state(snapshot) {
                eprintln!("focus state: {e}");
            }
        }
        if self.app.take_tasks_dirty() && self.writable {
            if let Err(e) = store::save_tasks(self.app.tasks()) {
                eprintln!("tasks: {e}");
            }
        }
        if self.app.take_markets_dirty() && self.writable {
            if let Err(e) = store::save_markets(self.app.markets_store()) {
                eprintln!("markets: {e}");
            }
        }
        if !self.app.take_settings_dirty() {
            return;
        }
        // The tray menu shows the choices: write them even when the file
        // cannot be saved, so the check marks never lie about this session.
        self.sync_tray();
        if !self.writable {
            return;
        }
        if let Err(e) = store::save(self.app.settings()) {
            eprintln!("settings: {e}");
        }
    }

    /// Hand the app's choices to the tray menu, which the host reads.
    fn sync_tray(&self) {
        let Some(tray) = self.tray.as_ref() else {
            return;
        };
        let settings = self.app.settings();
        tray.update(
            settings.theme,
            settings.idle_style,
            settings.lyrics,
            self.app.pinned(),
        );
    }

    /// A click on the tray icon or one of its menu rows.
    fn on_tray(&mut self, action: tray::Action) {
        match action {
            tray::Action::Quit => {
                self.persist();
                self.signal.stop();
                return;
            }
            tray::Action::Advanced => {
                self.app.apply_control(settings_page::Control::OpenAdvanced);
            }
            tray::Action::Theme(theme) => {
                self.app.apply_control(settings_page::Control::Theme(theme));
            }
            tray::Action::IdleStyle(style) => {
                self.app
                    .apply_control(settings_page::Control::IdleStyle(style));
            }
            tray::Action::ToggleLyrics => {
                let on = !self.app.settings().lyrics;
                self.app.apply_control(settings_page::Control::Lyrics(on));
            }
            tray::Action::TogglePinned => {
                self.app.toggle_pinned();
                self.sync_tray();
                return;
            }
            tray::Action::OpenSettings => {
                if let Some(path) = store::path() {
                    let _ = std::process::Command::new("xdg-open")
                        .arg(path)
                        .stdout(std::process::Stdio::null())
                        .stderr(std::process::Stdio::null())
                        .status();
                }
                return;
            }
            tray::Action::Activate => {
                let now = self.now();
                self.app.toggle_open(now);
                self.schedule_wake();
                let qh = self.qh.clone();
                self.tick_and_redraw(&qh);
                return;
            }
        }
        // Turning the words on for the song already playing asks for them now.
        if let Some(query) = self.app.take_lyrics_request() {
            self.lyrics.request(query);
        }
        self.sync_surfaces();
        self.persist();
        let qh = self.qh.clone();
        self.tick_and_redraw(&qh);
    }
}

fn request_frame(view: &mut View, qh: &QueueHandle<Platform>) {
    if view.frame_pending {
        return;
    }
    let surface = view.layer.wl_surface().clone();
    surface.frame(qh, FrameCallbackData(surface.clone()));
    view.frame_pending = true;
}

impl CompositorHandler for Platform {
    fn scale_factor_changed(
        &mut self,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
        surface: &wl_surface::WlSurface,
        new_factor: i32,
    ) {
        let scale = new_factor.max(1) as f32;
        let Some(idx) = self.view_index(surface) else {
            return;
        };
        if (scale - self.views[idx].scale).abs() > f32::EPSILON {
            let view = &mut self.views[idx];
            view.scale = scale;
            view.canvas = None;
            view.pool = None;
            self.redraw_all(qh);
        }
    }

    fn transform_changed(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _new_transform: wl_output::Transform,
    ) {
    }

    fn frame(
        &mut self,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
        surface: &wl_surface::WlSurface,
        time: u32,
    ) {
        let Some(idx) = self.view_index(surface) else {
            return;
        };
        self.views[idx].frame_pending = false;
        if self.views[idx].hidden {
            return;
        }
        let now = self.now();
        // The app chooses the budget: 72 Hz for motion (every second vblank
        // at 144), 30 while only the word fill moves on a settled page.
        //
        // Measured against the compositor's own frame time, not our dispatch
        // clock: the clock jitters by a vblank, so a frame just under the
        // budget was dropped and the next came two vblanks late — motion
        // presented at 14, 14, 26 ms on a 144 Hz panel, the visible "patah".
        // A compositor that repeats or zeroes the stamp still advances: the
        // stamp must change before a frame may be skipped.
        let interval = (self.app.frame_interval() * 1000.0).floor();
        let elapsed = time.wrapping_sub(self.last_frame_time) as f64;
        if self.last_frame_time != 0 && time != self.last_frame_time && elapsed < interval {
            request_frame(&mut self.views[idx], qh);
            // A frame request only counts once the surface is committed
            // (see the note below). Without this commit the callback never
            // comes back and the animation stalls until the next pointer
            // event or the one-second timer — the 2 fps the user saw.
            self.views[idx].layer.commit();
            return;
        }
        self.last_frame_time = time;
        self.app.tick(now);
        self.publish_on_open();
        self.redraw_all(qh);
    }

    fn surface_enter(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _output: &wl_output::WlOutput,
    ) {
    }

    fn surface_leave(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _output: &wl_output::WlOutput,
    ) {
    }
}

impl OutputHandler for Platform {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.outputs
    }

    fn new_output(
        &mut self,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
        _output: wl_output::WlOutput,
    ) {
        self.sync_outputs(qh);
    }

    fn update_output(
        &mut self,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
        _output: wl_output::WlOutput,
    ) {
        self.sync_outputs(qh);
    }

    fn output_destroyed(
        &mut self,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
        output: wl_output::WlOutput,
    ) {
        let removed: Vec<ViewId> = self
            .views
            .iter()
            .filter(|v| v.output.id() == output.id())
            .map(|v| v.id)
            .collect();
        self.views.retain(|v| v.output.id() != output.id());
        for id in removed {
            self.forget_view_ids(id);
        }
        self.sync_screen();
        self.sync_visible_any();
        self.redraw_all(qh);
    }
}

impl LayerShellHandler for Platform {
    fn closed(&mut self, _conn: &Connection, qh: &QueueHandle<Self>, layer: &LayerSurface) {
        let Some(idx) = self.view_index(layer.wl_surface()) else {
            return;
        };
        let view = self.views.remove(idx);
        self.forget_view_ids(view.id);
        let output_id = view.output.id();
        self.sync_screen();
        self.sync_visible_any();
        if !self.views.is_empty() {
            self.redraw_all(qh);
        }
        if self.views.is_empty() {
            return;
        }
        self.persist();
        let _ = self.handle.insert_source(
            Timer::from_duration(Duration::ZERO),
            move |_, _, platform: &mut Platform| {
                let output_known = platform
                    .outputs
                    .outputs()
                    .any(|output| output.id() == output_id);
                if output_known && !platform.views.is_empty() {
                    platform.closed_unexpected = true;
                    platform.signal.stop();
                }
                TimeoutAction::Drop
            },
        );
    }

    fn configure(
        &mut self,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
        layer: &LayerSurface,
        configure: LayerSurfaceConfigure,
        _serial: u32,
    ) {
        let Some(idx) = self.view_index(layer.wl_surface()) else {
            return;
        };
        let view = &mut self.views[idx];
        if configure.new_size.0 > 0 {
            view.size.0 = configure.new_size.0;
        }
        if configure.new_size.1 > 0 {
            view.size.1 = configure.new_size.1;
        }
        view.ready = true;
        self.redraw_all(qh);
    }
}

impl WindowHandler for Platform {
    fn request_close(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &Window) {
        self.settings_window = None;
    }

    fn configure(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        window: &Window,
        configure: WindowConfigure,
        _serial: u32,
    ) {
        let scale = self.primary_scale();
        let Some(w) = self.settings_window.as_mut() else {
            return;
        };
        if window.wl_surface() != w.window.wl_surface() {
            return;
        }
        if let Some(size) = configure.new_size.0 {
            w.physical.0 = (size.get() as f32 * scale).round() as u32;
        }
        if let Some(size) = configure.new_size.1 {
            w.physical.1 = (size.get() as f32 * scale).round() as u32;
        }
        w.canvas = None;
        let first = w.first_configure;
        w.first_configure = false;
        if first {
            self.draw_settings_window(qh);
        }
    }
}

impl SeatHandler for Platform {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seats
    }

    fn new_seat(&mut self, _: &Connection, qh: &QueueHandle<Self>, seat: wl_seat::WlSeat) {
        self.ensure_text_input(&seat, qh);
    }

    fn new_capability(
        &mut self,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
        seat: wl_seat::WlSeat,
        capability: Capability,
    ) {
        if capability == Capability::Pointer && self.pointer.is_none() {
            self.pointer = self.seats.get_pointer(qh, &seat).ok();
            if self.data_device.is_none() {
                if let Some(manager) = &self.data_device_manager {
                    self.data_device = Some(manager.get_data_device(qh, &seat));
                }
            }
        }
        if capability == Capability::Keyboard && self.keyboard.is_none() {
            self.keyboard = self.seats.get_keyboard(qh, &seat, None).ok();
        }
        self.ensure_text_input(&seat, qh);
    }

    fn remove_capability(
        &mut self,
        _conn: &Connection,
        _: &QueueHandle<Self>,
        _: wl_seat::WlSeat,
        capability: Capability,
    ) {
        if capability == Capability::Pointer {
            if let Some(p) = self.pointer.take() {
                p.release();
            }
        }
        if capability == Capability::Keyboard {
            if let Some(k) = self.keyboard.take() {
                k.release();
            }
        }
    }

    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
}

impl PointerHandler for Platform {
    fn pointer_frame(
        &mut self,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
        _pointer: &wl_pointer::WlPointer,
        events: &[PointerEvent],
    ) {
        let now = self.now();
        let mut changed = false;
        for event in events {
            let window_surface = self
                .settings_window
                .as_ref()
                .map(|w| w.window.wl_surface().clone());
            if Some(&event.surface) == window_surface.as_ref() {
                if let PointerEventKind::Press {
                    button: BTN_LEFT, ..
                } = event.kind
                {
                    let at = Point::new(event.position.0 as f32, event.position.1 as f32);
                    self.settings_window_press(at);
                    self.draw_settings_window(qh);
                }
                continue;
            }
            let Some(idx) = self.view_index(&event.surface) else {
                continue;
            };
            let (view_id, lw, lh) = {
                let view = &self.views[idx];
                (view.id, view.size.0 as f32, view.size.1 as f32)
            };
            match event.kind {
                PointerEventKind::Enter { .. } => {
                    let was_empty = self.hovered_views.is_empty();
                    self.leave_seq = self.leave_seq.wrapping_add(1);
                    self.hovered_views.insert(view_id);
                    if was_empty {
                        self.app.pointer_entered(now);
                        changed = true;
                    }
                    self.schedule_wake();
                }
                PointerEventKind::Leave { .. } => {
                    self.hovered_views.remove(&view_id);
                    if self.hovered_views.is_empty() {
                        self.schedule_pointer_leave();
                    }
                }
                PointerEventKind::Motion { .. } => {
                    let at = Point::new(event.position.0 as f32, event.position.1 as f32);
                    if self.app.pointer_moved(now, at) {
                        changed = true;
                    }
                    if self.app.pointer_hover(at, (lw, lh)) {
                        changed = true;
                    }
                }
                PointerEventKind::Release {
                    button: BTN_LEFT, ..
                } => {
                    if self.app.pointer_released(now) {
                        changed = true;
                    }
                }
                PointerEventKind::Axis {
                    horizontal,
                    vertical,
                    ..
                } => {
                    if horizontal.absolute == 0.0
                        && vertical.absolute != 0.0
                        && self.app.pointer_scrolled(vertical.absolute as f32)
                    {
                        changed = true;
                    }
                }
                PointerEventKind::Press {
                    button: BTN_LEFT,
                    serial,
                    ..
                } => {
                    self.last_press_serial = serial;
                    let at = Point::new(event.position.0 as f32, event.position.1 as f32);
                    if self.app.pointer_pressed(now, at, (lw, lh)) {
                        changed = true;
                        if let Some(preset) = self.app.take_fan_request() {
                            if let Some(service) = &self.fan {
                                let _ = service.apply(preset);
                            }
                            self.stats.refresh_fan_state();
                            self.app.set_stats(self.stats.data());
                        }
                        if let Some(app_id) = self.app.take_open_request() {
                            launch_app(app_id);
                        }
                        if self.app.take_apple_connect() {
                            match crate::services::apple::connect() {
                                Ok(where_) => {
                                    eprintln!("apple: connected ({where_})");
                                    self.app.set_apple_connected(true);
                                }
                                Err(why) => eprintln!("apple: {why}"),
                            }
                        }
                        if self.app.take_apple_disconnect() {
                            let _ = crate::services::apple::clear_token();
                            self.app.set_apple_connected(false);
                        }
                        self.drain_requests();
                        if self.app.take_window_request() {
                            if self.open_settings_window(qh) {
                                self.app.collapse(now);
                            } else {
                                self.app.show_advanced_page();
                            }
                        }
                        self.sync_surfaces();
                    }
                }
                _ => {}
            }
        }
        if changed {
            self.tick_and_redraw(qh);
            self.persist();
        }
    }
}

impl KeyboardHandler for Platform {
    fn enter(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _keyboard: &wl_keyboard::WlKeyboard,
        surface: &wl_surface::WlSurface,
        _serial: u32,
        _raw: &[u32],
        _keysyms: &[smithay_client_toolkit::seat::keyboard::Keysym],
    ) {
        if let Some(idx) = self.view_index(surface) {
            self.keyboard_view = Some(self.views[idx].id);
            self.keyboard_leave_seq = self.keyboard_leave_seq.wrapping_add(1);
        }
    }

    fn leave(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _keyboard: &wl_keyboard::WlKeyboard,
        surface: &wl_surface::WlSurface,
        _serial: u32,
    ) {
        let Some(idx) = self.view_index(surface) else {
            return;
        };
        let id = self.views[idx].id;
        if self.keyboard_view == Some(id) {
            self.keyboard_view = None;
            self.schedule_keyboard_leave();
        }
    }

    fn press_key(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _keyboard: &wl_keyboard::WlKeyboard,
        _serial: u32,
        event: KeyEvent,
    ) {
        if self.app.key_pressed(&event, self.ctrl_held) {
            let qh = self.qh.clone();
            self.tick_and_redraw(&qh);
            self.schedule_wake();
            self.persist();
        }
    }

    fn repeat_key(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _keyboard: &wl_keyboard::WlKeyboard,
        _serial: u32,
        event: KeyEvent,
    ) {
        if self.app.key_pressed(&event, self.ctrl_held) {
            let qh = self.qh.clone();
            self.tick_and_redraw(&qh);
            self.schedule_wake();
            self.persist();
        }
    }

    fn release_key(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _keyboard: &wl_keyboard::WlKeyboard,
        _serial: u32,
        _event: KeyEvent,
    ) {
    }

    fn update_modifiers(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _keyboard: &wl_keyboard::WlKeyboard,
        _serial: u32,
        modifiers: Modifiers,
        _raw_modifiers: RawModifiers,
        _layout: u32,
    ) {
        self.ctrl_held = modifiers.ctrl;
    }
}

impl DataDeviceHandler for Platform {
    fn enter(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _device: &WlDataDevice,
        _x: f64,
        _y: f64,
        _surface: &wl_surface::WlSurface,
    ) {
    }

    fn leave(&mut self, _conn: &Connection, _qh: &QueueHandle<Self>, _device: &WlDataDevice) {}

    fn motion(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _device: &WlDataDevice,
        _x: f64,
        _y: f64,
    ) {
    }

    fn selection(&mut self, _conn: &Connection, _qh: &QueueHandle<Self>, _device: &WlDataDevice) {}

    fn drop_performed(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _device: &WlDataDevice,
    ) {
    }
}

impl DataOfferHandler for Platform {
    fn source_actions(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _offer: &mut DragOffer,
        _actions: DndAction,
    ) {
    }

    fn selected_action(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _offer: &mut DragOffer,
        _actions: DndAction,
    ) {
    }
}

impl DataSourceHandler for Platform {
    fn accept_mime(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _source: &WlDataSource,
        _mime: Option<String>,
    ) {
    }

    fn send_request(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _source: &WlDataSource,
        mime: String,
        mut pipe: WritePipe,
    ) {
        if mime != "text/uri-list" {
            return;
        }
        if let Some(uri) = &self.drag_path {
            let _ = pipe.write_all(uri.as_bytes());
            let _ = pipe.write_all(b"\r\n");
        }
    }

    fn cancelled(&mut self, _conn: &Connection, _qh: &QueueHandle<Self>, _source: &WlDataSource) {
        self.drag_source = None;
        self.drag_path = None;
    }

    fn dnd_dropped(&mut self, _conn: &Connection, _qh: &QueueHandle<Self>, _source: &WlDataSource) {
    }

    fn dnd_finished(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _source: &WlDataSource,
    ) {
        self.drag_source = None;
        self.drag_path = None;
    }

    fn action(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _source: &WlDataSource,
        _action: DndAction,
    ) {
    }
}

impl Platform {
    fn ensure_text_input(&mut self, seat: &wl_seat::WlSeat, qh: &QueueHandle<Self>) {
        if let Some(ime) = self.ime.as_mut() {
            if ime.input.is_none() {
                let input = ime.manager.get_text_input(seat, qh, ());
                ime.input = Some(input);
            }
        }
    }

    fn sync_text_input(&mut self) {
        let size = self
            .ime
            .as_ref()
            .and_then(|ime| ime.surface.as_ref())
            .and_then(|surface| self.view_index(surface))
            .or_else(|| (!self.views.is_empty()).then_some(0))
            .and_then(|idx| self.views.get(idx))
            .map(|v| (v.size.0 as f32, v.size.1 as f32))
            .unwrap_or((1440.0, 900.0));
        let Some(mut ime) = self.ime.take() else {
            return;
        };
        let target = self.app.ime_target();
        let Some(input) = ime.input.clone() else {
            self.ime = Some(ime);
            return;
        };
        if target != ime.target {
            if ime.enabled {
                input.disable();
                input.commit();
                ime.commits = ime.commits.wrapping_add(1);
                ime.enabled = false;
            }
            let _ = self.app.ime_clear_preedit();
            ime.target = target;
            ime.force = true;
            ime.text.clear();
            ime.cursor = i32::MIN;
            ime.rect = None;
        }
        if ime.entered {
            if let Some(field) = target {
                if let Some((text, cursor, _)) = self.app.ime_surrounding() {
                    let rect = self.app.ime_cursor_rect(size).map(|r| {
                        (
                            r.x.round() as i32,
                            r.y.round() as i32,
                            r.w.round().max(1.0) as i32,
                            r.h.round().max(1.0) as i32,
                        )
                    });
                    let needs = !ime.enabled
                        || ime.force
                        || ime.text != text
                        || ime.cursor != cursor
                        || ime.rect != rect;
                    if needs {
                        if !ime.enabled {
                            input.enable();
                            input.set_content_type(
                                ContentHint::empty(),
                                if field == ImeField::Downloads {
                                    ContentPurpose::Url
                                } else {
                                    ContentPurpose::Normal
                                },
                            );
                            ime.enabled = true;
                        }
                        input.set_surrounding_text(text.clone(), cursor, cursor);
                        input.set_text_change_cause(if ime.cause_from_ime {
                            ChangeCause::InputMethod
                        } else {
                            ChangeCause::Other
                        });
                        if let Some((x, y, w, h)) = rect {
                            input.set_cursor_rectangle(x, y, w, h);
                        }
                        input.commit();
                        ime.commits = ime.commits.wrapping_add(1);
                        ime.force = false;
                        ime.cause_from_ime = false;
                        ime.text = text;
                        ime.cursor = cursor;
                        ime.rect = rect;
                    }
                }
            } else if ime.enabled {
                input.disable();
                input.commit();
                ime.commits = ime.commits.wrapping_add(1);
                ime.enabled = false;
                ime.force = false;
            }
        }
        self.ime = Some(ime);
    }
}

impl Dispatch2<ZwpTextInputManagerV3, Platform> for () {
    fn event(
        &self,
        _: &mut Platform,
        _: &ZwpTextInputManagerV3,
        _: zwp_text_input_manager_v3::Event,
        _: &Connection,
        _: &QueueHandle<Platform>,
    ) {
    }
}

impl Dispatch2<ZwpTextInputV3, Platform> for () {
    fn event(
        &self,
        platform: &mut Platform,
        _: &ZwpTextInputV3,
        event: zwp_text_input_v3::Event,
        _: &Connection,
        qh: &QueueHandle<Platform>,
    ) {
        match event {
            zwp_text_input_v3::Event::Enter { surface } => {
                if platform.view_index(&surface).is_none() {
                    if let Some(ime) = platform.ime.as_mut() {
                        ime.entered = false;
                        ime.surface = None;
                        ime.enabled = false;
                        ime.force = true;
                        ime.text.clear();
                        ime.cursor = i32::MIN;
                        ime.rect = None;
                    }
                    if platform.app.ime_clear_preedit() {
                        platform.tick_and_redraw(qh);
                    }
                    return;
                }
                if let Some(ime) = platform.ime.as_mut() {
                    ime.entered = true;
                    ime.surface = Some(surface);
                }
                platform.sync_text_input();
            }
            zwp_text_input_v3::Event::Leave { surface } => {
                let matches = platform
                    .ime
                    .as_ref()
                    .is_some_and(|ime| ime.surface.as_ref() == Some(&surface));
                if !matches {
                    return;
                }
                if let Some(ime) = platform.ime.as_mut() {
                    ime.entered = false;
                    ime.surface = None;
                    ime.enabled = false;
                    ime.force = true;
                    ime.text.clear();
                    ime.cursor = i32::MIN;
                    ime.rect = None;
                }
                if platform.app.ime_clear_preedit() {
                    platform.tick_and_redraw(qh);
                    platform.persist();
                }
            }
            zwp_text_input_v3::Event::PreeditString {
                text,
                cursor_begin,
                cursor_end,
            } => {
                if let Some(ime) = platform.ime.as_mut() {
                    ime.pending.preedit =
                        Some((text.unwrap_or_default(), cursor_begin, cursor_end));
                }
            }
            zwp_text_input_v3::Event::CommitString { text } => {
                if let Some(ime) = platform.ime.as_mut() {
                    ime.pending.commit = Some(text.unwrap_or_default());
                }
            }
            zwp_text_input_v3::Event::DeleteSurroundingText {
                before_length,
                after_length,
            } => {
                if let Some(ime) = platform.ime.as_mut() {
                    ime.pending.delete = Some((before_length, after_length));
                }
            }
            zwp_text_input_v3::Event::Done { .. } => {
                let mut pending = ImePending::default();
                if let Some(ime) = platform.ime.as_mut() {
                    ime.cause_from_ime = true;
                    pending = std::mem::take(&mut ime.pending);
                }
                if pending.apply(&mut platform.app) {
                    platform.tick_and_redraw(qh);
                    platform.persist();
                } else {
                    platform.sync_text_input();
                }
            }
            _ => {}
        }
    }
}

impl Dispatch2<ZwlrScreencopyManagerV1, Platform> for () {
    fn event(
        &self,
        _: &mut Platform,
        _: &ZwlrScreencopyManagerV1,
        _: <ZwlrScreencopyManagerV1 as Proxy>::Event,
        _: &Connection,
        _: &QueueHandle<Platform>,
    ) {
    }
}

impl Dispatch2<wl_buffer::WlBuffer, Platform> for () {
    fn event(
        &self,
        _: &mut Platform,
        _: &wl_buffer::WlBuffer,
        _: <wl_buffer::WlBuffer as Proxy>::Event,
        _: &Connection,
        _: &QueueHandle<Platform>,
    ) {
    }
}

impl Dispatch2<ZwlrScreencopyFrameV1, Platform> for () {
    fn event(
        &self,
        platform: &mut Platform,
        frame: &ZwlrScreencopyFrameV1,
        event: zwlr_screencopy_frame_v1::Event,
        _: &Connection,
        qh: &QueueHandle<Platform>,
    ) {
        let Some(idx) = platform.views.iter().position(|v| {
            v.capture
                .as_ref()
                .is_some_and(|c| c.frame.id() == frame.id())
        }) else {
            return;
        };
        match event {
            zwlr_screencopy_frame_v1::Event::Buffer {
                format,
                width,
                height,
                stride,
            } => {
                let Some(mut cap) = platform.views[idx].capture.take() else {
                    return;
                };
                let WEnum::Value(format) = format else {
                    discard_capture(cap);
                    release_hold(&mut platform.views[idx]);
                    if !platform.views[idx].hidden {
                        platform.redraw_all(qh);
                    }
                    return;
                };
                let len = capture_len(height, stride);
                let Ok(mut pool) = RawPool::new(len, &platform.shm) else {
                    discard_capture(cap);
                    release_hold(&mut platform.views[idx]);
                    if !platform.views[idx].hidden {
                        platform.redraw_all(qh);
                    }
                    return;
                };
                let buffer = pool.create_buffer(
                    0,
                    width as i32,
                    height as i32,
                    stride as i32,
                    format,
                    (),
                    qh,
                );
                frame.copy(&buffer);
                cap.width = width;
                cap.height = height;
                cap.stride = stride;
                cap.pool = Some(pool);
                cap.buffer = Some(buffer);
                platform.views[idx].capture = Some(cap);
            }
            zwlr_screencopy_frame_v1::Event::Ready { .. } => {
                if let Some(cap) = platform.views[idx].capture.take() {
                    platform.finish_capture(idx, cap, qh);
                }
            }
            zwlr_screencopy_frame_v1::Event::Failed => {
                if let Some(cap) = platform.views[idx].capture.take() {
                    discard_capture(cap);
                }
                release_hold(&mut platform.views[idx]);
                if !platform.views[idx].hidden {
                    platform.redraw_all(qh);
                }
            }
            _ => {}
        }
    }
}

fn discard_capture(cap: Capture) {
    cap.frame.destroy();
    if let Some(buffer) = cap.buffer {
        buffer.destroy();
    }
}

fn release_hold(view: &mut View) {
    view.capture_hold = false;
    view.capture_failed = true;
}

impl Platform {
    /// Take a fresh copy of the screen behind the island while it is at rest:
    /// with the card open the copy would show the card itself.
    fn maybe_capture(&mut self, view: &mut View, qh: &QueueHandle<Self>) {
        if view.capture.is_some() || view.capture_failed {
            return;
        }
        let Some(manager) = self.screencopy.clone() else {
            return;
        };
        if self.app.settings().theme != Theme::Glass {
            return;
        }
        let (sw, sh) = (view.size.0 as f32, view.size.1 as f32);
        if sw <= 0.0 || sh <= 0.0 {
            return;
        }
        let (body, _) = self.app.body_shape((sw, sh));
        if self.app.is_open() {
            // A copy for this open is already on show.
            if view.frost.is_some() {
                return;
            }
            // Only a card that has just left the rest shape: a theme switched
            // while it is open would put the card into its own copy.
            if body.h > 80.0 {
                return;
            }
            // Ask now and hold the closed frame: the compositor copies the
            // screen on its next frame, and the card must not be in it.
            view.capture_hold = true;
            view.capture_hold_at = self.now();
            self.start_capture(view, &manager, qh, sw, sh);
            return;
        }
        // Back at rest: drop the copy, so the next open takes a new one.
        if body.h <= 80.0 {
            view.frost = None;
            view.capture_failed = false;
        }
    }

    /// Ask for the screen behind the island, `sw`×`sh` DIPs at the top edge.
    fn start_capture(
        &mut self,
        view: &mut View,
        manager: &ZwlrScreencopyManagerV1,
        qh: &QueueHandle<Self>,
        sw: f32,
        sh: f32,
    ) {
        let output = view.output.clone();
        let Some(info) = self.outputs.info(&output) else {
            release_hold(view);
            return;
        };
        let Some((ow, _)) = info.logical_size else {
            release_hold(view);
            return;
        };
        let x = capture_x(ow as f32, sw);
        let frame = manager.capture_output_region(0, &output, x, 0, sw as i32, sh as i32, qh, ());
        view.capture = Some(Capture {
            frame,
            width: 0,
            height: 0,
            stride: 0,
            pool: None,
            buffer: None,
        });
    }

    /// The copy is in: frost it and draw again. A copy that arrives while the
    /// card is open may have the card in it, so it is dropped; a failure stops
    /// asking.
    fn finish_capture(&mut self, idx: usize, cap: Capture, qh: &QueueHandle<Self>) {
        let Capture {
            frame,
            width,
            height,
            stride,
            pool,
            buffer,
        } = cap;
        frame.destroy();
        if let Some(buffer) = buffer {
            buffer.destroy();
        }
        let view = &mut self.views[idx];
        view.capture_hold = false;
        if view.hidden {
            return;
        }
        let Some(mut pool) = pool else {
            release_hold(view);
            self.redraw_all(qh);
            return;
        };
        let scale = view.scale;
        let (sw, sh) = (view.size.0 as f32, view.size.1 as f32);
        let (body, _) = self.app.body_shape((sw, sh));
        let len = capture_len(height, stride);
        let frost = pool
            .mmap()
            .get(..len)
            .and_then(|data| glass::frost(data, stride as usize, width, height, scale, Some(body)));
        match frost {
            Some(frost) => view.frost = Some(frost),
            None => release_hold(view),
        }
        self.redraw_all(qh);
    }
}

impl ShmHandler for Platform {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

impl ProvidesRegistryState for Platform {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry
    }

    registry_handlers![OutputState, SeatState];
}

smithay_client_toolkit::delegate_registry!(Platform);
smithay_client_toolkit::delegate_dispatch2!(Platform);

impl Platform {
    /// Start the Wayland drag for a finished file. The source outlives this
    /// call until the compositor reports the drag finished or cancelled.
    fn start_file_drag(&mut self, path: String, qh: &QueueHandle<Self>) {
        let surface = self
            .hovered_views
            .iter()
            .find_map(|id| {
                self.views
                    .iter()
                    .find(|v| v.id == *id && !v.hidden)
                    .map(|v| v.layer.wl_surface().clone())
            })
            .or_else(|| {
                self.views
                    .iter()
                    .find(|v| !v.hidden)
                    .map(|v| v.layer.wl_surface().clone())
            });
        let Some(surface) = surface else {
            return;
        };
        let (Some(manager), Some(device)) =
            (self.data_device_manager.as_ref(), self.data_device.as_ref())
        else {
            return;
        };
        let source = manager.create_drag_and_drop_source(qh, ["text/uri-list"], DndAction::Copy);
        self.drag_path = Some(file_uri(&path));
        source.start_drag(device, &surface, None, self.last_press_serial);
        self.drag_source = Some(source);
    }
}

/// `file://` plus the path, with everything outside the URI unreserved set
/// percent-encoded (spaces, brackets, non-ASCII).
fn file_uri(path: &str) -> String {
    let mut uri = String::from("file://");
    for byte in path.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~/".contains(&byte) {
            uri.push(byte as char);
        } else {
            uri.push_str(&format!("%{byte:02X}"));
        }
    }
    uri
}

/// Whether `gtk-launch` is installed. It ships with gtk3/gtk4, so it is
/// optional: without it a notice offers no Open chip.
fn launcher_available() -> bool {
    std::env::var_os("PATH").is_some_and(|path| {
        std::env::split_paths(&path).any(|dir| dir.join("gtk-launch").is_file())
    })
}

/// Whether `id` names a desktop file in the XDG application directories, so
/// a notice's Open chip is only offered when it can start something.
fn desktop_entry_exists(id: &str) -> bool {
    let file = desktop_entry_file(id);
    let mut dirs: Vec<std::path::PathBuf> = Vec::new();
    match std::env::var_os("XDG_DATA_HOME") {
        Some(home) => dirs.push(std::path::PathBuf::from(home)),
        None => {
            if let Some(home) = std::env::var_os("HOME") {
                dirs.push(std::path::PathBuf::from(home).join(".local/share"));
            }
        }
    }
    let sys = std::env::var_os("XDG_DATA_DIRS")
        .map(|d| d.to_string_lossy().into_owned())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    dirs.extend(
        sys.split(':')
            .filter(|d| !d.is_empty())
            .map(std::path::PathBuf::from),
    );
    dirs.iter().any(|dir| dir.join(&file).is_file())
}

/// `applications/<id>.desktop`; a hint that already carries the suffix is not
/// doubled.
fn desktop_entry_file(id: &str) -> std::path::PathBuf {
    let name = id.strip_suffix(".desktop").unwrap_or(id);
    std::path::Path::new("applications").join(format!("{name}.desktop"))
}

/// Start the app a notice came from. `gtk-launch` resolves the desktop file;
/// a short-lived thread reaps it so no zombie is left behind.
fn launch_app(app_id: String) {
    let _ = std::thread::Builder::new()
        .name("notice-open".into())
        .spawn(move || {
            let _ = std::process::Command::new("gtk-launch")
                .arg(app_id)
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status();
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_surface_keeps_room_for_the_theme_and_the_width() {
        // Classic hangs from the edge: no gap, no shadow room below.
        assert_eq!(surface(Theme::Classic, 620.0), (660.0, 388.0));
        // Diorama floats: 8 DIP of gap and 20 of shadow below.
        assert_eq!(surface(Theme::Diorama, 620.0), (660.0, 416.0));
        // A wider card gets a wider surface, not a clipped one.
        assert_eq!(surface(Theme::Diorama, 900.0).0, 940.0);
    }

    #[test]
    fn a_file_path_becomes_a_uri() {
        assert_eq!(
            file_uri("/home/me/Clip [a].mp4"),
            "file:///home/me/Clip%20%5Ba%5D.mp4"
        );
        assert_eq!(file_uri("/tmp/a-b_c.d"), "file:///tmp/a-b_c.d");
        assert_eq!(file_uri("/tmp/é"), "file:///tmp/%C3%A9");
    }

    #[test]
    fn min_screen_uses_the_smallest_logical_size() {
        assert_eq!(
            min_screen([(1920.0, 1080.0), (2560.0, 1440.0)].into_iter()),
            Some((1920.0, 1080.0))
        );
        assert_eq!(
            min_screen([(1920.0, 1080.0)].into_iter()),
            Some((1920.0, 1080.0))
        );
        assert_eq!(min_screen(std::iter::empty()), None);
    }

    #[test]
    fn capture_x_centres_the_copy_on_the_output() {
        assert_eq!(capture_x(1920.0, 660.0), 630);
        assert_eq!(capture_x(2560.0, 660.0), 950);
        assert_eq!(capture_x(1921.0, 660.0), 631);
        assert_eq!(capture_x(1922.0, 660.0), 631);
    }

    #[test]
    fn capture_pool_matches_the_buffer_size_exactly() {
        assert_eq!(capture_len(388, 2644), 1_025_872);
        assert_ne!(capture_len(388, 2644) % 64, 0);
    }

    #[test]
    fn ime_done_applies_delete_commit_preedit_in_order() {
        let mut app = App::with_settings(0.0, notch_ui::settings::Settings::default());
        app.show_downloads_page(0.0);
        assert!(app.pointer_pressed(0.1, Point::new(100.0, 66.0), (660.0, 460.0)));
        assert_eq!(app.ime_target(), Some(ImeField::Downloads));
        assert!(app.ime_commit("abcd"));
        let mut pending = ImePending {
            delete: Some((1, 0)),
            commit: Some("X".into()),
            preedit: Some(("Y".into(), 0, 1)),
        };
        assert!(pending.apply(&mut app));
        assert_eq!(app.ime_surrounding().unwrap().0, "abcX");
        assert!(app.ime_clear_preedit());
        let mut empty = ImePending::default();
        assert!(!empty.apply(&mut app));
    }

    #[test]
    fn a_desktop_hint_names_one_file_not_two_suffixes() {
        assert_eq!(
            desktop_entry_file("firefox"),
            std::path::Path::new("applications/firefox.desktop")
        );
        assert_eq!(
            desktop_entry_file("firefox.desktop"),
            std::path::Path::new("applications/firefox.desktop")
        );
    }
}
