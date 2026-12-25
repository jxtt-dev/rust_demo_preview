//! JSON request dispatch from the web frontend.
//!
//! `RpcRequest` is the typed request shape. `RpcAction` is either a JSON reply
//! or a native folder dialog request for the window host. Every reply is an
//! object with an `ok` flag; `failure` builds the `ok: false` form.

use std::path::PathBuf;

use serde::Deserialize;
use serde_json::{Value, json};

use crate::state::LauncherState;
use crate::wire::FolderKind;

/// One request from the frontend.
#[derive(Debug, Deserialize)]
struct RpcRequest {
    id: u64,
    method: String,
    #[serde(default)]
    args: Value,
}

/// Result of one request.
pub(crate) enum RpcAction {
    /// Send this payload back with the request id.
    Reply {
        /// Request id.
        id: u64,
        /// JSON payload.
        payload: Value,
    },
    /// Ask the window host for a native folder dialog.
    BrowseFolder {
        /// Request id.
        id: u64,
        /// Folder kind.
        kind: FolderKind,
        /// Folder where the dialog starts.
        start_dir: PathBuf,
    },
    /// Stop every active job and close the window.
    Close,
}

/// Dispatch one raw request.
#[must_use]
pub(crate) fn dispatch(state: &mut LauncherState, raw: &str) -> RpcAction {
    let value: Value = match serde_json::from_str(raw) {
        Ok(value) => value,
        Err(error) => {
            return RpcAction::Reply {
                id: 0,
                payload: failure(format!("Invalid request: {error}.")),
            };
        }
    };
    let id = value.get("id").and_then(Value::as_u64).unwrap_or(0);
    let request = match serde_json::from_value::<RpcRequest>(value) {
        Ok(request) => request,
        Err(error) => {
            return RpcAction::Reply {
                id,
                payload: failure(format!("Invalid request: {error}.")),
            };
        }
    };
    match request.method.as_str() {
        "browse_folder" => browse_action(state, request.id, &request.args),
        "close_window" => {
            state.shutdown();
            RpcAction::Close
        }
        method => RpcAction::Reply {
            id: request.id,
            payload: route(state, method, &request.args),
        },
    }
}

/// Escape characters that JavaScript treats as line breaks inside a string.
#[must_use]
pub(crate) fn escape_js_json(json: &str) -> String {
    json.replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029")
}

/// Error object for a failed request.
pub(crate) fn failure(message: impl Into<String>) -> Value {
    let message = message.into();
    json!({ "ok": false, "error": message })
}

/// Route one method to the backend.
fn route(state: &mut LauncherState, method: &str, args: &Value) -> Value {
    match method {
        "get_initial_state" => state.initial_state(),
        "set_folders" => match (
            string_arg(args, "rust_dir"),
            string_arg(args, "demo_dir"),
            string_arg(args, "output_dir"),
            string_arg(args, "maps_dir"),
        ) {
            (Some(rust_dir), Some(demo_dir), Some(output_dir), Some(maps_dir)) => {
                state.set_folders(&rust_dir, &demo_dir, &output_dir, &maps_dir)
            }
            _ => invalid_arguments(method),
        },
        "set_keep_maps" => match args.get("keep").and_then(Value::as_bool) {
            Some(keep) => state.set_keep_maps(keep),
            None => invalid_arguments(method),
        },
        "list_files" => state.list_files(),
        "start_export" => match (demo_names(args), string_arg(args, "contents")) {
            (Some(names), Some(contents)) => state.start_export(&names, &contents),
            _ => invalid_arguments(method),
        },
        "restore_pack" => match string_arg(args, "name") {
            Some(name) => state.restore_pack(&name),
            None => invalid_arguments(method),
        },
        "start_extract" => match (demo_names(args), string_arg(args, "extract_kind")) {
            (Some(names), Some(kind)) => state.start_extract(&names, &kind),
            _ => invalid_arguments(method),
        },
        "start_trim" => route_trim(state, args, method),
        "stop_run" => state.stop_run(),
        "poll_state" => state.poll_state(),
        "get_task_log" => match string_arg(args, "demo_name") {
            Some(name) => json!({ "ok": true, "lines": state.task_log(&name) }),
            None => invalid_arguments(method),
        },
        "fetch_assets" => state.fetch_assets(),
        "toggle_viewer" => match port_arg(args) {
            Some(port) => state.toggle_viewer(&port),
            None => invalid_arguments(method),
        },
        "open_browser" => state.open_browser(),
        "watch_demo" => match (string_arg(args, "demo_name"), port_arg(args)) {
            (Some(name), Some(port)) => state.watch_demo(&name, &port),
            _ => invalid_arguments(method),
        },
        _ => failure(format!("Unknown method: {method}.")),
    }
}

/// Route the trim method, which has optional text arguments.
fn route_trim(state: &mut LauncherState, args: &Value, method: &str) -> Value {
    let Some(demo_name) = string_arg(args, "demo_name") else {
        return invalid_arguments(method);
    };
    let Some(style) = string_arg(args, "style") else {
        return invalid_arguments(method);
    };
    let Ok(start_sec) = optional_string_arg(args, "start_sec") else {
        return invalid_arguments(method);
    };
    let Ok(end_sec) = optional_string_arg(args, "end_sec") else {
        return invalid_arguments(method);
    };
    state.start_trim(&demo_name, start_sec.as_deref(), end_sec.as_deref(), &style)
}

/// Build a folder dialog action, or a reply for a bad request.
fn browse_action(state: &mut LauncherState, id: u64, args: &Value) -> RpcAction {
    let Some(kind_name) = string_arg(args, "kind") else {
        return RpcAction::Reply {
            id,
            payload: invalid_arguments("browse_folder"),
        };
    };
    let Some(kind) = FolderKind::from_name(&kind_name) else {
        return RpcAction::Reply {
            id,
            payload: failure(format!("Unknown folder kind: {kind_name}.")),
        };
    };
    let current = match optional_string_arg(args, "current_path") {
        Ok(value) => value.unwrap_or_default(),
        Err(()) => {
            return RpcAction::Reply {
                id,
                payload: invalid_arguments("browse_folder"),
            };
        }
    };
    RpcAction::BrowseFolder {
        id,
        kind,
        start_dir: state.browse_start_dir(kind, &current),
    }
}

/// Required string argument.
fn string_arg(args: &Value, key: &str) -> Option<String> {
    args.get(key).and_then(Value::as_str).map(str::to_owned)
}

/// Optional string argument that accepts missing and null values.
fn optional_string_arg(args: &Value, key: &str) -> Result<Option<String>, ()> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => Ok(Some(text.clone())),
        Some(_) => Err(()),
    }
}

/// Required list of demo names.
fn demo_names(args: &Value) -> Option<Vec<String>> {
    let values = args.get("demo_names")?.as_array()?;
    let mut names = Vec::with_capacity(values.len());
    for value in values {
        names.push(value.as_str()?.to_owned());
    }
    Some(names)
}

/// Port text from a string or number argument.
fn port_arg(args: &Value) -> Option<String> {
    match args.get("port_str") {
        Some(Value::String(text)) => Some(text.clone()),
        Some(value @ Value::Number(_)) => Some(value.to_string()),
        _ => None,
    }
}

/// Error object for bad method arguments.
fn invalid_arguments(method: &str) -> Value {
    failure(format!("Invalid arguments for {method}."))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reply(action: RpcAction) -> (u64, Value) {
        let RpcAction::Reply { id, payload } = action else {
            panic!("expected a reply");
        };
        (id, payload)
    }

    fn launcher_state() -> (tempfile::TempDir, LauncherState) {
        let dir = tempfile::tempdir().expect("temp dir");
        let state = LauncherState::new(dir.path(), &dir.path().join("data"), &[]);
        (dir, state)
    }

    #[test]
    fn unreadable_request_replies_with_its_id_when_present() {
        let (_dir, mut state) = launcher_state();
        let (id, payload) = reply(dispatch(&mut state, "not json"));
        assert_eq!(id, 0);
        assert_eq!(payload["ok"], false);
        assert!(
            payload["error"]
                .as_str()
                .is_some_and(|text| text.starts_with("Invalid request"))
        );
        let (id, payload) = reply(dispatch(&mut state, r#"{"id":7,"method":3}"#));
        assert_eq!(id, 7);
        assert!(
            payload["error"]
                .as_str()
                .is_some_and(|text| text.starts_with("Invalid request"))
        );
    }

    #[test]
    fn unknown_method_names_the_method() {
        let (_dir, mut state) = launcher_state();
        let (id, payload) = reply(dispatch(&mut state, r#"{"id":1,"method":"nope"}"#));
        assert_eq!(id, 1);
        assert_eq!(payload, failure("Unknown method: nope."));
    }

    #[test]
    fn methods_reject_missing_arguments() {
        let (_dir, mut state) = launcher_state();
        let cases = [
            (
                r#"{"id":2,"method":"set_folders","args":{"demo_dir":"x"}}"#,
                "set_folders",
            ),
            (
                r#"{"id":3,"method":"start_trim","args":{"demo_name":"a.dem"}}"#,
                "start_trim",
            ),
            (
                r#"{"id":4,"method":"toggle_viewer","args":{}}"#,
                "toggle_viewer",
            ),
            (
                r#"{"id":5,"method":"start_export","args":{"demo_names":[1]}}"#,
                "start_export",
            ),
        ];
        for (raw, method) in cases {
            let (_, payload) = reply(dispatch(&mut state, raw));
            assert_eq!(payload, invalid_arguments(method), "request {raw}");
        }
    }

    #[test]
    fn browse_folder_checks_kind_and_builds_dialog_action() {
        let (_dir, mut state) = launcher_state();
        let (id, payload) = reply(dispatch(
            &mut state,
            r#"{"id":8,"method":"browse_folder","args":{"kind":"bogus"}}"#,
        ));
        assert_eq!(id, 8);
        assert_eq!(payload, failure("Unknown folder kind: bogus."));
        let action = dispatch(
            &mut state,
            r#"{"id":9,"method":"browse_folder","args":{"kind":"demo"}}"#,
        );
        assert!(matches!(
            action,
            RpcAction::BrowseFolder {
                id: 9,
                kind: FolderKind::Demo,
                ..
            }
        ));
    }

    #[test]
    fn valid_read_only_method_routes_to_state() {
        let (_dir, mut state) = launcher_state();
        let (id, payload) = reply(dispatch(
            &mut state,
            r#"{"id":10,"method":"get_task_log","args":{"demo_name":"missing.dem"}}"#,
        ));
        assert_eq!(id, 10);
        assert_eq!(payload, json!({ "ok": true, "lines": [] }));
    }

    #[test]
    fn every_successful_reply_carries_ok() {
        let (_dir, mut state) = launcher_state();
        for method in ["get_initial_state", "poll_state"] {
            let (_, payload) = reply(dispatch(
                &mut state,
                &format!(r#"{{"id":1,"method":"{method}"}}"#),
            ));
            assert_eq!(payload["ok"], true, "{method}: {payload}");
        }
    }

    #[test]
    fn js_line_separators_are_escaped() {
        assert_eq!(escape_js_json("a\u{2028}b\u{2029}c"), "a\\u2028b\\u2029c");
    }

    #[test]
    fn stop_run_and_close_window_are_routed() {
        let (_dir, mut state) = launcher_state();
        let (id, payload) = reply(dispatch(&mut state, r#"{"id":11,"method":"stop_run"}"#));
        assert_eq!(id, 11);
        assert_eq!(payload, json!({ "ok": true }));

        let action = dispatch(&mut state, r#"{"id":12,"method":"close_window"}"#);
        assert!(matches!(action, RpcAction::Close));
    }

    /// Methods that the page calls, in page order.
    fn page_methods(script: &str) -> Vec<String> {
        let mut methods = Vec::new();
        let mut rest = script;
        while let Some(index) = rest.find("call(\"") {
            rest = &rest[index + "call(\"".len()..];
            let Some(end) = rest.find('"') else {
                break;
            };
            methods.push(rest[..end].to_owned());
            rest = &rest[end..];
        }
        methods
    }

    #[test]
    fn the_page_uses_the_rpc_contract() {
        let methods = page_methods(include_str!("../web/app.js"));
        for method in [
            "get_initial_state",
            "browse_folder",
            "set_folders",
            "start_export",
            "restore_pack",
            "list_files",
            "start_extract",
            "start_trim",
            "stop_run",
            "poll_state",
            "get_task_log",
            "fetch_assets",
            "toggle_viewer",
            "open_browser",
            "watch_demo",
            "close_window",
        ] {
            assert!(
                methods.iter().any(|found| found == method),
                "the page does not call {method}"
            );
        }
        let (_dir, mut state) = launcher_state();
        for method in &methods {
            let raw = format!(r#"{{"id":1,"method":"{method}"}}"#);
            match dispatch(&mut state, &raw) {
                RpcAction::Reply { payload, .. } => assert!(
                    !payload["error"]
                        .as_str()
                        .is_some_and(|error| error.starts_with("Unknown method")),
                    "{method} is not routed"
                ),
                RpcAction::BrowseFolder { .. } | RpcAction::Close => {}
            }
        }

        let script = include_str!("../web/app.js");
        for key in [
            r#"call("set_folders", { rust_dir: rustDir, demo_dir:"#,
            r#"call("start_export", { demo_names: demoNames, contents"#,
            r#"call("restore_pack", { name"#,
            r#"call("start_extract", { demo_names:"#,
            r#"call("start_trim", { demo_name:"#,
            r#"call("get_task_log", { demo_name:"#,
            r#"call("toggle_viewer", { port_str:"#,
            r#"call("watch_demo", { demo_name: demoName, port_str:"#,
            r#"call("browse_folder", { kind, current_path:"#,
        ] {
            assert!(script.contains(key), "missing argument contract: {key}");
        }

        let html = include_str!("../web/index.html");
        for value in ["chat", "players", "synthetic", "simple", "full", "replay"] {
            assert!(
                html.contains(&format!(r#"value="{value}""#)),
                "the page has no {value} wire value"
            );
        }
    }
}
