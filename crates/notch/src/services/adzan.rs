//! The Prayer times add-on's adzan, played with `ffplay` in its own process
//! group so Stop ends the whole player. One adzan at a time.

use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::thread;

use calloop::channel::{channel, Channel, Sender};
use rustix::process::{kill_process_group, Pid, Signal};

pub enum Request {
    Play,
    Stop,
}

pub enum Event {
    Ended(u64),
}

pub struct AdzanService {
    tx: Sender<Event>,
    next_id: u64,
    current: Option<(u64, Pid)>,
}

pub fn start() -> (AdzanService, Channel<Event>) {
    let (tx, rx) = channel();
    (
        AdzanService {
            tx,
            next_id: 1,
            current: None,
        },
        rx,
    )
}

impl AdzanService {
    pub fn play(&mut self, path: &Path) -> Result<(), String> {
        self.stop();
        let mut child = Command::new("ffplay")
            .args(["-nodisp", "-autoexit"])
            .arg(path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0)
            .spawn()
            .map_err(|e| format!("ffplay: {e}"))?;
        let Some(pid) = Pid::from_raw(child.id() as i32) else {
            let _ = child.kill();
            let _ = child.wait();
            return Err("ffplay: bad pid".into());
        };
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1).max(1);
        let tx = self.tx.clone();
        if let Err(e) = thread::Builder::new().name("adzan".into()).spawn(move || {
            let mut child: Child = child;
            let _ = child.wait();
            let _ = tx.send(Event::Ended(id));
        }) {
            let _ = kill_process_group(pid, Signal::KILL);
            return Err(format!("adzan thread: {e}"));
        }
        self.current = Some((id, pid));
        Ok(())
    }

    pub fn stop(&mut self) {
        if let Some((_, pid)) = self.current.take() {
            let _ = kill_process_group(pid, Signal::TERM);
        }
    }

    pub fn finished(&mut self, id: u64) -> bool {
        if self.current.is_some_and(|(current, _)| current == id) {
            self.current = None;
            true
        } else {
            false
        }
    }
}

impl Drop for AdzanService {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stale_end_does_not_match_the_current_adzan() {
        let (mut service, _rx) = start();
        assert!(!service.finished(1));
        assert!(!service.finished(0));
        service.stop();
    }
}
