//! Whether the focused window is fullscreen, for the Hide in fullscreen
//! setting.
//!
//! niri 26.04's IPC has no fullscreen flag (`niri msg --json windows` lists
//! none), so this compares the focused window's size with its output's
//! logical size: a fullscreen window is drawn at exactly the output's size,
//! while a tiled one is inset by the bar's struts and the layout's gaps. A
//! compositor without niri, or a query that fails, reads as "not fullscreen".
//!
//! shortcut: on a desktop with no bar and a single tiled window, that window
//! can also fill the output and read as fullscreen; enable the setting only
//! where the top edge is covered by the compositor's own bar.

use std::process::Command;

/// Whether the focused window covers its whole output.
pub fn focused_fullscreen() -> bool {
    let Some(window) = command(&["--json", "focused-window"]) else {
        return false;
    };
    let Some(output) = command(&["--json", "focused-output"]) else {
        return false;
    };
    from_json(&window, &output)
}

fn command(args: &[&str]) -> Option<String> {
    let out = Command::new("niri").arg("msg").args(args).output().ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// The pure part: the focused window's `window_size` equals its output's
/// `logical` size (both in logical pixels).
pub fn from_json(window: &str, output: &str) -> bool {
    let layout = object_after(window, "layout").unwrap_or(window);
    let Some((w, h)) = pair_after(layout, "window_size") else {
        return false;
    };
    let Some(logical) = object_after(output, "logical") else {
        return false;
    };
    let (Some(ow), Some(oh)) = (
        number_after(logical, "width"),
        number_after(logical, "height"),
    ) else {
        return false;
    };
    w > 0.0 && h > 0.0 && (w - ow).abs() <= 0.5 && (h - oh).abs() <= 0.5
}

/// The text of the flat object under `"key":{…}` (niri's `layout` and
/// `logical` hold no nested objects, only arrays and values).
fn object_after<'a>(body: &'a str, key: &str) -> Option<&'a str> {
    let pattern = format!("\"{key}\":");
    let at = body.find(&pattern)? + pattern.len();
    let rest = &body[at..];
    let start = rest.find('{')? + 1;
    let end = rest[start..].find('}')?;
    Some(&rest[start..start + end])
}

/// The first number after `"key"` in a flat object.
fn number_after(body: &str, key: &str) -> Option<f64> {
    let pattern = format!("\"{key}\":");
    let at = body.find(&pattern)? + pattern.len();
    let rest = body[at..].trim_start();
    let end = rest
        .find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-'))
        .unwrap_or(rest.len());
    rest[..end].parse().ok()
}

/// The two numbers of `"key":[a,b]`.
fn pair_after(body: &str, key: &str) -> Option<(f64, f64)> {
    let pattern = format!("\"{key}\":");
    let at = body.find(&pattern)? + pattern.len();
    let rest = &body[at..];
    let start = rest.find('[')? + 1;
    let end = rest[start..].find(']')?;
    let mut nums = rest[start..start + end]
        .split(',')
        .map(|n| n.trim().parse().ok());
    Some((nums.next()??, nums.next()??))
}

#[cfg(test)]
mod tests {
    use super::*;

    const WINDOW: &str = r#"{"id":22,"title":"x","app_id":"kitty","layout":{"pos_in_scrolling_layout":[2,1],"tile_size":[1920.0,1080.0],"window_size":[1920,1080],"tile_pos_in_workspace_view":null}}"#;
    const TILED: &str = r#"{"id":22,"title":"x","app_id":"kitty","layout":{"pos_in_scrolling_layout":[2,1],"tile_size":[939.0,1011.0],"window_size":[939,1011],"tile_pos_in_workspace_view":null}}"#;
    const OUTPUT: &str = r#"{"name":"eDP-1","modes":[{"width":1920,"height":1080}],"current_mode":1,"logical":{"x":0,"y":0,"width":1920,"height":1080,"scale":1.0,"transform":"Normal"}}"#;

    #[test]
    fn a_window_at_the_outputs_size_is_fullscreen() {
        assert!(from_json(WINDOW, OUTPUT));
    }

    #[test]
    fn a_tiled_window_is_not() {
        assert!(!from_json(TILED, OUTPUT));
    }

    #[test]
    fn unreadable_json_is_not_fullscreen() {
        assert!(!from_json("", OUTPUT));
        assert!(!from_json(WINDOW, "{}"));
        assert!(!from_json(r#"{"layout":{}}"#, OUTPUT));
    }
}
