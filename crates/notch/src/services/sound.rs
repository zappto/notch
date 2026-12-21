//! System sounds for timers and reminders, through freedesktop's sound theme.

use std::process::{Command, Stdio};

pub fn play() {
    let Ok(mut child) = Command::new("canberra-gtk-play")
        .arg("--id=Notification.Reminder")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    else {
        return;
    };
    let _ = std::thread::Builder::new()
        .name("chime".into())
        .spawn(move || {
            let _ = child.wait();
        });
}
