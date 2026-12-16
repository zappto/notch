use std::process::Command;

pub fn read() -> Option<String> {
    let output = Command::new("timeout")
        .args(["1", "wl-paste", "-n"])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8(output.stdout).ok()?;
    (!text.trim().is_empty()).then_some(text)
}
