//! Viewer server control, viewer status, and the viewer log buffer.

use std::io::ErrorKind;
use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};

use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use serde_json::{Value, json};

use crate::rpc::failure;
use crate::viewer_server::{ViewerLog, ViewerServer};

use super::{BoundedLog, LauncherState, find_demo};

/// Smallest accepted viewer port. Ports below this often hold system services.
const MIN_PORT: u16 = 1024;

impl LauncherState {
    /// Start the viewer server, or stop the running one.
    pub(crate) fn toggle_viewer(&mut self, port_str: &str) -> Value {
        if self.viewer.as_ref().is_some_and(ViewerServer::is_running) {
            if let Some(mut server) = self.viewer.take() {
                server.stop();
            }
            self.viewer_error.clear();
            return json!({ "ok": true, "running": false, "status_text": "Stopped" });
        }
        let port = match port_str.trim().parse::<u16>() {
            Ok(port) if port >= MIN_PORT => port,
            _ => {
                let message = format!("Port must be {MIN_PORT} to {}.", u16::MAX);
                let reply = failure(message.as_str());
                self.viewer_error = message;
                return reply;
            }
        };
        if !self.viewer_index().is_file() {
            let message = String::from("Build the viewer first (needs Node.js).");
            let reply = failure(message.as_str());
            self.viewer_error = message;
            return reply;
        }
        self.drain_assets();
        let not_ready = if self.fetch_active {
            Some("Wait for the asset fetch to finish.")
        } else if self.folders.model_source().is_some() {
            None
        } else if self.assets_ok.is_none() {
            Some("Checking viewer assets...")
        } else if self.assets_ok == Some(false) {
            Some("Set the Rust folder or get the viewer assets first.")
        } else {
            None
        };
        if let Some(message) = not_ready {
            let reply = failure(message);
            message.clone_into(&mut self.asset_error);
            return reply;
        }
        let logs = std::sync::Arc::clone(&self.viewer_logs);
        let log = ViewerLog::new(move |line| push_viewer_log(&logs, line));
        let mut server = ViewerServer::new(
            self.viewer_paths.public.clone(),
            self.viewer_paths.dist.clone(),
            port,
            log,
            std::sync::Arc::clone(&self.live),
        )
        .with_local(std::sync::Arc::clone(&self.local));
        if let Err(error) = server.start() {
            let message = if error.kind() == ErrorKind::AddrInUse {
                format!("Port {port} is in use.")
            } else {
                format!("Cannot start the viewer: {error}.")
            };
            let reply = failure(message.as_str());
            self.viewer_error = message;
            return reply;
        }
        let status_text = format!("Running at {}", server.url());
        self.viewer = Some(server);
        self.viewer_error.clear();
        self.asset_error.clear();
        json!({ "ok": true, "running": true, "status_text": status_text })
    }

    /// Open the running viewer in the default browser.
    pub(crate) fn open_browser(&self) -> Value {
        let Some(server) = self.viewer.as_ref().filter(|server| server.is_running()) else {
            return failure("Viewer is not running.");
        };
        match open::that(server.url()) {
            Ok(()) => json!({ "ok": true }),
            Err(error) => failure(format!("Cannot open the browser: {error}.")),
        }
    }

    /// Play one demo or converted demo in the browser, and start the viewer when it is stopped.
    pub(crate) fn watch_demo(&mut self, demo_name: &str, port_str: &str) -> Value {
        if let Err(error) = self.resolve_demo(demo_name)
            && find_demo(&self.output_dir, demo_name).is_none()
        {
            return error;
        }
        if !self.viewer.as_ref().is_some_and(ViewerServer::is_running) {
            let started = self.toggle_viewer(port_str);
            if started["ok"] != true {
                return started;
            }
        }
        let Some(server) = &self.viewer else {
            return failure("Viewer is not running.");
        };
        let name = utf8_percent_encode(demo_name, NON_ALPHANUMERIC);
        match open::that(format!("{}?demo={name}", server.url())) {
            Ok(()) => json!({ "ok": true }),
            Err(error) => failure(format!("Cannot open the browser: {error}.")),
        }
    }

    /// New viewer log lines since the last call.
    pub(super) fn take_viewer_logs(&mut self) -> Vec<String> {
        let mut logs = self
            .viewer_logs
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        logs.take_new()
    }

    /// JSON block for the viewer panel.
    pub(super) fn viewer_json(&self) -> Value {
        let running = self.viewer.as_ref().is_some_and(ViewerServer::is_running);
        let url = match &self.viewer {
            Some(server) if running => server.url(),
            _ => String::new(),
        };
        let status = if running {
            format!("Running at {url}")
        } else if self.fetch_active {
            "Fetching assets...".to_owned()
        } else if !self.viewer_error.is_empty() {
            self.viewer_error.clone()
        } else if !self.asset_error.is_empty() {
            self.asset_error.clone()
        } else if !self.viewer_index().is_file() {
            "Build the viewer first (needs Node.js)".to_owned()
        } else if self.folders.model_source().is_some() {
            "Stopped".to_owned()
        } else if self.assets_ok.is_none() {
            "Checking viewer assets...".to_owned()
        } else if self.assets_ok == Some(false) {
            "Set the Rust folder or get the viewer assets first".to_owned()
        } else {
            "Stopped".to_owned()
        };
        json!({
            "running": running,
            "status_text": status,
            "failed": !running && (!self.viewer_error.is_empty() || !self.asset_error.is_empty()),
        })
    }

    /// Built viewer entry file.
    pub(super) fn viewer_index(&self) -> PathBuf {
        self.viewer_paths.dist.join("index.html")
    }
}

/// Append one line to the viewer log.
pub(super) fn push_viewer_log(logs: &Mutex<BoundedLog>, line: String) {
    match logs.lock() {
        Ok(mut guard) => guard.push(line),
        Err(poisoned) => poisoned.into_inner().push(line),
    }
}

#[cfg(test)]
mod tests {
    use super::LauncherState;

    fn state_with_viewer() -> (tempfile::TempDir, LauncherState) {
        let dir = tempfile::tempdir().expect("temp dir");
        let index = dir
            .path()
            .join("demo_viewer")
            .join("dist")
            .join("index.html");
        std::fs::create_dir_all(index.parent().expect("dist folder")).expect("dist folder");
        std::fs::write(&index, b"<html></html>").expect("index");
        let state = LauncherState::new(dir.path(), &dir.path().join("data"), &[]);
        (dir, state)
    }

    #[test]
    fn toggle_viewer_checks_the_port_bounds() {
        let (_dir, mut state) = state_with_viewer();
        assert_eq!(
            state.toggle_viewer("80")["error"],
            "Port must be 1024 to 65535."
        );
        assert_eq!(
            state.toggle_viewer("not a port")["error"],
            "Port must be 1024 to 65535."
        );
    }

    #[test]
    fn watch_demo_needs_a_demo_and_a_viewer() {
        let (_dir, mut state) = state_with_viewer();
        for name in ["../a.dem", "missing.dem"] {
            assert_eq!(state.watch_demo(name, "45000")["ok"], false, "{name}");
        }
        std::fs::write(state.demo_dir.join("a.dem"), b"x").expect("demo");
        assert_eq!(
            state.watch_demo("a.dem", "80")["error"],
            "Port must be 1024 to 65535."
        );
        assert!(state.viewer.is_none());
    }

    #[test]
    fn toggle_viewer_names_the_asset_state() {
        let (_dir, mut state) = state_with_viewer();
        state.assets_rx = None;
        state.fetch_active = true;
        assert_eq!(
            state.toggle_viewer("45000")["error"],
            "Wait for the asset fetch to finish."
        );
        state.fetch_active = false;
        state.assets_ok = None;
        assert_eq!(
            state.toggle_viewer("45000")["error"],
            "Checking viewer assets..."
        );
        state.assets_ok = Some(false);
        assert_eq!(
            state.toggle_viewer("45000")["error"],
            "Set the Rust folder or get the viewer assets first."
        );
        assert_eq!(
            state.asset_error,
            "Set the Rust folder or get the viewer assets first."
        );
        assert_eq!(state.viewer_error, "");
    }
}
