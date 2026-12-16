//! One tray item another app published, and the rows of one of its menus.
//!
//! Plain data: the host service fills it, the page draws it. No D-Bus types
//! leak into the UI.

use super::media::Artwork;

/// An item registered with the desktop's status-notifier watcher.
#[derive(Clone, Debug)]
pub struct HostItem {
    /// The bus name that owns the item.
    pub service: String,
    /// The item's object path.
    pub path: String,
    /// The item's own `Id` (e.g. `nm-applet`), stable across restarts.
    pub id: String,
    pub title: String,
    /// `Active`, `Passive` or `NeedsAttention`.
    pub status: String,
    pub icon: Option<Artwork>,
    /// The item's menu object path, when it has one.
    pub menu: Option<String>,
    /// Left click should show the menu instead of activating.
    pub item_is_menu: bool,
}

/// One row of a tray item's menu (`com.canonical.dbusmenu`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MenuRow {
    pub id: i32,
    pub label: String,
    pub enabled: bool,
    pub separator: bool,
    /// `Some(true)` when the row carries a check mark.
    pub checked: Option<bool>,
    pub submenu: bool,
}
