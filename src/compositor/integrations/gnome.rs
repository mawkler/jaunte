//! Talks to GNOME Shell through the Window Calls extension
//! (<https://extensions.gnome.org/extension/4724/window-calls/>): GNOME has
//! no way of its own for another program to list or focus windows.

use std::process::Command;

use anyhow::{Context, Result};

use crate::compositor::{self, Window};

/// Mutter's `Meta.WindowType.NORMAL`, which leaves out menus, tooltips and
/// the like.
const NORMAL: u32 = 0;

/// A window as Window Calls describes it.
#[derive(serde::Deserialize)]
struct ShellWindow {
    id: u64,
    wm_class: Option<String>,
    title: Option<String>,
    window_type: u32,
    #[serde(default)]
    focus: bool,
}

impl From<ShellWindow> for Window {
    fn from(window: ShellWindow) -> Self {
        Self {
            id: window.id.to_string(),
            app_id: window.wm_class.unwrap_or_default(),
            title: window.title.unwrap_or_default(),
            size: None,
            initial_title: String::new(),
        }
    }
}

/// Calls one of Window Calls' methods, and returns busctl's answer as JSON.
fn call(method: &str, args: &[&str]) -> Result<String> {
    let output = Command::new("busctl")
        .args([
            "--user",
            "--json=short",
            "call",
            "org.gnome.Shell",
            "/org/gnome/Shell/Extensions/Windows",
            "org.gnome.Shell.Extensions.Windows",
            method,
        ])
        .args(args)
        .output()
        .context("failed to run busctl")?;

    anyhow::ensure!(
        output.status.success(),
        "Window Calls' {method} failed (is the extension enabled?): {}",
        String::from_utf8_lossy(&output.stderr).trim()
    );

    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// Reads the windows out of the answer to `List`, which busctl wraps as
/// `{"type":"s","data":["<the windows as JSON>"]}`.
fn parse(reply: &str) -> Result<Vec<ShellWindow>> {
    #[derive(serde::Deserialize)]
    struct Reply {
        data: (String,),
    }

    let Reply { data: (list,) } =
        serde_json::from_str(reply).context("failed to read busctl's answer")?;
    let mut windows: Vec<ShellWindow> =
        serde_json::from_str(&list).context("failed to parse GNOME's window list")?;

    windows.retain(|window| {
        window.window_type == NORMAL
            && window
                .wm_class
                .as_deref()
                .is_some_and(|class| !class.is_empty())
    });
    // shortcut: Window Calls lists windows bottom to top, and topmost first
    // stands in for most recently focused, which holds as long as focusing a
    // window raises it. Use focus history if Window Calls ever exposes it.
    windows.reverse();

    Ok(windows)
}

fn list() -> Result<Vec<ShellWindow>> {
    parse(&call("List", &[])?)
}

pub struct Compositor;

impl compositor::Compositor for Compositor {
    fn name(&self) -> &'static str {
        "gnome"
    }

    fn get_windows(&self) -> Result<Vec<Window>> {
        Ok(list()?.into_iter().map(Window::from).collect())
    }

    fn get_focused_window(&self) -> Result<Option<Window>> {
        Ok(list()?
            .into_iter()
            .find(|window| window.focus)
            .map(Window::from))
    }

    fn focus_window(&self, window: &Window) -> Result<()> {
        call("Activate", &["u", &window.id]).map(drop)
    }

    fn is_running(&self) -> bool {
        std::env::var("XDG_CURRENT_DESKTOP")
            .is_ok_and(|desktops| desktops.split(':').any(|desktop| desktop == "GNOME"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_come_topmost_first_without_menus_or_windows_lacking_a_class() {
        // Bottom to top, the way Window Calls lists them.
        let list = serde_json::json!([
            { "id": 1, "wm_class": "firefox", "title": "Docs", "window_type": 0, "focus": false },
            { "id": 2, "wm_class": "firefox", "title": null, "window_type": 6 },
            { "id": 3, "wm_class": null, "title": "Splash", "window_type": 0 },
            { "id": 4, "wm_class": "com.mitchellh.ghostty", "title": "~", "window_type": 0, "focus": true },
        ]);
        let reply = serde_json::json!({ "type": "s", "data": [list.to_string()] });

        let windows = parse(&reply.to_string()).unwrap();

        let ids: Vec<u64> = windows.iter().map(|window| window.id).collect();
        assert_eq!(ids, [4, 1]);
        assert!(windows[0].focus);
    }
}
