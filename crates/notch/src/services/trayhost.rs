//! The other direction of the tray: notch as a status-notifier **host**.
//!
//! waybar owns `org.kde.StatusNotifierWatcher`; this service only registers as
//! a second host and reads the items the watcher lists. Both hosts may show
//! the same items (the spec allows it), and notch never takes the watcher
//! name, so waybar's tray keeps working.
//!
//! One worker thread does all D-Bus work, created lazily when the Tray page is
//! first opened. The page asks for the list, activates an item, or opens one
//! item's `com.canonical.dbusmenu` menu; nothing runs while the page is away.

use std::collections::HashMap;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::time::Duration;

use calloop::channel::{channel, Channel};
use notch_core::data::media::Artwork;
use notch_core::data::tray::{HostItem, MenuRow};
use zbus::blocking::Connection;
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};

use super::appicon;
use super::media::average_colour;

const WATCHER: &str = "org.kde.StatusNotifierWatcher";
const WATCHER_PATH: &str = "/StatusNotifierWatcher";
const HOST_PATH: &str = "/StatusNotifierHost";
const ITEM_IFACE: &str = "org.kde.StatusNotifierItem";
const MENU_IFACE: &str = "com.canonical.dbusmenu";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
/// How long one menu answer may take before the page shows an empty menu.
const MENU_TIMEOUT: Duration = Duration::from_secs(1);
const ITEM_PROPERTY: &str = "RegisteredStatusNotifierItems";

/// What the page asks the worker to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    /// Read the watcher's list and every item's properties.
    List,
    Activate {
        service: String,
        path: String,
    },
    /// Read one level of an item's menu (`parent` is the menu item id).
    Menu {
        service: String,
        menu: String,
        parent: i32,
    },
    /// Click a menu row.
    MenuEvent {
        service: String,
        menu: String,
        id: i32,
    },
}

/// What the worker tells the page.
#[derive(Clone, Debug)]
pub enum Event {
    Items(Vec<HostItem>),
    /// An item changed its icon, title or status: the page should re-read.
    Changed,
    Menu {
        service: String,
        menu: String,
        parent: i32,
        rows: Vec<MenuRow>,
    },
}

/// The request sender and the event channel the platform inserts.
pub fn start() -> (Sender<Request>, Channel<Event>) {
    let (requests, worker_rx) = mpsc::channel();
    let (tx, events) = channel();
    let worker_tx = tx.clone();
    let spawned = std::thread::Builder::new()
        .name("trayhost".into())
        .spawn(move || serve(worker_rx, worker_tx));
    if spawned.is_err() {
        // The channel still exists; the page simply never gets items.
    }
    // A second, quiet thread listens for the items' own changes.
    let listener = tx.clone();
    let _ = std::thread::Builder::new()
        .name("tray-signals".into())
        .spawn(move || listen(listener));
    (requests, events)
}

/// Read the watcher's items once, on the caller's thread. For the render
/// command and tests; the app always goes through the worker.
pub fn list_now() -> Vec<HostItem> {
    Worker::default().list()
}

/// Read one item's menu once, on the caller's thread.
pub fn menu_now(service: &str, menu: &str, parent: i32) -> Vec<MenuRow> {
    Worker::default().menu(service, menu, parent)
}

/// Wait for the items' own signals (`NewIcon`, `NewTitle`, `NewStatus`) and
/// tell the page, instead of polling. Reconnects if the bus drops.
fn listen(tx: calloop::channel::Sender<Event>) {
    loop {
        let Ok(connection) = Connection::session() else {
            return;
        };
        let rule = match zbus::MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .interface("org.kde.StatusNotifierItem")
        {
            Ok(builder) => builder.build(),
            Err(_) => return,
        };
        let Ok(messages) =
            zbus::blocking::MessageIterator::for_match_rule(rule, &connection, Some(16))
        else {
            return;
        };
        for message in messages.flatten() {
            let changed = message
                .header()
                .member()
                .is_some_and(|member| is_item_change(member.as_str()));
            if changed {
                let _ = tx.send(Event::Changed);
            }
        }
        std::thread::sleep(std::time::Duration::from_secs(1));
    }
}

/// The item signals the Tray page draws differently.
fn is_item_change(member: &str) -> bool {
    matches!(
        member,
        "NewIcon" | "NewTitle" | "NewStatus" | "NewToolTip" | "NewAttentionIcon"
    )
}

fn serve(rx: Receiver<Request>, tx: calloop::channel::Sender<Event>) {
    let mut worker = Worker::default();
    for request in rx {
        if let Some(event) = worker.handle(request) {
            let _ = tx.send(event);
        }
    }
}

#[derive(Default)]
struct Worker {
    connection: Option<Connection>,
    /// Menu calls use the async connection, so one can be given a deadline.
    async_connection: Option<zbus::Connection>,
    host_registered: bool,
    icons: HashMap<(String, String), Option<Artwork>>,
}

impl Worker {
    fn handle(&mut self, request: Request) -> Option<Event> {
        match request {
            Request::List => Some(Event::Items(self.list())),
            Request::Activate { service, path } => {
                self.item_call(&service, &path, "Activate");
                None
            }
            Request::Menu {
                service,
                menu,
                parent,
            } => {
                let rows = self.menu(&service, &menu, parent);
                Some(Event::Menu {
                    service,
                    menu,
                    parent,
                    rows,
                })
            }
            Request::MenuEvent { service, menu, id } => {
                self.menu_event(&service, &menu, id);
                None
            }
        }
    }

    /// The session connection, made on first use and kept for the thread.
    fn connection(&mut self) -> Option<Connection> {
        if self.connection.is_none() {
            self.connection = Connection::session().ok();
        }
        self.connection.clone()
    }

    fn item_call(&mut self, service: &str, path: &str, method: &str) {
        let Some(connection) = self.connection() else {
            return;
        };
        let _ =
            connection.call_method(Some(service), path, Some(ITEM_IFACE), method, &(0i32, 0i32));
    }

    fn menu_event(&mut self, service: &str, menu: &str, id: i32) {
        let Some(connection) = self.connection() else {
            return;
        };
        // `Event(i s v u)`: the data argument is a variant, not a bare int.
        let data = Value::from(0i32);
        let _ = connection.call_method(
            Some(service),
            menu,
            Some(MENU_IFACE),
            "Event",
            &(id, "clicked", data, 0u32),
        );
    }

    fn list(&mut self) -> Vec<HostItem> {
        let Some(connection) = self.connection() else {
            return Vec::new();
        };
        if !self.host_registered {
            let _ = connection.call_method(
                Some(WATCHER),
                WATCHER_PATH,
                Some(WATCHER),
                "RegisterStatusNotifierHost",
                &(HOST_PATH,),
            );
            self.host_registered = true;
        }
        let mut items = Vec::new();
        for name in registered(&connection) {
            let Some((service, path)) = split_item(&name) else {
                continue;
            };
            let Some(props) = all(&connection, &service, &path) else {
                continue;
            };
            // Notch's own item is published for waybar, not for this page.
            if text(&props, "Id").as_deref() == Some("notch") {
                continue;
            }
            items.push(self.item(service, path, &props));
        }
        items
    }

    fn item(
        &mut self,
        service: String,
        path: String,
        props: &HashMap<String, OwnedValue>,
    ) -> HostItem {
        let title = text(props, "Title")
            .filter(|title| !title.trim().is_empty())
            .or_else(|| text(props, "Id"))
            .unwrap_or_else(|| service.clone());
        HostItem {
            id: text(props, "Id").unwrap_or_else(|| service.clone()),
            service,
            path,
            title,
            status: text(props, "Status").unwrap_or_else(|| "Active".into()),
            icon: self.icon(props),
            menu: object(props, "Menu").filter(|menu| menu != "/"),
            item_is_menu: flag(props, "ItemIsMenu").unwrap_or(false),
        }
    }

    fn icon(&mut self, props: &HashMap<String, OwnedValue>) -> Option<Artwork> {
        if let Some(pixmaps) = props
            .get("IconPixmap")
            .and_then(|value| Vec::<(i32, i32, Vec<u8>)>::try_from(value.clone()).ok())
        {
            if let Some(art) = pixmap(&pixmaps) {
                return Some(art);
            }
        }
        let name = text(props, "IconName")?;
        if name.is_empty() {
            return None;
        }
        let theme = text(props, "IconThemePath").unwrap_or_default();
        let key = (name, theme);
        if let Some(hit) = self.icons.get(&key) {
            return hit.clone();
        }
        let art = appicon::load_named(&key.0, (!key.1.is_empty()).then_some(key.1.as_str()));
        if self.icons.len() < 64 {
            self.icons.insert(key, art.clone());
        }
        art
    }

    fn menu(&mut self, service: &str, menu: &str, parent: i32) -> Vec<MenuRow> {
        let Some(connection) = self.async_connection() else {
            return Vec::new();
        };
        let about_body = (parent,);
        let about = connection.call_method(
            Some(service),
            menu,
            Some(MENU_IFACE),
            "AboutToShow",
            &about_body,
        );
        let _ = async_io::block_on(with_timeout(about));
        let layout_body = (parent, -1i32, Vec::<String>::new());
        let call = connection.call_method(
            Some(service),
            menu,
            Some(MENU_IFACE),
            "GetLayout",
            &layout_body,
        );
        let Some(Ok(reply)) = async_io::block_on(with_timeout(call)) else {
            return Vec::new();
        };
        let Ok((_, layout)) = reply.body().deserialize::<(u32, Layout)>() else {
            return Vec::new();
        };
        rows(&layout)
    }

    /// The async session connection, made on first use and kept.
    fn async_connection(&mut self) -> Option<zbus::Connection> {
        if self.async_connection.is_none() {
            self.async_connection = async_io::block_on(zbus::Connection::session()).ok();
        }
        self.async_connection.clone()
    }
}

/// Run `future`, or give up after [`MENU_TIMEOUT`].
async fn with_timeout<F, T>(future: F) -> Option<T>
where
    F: std::future::Future<Output = T>,
{
    futures_lite::future::or(async { Some(future.await) }, async {
        async_io::Timer::after(MENU_TIMEOUT).await;
        None
    })
    .await
}

/// `(ia{sv}av)`: a menu node, its properties and its children.
type Layout = (i32, HashMap<String, OwnedValue>, Vec<OwnedValue>);

fn registered(connection: &Connection) -> Vec<String> {
    let Ok(reply) = connection.call_method(
        Some(WATCHER),
        WATCHER_PATH,
        Some(PROPERTIES),
        "Get",
        &(WATCHER, ITEM_PROPERTY),
    ) else {
        return Vec::new();
    };
    let Ok((value,)) = reply.body().deserialize::<(OwnedValue,)>() else {
        return Vec::new();
    };
    Vec::<String>::try_from(value).unwrap_or_default()
}

fn all(connection: &Connection, service: &str, path: &str) -> Option<HashMap<String, OwnedValue>> {
    let reply = connection
        .call_method(
            Some(service),
            path,
            Some(PROPERTIES),
            "GetAll",
            &(ITEM_IFACE,),
        )
        .ok()?;
    let (props,) = reply
        .body()
        .deserialize::<(HashMap<String, OwnedValue>,)>()
        .ok()?;
    Some(props)
}

/// The watcher stores `bus_name` and object path together
/// (`:1.29/org/ayatana/NotificationItem/nm_applet`).
fn split_item(name: &str) -> Option<(String, String)> {
    let name = name.trim();
    if name.is_empty() {
        return None;
    }
    match name.find('/') {
        Some(0) => None,
        Some(i) => Some((name[..i].to_string(), name[i..].to_string())),
        None => Some((name.to_string(), "/StatusNotifierItem".to_string())),
    }
}

fn text(props: &HashMap<String, OwnedValue>, key: &str) -> Option<String> {
    props
        .get(key)
        .and_then(|value| String::try_from(value.clone()).ok())
}

fn flag(props: &HashMap<String, OwnedValue>, key: &str) -> Option<bool> {
    props
        .get(key)
        .and_then(|value| bool::try_from(value.clone()).ok())
}

fn object(props: &HashMap<String, OwnedValue>, key: &str) -> Option<String> {
    props
        .get(key)
        .and_then(|value| OwnedObjectPath::try_from(value.clone()).ok())
        .map(|path| path.to_string())
}

/// The largest sane pixmap as straight RGBA (the protocol sends ARGB).
fn pixmap(pixmaps: &[(i32, i32, Vec<u8>)]) -> Option<Artwork> {
    let (w, h, data) = pixmaps
        .iter()
        .filter(|(w, h, data)| {
            *w > 0
                && *h > 0
                && (*w as u64) * (*h as u64) <= 4_000_000
                && data.len() == (*w as usize) * (*h as usize) * 4
        })
        .max_by_key(|(w, h, _)| i64::from(*w) * i64::from(*h))?;
    let mut rgba = Vec::with_capacity(data.len());
    for pixel in data.chunks_exact(4) {
        rgba.extend_from_slice(&[pixel[1], pixel[2], pixel[3], pixel[0]]);
    }
    let image = image::RgbaImage::from_raw(*w as u32, *h as u32, rgba)?;
    // 64 px is twice the 24-DIP row icon; smaller icons are left alone.
    let image = if image.width() > 64 || image.height() > 64 {
        image::imageops::thumbnail(&image, 64, 64)
    } else {
        image
    };
    let (w, h) = image.dimensions();
    let rgba = image.into_raw();
    Some(Artwork {
        w,
        h,
        accent: average_colour(&rgba),
        rgba: Arc::new(rgba),
    })
}

/// The rows of one menu level, skipping what the host must not draw.
fn rows(layout: &Layout) -> Vec<MenuRow> {
    layout
        .2
        .iter()
        .filter_map(|child| {
            let node = Layout::try_from(child.clone()).ok()?;
            let (id, props, children) = node;
            if !flag(&props, "visible").unwrap_or(true) {
                return None;
            }
            let separator = text(&props, "type").as_deref() == Some("separator");
            // GTK menus mark the mnemonic with `_`; the host draws plain text.
            let label = text(&props, "label").unwrap_or_default().replace('_', "");
            let enabled = flag(&props, "enabled").unwrap_or(true);
            let checked = props
                .get("toggle-state")
                .and_then(|value| i32::try_from(value.clone()).ok())
                .map(|state| state == 1);
            Some(MenuRow {
                id,
                label,
                enabled,
                separator,
                checked,
                submenu: !children.is_empty(),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn value(text: &str) -> OwnedValue {
        OwnedValue::try_from(Value::from(text.to_string())).expect("test value")
    }

    fn node(id: i32, props: Vec<(&str, OwnedValue)>, children: Vec<Layout>) -> Layout {
        let map: HashMap<String, OwnedValue> = props
            .into_iter()
            .map(|(key, value)| (key.to_string(), value))
            .collect();
        let children = children
            .into_iter()
            .map(|child| OwnedValue::try_from(Value::from(child)).expect("test child"))
            .collect();
        (id, map, children)
    }

    #[test]
    fn a_menu_click_is_sent_as_a_variant() {
        use zbus::zvariant::Type;
        let data = Value::from(0i32);
        let body = (13i32, "clicked", data, 0u32);
        assert_eq!(
            <(i32, &str, Value<'static>, u32)>::SIGNATURE.to_string(),
            "(isvu)",
            "com.canonical.dbusmenu Event takes a variant, not a bare int"
        );
        let _ = body;
    }

    #[test]
    fn a_menu_call_gives_up_at_the_deadline() {
        let start = std::time::Instant::now();
        let result: Option<()> = async_io::block_on(with_timeout(async {
            async_io::Timer::after(Duration::from_secs(30)).await;
        }));
        assert_eq!(result, None, "the deadline wins");
        assert!(start.elapsed() < Duration::from_secs(3));
    }

    #[test]
    fn only_the_item_signals_the_page_draws_are_changes() {
        assert!(is_item_change("NewIcon"));
        assert!(is_item_change("NewTitle"));
        assert!(is_item_change("NewStatus"));
        assert!(!is_item_change("NewMenu"));
        assert!(!is_item_change("Activate"));
    }

    #[test]
    fn an_item_name_splits_into_service_and_path() {
        assert_eq!(
            split_item(":1.29/org/ayatana/NotificationItem/nm_applet"),
            Some((
                ":1.29".to_string(),
                "/org/ayatana/NotificationItem/nm_applet".to_string()
            ))
        );
        assert_eq!(
            split_item("org.example.App"),
            Some((
                "org.example.App".to_string(),
                "/StatusNotifierItem".to_string()
            ))
        );
        assert_eq!(split_item("/only/a/path"), None);
        assert_eq!(split_item("  "), None);
    }

    #[test]
    fn a_pixmap_becomes_straight_rgba() {
        // Two pixels, ARGB: opaque red, half-transparent blue.
        let data = vec![255, 255, 0, 0, 128, 0, 0, 255];
        let art = pixmap(&[(2, 1, data)]).expect("a valid pixmap");
        assert_eq!((art.w, art.h), (2, 1));
        assert_eq!(&*art.rgba, &[255, 0, 0, 255, 0, 0, 255, 128]);
    }

    #[test]
    fn a_broken_pixmap_is_refused() {
        assert!(pixmap(&[(2, 2, vec![0; 8])]).is_none(), "short data");
        assert!(pixmap(&[(0, 5, vec![])]).is_none(), "no width");
        assert!(pixmap(&[(4000, 4000, vec![0; 64])]).is_none(), "too large");
    }

    #[test]
    fn menu_rows_keep_labels_checks_and_submenus() {
        let tree = node(
            0,
            vec![],
            vec![
                node(
                    1,
                    vec![
                        ("label", value("_Wi-Fi")),
                        ("toggle-state", OwnedValue::from(1i32)),
                    ],
                    vec![],
                ),
                node(2, vec![("type", value("separator"))], vec![]),
                node(
                    3,
                    vec![
                        ("label", value("Devices")),
                        ("enabled", OwnedValue::from(false)),
                    ],
                    vec![node(4, vec![("label", value("Mouse"))], vec![])],
                ),
                node(
                    5,
                    vec![
                        ("label", value("Hidden")),
                        ("visible", OwnedValue::from(false)),
                    ],
                    vec![],
                ),
            ],
        );
        let rows = rows(&tree);
        assert_eq!(rows.len(), 3, "the invisible row is dropped");
        assert_eq!(rows[0].label, "Wi-Fi");
        assert_eq!(rows[0].checked, Some(true));
        assert!(rows[1].separator);
        assert_eq!(rows[2].label, "Devices");
        assert!(!rows[2].enabled);
        assert!(rows[2].submenu);
    }
}
