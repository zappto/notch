//! Titik masuk aplikasi: menyusun backend Wayland, state, dan loop.
//!
//! `--render-pill` dan `--render-open` menggambar island ke PNG tanpa
//! compositor (checkpoint bentuk); tanpa argumen, island hidup di layer
//! overlay niri.

#![forbid(unsafe_code)]

mod app;
mod platform;
mod services;

use std::process::ExitCode;

use notch_core::data::battery;
use notch_core::data::notice::{compose, Notice};
use notch_core::datetime::{days_from_civil, Local};
use notch_core::geom::{Color, Rect};
use notch_diorama::{Clock, Moment, View};
use notch_render::SkiaCanvas;
use notch_ui::activities;
use notch_ui::canvas::Canvas;
use notch_ui::island::{Geom, HudKind, HIT_MARGIN, SHOULDER};
use notch_ui::pages::header;
use notch_ui::pages::markets as markets_page;
use notch_ui::pages::media;
use notch_ui::pages::settings as settings_page;
use notch_ui::pages::system::{self, Module};
use notch_ui::pages::tray;
use notch_ui::pages::window as settings_window;
use notch_ui::pages::{card_height, header_rect, PageKind};
use notch_ui::settings::IdleStyle;
use notch_ui::themes::{classic, glass, pill, Theme};

/// Margin around the island in the PNG, so its border and shoulders are
/// visible against the desktop colour. The top edge stays flush: the island
/// hangs from the top of the screen.
const MARGIN: f32 = 14.0;

/// Desktop colour behind the island, to see the silhouette.
const DESKTOP: Color = Color::rgb(0x1B, 0x1B, 0x1F);

/// Find a signed-in Apple Music in a browser, check the token and keep it.
fn apple_connect() -> ExitCode {
    match services::apple::connect() {
        Ok(where_) => {
            println!("connected: {where_}");
            ExitCode::SUCCESS
        }
        Err(why) => {
            println!("{why}");
            ExitCode::FAILURE
        }
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();

    if args.iter().any(|a| a == "--apple-connect") {
        return apple_connect();
    }
    if args.iter().any(|a| a == "--apple-disconnect") {
        println!(
            "{}",
            if services::apple::clear_token() {
                "disconnected"
            } else {
                "no Apple Music token stored"
            }
        );
        return ExitCode::SUCCESS;
    }
    if args.iter().any(|a| a == "--apple-status") {
        println!(
            "{}",
            if services::apple::token().is_some() {
                "connected"
            } else {
                "disconnected"
            }
        );
        return ExitCode::SUCCESS;
    }
    if let Some(i) = args.iter().position(|a| a == "--apple-lyrics") {
        let title = args.get(i + 1).map(String::as_str).unwrap_or("");
        let artist = args.get(i + 2).map(String::as_str).unwrap_or("");
        let album = args.get(i + 3).map(String::as_str).unwrap_or("");
        let mut apple = services::apple::Apple::new();
        match apple.lyrics_for(title, artist, album, 0) {
            Some(ttml) => println!("found {} bytes of TTML", ttml.len()),
            None => println!("no lyrics"),
        }
        return ExitCode::SUCCESS;
    }

    let flag = args.iter().position(|a| {
        a == "--render-pill"
            || a == "--render-open"
            || a == "--render-settings"
            || a == "--render-advanced"
            || a == "--render-media"
            || a == "--render-focus"
            || a == "--render-tasks"
            || a == "--render-notice"
            || a == "--render-window"
            || a == "--render-markets"
            || a == "--render-hud"
            || a == "--render-tray"
            || a == "--render-downloads"
    });

    let Some(i) = flag else {
        let open_settings = args.iter().any(|a| a == "--settings");
        let open_tray = args.iter().any(|a| a == "--tray");
        let open_downloads = args.iter().any(|a| a == "--downloads");
        let open_focus = args.iter().any(|a| a == "--focus");
        let open_tasks = args.iter().any(|a| a == "--tasks");
        let open_prayer = args.iter().any(|a| a == "--prayer");
        let download = args
            .iter()
            .position(|a| a == "--download")
            .and_then(|i| args.get(i + 1).cloned());
        return match platform::run(
            open_settings,
            open_tray,
            open_downloads,
            open_focus,
            open_tasks,
            open_prayer,
            download,
        ) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("notch: {e}");
                ExitCode::FAILURE
            }
        };
    };

    let open = args[i] != "--render-pill";
    let settings_page = args[i] == "--render-settings";
    let advanced = args[i] == "--render-advanced";
    let media_page = args[i] == "--render-media";
    let focus_page = args[i] == "--render-focus";
    let tasks_page_flag = args[i] == "--render-tasks";
    let tray_page = args[i] == "--render-tray";
    let downloads_page = args[i] == "--render-downloads";
    let downloads_empty = downloads_page && args.get(i + 2).map(String::as_str) == Some("empty");
    let path = args
        .get(i + 1)
        .cloned()
        .unwrap_or_else(|| "notch.png".to_string());
    let player = args.get(i + 2).cloned();

    if args[i] == "--render-notice" {
        return match render_notice(&path) {
            Ok(line) => {
                println!("{line}");
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("render failed: {e}");
                ExitCode::FAILURE
            }
        };
    }
    if args[i] == "--render-hud" {
        return match render_hud(&path) {
            Ok(line) => {
                println!("{line}");
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("render failed: {e}");
                ExitCode::FAILURE
            }
        };
    }

    if args[i] == "--render-markets" {
        return match render_markets(&path) {
            Ok(line) => {
                println!("{line}");
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("render failed: {e}");
                ExitCode::FAILURE
            }
        };
    }

    if args[i] == "--render-window" {
        return match render_window(&path, args.get(i + 2).map(String::as_str)) {
            Ok(line) => {
                println!("{line}");
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("render failed: {e}");
                ExitCode::FAILURE
            }
        };
    }

    let tray_index = tray_page
        .then(|| args.get(i + 2).and_then(|value| value.parse().ok()))
        .flatten();
    let tray_scroll = if tray_page {
        args.get(i + 3)
            .and_then(|value| value.parse().ok())
            .unwrap_or(0.0)
    } else {
        0.0
    };
    match render(
        &path,
        open,
        settings_page,
        advanced,
        media_page,
        tray_page,
        tray_index,
        tray_scroll,
        downloads_page,
        focus_page,
        tasks_page_flag,
        downloads_empty,
        player.as_deref(),
    ) {
        Ok(line) => {
            println!("{line}");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("render failed: {e}");
            ExitCode::FAILURE
        }
    }
}

/// Draw the notice capsule with its Show chip and the app's own colour (the
/// lane's own evidence), and save it.
fn render_notice(path: &str) -> Result<String, String> {
    let notice = Notice {
        id: 1,
        app: "Telegram Desktop".into(),
        app_id: "org.telegram.desktop".into(),
        summary: "Rina".into(),
        body: "the deck is up".into(),
        urgency: 1,
        launch: Some("org.telegram.desktop".into()),
        count: 1,
    };
    let said = compose(&notice).ok_or_else(|| "no words".to_string())?;
    let scale = 2.0;
    let (w, h, r) = (
        activities::NOTICE_W,
        activities::NOTICE_H,
        activities::NOTICE_R,
    );
    let mut c = SkiaCanvas::new(
        ((w + 2.0 * MARGIN) * scale).round() as u32,
        ((h + 2.0 * MARGIN) * scale).round() as u32,
        scale,
    )
    .ok_or_else(|| "could not allocate the canvas".to_string())?;
    c.fill_rect(
        Rect::new(0.0, 0.0, w + 2.0 * MARGIN, h + 2.0 * MARGIN),
        DESKTOP,
    );
    c.set_look(notch_ui::look::of(Theme::Pill, false));
    let body = Rect::new(MARGIN, MARGIN, w, h);
    pill::draw_body(&mut c, body, r, true, scale);
    activities::draw_notice(&mut c, body, &notice, &said, None, None, Some("Reply"));
    c.pixmap()
        .save_png(path)
        .map_err(|e| format!("writing {path}: {e}"))?;
    Ok(format!(
        "saved {path} {}x{}px at {scale}x (notice with its action chip)",
        c.pixmap().width(),
        c.pixmap().height()
    ))
}

fn render_hud(path: &str) -> Result<String, String> {
    let kind = HudKind::Bluetooth {
        name: "Sound Buds".into(),
        connected: true,
        battery: Some(80),
        audio: true,
    };
    let scale = 2.0;
    let (w, h, r) = activities::hud_size(&kind, true);
    let mut c = SkiaCanvas::new(
        ((w + 2.0 * MARGIN) * scale).round() as u32,
        ((h + 2.0 * MARGIN) * scale).round() as u32,
        scale,
    )
    .ok_or_else(|| "could not allocate the canvas".to_string())?;
    c.fill_rect(
        Rect::new(0.0, 0.0, w + 2.0 * MARGIN, h + 2.0 * MARGIN),
        DESKTOP,
    );
    c.set_look(notch_ui::look::of(Theme::Pill, false));
    let body = Rect::new(MARGIN, MARGIN, w, h);
    pill::draw_body(&mut c, body, r, true, scale);
    activities::draw_hud(&mut c, body, &kind, 1.0, true);
    c.pixmap()
        .save_png(path)
        .map_err(|e| format!("writing {path}: {e}"))?;
    Ok(format!(
        "saved {path} {}x{}px at {scale}x (Bluetooth pop-up)",
        c.pixmap().width(),
        c.pixmap().height()
    ))
}

/// Draw the Markets page with made-up quotes and a chart, and save it.
fn render_markets(path: &str) -> Result<String, String> {
    use notch_core::markets::{AssetKind, Board, Category, History, Phase, Quote};
    let store = notch_core::markets::MarketStore::default();
    let field = notch_ui::text_field::TextField::new(40);
    let mut spark = Vec::new();
    for i in 0..36 {
        let t = 1_797_559_200 + i * 300;
        let drift = (i as f64 * 0.32).sin() * 14.0 + (i as f64 * 0.11).cos() * 8.0;
        let p = 5076.0 + i as f64 * 2.5 + drift;
        spark.push((t, p));
    }
    let mk =
        |code: &str, name: &str, price: f64, prev: f64, volume: Option<f64>, mcap: Option<f64>| {
            let mut own = Vec::new();
            for i in 0..36 {
                let t = 1_797_559_200 + i * 300;
                let f = i as f64 / 35.0;
                let wave = (i as f64 * 0.4).sin() * 8.0 + (i as f64 * 0.17).cos() * 5.0;
                let p = prev + (price - prev) * f + wave * (price / 5000.0).max(0.2);
                own.push((t, p));
            }
            Quote {
                code: code.into(),
                name: name.into(),
                kind: AssetKind::Stock,
                currency: "IDR".into(),
                price,
                prev,
                open: Some(prev + 20.0),
                high: Some(price.max(prev + 30.0)),
                low: Some(prev - 30.0),
                volume,
                value: volume.map(|v| v * price),
                w52: Some((price * 0.82, price * 1.13)),
                mcap,
                spark: own,
                delayed: true,
                source: "Delayed Quote".into(),
            }
        };
    let rows = vec![
        Quote {
            code: "IHSG".into(),
            name: "IDX Composite".into(),
            kind: AssetKind::Index,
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
            spark: spark.clone(),
            delayed: true,
            source: "Delayed Quote".into(),
        },
        mk(
            "BBCA",
            "PT Bank Central Asia Tbk",
            5850.0,
            5600.0,
            Some(64_136_700.0),
            Some(718_825_993_535_488.0),
        ),
        mk(
            "BBRI",
            "PT Bank Rakyat Indonesia Tbk",
            4120.0,
            4190.0,
            Some(88_213_400.0),
            Some(623_000_000_000_000.0),
        ),
        mk(
            "BMRI",
            "PT Bank Mandiri Tbk",
            6450.0,
            6325.0,
            Some(41_500_000.0),
            Some(602_000_000_000_000.0),
        ),
        mk(
            "TLKM",
            "PT Telkom Indonesia Tbk",
            2810.0,
            2790.0,
            Some(39_100_000.0),
            Some(278_000_000_000_000.0),
        ),
        mk(
            "ASII",
            "PT Astra International Tbk",
            5125.0,
            5200.0,
            Some(22_000_000.0),
            Some(207_000_000_000_000.0),
        ),
    ];
    let board = Board {
        rows,
        at: 1_797_559_200,
        delayed: true,
        source: "Delayed Quote".into(),
        phase: Phase::Open,
        stale: false,
    };
    let history = History {
        code: "IHSG".into(),
        points: spark,
        prev: Some(5076.0),
    };
    let view = markets_page::View {
        category: Category::Stocks,
        store: &store,
        board: Some(&board),
        chart: Some(&history),
        adding: false,
        editing: false,
        query: &field,
        results: &[],
        hover: None,
        drag: None,
        scroll: 0.0,
        now: 1_797_559_200,
        status: "Open · delayed".into(),
        error: None,
        scrub: None,
    };
    let scale: f32 = 2.0;
    let (w, h): (f32, f32) = (620.0, 444.0);
    let mut c = SkiaCanvas::new(
        (w * scale).round() as u32,
        (h * scale).round() as u32,
        scale,
    )
    .ok_or_else(|| "could not allocate the canvas".to_string())?;
    c.fill_rect(Rect::new(0.0, 0.0, w, h), Color::rgb(0x11, 0x11, 0x14));
    markets_page::draw(&mut c, Rect::new(0.0, 0.0, w, h), &view);
    c.pixmap()
        .save_png(path)
        .map_err(|e| format!("writing {path}: {e}"))?;
    Ok(format!(
        "saved {path} {}x{}px at {scale}x (Markets)",
        c.pixmap().width(),
        c.pixmap().height()
    ))
}

/// Draw the Settings window's content at its resting size and save it.
fn render_window(path: &str, section: Option<&str>) -> Result<String, String> {
    let settings = crate::services::store::load().0;
    let section = match section {
        Some("fan") => settings_window::Section::Fan,
        Some("island") => settings_window::Section::Island,
        Some("addons") => settings_window::Section::Addons,
        Some("focus") => settings_window::Section::Focus,
        Some("prayer") => settings_window::Section::Prayer,
        Some("popups") => settings_window::Section::Popups,
        _ => settings_window::Section::Appearance,
    };
    let prayer_on = settings_window::Section::shown(section, true) && settings.addon_on("sholat");
    let helper = std::path::Path::new("/usr/local/bin/tuf-power").is_file();
    let conf = notch_core::data::fan::conf_text()
        .and_then(|text| notch_core::data::fan::conf_preset(&text));
    let fan = notch_core::data::fan::state_of(
        notch_core::data::fan::curve_pwm1_enable(),
        conf.as_deref(),
        helper,
    );
    let scale = 2.0;
    let (w, h) = (settings_window::CARD_W, settings_window::CARD_H);
    let mut c = SkiaCanvas::new(
        (w * scale).round() as u32,
        (h * scale).round() as u32,
        scale,
    )
    .ok_or_else(|| "could not allocate the canvas".to_string())?;
    c.clear();
    settings_window::draw(
        &mut c,
        &settings,
        section,
        (w, h),
        Some(&fan),
        prayer_on || section == settings_window::Section::Prayer,
        settings_window::AddonView::default(),
    );
    c.pixmap()
        .save_png(path)
        .map_err(|e| format!("writing {path}: {e}"))?;
    Ok(format!(
        "saved {path} {}x{}px at {scale}x (Settings window, {:?})",
        c.pixmap().width(),
        c.pixmap().height(),
        section
    ))
}

/// Draw one static island and save it. Returns a one-line report so the
/// caller can check the result without opening the image.
/// Three rows for the Downloads page's render: one coming in, one saved,
/// one waiting its turn.
fn sample_downloads() -> Vec<notch_core::data::downloads::Job> {
    use notch_core::data::downloads::{Job, Mode, State};
    let mut playing = Job::new(
        1,
        "https://www.youtube.com/watch?v=example".into(),
        Mode::Video,
    );
    playing.title = Some("A short clip".into());
    playing.state = State::Downloading {
        done: 12_400_000,
        total: Some(40_000_000),
        speed: Some(3_200_000.0),
        eta_s: Some(9),
    };
    playing.preview = crate::services::appicon::load("spotify", "Spotify");
    let mut saved = Job::new(2, "https://vimeo.com/example".into(), Mode::Audio);
    saved.title = Some("Another clip".into());
    saved.state = State::Done {
        path: "/home/me/Downloads/Another clip [xyz] (audio).m4a".into(),
    };
    let mut waiting = Job::new(3, "https://example.org/video".into(), Mode::Video);
    waiting.state = State::Queued;
    vec![playing, saved, waiting]
}

#[allow(clippy::too_many_arguments)]
fn render(
    path: &str,
    open: bool,
    settings_page: bool,
    advanced: bool,
    media_page: bool,
    tray_page: bool,
    tray_index: Option<usize>,
    tray_scroll: f32,
    downloads_page: bool,
    focus_page: bool,
    tasks_page: bool,
    downloads_empty: bool,
    player: Option<&str>,
) -> Result<String, String> {
    let settings = crate::services::store::load().0;
    let theme = settings.theme;
    let volume = crate::services::volume::read().unwrap_or_default();
    let battery = battery::read().map(|b| {
        (
            b.capacity.min(100.0) as u8,
            b.status == battery::Status::Charging || b.on_ac,
        )
    });
    let mut app = crate::app::App::with_settings(0.0, settings.clone());
    app.set_battery(battery, 0.0);
    app.set_volume(volume, 0.0);
    let geom = if open {
        let page = if advanced {
            PageKind::SettingsAdvanced
        } else if settings_page {
            PageKind::Settings
        } else if media_page {
            PageKind::Media
        } else if focus_page {
            PageKind::Focus
        } else if tasks_page {
            PageKind::Tasks
        } else if tray_page {
            PageKind::Tray
        } else if downloads_page {
            PageKind::Downloads
        } else {
            PageKind::System
        };
        Geom::new(
            settings.expanded_width,
            card_height(page),
            theme.open_radius(),
        )
        .below(theme.top_gap())
    } else {
        app.rest_geom()
    };

    let scale = 2.0;
    let w = geom.w + 2.0 * (SHOULDER + HIT_MARGIN) + 2.0 * MARGIN;
    let h = geom.dy + geom.h + theme.margin() + MARGIN;

    let mut c = SkiaCanvas::new(
        (w * scale).round() as u32,
        (h * scale).round() as u32,
        scale,
    )
    .ok_or_else(|| "could not allocate the canvas".to_string())?;

    c.fill_rect(Rect::new(0.0, 0.0, w, h), DESKTOP);

    let clock = Local::now();
    let night = clock.as_ref().is_some_and(|clock| {
        let minute = clock.hour as f32 * 60.0 + clock.minute as f32;
        minute < 360.0 || minute >= 1080.0
    });
    c.set_look(notch_ui::look::of(theme, night));

    let body = Rect::new(MARGIN + SHOULDER + HIT_MARGIN, geom.dy, geom.w, geom.h);
    let hidden = !open && settings.idle_style == IdleStyle::Hidden;
    if !hidden {
        if theme == Theme::Glass {
            glass::draw_body(&mut c, body, geom.r, None, Rect::new(0.0, 0.0, w, h));
        } else if theme.floating() {
            pill::draw_body(&mut c, body, geom.r, true, scale);
        } else {
            classic::draw_body(&mut c, body, geom.r, true);
        }
    }
    let media_session = media_page
        .then(|| crate::services::media::read_once(player))
        .flatten();
    let badge = media_session.as_ref().and_then(|m| {
        let label = m.player.split('.').next().unwrap_or("").trim();
        (!label.is_empty())
            .then(|| crate::services::appicon::load(label, label))
            .flatten()
    });
    if open {
        if advanced {
            settings_page::draw_advanced(&mut c, body, &settings);
        } else if settings_page {
            settings_page::draw(
                &mut c,
                body,
                &settings,
                crate::services::apple::token().is_some(),
            );
        } else if tasks_page {
            let mut list = notch_core::todo::TaskList::default();
            let a = list.add("Pay the electricity bill", 10).unwrap();
            list.add("Reply to Rina about the deck", 20);
            list.add("Book the dentist", 30);
            list.toggle(a, 40);
            let field = notch_ui::text_field::TextField::new(200);
            let view = notch_ui::pages::tasks::View {
                field: &field,
                focus: true,
                tasks: &list,
                scroll: 0.0,
                hover: Some(2),
                hover_delete: false,
                hover_input: false,
                undo: false,
                day_start: 0,
                progress: 1.0 / 3.0,
                rows_y: None,
                appeared: None,
                toggled: None,
                now: 0.0,
            };
            notch_ui::pages::tasks::draw(&mut c, body, &view);
        } else if focus_page {
            let mut pomo = notch_core::pomodoro::Pomodoro::new(settings.pomodoro.clone());
            pomo.start(0.0);
            let ring = (
                pomo.progress(600.0),
                notch_ui::pages::focus::phase_color(pomo.phase),
            );
            notch_ui::pages::focus::draw(
                &mut c,
                body,
                &pomo,
                ring,
                600.0,
                settings.use_24h,
                clock.as_ref(),
                2,
            );
        } else if downloads_page {
            let jobs = if downloads_empty {
                Vec::new()
            } else {
                sample_downloads()
            };
            let link = if downloads_empty {
                ""
            } else {
                "https://www.youtube.com/watch?v=example"
            };
            let mut field = notch_ui::text_field::TextField::new(2048);
            field.set_text(link);
            let view = notch_ui::pages::downloads::View {
                field: &field,
                focus: false,
                mode: notch_core::data::downloads::Mode::Video,
                jobs: &jobs,
                note: None,
                scroll: 0.0,
                tools: true,
            };
            notch_ui::pages::downloads::draw(&mut c, body, &view);
        } else if tray_page {
            let items = crate::services::trayhost::list_now();
            match tray_index
                .and_then(|index| items.get(index))
                .and_then(|item| item.menu.as_ref().map(|menu| (item, menu)))
            {
                Some((item, menu)) => {
                    let rows = crate::services::trayhost::menu_now(&item.service, menu, 0);
                    tray::draw(&mut c, body, &items, Some(&rows), tray_scroll, None, None);
                }
                None => tray::draw(&mut c, body, &items, None, tray_scroll, None, None),
            }
        } else if media_page {
            let lyrics = media_session
                .as_ref()
                .filter(|m| m.length_us >= 500_000 || m.position_us >= 1_000_000)
                .and_then(|m| {
                    crate::services::lyrics::cached(
                        &crate::services::lyrics::track_key(m),
                        (m.length_us.max(0) / 1_000_000) as u32,
                    )
                });
            let position_s = media_session
                .as_ref()
                .map_or(0.0, |m| m.position_us as f64 / 1_000_000.0);
            let _ = media::draw(
                &mut c,
                body,
                media_session.as_ref(),
                media_session.as_ref().map_or(0, |m| m.position_us),
                None,
                lyrics.as_ref(),
                None,
                badge.as_ref(),
                lyrics
                    .as_ref()
                    .and_then(|l| l.display_index_at(position_s))
                    .map_or(0.0, |i| i as f32),
                position_s,
            );
        } else {
            system::draw(&mut c, body, &Default::default(), Module::Cpu, 1.0);
        }
        let inset = theme.header_inset();
        let r = header_rect(body);
        let rect = Rect::new(r.x + inset, r.y, (r.w - inset).max(0.0), r.h);
        let page = if advanced || settings_page {
            None
        } else if media_page {
            Some(PageKind::Media)
        } else if focus_page {
            Some(PageKind::Focus)
        } else if tasks_page {
            Some(PageKind::Tasks)
        } else if tray_page {
            Some(PageKind::Tray)
        } else if downloads_page {
            Some(PageKind::Downloads)
        } else {
            Some(PageKind::System)
        };
        let layout = header::layout(&mut c, rect, page, clock.as_ref(), settings.use_24h);
        header::draw(
            &mut c,
            &layout,
            page,
            clock.as_ref(),
            settings.use_24h,
            settings_page || advanced,
            None,
        );
    } else if theme == Theme::Diorama {
        if let Some(clock) = clock.as_ref() {
            let minute = clock.hour as f32 * 60.0 + clock.minute as f32;
            let clock_value = Clock {
                hour: clock.hour,
                minute: clock.minute,
                h24: settings.use_24h,
            };
            let rest_w = notch_diorama::width(
                settings
                    .idle_style
                    .eq(&IdleStyle::Clock)
                    .then_some(clock_value),
                None,
            );
            let moment = Moment {
                minute,
                sunrise: 360.0,
                sunset: 1080.0,
                day: days_from_civil(clock.year, clock.month, clock.day) as i32 - 10_957,
                lens: 0.0,
                clock: settings
                    .idle_style
                    .eq(&IdleStyle::Clock)
                    .then_some(clock_value),
                badge: None,
                dark: None,
            };
            let moment = Moment {
                lens: moment.rest_lens(),
                ..moment
            };
            let view = View {
                w: rest_w,
                h: notch_diorama::H,
                rest_w,
                rest_h: notch_diorama::H,
                scale,
            };
            let picture = notch_diorama::render(&moment, &view);
            let mut rgba = Vec::with_capacity(picture.bgra.len());
            for px in picture.bgra.chunks_exact(4) {
                rgba.extend_from_slice(&[px[2], px[1], px[0], px[3]]);
            }
            c.push_outline_mask(&pill::segments(body, (body.h / 2.0).min(body.w / 2.0)));
            c.image(
                &notch_ui::canvas::Image {
                    w: picture.w,
                    h: picture.h,
                    rgba: &rgba,
                },
                body,
            );
            c.pop_mask();
        }
    } else if settings.idle_style.shown(theme) == IdleStyle::Status {
        activities::draw_status(
            &mut c,
            body,
            clock.as_ref(),
            battery,
            volume,
            settings.use_24h,
        );
    } else if settings.idle_style.shown(theme) == IdleStyle::Clock {
        activities::draw_resting(&mut c, body, clock.as_ref(), None, theme, settings.use_24h);
    }

    c.pixmap()
        .save_png(path)
        .map_err(|e| format!("writing {path}: {e}"))?;

    // Read two pixels back so the report proves the shape landed.
    let pix = c.pixmap();
    let at = |x: f32, y: f32| {
        let idx = ((y * scale) as u32 * pix.width() + (x * scale) as u32) as usize;
        let p = pix.pixels()[idx];
        (p.red(), p.green(), p.blue())
    };
    let centre = at(body.center().x, body.center().y);
    let corner = at(2.0, 2.0);

    Ok(format!(
        "saved {path} {}x{}px at {scale}x: body centre rgb{:?}, desktop corner rgb{:?}",
        pix.width(),
        pix.height(),
        centre,
        corner
    ))
}
