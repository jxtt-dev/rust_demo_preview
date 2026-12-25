//! Desktop window host for the launcher frontend.
//!
//! The window serves four embedded web files over one custom protocol. Page
//! requests arrive as JSON on the event loop. Each reply goes back through
//! `window.__launcherResolve`.

use std::borrow::Cow;
use std::fs;
use std::io::Cursor;

use serde_json::Value;
use tao::dpi::LogicalSize;
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopWindowTarget};
use tao::window::{Icon, Window, WindowBuilder};
use wry::http::header::{CACHE_CONTROL, CONTENT_TYPE, HeaderValue, X_CONTENT_TYPE_OPTIONS};
use wry::http::{Response, StatusCode};
use wry::{NewWindowResponse, WebContext, WebView, WebViewBuilder};

use crate::paths;
use crate::rpc::{self, RpcAction};
use crate::state::LauncherState;

/// Window title.
const WINDOW_TITLE: &str = "Rust Demo Preview Launcher";

/// Window width in logical pixels.
const WINDOW_WIDTH: f64 = 1400.0;

/// Window height in logical pixels.
const WINDOW_HEIGHT: f64 = 920.0;

/// Smallest window width in logical pixels.
const MIN_WINDOW_WIDTH: f64 = 1150.0;

/// Smallest window height in logical pixels.
const MIN_WINDOW_HEIGHT: f64 = 750.0;

/// Background color of the page area.
const BACKGROUND_COLOR: (u8, u8, u8, u8) = (12, 16, 22, 255);

/// Name of the custom protocol that serves the page.
const PROTOCOL: &str = "launcher";

/// Page URL loaded at startup.
///
/// `WebView2` maps a custom protocol to the `http` form on Windows.
const INITIAL_URL: &str = "http://launcher.localhost/index.html";

/// Page hook that asks whether a busy launcher may close.
const CLOSE_REQUESTED_SCRIPT: &str = "window.__launcherCloseRequested();";

/// Origin of the page served by the custom protocol.
const APP_ORIGIN: &str = "http://launcher.localhost";

/// External pages that the footer links open in the default browser.
const EXTERNAL_LINKS: [&str; 1] = ["https://github.com/jxtt-dev/rust_demo_preview"];

/// True when a URL is one of the external pages in the footer.
fn is_external_link(url: &str) -> bool {
    EXTERNAL_LINKS.contains(&url)
}

/// Open a footer link in the default browser.
///
/// A failure only means that the browser did not start.
fn open_link_in_browser(url: &str) {
    if is_external_link(url) {
        let _ = open::that(url);
    }
}

/// True when a URL belongs to the launcher page origin.
///
/// The scheme and the host name are case-insensitive.
fn is_app_url(url: &str) -> bool {
    let Some(prefix) = url.get(..APP_ORIGIN.len()) else {
        return false;
    };
    if !prefix.eq_ignore_ascii_case(APP_ORIGIN) {
        return false;
    }
    matches!(
        url[APP_ORIGIN.len()..].chars().next(),
        None | Some('/' | '?' | '#')
    )
}

/// Content type of the HTML page.
const HTML_TYPE: &str = "text/html; charset=utf-8";

/// Content type of the style sheet.
const CSS_TYPE: &str = "text/css; charset=utf-8";

/// Content type of the script.
const JS_TYPE: &str = "text/javascript; charset=utf-8";

/// Content type of the icon.
const ICON_TYPE: &str = "image/x-icon";

/// Content type of the not-found body.
const TEXT_TYPE: &str = "text/plain; charset=utf-8";

/// Cache policy of the embedded files. They change only with a new build.
const EMBEDDED_CACHE: &str = "no-cache";

/// Body of a missing-asset reply.
const NOT_FOUND_BODY: &[u8] = b"Not found";

/// HTML page.
const INDEX_HTML: &[u8] = include_bytes!("../web/index.html");

/// Style sheet.
const STYLES_CSS: &[u8] = include_bytes!("../web/styles.css");

/// Frontend script.
const APP_JS: &[u8] = include_bytes!("../web/app.js");

/// Window icon and favicon.
const FAVICON_ICO: &[u8] = include_bytes!("../assets/rust_demo_preview_icon.ico");

/// Events sent from the webview to the event loop.
enum UserEvent {
    /// Raw JSON request body from the page.
    Ipc(String),
}

/// Window startup failure.
#[derive(Debug, thiserror::Error)]
pub(crate) enum StartupError {
    /// The window could not be created.
    #[error("cannot create the launcher window: {source}")]
    Window {
        /// Cause.
        #[source]
        source: tao::error::OsError,
    },
    /// The data folder could not be created.
    #[error("cannot create the webview data folder: {source}")]
    DataDirectory {
        /// Cause.
        #[source]
        source: std::io::Error,
    },
    /// The webview could not be created.
    #[error("cannot create the launcher webview: {source}")]
    WebView {
        /// Cause.
        #[source]
        source: wry::Error,
    },
}

/// Run the launcher window until the user closes it.
///
/// Returns an error when the window or the webview cannot start.
pub(crate) fn run() -> Result<(), StartupError> {
    let mut builder = EventLoopBuilder::<UserEvent>::with_user_event();
    let event_loop = builder.build();
    let proxy = event_loop.create_proxy();
    let window = build_window(&event_loop)?;
    let data_dir = paths::webview_data_dir();
    fs::create_dir_all(&data_dir).map_err(|source| StartupError::DataDirectory { source })?;
    let mut web_context = WebContext::new(Some(data_dir));
    let webview = WebViewBuilder::new_with_web_context(&mut web_context)
        .with_background_color(BACKGROUND_COLOR)
        .with_custom_protocol(PROTOCOL.to_owned(), |_id, request| {
            asset_response(request.uri().path())
        })
        // This handler is what blocks top-level navigation away from the page.
        .with_navigation_handler(|url| {
            if is_app_url(&url) {
                return true;
            }
            open_link_in_browser(&url);
            false
        })
        .with_new_window_req_handler(|url, _features| {
            if is_app_url(&url) {
                NewWindowResponse::Allow
            } else {
                open_link_in_browser(&url);
                NewWindowResponse::Deny
            }
        })
        .with_ipc_handler(move |request| {
            // A send failure only means that the event loop has stopped.
            let _ = proxy.send_event(UserEvent::Ipc(request.into_body()));
        })
        .with_url(INITIAL_URL)
        .build(&window)
        .map_err(|source| StartupError::WebView { source })?;
    let mut state = LauncherState::new(
        &paths::project_root(),
        &paths::data_dir(),
        demo_parser_assets::installed_clients(),
    );
    event_loop.run(move |event, _, control_flow| {
        // Tao defaults to `Poll`, which keeps the thread busy. Wait for the
        // next message instead; events still wake the loop.
        *control_flow = ControlFlow::Wait;
        match event {
            Event::UserEvent(UserEvent::Ipc(raw)) => {
                if handle_ipc(&mut state, &webview, &window, &raw) {
                    *control_flow = ControlFlow::Exit;
                }
            }
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => {
                if state.has_running_child() {
                    // The page asks for confirmation before it calls
                    // `close_window`.
                    let _ = webview.evaluate_script(CLOSE_REQUESTED_SCRIPT);
                } else {
                    state.shutdown();
                    *control_flow = ControlFlow::Exit;
                }
            }
            _ => {}
        }
    });
}

/// Build the window with the launcher size, title, and icon.
fn build_window(event_loop: &EventLoopWindowTarget<UserEvent>) -> Result<Window, StartupError> {
    WindowBuilder::new()
        .with_title(WINDOW_TITLE)
        .with_inner_size(LogicalSize::new(WINDOW_WIDTH, WINDOW_HEIGHT))
        .with_min_inner_size(LogicalSize::new(MIN_WINDOW_WIDTH, MIN_WINDOW_HEIGHT))
        .with_window_icon(decode_window_icon(FAVICON_ICO))
        .build(event_loop)
        .map_err(|source| StartupError::Window { source })
}

/// Run one page request and send its JSON reply. Returns true to close.
fn handle_ipc(state: &mut LauncherState, webview: &WebView, window: &Window, raw: &str) -> bool {
    match rpc::dispatch(state, raw) {
        RpcAction::Reply { id, payload } => {
            send_reply(webview, id, &payload);
            false
        }
        RpcAction::BrowseFolder {
            id,
            kind,
            start_dir,
        } => {
            // The native folder dialog is modal, so blocking the event loop
            // here until the user answers is intended.
            let picked = rfd::FileDialog::new()
                .set_directory(&start_dir)
                .set_parent(window)
                .pick_folder();
            let payload = state.apply_browsed_folder(kind, picked);
            send_reply(webview, id, &payload);
            false
        }
        RpcAction::Close => true,
    }
}

/// Send one reply to the waiting JavaScript promise.
fn send_reply(webview: &WebView, id: u64, payload: &Value) {
    let json = rpc::escape_js_json(&payload.to_string());
    let script = format!("window.__launcherResolve({id}, {json});");
    // A failed call only means that the page is gone; the reply is then unused.
    let _ = webview.evaluate_script(&script);
}

/// Build the HTTP reply for one asset path.
fn asset_response(path: &str) -> Response<Cow<'static, [u8]>> {
    let Some((bytes, content_type)) = embedded_asset(path) else {
        return not_found_response();
    };
    let mut response = Response::new(Cow::Borrowed(bytes));
    let headers = response.headers_mut();
    headers.insert(CONTENT_TYPE, HeaderValue::from_static(content_type));
    headers.insert(CACHE_CONTROL, HeaderValue::from_static(EMBEDDED_CACHE));
    headers.insert(X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    response
}

/// Reply for an unknown asset path.
fn not_found_response() -> Response<Cow<'static, [u8]>> {
    let mut response = Response::new(Cow::Borrowed(NOT_FOUND_BODY));
    *response.status_mut() = StatusCode::NOT_FOUND;
    let headers = response.headers_mut();
    headers.insert(CONTENT_TYPE, HeaderValue::from_static(TEXT_TYPE));
    headers.insert(X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    response
}

/// Bytes and content type of one embedded asset path.
fn embedded_asset(path: &str) -> Option<(&'static [u8], &'static str)> {
    match path {
        "/" | "/index.html" => Some((INDEX_HTML, HTML_TYPE)),
        "/styles.css" => Some((STYLES_CSS, CSS_TYPE)),
        "/app.js" => Some((APP_JS, JS_TYPE)),
        "/favicon.ico" => Some((FAVICON_ICO, ICON_TYPE)),
        _ => None,
    }
}

/// RGBA pixels of one decoded icon image.
struct RgbaImage {
    /// Pixel bytes in RGBA order.
    rgba: Vec<u8>,
    /// Pixel width.
    width: u32,
    /// Pixel height.
    height: u32,
}

/// Largest icon image that decodes from `.ico` bytes.
fn decode_largest_image(bytes: &[u8]) -> Option<RgbaImage> {
    let directory = ico::IconDir::read(Cursor::new(bytes)).ok()?;
    let mut entries: Vec<&ico::IconDirEntry> = directory.entries().iter().collect();
    entries.sort_by_key(|entry| {
        std::cmp::Reverse(u64::from(entry.width()) * u64::from(entry.height()))
    });
    entries.iter().find_map(|entry| {
        let image = entry.decode().ok()?;
        Some(RgbaImage {
            rgba: image.rgba_data().to_vec(),
            width: image.width(),
            height: image.height(),
        })
    })
}

/// Window icon from `.ico` bytes, or `None` when no entry decodes.
fn decode_window_icon(bytes: &[u8]) -> Option<Icon> {
    let image = decode_largest_image(bytes)?;
    Icon::from_rgba(image.rgba, image.width, image.height).ok()
}

#[cfg(test)]
mod tests {
    use super::{
        EXTERNAL_LINKS, decode_largest_image, embedded_asset, is_app_url, is_external_link,
    };

    #[test]
    fn app_urls_match_case_insensitively() {
        for url in [
            "http://launcher.localhost",
            "http://launcher.localhost/index.html",
            "HTTP://LAUNCHER.LOCALHOST/index.html",
            "http://launcher.localhost?x=1",
            "http://launcher.localhost#view",
        ] {
            assert!(is_app_url(url), "{url}");
        }
        for url in [
            "",
            "https://launcher.localhost/index.html",
            "http://launcher.localhost.evil/index.html",
            "http://launcher.localhostx/",
            "launcher://localhost/index.html",
        ] {
            assert!(!is_app_url(url), "{url}");
        }
    }

    #[test]
    fn only_the_footer_links_are_external() {
        for url in EXTERNAL_LINKS {
            assert!(is_external_link(url), "{url}");
        }
        for url in [
            "",
            "https://github.com/jxtt-dev",
            "https://github.com/jxtt-dev/rust_demo_preview/",
            "http://github.com/jxtt-dev/rust_demo_preview",
            "https://github.com/jxtt-dev/rust_demo_preview/blob/main/README.md",
            "http://launcher.localhost/index.html",
        ] {
            assert!(!is_external_link(url), "{url}");
        }
    }

    #[test]
    fn embedded_assets_cover_only_the_served_paths() {
        for path in ["/", "/index.html", "/styles.css", "/app.js", "/favicon.ico"] {
            assert!(embedded_asset(path).is_some(), "{path}");
        }
        for path in ["", "/../app.js", "/app.js?x=1", "/launcher"] {
            assert!(embedded_asset(path).is_none(), "{path}");
        }
    }

    #[test]
    fn largest_icon_entry_decodes() {
        let mut directory = ico::IconDir::new(ico::ResourceType::Icon);
        for (size, color) in [(1_u32, [255_u8, 0, 0, 255]), (2, [0, 255, 0, 255])] {
            let pixels = color.repeat(usize::try_from(size * size).expect("small square"));
            let image = ico::IconImage::from_rgba_data(size, size, pixels);
            directory.add_entry(ico::IconDirEntry::encode(&image).expect("encode icon"));
        }
        let mut bytes = Vec::new();
        directory.write(&mut bytes).expect("write icon");
        let largest = decode_largest_image(&bytes).expect("decode icon");
        assert_eq!((largest.width, largest.height), (2, 2));
        assert_eq!(largest.rgba.len(), 16);
    }
}
