use std::fs;
use std::time::Duration;

use anyhow::{Context, Result};

use crate::compositor::{ActiveCompositor, Compositor, Window};
use crate::daemon::runtime_path;

/// How soon another press has to follow for it to carry on the same switch
/// rather than start a new one. There's no telling when Super is released
/// from here, so time stands in for it.
const SESSION: Duration = Duration::from_secs(1);

pub(crate) struct Application {
    app: String,
    app_id: Option<String>,
    compositor: ActiveCompositor,
}

impl Application {
    pub(crate) fn new(compositor: ActiveCompositor, app: &str, app_id: Option<&str>) -> Self {
        Self {
            app: app.to_owned(),
            app_id: app_id.map(str::to_owned),
            compositor,
        }
    }

    pub(crate) fn run(&self) -> anyhow::Result<()> {
        let search_string = self.app_id.as_deref().unwrap_or(&self.app).to_lowercase();
        let mut sibling_windows = self
            .get_window_group(&search_string)
            .context("failed to get window group")?;

        if sibling_windows.is_empty() {
            self.compositor.launch_application(&self.app)?;
            return Ok(());
        }

        let focused_window = self
            .compositor
            .get_focused_window()
            .context("failed to get focused window")?;

        if let Some(focused_window) = &focused_window {
            resume(&mut sibling_windows, &saved_order(focused_window));
        }
        save_order(&sibling_windows);

        let target_window =
            Self::get_cycle_window_target(focused_window.as_ref(), &sibling_windows);
        self.compositor
            .focus_window(target_window)
            .context("failed to focus window")?;

        Ok(())
    }

    fn get_cycle_window_target_index(
        focused_window: Option<&Window>,
        sibling_windows: &[Window],
    ) -> usize {
        let Some(focused_window) = focused_window else {
            return 0;
        };

        let focused_app_id = focused_window.app_id.to_lowercase();
        let target_app_id = sibling_windows[0].app_id.to_lowercase();

        // Switching from one application to another
        if focused_app_id != target_app_id {
            return 0;
        }

        let Some(window_position) = sibling_windows.iter().position(|w| w == focused_window) else {
            return 0;
        };

        (window_position + 1) % sibling_windows.len()
    }

    fn get_cycle_window_target<'a>(
        focused_window: Option<&'a Window>,
        sibling_windows: &'a [Window],
    ) -> &'a Window {
        assert!(!sibling_windows.is_empty());

        let target_index = Self::get_cycle_window_target_index(focused_window, sibling_windows);
        &sibling_windows[target_index]
    }

    fn search_for_app_id(search_string: &str, windows: &[Window]) -> Option<String> {
        // Exact match
        let target_app_id = windows
            .iter()
            .map(|window| window.app_id.to_lowercase())
            .find(|app_id| app_id == search_string);

        if target_app_id.is_some() {
            return target_app_id;
        }

        // Substring match
        windows
            .iter()
            .map(|window| window.app_id.to_lowercase())
            .find(|app_id| app_id.contains(search_string))
    }

    fn get_window_group(&self, search_string: &str) -> Result<Vec<Window>> {
        let windows = self
            .compositor
            .get_windows()
            .context("failed to get windows")?;

        let Some(target_app_id) = Self::search_for_app_id(search_string, &windows) else {
            return Ok(vec![]);
        };

        Ok(windows
            .into_iter()
            .filter(|window| window.app_id.to_lowercase() == target_app_id)
            .collect())
    }
}

/// Where the switch in progress keeps its order of windows between presses.
fn session_path() -> std::path::PathBuf {
    runtime_path("-session")
}

/// The order the switch in progress has been going through windows in, or
/// nothing if the last press was too long ago or focus has left the switch.
fn saved_order(focused_window: &Window) -> Vec<String> {
    let path = session_path();
    let in_progress = fs::metadata(&path)
        .and_then(|metadata| metadata.modified())
        .is_ok_and(|modified| modified.elapsed().is_ok_and(|age| age < SESSION));

    if !in_progress {
        return vec![];
    }

    let order: Vec<String> = fs::read_to_string(&path)
        .unwrap_or_default()
        .lines()
        .map(str::to_owned)
        .collect();

    if order.contains(&focused_window.id) {
        order
    } else {
        vec![]
    }
}

fn save_order(windows: &[Window]) {
    let order: String = windows
        .iter()
        .map(|window| window.id.clone() + "\n")
        .collect();

    // Losing it only means that the next press starts a new switch.
    let _ = fs::write(session_path(), order);
}

/// Puts `windows` back in the order the switch in progress found them in, so
/// that pressing again carries on to a window it hasn't been to yet, instead of
/// going back to the one it came from. Windows opened since go last.
fn resume(windows: &mut [Window], order: &[String]) {
    windows.sort_by_key(|window| {
        order
            .iter()
            .position(|id| *id == window.id)
            .unwrap_or(usize::MAX)
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(id: &str) -> Window {
        Window {
            id: id.to_owned(),
            app_id: "ghostty".to_owned(),
            title: String::new(),
            size: None,
            initial_title: String::new(),
        }
    }

    /// `b` is focused, having been switched to from `a`, so it's now the most
    /// recently used.
    fn after_switching_from_a_to_b() -> Vec<Window> {
        vec![window("b"), window("a"), window("c")]
    }

    #[test]
    fn a_new_switch_goes_back_to_the_window_used_before() {
        let mut windows = after_switching_from_a_to_b();
        resume(&mut windows, &[]);

        let focused = window("b");
        let target = Application::get_cycle_window_target(Some(&focused), &windows);

        assert_eq!(target.id, "a");
    }

    #[test]
    fn a_switch_in_progress_goes_on_to_a_window_it_hasnt_been_to() {
        let mut windows = after_switching_from_a_to_b();
        resume(&mut windows, &["a", "b", "c"].map(str::to_owned));

        let focused = window("b");
        let target = Application::get_cycle_window_target(Some(&focused), &windows);

        assert_eq!(target.id, "c");
    }
}
