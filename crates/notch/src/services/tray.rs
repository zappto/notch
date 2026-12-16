//! The tray item: notch published as `org.kde.StatusNotifierItem`, with its
//! menu through `com.canonical.dbusmenu`.
//!
//! Linux has one status-notifier host per desktop; waybar already runs one.
//! This service only announces an item to that host (the reference's Windows
//! tray, `poni/src/tray.rs`, has to be rewritten for the protocol). It asks for
//! no well-known name: the item lives on the connection's own bus name, and
//! the watcher resolves the sender from the call. When no watcher is running
//! yet (a login race with waybar) the attempt repeats a few times, then stops.
//!
//! The D-Bus thread never touches the island: menu actions go to the app over
//! a calloop channel, and the app writes the checked state back into
//! [`MenuState`], which the menu reads when the host asks.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use calloop::channel::{channel, Channel, Sender};
use notch_core::geom::palette;
use notch_ui::settings::IdleStyle;
use notch_ui::themes::Theme;
use zbus::blocking::Connection;
use zbus::zvariant::{ObjectPath, OwnedObjectPath, OwnedValue, Value};

/// One image the host draws: width, height, and straight-alpha ARGB bytes.
type Pixmap = (i32, i32, Vec<u8>);
/// The tooltip the host shows: icon name, icon pixmaps, title, description.
type ToolTip = (String, Vec<Pixmap>, String, String);

/// The host every desktop with a tray runs (`org.kde.StatusNotifierWatcher`).
const WATCHER: &str = "org.kde.StatusNotifierWatcher";
const WATCHER_PATH: &str = "/StatusNotifierWatcher";
const ITEM_PATH: &str = "/StatusNotifierItem";
const MENU_PATH: &str = "/MenuBar";

// Menu ids are fixed so a click keeps its meaning across rebuilds.
const ID_ROOT: i32 = 0;
const ID_ADVANCED: i32 = 1;
const ID_SEP_A: i32 = 2;
const ID_THEME: i32 = 3;
const ID_THEME_CLASSIC: i32 = 4;
const ID_THEME_PILL: i32 = 5;
const ID_THEME_DIORAMA: i32 = 6;
const ID_IDLE: i32 = 7;
const ID_IDLE_CLOCK: i32 = 8;
const ID_IDLE_MINIMAL: i32 = 9;
const ID_IDLE_HIDDEN: i32 = 10;
const ID_IDLE_STATUS: i32 = 11;
const ID_SEP_B: i32 = 12;
const ID_LYRICS: i32 = 13;
const ID_SEP_C: i32 = 14;
const ID_QUIT: i32 = 15;
const ID_PINNED: i32 = 16;
const ID_OPEN_SETTINGS: i32 = 17;
const ID_ABOUT: i32 = 18;
const ID_SEP_D: i32 = 19;
const ID_THEME_GLASS: i32 = 20;

/// What the host's click means. The platform applies it to the app; the D-Bus
/// thread never does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// A left click on the icon: open or close the card.
    Activate,
    /// `Advanced settings…`: the Settings window.
    Advanced,
    Theme(Theme),
    IdleStyle(IdleStyle),
    ToggleLyrics,
    /// "Keep island open": the card ignores the pointer leaving.
    TogglePinned,
    /// Open `settings.conf` in the desktop's editor.
    OpenSettings,
    Quit,
}

/// The checked state the menu draws. Written by the app, read by the host.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MenuState {
    pub theme: Theme,
    pub idle_style: IdleStyle,
    pub lyrics: bool,
    pub pinned: bool,
    revision: u32,
}

/// The app's handle on the item: it updates the checked state, and the menu
/// tells the host when the layout changed.
#[derive(Clone)]
pub struct TrayHandle {
    state: Arc<Mutex<MenuState>>,
    connection: Arc<Mutex<Option<Connection>>>,
}

impl TrayHandle {
    /// Write the state the menu should show; the host is told only when it
    /// differs from what it last read.
    pub fn update(&self, theme: Theme, idle_style: IdleStyle, lyrics: bool, pinned: bool) {
        let Ok(mut state) = self.state.lock() else {
            return;
        };
        if state.theme == theme
            && state.idle_style == idle_style
            && state.lyrics == lyrics
            && state.pinned == pinned
        {
            return;
        }
        state.theme = theme;
        state.idle_style = idle_style;
        state.lyrics = lyrics;
        state.pinned = pinned;
        state.revision = state.revision.wrapping_add(1);
        let revision = state.revision;
        drop(state);
        let Ok(slot) = self.connection.lock() else {
            return;
        };
        let Some(connection) = slot.as_ref() else {
            return;
        };
        let _ = connection.emit_signal(
            None::<&str>,
            MENU_PATH,
            "com.canonical.dbusmenu",
            "LayoutUpdated",
            &(revision, ID_ROOT),
        );
    }
}

/// Try to publish the item. The handle and the event channel exist at once;
/// the connection is made (and retried) on the service's own thread.
pub fn start() -> (TrayHandle, Channel<Action>) {
    let (tx, rx) = channel();
    let state = Arc::new(Mutex::new(MenuState::default()));
    let connection = Arc::new(Mutex::new(None));
    let handle = TrayHandle {
        state: state.clone(),
        connection: connection.clone(),
    };
    let spawned = std::thread::Builder::new()
        .name("tray".into())
        .spawn(move || serve(state, connection, tx));
    if spawned.is_err() {
        // No thread: the channel still exists, the host simply never sees us.
    }
    (handle, rx)
}

/// Publish the item, register it, and register again whenever a watcher
/// appears (waybar starting after us, or restarting on a config reload). The
/// connection and its object server live for the whole process.
fn serve(state: Arc<Mutex<MenuState>>, slot: Arc<Mutex<Option<Connection>>>, tx: Sender<Action>) {
    let Ok(connection) = Connection::session() else {
        return;
    };
    let item = Item {
        tx: tx.clone(),
        icon: icon_pixmap(),
    };
    let menu = Menu {
        tx: tx.clone(),
        state: state.clone(),
    };
    if connection.object_server().at(ITEM_PATH, item).is_err() {
        return;
    }
    if connection.object_server().at(MENU_PATH, menu).is_err() {
        return;
    }
    if let Ok(mut slot) = slot.lock() {
        *slot = Some(connection.clone());
    }
    register(&connection);
    // No polling: the bus tells us when a watcher takes the name again.
    let Ok(bus) = zbus::blocking::fdo::DBusProxy::new(&connection) else {
        return;
    };
    let Ok(changes) = bus.receive_name_owner_changed() else {
        return;
    };
    for signal in changes {
        let Ok(args) = signal.args() else {
            continue;
        };
        if args.name().as_str() == WATCHER && args.new_owner().is_some() {
            register(&connection);
        }
    }
}

/// Announce the item to the current watcher; a missing watcher is not an
/// error, the signal loop registers when one appears.
fn register(connection: &Connection) {
    let _ = connection.call_method(
        Some(WATCHER),
        WATCHER_PATH,
        Some(WATCHER),
        "RegisterStatusNotifierItem",
        &(ITEM_PATH,),
    );
}

// ------------------------------------------------------------------ the item

struct Item {
    tx: Sender<Action>,
    icon: Vec<(i32, i32, Vec<u8>)>,
}

#[zbus::interface(name = "org.kde.StatusNotifierItem")]
impl Item {
    #[zbus(property)]
    fn category(&self) -> String {
        "ApplicationStatus".into()
    }

    #[zbus(property)]
    fn id(&self) -> String {
        "notch".into()
    }

    #[zbus(property)]
    fn title(&self) -> String {
        "Notch".into()
    }

    #[zbus(property)]
    fn status(&self) -> String {
        "Active".into()
    }

    #[zbus(property)]
    fn window_id(&self) -> u32 {
        0
    }

    #[zbus(property)]
    fn icon_name(&self) -> String {
        // `packaging/notch.svg` installs this in hicolor; the pixmap below is
        // the fallback for a checkout that has not installed the icon.
        "notch".into()
    }

    #[zbus(property)]
    fn icon_pixmap(&self) -> Vec<Pixmap> {
        self.icon.clone()
    }

    #[zbus(property)]
    fn overlay_icon_name(&self) -> String {
        String::new()
    }

    #[zbus(property)]
    fn overlay_icon_pixmap(&self) -> Vec<Pixmap> {
        Vec::new()
    }

    #[zbus(property)]
    fn attention_icon_name(&self) -> String {
        String::new()
    }

    #[zbus(property)]
    fn attention_icon_pixmap(&self) -> Vec<Pixmap> {
        Vec::new()
    }

    #[zbus(property)]
    fn attention_movie_name(&self) -> String {
        String::new()
    }

    #[zbus(property)]
    fn tool_tip(&self) -> ToolTip {
        (
            String::new(),
            Vec::new(),
            "Notch".into(),
            "Music, lyrics, system".into(),
        )
    }

    #[zbus(property)]
    fn item_is_menu(&self) -> bool {
        // Left click activates; the menu opens on the right button.
        false
    }

    #[zbus(property)]
    fn menu(&self) -> OwnedObjectPath {
        menu_path()
    }

    fn activate(&self, _x: i32, _y: i32) {
        let _ = self.tx.send(Action::Activate);
    }

    fn secondary_activate(&self, _x: i32, _y: i32) {}

    fn context_menu(&self, _x: i32, _y: i32) {}

    fn scroll(&self, _delta: i32, _orientation: String) {}
}

fn menu_path() -> OwnedObjectPath {
    OwnedObjectPath::from(ObjectPath::from_static_str_unchecked(MENU_PATH))
}

/// The 32 px notch mark: a rounded square with a half-circle bite out of its
/// top edge. Straight alpha, ARGB byte order, drawn once when the item starts.
fn icon_pixmap() -> Vec<Pixmap> {
    const SIZE: i32 = 32;
    const INSET: f32 = 3.0;
    const RADIUS: f32 = 7.0;
    const BITE_Y: f32 = 3.0;
    const BITE_R: f32 = 5.0;
    let mut pixels = vec![0u8; (SIZE * SIZE * 4) as usize];
    let body = |x: f32, y: f32| {
        let half = (SIZE as f32 / 2.0 - INSET - RADIUS).max(0.0);
        let dx = ((x - SIZE as f32 / 2.0).abs() - half).max(0.0);
        let dy = ((y - SIZE as f32 / 2.0).abs() - half).max(0.0);
        dx * dx + dy * dy <= RADIUS * RADIUS
    };
    let bite = |x: f32, y: f32| {
        let dx = x - SIZE as f32 / 2.0;
        let dy = y - BITE_Y;
        dx * dx + dy * dy <= BITE_R * BITE_R
    };
    for y in 0..SIZE {
        for x in 0..SIZE {
            let mut inside = 0u32;
            for sy in 0..4 {
                for sx in 0..4 {
                    let px = x as f32 + (sx as f32 + 0.5) / 4.0;
                    let py = y as f32 + (sy as f32 + 0.5) / 4.0;
                    if body(px, py) && !bite(px, py) {
                        inside += 1;
                    }
                }
            }
            let i = ((y * SIZE + x) * 4) as usize;
            pixels[i] = (inside * 255 / 16) as u8;
            pixels[i + 1] = palette::BLUE.r;
            pixels[i + 2] = palette::BLUE.g;
            pixels[i + 3] = palette::BLUE.b;
        }
    }
    vec![(SIZE, SIZE, pixels)]
}

// ------------------------------------------------------------------ the menu

type LayoutNode = (i32, HashMap<String, OwnedValue>, Vec<OwnedValue>);

struct Menu {
    tx: Sender<Action>,
    state: Arc<Mutex<MenuState>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Standard,
    Sub,
    Separator,
}

struct Entry {
    id: i32,
    label: &'static str,
    kind: Kind,
    checked: Option<bool>,
    enabled: bool,
    children: Vec<Entry>,
}

/// The version line, from the binary's own metadata.
const ABOUT: &str = concat!("notch ", env!("CARGO_PKG_VERSION"));

#[zbus::interface(name = "com.canonical.dbusmenu")]
impl Menu {
    #[zbus(property)]
    fn version(&self) -> u32 {
        3
    }

    #[zbus(property)]
    fn text_direction(&self) -> String {
        "ltr".into()
    }

    #[zbus(property)]
    fn status(&self) -> String {
        "normal".into()
    }

    #[zbus(property)]
    fn icon_theme_path(&self) -> Vec<String> {
        Vec::new()
    }

    #[zbus(name = "GetLayout")]
    fn get_layout(
        &self,
        parent_id: i32,
        recursion_depth: i32,
        _property_names: Vec<String>,
    ) -> (u32, LayoutNode) {
        let state = self.snapshot();
        (state.revision, layout(&state, parent_id, recursion_depth))
    }

    #[zbus(name = "GetGroupProperties")]
    fn get_group_properties(
        &self,
        ids: Vec<i32>,
        _property_names: Vec<String>,
    ) -> Vec<(i32, HashMap<String, OwnedValue>)> {
        let state = self.snapshot();
        let entries = entries(&state);
        ids.into_iter()
            .filter_map(|id| properties(&entries, id).map(|props| (id, props)))
            .collect()
    }

    #[zbus(name = "GetProperty")]
    fn get_property(&self, id: i32, name: String) -> OwnedValue {
        let state = self.snapshot();
        let entries = entries(&state);
        properties(&entries, id)
            .and_then(|props| props.get(&name).cloned())
            .unwrap_or_else(|| text(""))
    }

    #[zbus(name = "Event")]
    fn event(&self, id: i32, event_id: String, _data: OwnedValue, _timestamp: u32) {
        if event_id == "clicked" {
            if let Some(action) = action_for(id) {
                let _ = self.tx.send(action);
            }
        }
    }

    #[zbus(name = "EventGroup")]
    fn event_group(&self, events: Vec<(i32, String, OwnedValue, u32)>) {
        // libdbusmenu groups clicks here once the server reports version 3,
        // so this is the path a real menu click takes.
        for (id, event_id, _data, _timestamp) in events {
            if event_id == "clicked" {
                if let Some(action) = action_for(id) {
                    let _ = self.tx.send(action);
                }
            }
        }
    }

    #[zbus(name = "AboutToShow")]
    fn about_to_show(&self, _id: i32) -> bool {
        false
    }

    #[zbus(name = "AboutToShowGroup")]
    fn about_to_show_group(&self, _ids: Vec<i32>) -> (Vec<i32>, Vec<i32>) {
        (Vec::new(), Vec::new())
    }
}

impl Menu {
    fn snapshot(&self) -> MenuState {
        self.state.lock().map(|s| *s).unwrap_or_default()
    }
}

fn text(value: &'static str) -> OwnedValue {
    OwnedValue::from(zbus::zvariant::Str::from(value))
}

fn owned(node: LayoutNode) -> OwnedValue {
    OwnedValue::try_from(Value::from(node)).unwrap_or_else(|_| OwnedValue::from(0i32))
}

fn action_for(id: i32) -> Option<Action> {
    match id {
        ID_ADVANCED => Some(Action::Advanced),
        ID_THEME_CLASSIC => Some(Action::Theme(Theme::Classic)),
        ID_THEME_PILL => Some(Action::Theme(Theme::Pill)),
        ID_THEME_DIORAMA => Some(Action::Theme(Theme::Diorama)),
        ID_THEME_GLASS => Some(Action::Theme(Theme::Glass)),
        ID_IDLE_CLOCK => Some(Action::IdleStyle(IdleStyle::Clock)),
        ID_IDLE_MINIMAL => Some(Action::IdleStyle(IdleStyle::Minimal)),
        ID_IDLE_HIDDEN => Some(Action::IdleStyle(IdleStyle::Hidden)),
        ID_IDLE_STATUS => Some(Action::IdleStyle(IdleStyle::Status)),
        ID_LYRICS => Some(Action::ToggleLyrics),
        ID_PINNED => Some(Action::TogglePinned),
        ID_OPEN_SETTINGS => Some(Action::OpenSettings),
        ID_QUIT => Some(Action::Quit),
        _ => None,
    }
}

/// The menu as it is built for the current state. Only what this build has:
/// no autostart toggle, no update line.
fn entries(state: &MenuState) -> Vec<Entry> {
    let item = |id: i32, label: &'static str, checked: Option<bool>| Entry {
        id,
        label,
        kind: Kind::Standard,
        checked,
        enabled: true,
        children: Vec::new(),
    };
    let info = |id: i32, label: &'static str| Entry {
        id,
        label,
        kind: Kind::Standard,
        checked: None,
        enabled: false,
        children: Vec::new(),
    };
    let separator = |id: i32| Entry {
        id,
        label: "",
        kind: Kind::Separator,
        checked: None,
        enabled: true,
        children: Vec::new(),
    };
    let theme =
        |id: i32, label: &'static str, value: Theme| item(id, label, Some(state.theme == value));
    let idle = |id: i32, label: &'static str, value: IdleStyle| {
        item(
            id,
            label,
            Some(state.idle_style.shown(state.theme) == value),
        )
    };
    vec![
        item(ID_ADVANCED, "Advanced settings\u{2026}", None),
        separator(ID_SEP_A),
        item(ID_PINNED, "Keep island open", Some(state.pinned)),
        Entry {
            id: ID_THEME,
            label: "Theme",
            kind: Kind::Sub,
            checked: None,
            enabled: true,
            children: vec![
                theme(ID_THEME_CLASSIC, "Classic", Theme::Classic),
                theme(ID_THEME_PILL, "Pill", Theme::Pill),
                theme(ID_THEME_DIORAMA, "Diorama", Theme::Diorama),
                theme(ID_THEME_GLASS, "Glass", Theme::Glass),
            ],
        },
        Entry {
            id: ID_IDLE,
            label: "Idle look",
            kind: Kind::Sub,
            checked: None,
            enabled: true,
            children: IdleStyle::looks(state.theme)
                .iter()
                .map(|style| match style {
                    IdleStyle::Clock => idle(ID_IDLE_CLOCK, "Clock", IdleStyle::Clock),
                    IdleStyle::Minimal => idle(ID_IDLE_MINIMAL, "Minimal", IdleStyle::Minimal),
                    IdleStyle::Hidden => idle(ID_IDLE_HIDDEN, "Hidden", IdleStyle::Hidden),
                    IdleStyle::Status => idle(ID_IDLE_STATUS, "Status", IdleStyle::Status),
                })
                .collect(),
        },
        separator(ID_SEP_B),
        item(ID_LYRICS, "Synced lyrics", Some(state.lyrics)),
        separator(ID_SEP_C),
        item(ID_OPEN_SETTINGS, "Open settings file", None),
        info(ID_ABOUT, ABOUT),
        separator(ID_SEP_D),
        item(ID_QUIT, "Quit notch", None),
    ]
}

fn find(entries: &[Entry], id: i32) -> Option<&Entry> {
    for entry in entries {
        if entry.id == id {
            return Some(entry);
        }
        if let Some(found) = find(&entry.children, id) {
            return Some(found);
        }
    }
    None
}

fn props(entry: &Entry) -> HashMap<String, OwnedValue> {
    let mut props = HashMap::new();
    props.insert("label".into(), text(entry.label));
    props.insert("enabled".into(), OwnedValue::from(entry.enabled));
    props.insert("visible".into(), OwnedValue::from(true));
    match entry.kind {
        Kind::Separator => {
            props.insert("type".into(), text("separator"));
        }
        Kind::Sub => {
            props.insert("type".into(), text("standard"));
            props.insert("children-display".into(), text("submenu"));
        }
        Kind::Standard => {
            props.insert("type".into(), text("standard"));
        }
    }
    if let Some(checked) = entry.checked {
        props.insert("toggle-type".into(), text("checkmark"));
        props.insert(
            "toggle-state".into(),
            OwnedValue::from(if checked { 1i32 } else { 0i32 }),
        );
    }
    props
}

fn node(entry: &Entry, depth: i32) -> LayoutNode {
    let children = if depth == 0 {
        Vec::new()
    } else {
        entry
            .children
            .iter()
            .map(|child| owned(node(child, depth - 1)))
            .collect()
    };
    (entry.id, props(entry), children)
}

fn root_node(state: &MenuState, depth: i32) -> LayoutNode {
    let mut props = HashMap::new();
    props.insert("children-display".into(), text("submenu"));
    let children = if depth == 0 {
        Vec::new()
    } else {
        entries(state)
            .iter()
            .map(|entry| owned(node(entry, depth - 1)))
            .collect()
    };
    (ID_ROOT, props, children)
}

fn layout(state: &MenuState, parent_id: i32, depth: i32) -> LayoutNode {
    if parent_id == ID_ROOT {
        return root_node(state, depth);
    }
    let entries = entries(state);
    match find(&entries, parent_id) {
        Some(entry) => node(entry, depth),
        None => (parent_id, HashMap::new(), Vec::new()),
    }
}

fn properties(entries: &[Entry], id: i32) -> Option<HashMap<String, OwnedValue>> {
    if id == ID_ROOT {
        let mut props = HashMap::new();
        props.insert("children-display".into(), text("submenu"));
        return Some(props);
    }
    find(entries, id).map(props)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state() -> MenuState {
        MenuState {
            theme: Theme::Classic,
            idle_style: IdleStyle::Clock,
            lyrics: true,
            pinned: false,
            revision: 1,
        }
    }

    fn labels(entries: &[Entry]) -> Vec<&'static str> {
        entries.iter().map(|entry| entry.label).collect()
    }

    fn entry<'a>(entries: &'a [Entry], label: &str) -> &'a Entry {
        entries
            .iter()
            .find(|entry| entry.label == label)
            .expect("the menu names this entry")
    }

    #[test]
    fn the_icon_is_a_notched_square() {
        let icon = icon_pixmap();
        assert_eq!(icon.len(), 1);
        let (w, h, pixels) = &icon[0];
        assert_eq!((*w, *h), (32, 32));
        assert_eq!(pixels.len(), 32 * 32 * 4);
        let alpha = |x: i32, y: i32| pixels[((y * 32 + x) * 4) as usize];
        assert_eq!(alpha(16, 16), 255, "the body is opaque");
        assert_eq!(alpha(16, 4), 0, "the bite is cut out");
        assert_eq!(alpha(1, 1), 0, "the rounded corner is outside");
        assert_eq!(alpha(31, 16), 0, "the right edge is outside");
        let i = ((16 * 32 + 16) * 4) as usize;
        assert_eq!(
            &pixels[i + 1..i + 4],
            &[palette::BLUE.r, palette::BLUE.g, palette::BLUE.b],
            "ARGB: alpha first, then the blue mark"
        );
    }

    #[test]
    fn the_menu_names_what_this_build_has() {
        assert_eq!(
            labels(&entries(&state())),
            vec![
                "Advanced settings\u{2026}",
                "",
                "Keep island open",
                "Theme",
                "Idle look",
                "",
                "Synced lyrics",
                "",
                "Open settings file",
                ABOUT,
                "",
                "Quit notch"
            ]
        );
    }

    #[test]
    fn the_theme_submenu_checks_the_active_theme() {
        let menu = entries(&state());
        let theme = entry(&menu, "Theme");
        assert_eq!(
            labels(&theme.children),
            vec!["Classic", "Pill", "Diorama", "Glass"]
        );
        assert_eq!(entry(&theme.children, "Classic").checked, Some(true));
        assert_eq!(entry(&theme.children, "Pill").checked, Some(false));
        assert_eq!(entry(&theme.children, "Diorama").checked, Some(false));
    }

    #[test]
    fn the_idle_look_lists_what_the_theme_offers() {
        let classic = entries(&state());
        assert_eq!(
            labels(&entry(&classic, "Idle look").children),
            vec!["Clock", "Minimal", "Hidden"]
        );
        let mut pill = state();
        pill.theme = Theme::Pill;
        assert_eq!(
            labels(&entry(&entries(&pill), "Idle look").children),
            vec!["Clock", "Minimal", "Hidden", "Status"]
        );
    }

    #[test]
    fn the_version_line_is_disabled() {
        let menu = entries(&state());
        let about = entry(&menu, ABOUT);
        assert!(!about.enabled);
        assert_eq!(about.checked, None);
        assert!(entry(&menu, "Open settings file").enabled);
    }

    #[test]
    fn pinned_carries_its_check() {
        let menu = entries(&state());
        assert_eq!(entry(&menu, "Keep island open").checked, Some(false));
        let mut on = state();
        on.pinned = true;
        assert_eq!(entry(&entries(&on), "Keep island open").checked, Some(true));
    }

    #[test]
    fn lyrics_carries_its_check() {
        let menu = entries(&state());
        assert_eq!(entry(&menu, "Synced lyrics").checked, Some(true));
        let mut off = state();
        off.lyrics = false;
        assert_eq!(entry(&entries(&off), "Synced lyrics").checked, Some(false));
    }

    #[test]
    fn every_click_maps_to_an_action() {
        assert_eq!(action_for(ID_ADVANCED), Some(Action::Advanced));
        assert_eq!(action_for(ID_THEME_PILL), Some(Action::Theme(Theme::Pill)));
        assert_eq!(
            action_for(ID_IDLE_STATUS),
            Some(Action::IdleStyle(IdleStyle::Status))
        );
        assert_eq!(action_for(ID_LYRICS), Some(Action::ToggleLyrics));
        assert_eq!(action_for(ID_PINNED), Some(Action::TogglePinned));
        assert_eq!(action_for(ID_OPEN_SETTINGS), Some(Action::OpenSettings));
        assert_eq!(action_for(ID_ABOUT), None, "the version line does nothing");
        assert_eq!(action_for(ID_QUIT), Some(Action::Quit));
        assert_eq!(action_for(ID_SEP_A), None);
        assert_eq!(
            action_for(ID_THEME),
            None,
            "a submenu opens, it does not act"
        );
    }

    #[test]
    fn the_layout_honours_the_depth() {
        let state = state();
        assert!(layout(&state, ID_ROOT, 0).2.is_empty());
        assert!(!layout(&state, ID_ROOT, -1).2.is_empty());
        let theme = layout(&state, ID_THEME, 0);
        assert_eq!(theme.0, ID_THEME);
        assert!(theme.2.is_empty());
        assert_eq!(layout(&state, ID_THEME, -1).2.len(), 4);
    }

    #[test]
    fn the_check_state_is_a_toggle_property() {
        let entries = entries(&state());
        let theme = entry(&entries, "Theme");
        let props = props(entry(&theme.children, "Classic"));
        assert_eq!(
            props
                .get("toggle-state")
                .and_then(|value| i32::try_from(value).ok()),
            Some(1)
        );
        assert_eq!(
            props
                .get("toggle-type")
                .and_then(|value| value.try_clone().ok())
                .and_then(|value| String::try_from(value).ok()),
            Some("checkmark".to_string())
        );
    }

    #[test]
    fn the_handle_only_writes_a_change() {
        let state = Arc::new(Mutex::new(MenuState::default()));
        let handle = TrayHandle {
            state: state.clone(),
            connection: Arc::new(Mutex::new(None)),
        };
        handle.update(Theme::Pill, IdleStyle::Clock, true, false);
        let first = *state.lock().expect("test lock");
        assert_eq!(first.theme, Theme::Pill);
        assert_eq!(first.revision, 1);
        handle.update(Theme::Pill, IdleStyle::Clock, true, false);
        assert_eq!(state.lock().expect("test lock").revision, 1);
        handle.update(Theme::Pill, IdleStyle::Minimal, true, false);
        assert_eq!(state.lock().expect("test lock").revision, 2);
        handle.update(Theme::Pill, IdleStyle::Minimal, true, true);
        assert_eq!(state.lock().expect("test lock").revision, 3);
        assert!(state.lock().expect("test lock").pinned);
    }
}
