//! The Wayland layer: one overlay layer-surface, a software buffer, a frame
//! callback only while something moves, and the input region taken from the
//! same hit test the island draws with.
//!
//! This is the third backend of the same contract the reference implements
//! twice (Win32 and AppKit): create, place, show, click-through, frame,
//! redraw, pointer. Nothing here decides what the island looks like.

use std::cell::RefCell;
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

use crate::services::bluetooth::{self, BluetoothService};
use crate::services::downloader;
use crate::services::fan::{self, FanService};
use crate::services::fullscreen;
use crate::services::lyrics::{self, LyricsService};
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
        slot::{Buffer, Slot, SlotPool},
        Shm, ShmHandler,
    },
};
use wayland_client::{
    globals::registry_queue_init,
    protocol::{
        wl_data_device::WlDataDevice, wl_data_device_manager::DndAction,
        wl_data_source::WlDataSource, wl_keyboard, wl_output, wl_pointer, wl_seat, wl_shm,
        wl_surface,
    },
    Connection, Proxy, QueueHandle, WEnum,
};

use crate::app::App;
use crate::services::stats::Stats;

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
    let theme = settings.theme;
    let surf = surface(theme, settings.expanded_width);
    let compositor =
        CompositorState::bind(&globals, &qh).map_err(|e| format!("compositor: {e}"))?;
    let layer_shell = LayerShell::bind(&globals, &qh).map_err(|e| format!("layer shell: {e}"))?;
    let shm = Shm::bind(&globals, &qh).map_err(|e| format!("wl_shm: {e}"))?;
    // The Settings window needs a desktop window; a compositor without
    // xdg-shell keeps the island's own advanced page instead.
    let xdg = XdgShell::bind(&globals, &qh).ok();

    // The island lives on the output at the origin (the primary one); with no
    // such output, the largest.
    let data_device_manager = DataDeviceManagerState::bind(&globals, &qh).ok();
    let outputs = OutputState::new(&globals, &qh);
    // The Glass theme frosts its own copy of the screen; a compositor without
    // wlr-screencopy keeps the see-through tint.
    let screencopy = globals
        .bind::<ZwlrScreencopyManagerV1, _, ()>(&qh, 1..=3, ())
        .ok();
    let output = pick_output(&outputs);
    let scale = output
        .as_ref()
        .and_then(|o| outputs.info(o))
        .map(|i| i.scale_factor.max(1) as f32)
        .unwrap_or(1.0);

    let surface = compositor.create_surface(&qh);
    let layer = layer_shell.create_layer_surface(
        &qh,
        surface,
        Layer::Overlay,
        Some("notch"),
        output.as_ref(),
    );
    layer.set_anchor(Anchor::TOP);
    layer.set_size(surf.0 as u32, surf.1 as u32);
    // -1: do not be pushed down by another surface's exclusive zone (waybar
    // reserves the top strip); the island sits on the screen edge.
    layer.set_exclusive_zone(-1);
    layer.set_keyboard_interactivity(KeyboardInteractivity::None);
    // A first commit with no buffer so the compositor sends the configure.
    layer.commit();

    // Three buffers: the compositor may still hold the last one while the next
    // frame is drawn, and with a single slot `create_buffer` would fail and the
    // frame would be dropped.

    let started = Instant::now();
    let mut stats = Stats::default();
    stats.seed();
    let mut app = App::with_settings(0.0, settings);
    app.set_battery(stats.battery_state(), 0.0);
    app.set_focus_sessions(store::load_focus());
    app.set_tasks(store::load_tasks());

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
        layer,
        settings_window: None,
        media: media_service,
        processes: process_service,
        meter: meter_service,
        lyrics: lyrics_service,
        notifications: notification_server,
        tray: Some(tray_handle),
        tray_host,
        downloads: download_host,
        _bluetooth: bluetooth_service,
        fan: fan_service,
        text: Rc::new(RefCell::new(Text::new())),
        _volume: volume_service,
        pool: None,
        format: wl_shm::Format::Argb8888,
        pointer: None,
        keyboard: None,
        ctrl_held: false,
        data_device_manager,
        data_device: None,
        drag_source: None,
        drag_path: None,
        last_press_serial: 0,
        output,
        screencopy,
        capture: None,
        capture_failed: false,
        capture_hold: false,
        capture_hold_at: 0.0,
        keyboard_mode: KeyboardInteractivity::None,
        canvas: None,
        app,
        surf,
        ready: false,
        size: (surf.0 as u32, surf.1 as u32),
        scale,
        frame_pending: false,
        frame_time: 0,
        media_checked_at: -10.0,
        fullscreen_checked_at: -10.0,
        started,
        qh,
        handle: handle.clone(),
        signal,
        stats,
        was_open: false,
        wake: None,
        writable,
        region_key: None,
    };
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
    // A guarded stop (or an error) still keeps the song's place.
    result.map_err(|e| format!("dispatch: {e}"))
}

/// The output at the origin if there is one, else the largest.
fn pick_output(state: &OutputState) -> Option<wl_output::WlOutput> {
    let all: Vec<wl_output::WlOutput> = state.outputs().collect();
    let mut largest: Option<(i64, wl_output::WlOutput)> = None;

    for o in &all {
        let Some(info) = state.info(o) else { continue };
        let (Some((x, y)), Some((w, h))) = (info.logical_position, info.logical_size) else {
            continue;
        };
        if x <= 0 && y <= 0 && x + w > 0 && y + h > 0 {
            return Some(o.clone());
        }
        let area = w as i64 * h as i64;
        if largest.as_ref().is_none_or(|(a, _)| area > *a) {
            largest = Some((area, o.clone()));
        }
    }

    largest.map(|(_, o)| o).or_else(|| all.first().cloned())
}

/// The screen copy in flight: the frame, and the shm pool and buffer it will
/// fill once the compositor says what size and format it wants.
struct Capture {
    frame: ZwlrScreencopyFrameV1,
    width: u32,
    height: u32,
    stride: u32,
    pool: Option<SlotPool>,
    buffer: Option<Buffer>,
    slot: Option<Slot>,
}

struct Platform {
    registry: RegistryState,
    seats: SeatState,
    outputs: OutputState,
    shm: Shm,
    compositor: CompositorState,
    xdg: Option<XdgShell>,
    layer: LayerSurface,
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
    /// Requests for the tray host worker (the items waybar lists).
    tray_host: Sender<trayhost::Request>,
    /// Requests for the yt-dlp worker (the Downloads page).
    downloads: Sender<downloader::Request>,
    /// Created on the first draw, when the compositor's shm formats are known.
    pool: Option<SlotPool>,
    format: wl_shm::Format,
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
    /// The output the island is on, for the Glass frost's screen copy.
    output: Option<wl_output::WlOutput>,
    screencopy: Option<ZwlrScreencopyManagerV1>,
    /// The screen copy in flight, and whether one already failed for good.
    capture: Option<Capture>,
    capture_failed: bool,
    /// The card waits for a fresh copy before it opens: the copy must not
    /// contain the card itself.
    capture_hold: bool,
    /// When the wait began, so a copy that never comes cannot keep it shut.
    capture_hold_at: f64,
    /// The layer's current keyboard interactivity; a change is committed with
    /// the next buffer.
    keyboard_mode: KeyboardInteractivity,
    canvas: Option<SkiaCanvas>,
    app: App,
    /// The fixed surface size this theme asks for.
    surf: (f32, f32),
    /// The layer's first configure arrived; a buffer before it is a protocol
    /// error (an early media/volume event used to draw too soon).
    ready: bool,
    /// Logical size the compositor gave the surface.
    size: (u32, u32),
    scale: f32,
    frame_pending: bool,
    /// When the last frame was drawn; frames are capped to 60 Hz even on a
    /// 144 Hz panel (a thin bar gains nothing above that and costs ~3× the
    /// CPU).
    /// The compositor frame stamp of the last presented frame, 0 before the
    /// first one.
    frame_time: u32,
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
    /// Whether the settings file may be replaced (a file we could not read
    /// is left alone).
    writable: bool,
    /// The mode and surface the current input region was built for. The region
    /// persists across commits, so it is only rebuilt when these change.
    region_key: Option<(bool, Option<Rect>)>,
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
        let scale = self.scale;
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
        let scale = self.scale;
        let format = self.format;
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
        let fan_state = self.fan.as_ref().map(|service| service.state());
        settings_window::draw(
            canvas,
            &settings,
            section,
            (pw as f32 / scale, ph as f32 / scale),
            fan_state.as_ref(),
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
        match settings_window::hit(&settings, section, at, fan_state.as_ref()) {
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
        self.sync_surface();
        self.persist();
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
                platform.redraw(&qh);
                platform.schedule_wake();
                TimeoutAction::Drop
            },
        );
    }

    fn now(&self) -> f64 {
        self.started.elapsed().as_secs_f64()
    }

    /// Draw one frame, set the input region, present, and ask for another
    /// frame only if something is still moving.
    fn redraw(&mut self, qh: &QueueHandle<Self>) {
        self.drain_requests();
        self.drain_notice_closes();
        // The card takes the keyboard only while it is open; a field is
        // focused by a click, and the compositor sends keys from then on.
        let want = if self.app.is_open() {
            KeyboardInteractivity::OnDemand
        } else {
            KeyboardInteractivity::None
        };
        if want != self.keyboard_mode {
            self.layer.set_keyboard_interactivity(want);
            self.keyboard_mode = want;
        }
        self.maybe_capture(qh);
        // The card opens on a copy taken before it was drawn: hold the last
        // frame (the closed island) until the copy is in.
        if self.capture_hold {
            return;
        }
        if !self.ready {
            return;
        }
        self.sync_surface();
        let (lw, lh) = self.size;
        if lw == 0 || lh == 0 {
            return;
        }
        let scale = self.scale;
        let w = (lw as f32 * scale).round().max(1.0) as u32;
        let h = (lh as f32 * scale).round().max(1.0) as u32;

        let stale = self
            .canvas
            .as_ref()
            .is_none_or(|c| c.pixmap().width() != w || c.pixmap().height() != h);
        if stale {
            self.canvas = SkiaCanvas::with_text(w, h, scale, Rc::clone(&self.text));
        }
        let Some(canvas) = self.canvas.as_mut() else {
            return;
        };

        canvas.clear();
        self.app.draw(canvas, (lw as f32, lh as f32));

        if self.pool.is_none() {
            // Abgr8888 is RGBA in memory — exactly what tiny-skia produces —
            // so the frame can be copied without swapping channels.
            self.format = if self.shm.formats().contains(&wl_shm::Format::Abgr8888) {
                wl_shm::Format::Abgr8888
            } else {
                wl_shm::Format::Argb8888
            };
            self.pool =
                SlotPool::new((self.surf.0 * self.surf.1 * 4.0 * 3.0) as usize, &self.shm).ok();
        }
        let Some(pool) = self.pool.as_mut() else {
            return;
        };

        let stride = (w * 4) as i32;
        let (buffer, data) = match pool.create_buffer(w as i32, h as i32, stride, self.format) {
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
        if self.format == wl_shm::Format::Abgr8888 {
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
        let key = (self.app.is_open(), mask.bounds());
        // Held only so it outlives the commit below.
        let _region = if self.region_key != Some(key) {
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
                self.layer.set_input_region(Some(region.wl_region()));
                self.region_key = Some(key);
            }
            region
        } else {
            None
        };

        let surface = self.layer.wl_surface().clone();
        surface.damage_buffer(0, 0, w as i32, h as i32);

        // The frame callback must be part of this commit: asked for after a
        // commit it is only registered by the next one, and at rest there is
        // no next commit.
        if self.app.needs_frames() {
            self.request_frame(qh);
        }

        let _ = buffer.attach_to(&surface);
        self.layer.commit();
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
        self.redraw(qh);
    }

    /// Send what the app asked its workers for, wherever the request was
    /// made: a pointer, the tick, or a startup flag.
    fn drain_requests(&mut self) {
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
    fn sync_surface(&mut self) {
        let screen = self
            .output
            .as_ref()
            .and_then(|o| self.outputs.info(o))
            .and_then(|i| i.logical_size)
            .map(|(w, h)| (w as f32, h as f32))
            .unwrap_or((1440.0, 900.0));
        self.app.set_screen(screen.0, screen.1);
        let want = self.app.surface_need();
        if want == self.surf {
            return;
        }
        if (want.0 < self.surf.0 || want.1 < self.surf.1) && !self.app.shrink_ok() {
            return;
        }
        self.surf = want;
        self.size = (want.0 as u32, want.1 as u32);
        self.canvas = None;
        // The pool was sized for the old surface; the next draw makes a new one.
        self.pool = None;
        self.layer.set_size(want.0 as u32, want.1 as u32);
        self.layer.commit();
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
        if self.capture_hold && self.now() - self.capture_hold_at > 0.5 {
            self.release_hold();
            let qh = self.qh.clone();
            self.redraw(&qh);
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
            // The setting is asked first, so `niri` is never spawned while it
            // is off; switching it off while hidden shows the island again on
            // this same tick.
            let hidden = self.app.hide_in_fullscreen() && fullscreen::focused_fullscreen();
            if self.app.set_fullscreen_hidden(hidden, now) {
                let qh = self.qh.clone();
                self.redraw(&qh);
            }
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
            if minute_changed || battery_changed || self.app.mode() != before {
                let qh = self.qh.clone();
                self.redraw(&qh);
            }
            return;
        }
        self.app.set_stats(self.stats.data());
        let now = self.now();
        self.app.tick(now);
        let qh = self.qh.clone();
        self.redraw(&qh);
    }

    /// Save the settings when a press changed them.
    fn persist(&mut self) {
        if self.app.take_focus_dirty() && self.writable {
            if let Err(e) = store::save_focus(self.app.focus_sessions()) {
                eprintln!("focus: {e}");
            }
        }
        if self.app.take_tasks_dirty() && self.writable {
            if let Err(e) = store::save_tasks(self.app.tasks()) {
                eprintln!("tasks: {e}");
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
        self.sync_surface();
        self.persist();
        let qh = self.qh.clone();
        self.tick_and_redraw(&qh);
    }

    fn request_frame(&mut self, qh: &QueueHandle<Self>) {
        if self.frame_pending {
            return;
        }
        let surface = self.layer.wl_surface().clone();
        surface.frame(qh, FrameCallbackData(surface.clone()));
        self.frame_pending = true;
    }
}

impl CompositorHandler for Platform {
    fn scale_factor_changed(
        &mut self,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        new_factor: i32,
    ) {
        let scale = new_factor.max(1) as f32;
        if (scale - self.scale).abs() > f32::EPSILON {
            self.scale = scale;
            self.canvas = None;
            self.redraw(qh);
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
        if surface != self.layer.wl_surface() {
            return;
        }
        self.frame_pending = false;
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
        let elapsed = time.wrapping_sub(self.frame_time) as f64;
        if self.frame_time != 0 && time != self.frame_time && elapsed < interval {
            self.request_frame(qh);
            // A frame request only counts once the surface is committed
            // (see the note below). Without this commit the callback never
            // comes back and the animation stalls until the next pointer
            // event or the one-second timer — the 2 fps the user saw.
            self.layer.commit();
            return;
        }
        self.frame_time = time;
        self.app.tick(now);
        self.publish_on_open();
        self.redraw(qh);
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
        _qh: &QueueHandle<Self>,
        _output: wl_output::WlOutput,
    ) {
    }

    fn update_output(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _output: wl_output::WlOutput,
    ) {
    }

    fn output_destroyed(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _output: wl_output::WlOutput,
    ) {
    }
}

impl LayerShellHandler for Platform {
    fn closed(&mut self, _conn: &Connection, _qh: &QueueHandle<Self>, _layer: &LayerSurface) {
        self.persist();
        self.signal.stop();
    }

    fn configure(
        &mut self,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
        _layer: &LayerSurface,
        configure: LayerSurfaceConfigure,
        _serial: u32,
    ) {
        if configure.new_size.0 > 0 {
            self.size.0 = configure.new_size.0;
        }
        if configure.new_size.1 > 0 {
            self.size.1 = configure.new_size.1;
        }
        self.ready = true;
        self.redraw(qh);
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
        let Some(w) = self.settings_window.as_mut() else {
            return;
        };
        if window.wl_surface() != w.window.wl_surface() {
            return;
        }
        let scale = self.scale;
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

    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}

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
            if &event.surface != self.layer.wl_surface() {
                continue;
            }
            match event.kind {
                PointerEventKind::Enter { .. } => {
                    self.app.pointer_entered(now);
                    self.schedule_wake();
                    changed = true;
                }
                PointerEventKind::Leave { .. } => {
                    self.app.pointer_left(now);
                    self.schedule_wake();
                    changed = true;
                }
                PointerEventKind::Motion { .. } => {
                    let at = Point::new(event.position.0 as f32, event.position.1 as f32);
                    if self.app.pointer_moved(now, at) {
                        changed = true;
                    }
                    let (lw, lh) = self.size;
                    if self.app.pointer_hover(at, (lw as f32, lh as f32)) {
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
                    let (lw, lh) = self.size;
                    let at = Point::new(event.position.0 as f32, event.position.1 as f32);
                    if self.app.pointer_pressed(now, at, (lw as f32, lh as f32)) {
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
                        self.sync_surface();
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
        _surface: &wl_surface::WlSurface,
        _serial: u32,
        _raw: &[u32],
        _keysyms: &[smithay_client_toolkit::seat::keyboard::Keysym],
    ) {
    }

    fn leave(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _keyboard: &wl_keyboard::WlKeyboard,
        _surface: &wl_surface::WlSurface,
        _serial: u32,
    ) {
        if self.app.keyboard_left() {
            let qh = self.qh.clone();
            self.tick_and_redraw(&qh);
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

impl Dispatch2<ZwlrScreencopyFrameV1, Platform> for () {
    fn event(
        &self,
        platform: &mut Platform,
        frame: &ZwlrScreencopyFrameV1,
        event: zwlr_screencopy_frame_v1::Event,
        _: &Connection,
        qh: &QueueHandle<Platform>,
    ) {
        match event {
            zwlr_screencopy_frame_v1::Event::Buffer {
                format,
                width,
                height,
                stride,
            } => {
                let Some(mut cap) = platform.capture.take() else {
                    return;
                };
                let WEnum::Value(format) = format else {
                    platform.capture_failed = true;
                    return;
                };
                let len = ((height as usize * stride as usize) + 63) & !63;
                let Ok(mut pool) = SlotPool::new(len, &platform.shm) else {
                    platform.capture_failed = true;
                    return;
                };
                let Ok(slot) = pool.new_slot(len) else {
                    platform.capture_failed = true;
                    return;
                };
                let Ok(buffer) = pool.create_buffer_in(
                    &slot,
                    width as i32,
                    height as i32,
                    stride as i32,
                    format,
                ) else {
                    platform.capture_failed = true;
                    return;
                };
                frame.copy(buffer.wl_buffer());
                cap.width = width;
                cap.height = height;
                cap.stride = stride;
                cap.pool = Some(pool);
                cap.buffer = Some(buffer);
                cap.slot = Some(slot);
                platform.capture = Some(cap);
            }
            zwlr_screencopy_frame_v1::Event::Ready { .. } => {
                if let Some(cap) = platform.capture.take() {
                    platform.finish_capture(cap, qh);
                }
            }
            zwlr_screencopy_frame_v1::Event::Failed => {
                if let Some(cap) = platform.capture.take() {
                    cap.frame.destroy();
                }
                platform.release_hold();
                platform.redraw(qh);
            }
            _ => {}
        }
    }
}

impl Platform {
    /// Take a fresh copy of the screen behind the island while it is at rest:
    /// with the card open the copy would show the card itself.
    fn maybe_capture(&mut self, qh: &QueueHandle<Self>) {
        if self.capture.is_some() || self.capture_failed {
            return;
        }
        let Some(manager) = self.screencopy.clone() else {
            return;
        };
        if self.app.settings().theme != Theme::Glass {
            return;
        }
        let (sw, sh) = (self.size.0 as f32, self.size.1 as f32);
        if sw <= 0.0 || sh <= 0.0 {
            return;
        }
        let (body, _) = self.app.body_shape((sw, sh));
        if self.app.is_open() {
            // A copy for this open is already on show.
            if self.app.frost().is_some() {
                return;
            }
            // Only a card that has just left the rest shape: a theme switched
            // while it is open would put the card into its own copy.
            if body.h > 80.0 {
                return;
            }
            // Ask now and hold the closed frame: the compositor copies the
            // screen on its next frame, and the card must not be in it.
            self.capture_hold = true;
            self.capture_hold_at = self.now();
            self.start_capture(&manager, qh, sw, sh);
            return;
        }
        // Back at rest: drop the copy, so the next open takes a new one.
        if body.h <= 80.0 {
            self.app.set_frost(None);
            self.capture_failed = false;
        }
    }

    /// Ask for the screen behind the island, `sw`×`sh` DIPs at the top edge.
    fn start_capture(
        &mut self,
        manager: &ZwlrScreencopyManagerV1,
        qh: &QueueHandle<Self>,
        sw: f32,
        sh: f32,
    ) {
        let Some(output) = self.output.clone() else {
            self.release_hold();
            return;
        };
        let Some(info) = self.outputs.info(&output) else {
            self.release_hold();
            return;
        };
        let Some((ow, _)) = info.logical_size else {
            self.release_hold();
            return;
        };
        let x = ((ow as f32 - sw) / 2.0).round() as i32;
        let frame = manager.capture_output_region(0, &output, x, 0, sw as i32, sh as i32, qh, ());
        self.capture = Some(Capture {
            frame,
            width: 0,
            height: 0,
            stride: 0,
            pool: None,
            buffer: None,
            slot: None,
        });
    }

    /// Stop waiting for a copy: draw the card with the see-through tint.
    fn release_hold(&mut self) {
        self.capture_hold = false;
        self.capture_failed = true;
    }

    /// The copy is in: frost it and draw again. A copy that arrives while the
    /// card is open may have the card in it, so it is dropped; a failure stops
    /// asking.
    fn finish_capture(&mut self, cap: Capture, qh: &QueueHandle<Self>) {
        let Capture {
            frame,
            width,
            height,
            stride,
            pool,
            buffer,
            slot,
        } = cap;
        frame.destroy();
        self.capture_hold = false;
        let (Some(mut pool), Some(buffer), Some(slot)) = (pool, buffer, slot) else {
            self.release_hold();
            self.redraw(qh);
            return;
        };
        // Release the buffer so its pixels can be read.
        drop(buffer);
        let scale = self.scale;
        let (sw, sh) = (self.size.0 as f32, self.size.1 as f32);
        let (body, _) = self.app.body_shape((sw, sh));
        let frost = pool
            .canvas(&slot)
            .and_then(|data| glass::frost(data, stride as usize, width, height, scale, Some(body)));
        match frost {
            Some(frost) => self.app.set_frost(Some(frost)),
            None => self.release_hold(),
        }
        self.redraw(qh);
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
        let (Some(manager), Some(device)) =
            (self.data_device_manager.as_ref(), self.data_device.as_ref())
        else {
            return;
        };
        let source = manager.create_drag_and_drop_source(qh, ["text/uri-list"], DndAction::Copy);
        self.drag_path = Some(file_uri(&path));
        source.start_drag(
            device,
            self.layer.wl_surface(),
            None,
            self.last_press_serial,
        );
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
