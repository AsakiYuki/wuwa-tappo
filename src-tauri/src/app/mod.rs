//! Core application state, QuickJS backend bridge, IPC commands, and save persistence.

pub(crate) mod assets;
pub(crate) mod backend;
pub(crate) mod commands;
pub(crate) mod storage;

use crate::input;
use crate::online;
#[cfg(target_os = "linux")]
use crate::platform::linux::wayland;
use crate::window::{pet, studio};
use backend::Backend;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use storage::Store;
use tauri::{AppHandle, Emitter, Manager, WebviewWindow};

pub(crate) const PET_LABEL: &str = "pet";
pub(crate) const STUDIO_LABEL: &str = "studio";
const BRIDGE_JS: &str = include_str!("../../bridge.js");
pub(crate) const CATALOG_JSON: &str = include_str!("../../../assets/catalog.json");
/// Frequent changes (taps, dragging) are coalesced into one save this much later.
const DEFERRED_SAVE: Duration = Duration::from_secs(3);
pub(crate) const SAVE_FAILED: &str = "Failed to save collection, please check folder permissions";

/// Which raw input devices evdev has open (Linux). While one is, the rdev hook's events of the same
/// kind are ignored, since evdev already reports them.
#[derive(Default)]
pub(crate) struct InputDevices {
	pub keyboard: AtomicBool,
	pub mouse: AtomicBool,
}

/// Everything the app tracks besides the collection itself, which lives in the backend.
pub(crate) struct AppState {
	/// Copy of the backend's settings, read on every input event and cursor poll.
	pub settings: Value,
	/// Equipped emotes, for the Ctrl/Meta+Alt+1…5 shortcuts.
	pub emotes: Vec<String>,
	pub counts: (Value, Value, Value),
	pub pressed: HashSet<String>,
	pub serial: u64,
	/// The pet's visible content, as reported by its page; hover-fade hit-tests the cursor against it.
	pub hover_area: Option<pet::HoverArea>,
	/// Hover-fade's cursor feed to the pet page (`pet::feed_cursor`).
	pub cursor: pet::CursorFeed,
	/// Set when the global input hook stopped with an error.
	pub hook_error: Option<String>,
	pub save_warning: String,
	pub studio: studio::StudioState,
}

pub(crate) struct Core {
	pub(crate) state: Mutex<AppState>,
	pub(crate) backend: Mutex<Backend>,
	pub(crate) store: Store,
	pub(crate) online: online::Online,
	save_scheduled: AtomicBool,
	pub(crate) devices: Arc<InputDevices>,
}

pub(crate) type Shared = Arc<Core>;

impl Core {
	pub(crate) fn init() -> Result<Shared, String> {
		let backend = Backend::new(CATALOG_JSON)?;
		let store = Store::new().ok_or_else(|| "no config directory".to_string())?;
		let warning = store.load(&backend);
		let shared: Shared = Arc::new(Core {
			state: Mutex::new(AppState {
				settings: Value::Null,
				emotes: Vec::new(),
				counts: (Value::Null, Value::Null, Value::Null),
				pressed: HashSet::new(),
				serial: 0,
				hover_area: None,
				cursor: pet::CursorFeed::default(),
				hook_error: None,
				save_warning: warning,
				studio: studio::StudioState::default(),
			}),
			backend: Mutex::new(backend),
			online: online::Online::new(store.directory()),
			store,
			save_scheduled: AtomicBool::new(false),
			devices: Arc::new(InputDevices::default()),
		});
		refresh_cache(&shared);
		Ok(shared)
	}
}

pub(crate) fn setting_bool(settings: &Value, key: &str, default: bool) -> bool {
	settings[key].as_bool().unwrap_or(default)
}

pub(crate) fn setting_f64(settings: &Value, key: &str, default: f64) -> f64 {
	settings[key].as_f64().unwrap_or(default)
}

pub(crate) fn settings(shared: &Shared) -> Value {
	shared.state.lock().unwrap().settings.clone()
}

pub(crate) fn window(app: &AppHandle, label: &str) -> Option<WebviewWindow> {
	app.get_webview_window(label)
}

/// A pointer delta from a page (CSS pixels) in physical pixels. Deltas beyond any screen are
/// clamped, so window arithmetic on them cannot overflow `i32`.
pub(crate) fn pointer_delta(css_pixels: f64, scale: f64) -> i32 {
	const MAX_CSS_PIXELS: f64 = 100_000.0;
	(css_pixels.clamp(-MAX_CSS_PIXELS, MAX_CSS_PIXELS) * scale).round() as i32
}

/// A native Wayland session (not XWayland).
pub(crate) fn wayland_session() -> bool {
	#[cfg(target_os = "linux")]
	return wayland::session();
	#[cfg(not(target_os = "linux"))]
	false
}

/// The pet is a Wayland layer surface: placed by margins, not window positions.
pub(crate) fn layer_pet() -> bool {
	#[cfg(target_os = "linux")]
	return wayland::layer_shell();
	#[cfg(not(target_os = "linux"))]
	false
}

/// Scripts injected into the pet and studio pages: whether native Wayland behaviour applies, then the bridge.
pub(crate) fn page_scripts() -> String {
	format!("window.__WUWA_WAYLAND__ = {};\n{BRIDGE_JS}", wayland_session())
}

/// Minimal bridge injected into the room overlay window (untrusted remote data):
/// only exposes catalog init, room snapshot, pet position updates, and remote pet/emote listeners.
pub(crate) fn room_page_scripts() -> String {
	format!(
		r#"window.__WUWA_WAYLAND__ = {};
;(() => {{
	const tauri = () => window.__TAURI__
	const invoke = (cmd, args) => tauri().core.invoke(cmd, args)
	const listen = channel => callback => {{
		tauri().event.listen(channel, event => callback(event.payload))
	}}
	window.petAPI = {{
		init: () => invoke("init"),
		online: {{
			roomSnapshot: () => invoke("online_room_snapshot"),
			roomMoveMember: (memberId, x, y, commit) =>
				void invoke("online_room_move_member", {{ memberId, x, y, commit }}),
			onRoomMembers: listen("room-members"),
			onRoomEmote: listen("room-emote"),
			onRoomCursor: listen("room-cursor"),
			onRoomPosition: listen("room-position"),
		}},
	}}
}})()"#,
		wayland_session()
	)
}

/// Allows WebView navigation only within Tauri's local app origins (blocks external URLs and file:// drops).
pub(crate) fn is_app_url(url: &tauri::Url) -> bool {
	let host = url.host_str();
	match url.scheme() {
		"tauri" => host == Some("localhost"),
		"http" | "https" => host == Some("tauri.localhost"),
		_ => false,
	}
}

/* ------------------------------ state & saving ------------------------------ */

/// Re-reads what Rust caches from the backend after the state changed.
pub(crate) fn refresh_cache(shared: &Shared) -> Value {
	let state = shared.backend.lock().unwrap().state();
	let mut app_state = shared.state.lock().unwrap();
	app_state.settings = state["settings"].clone();
	app_state.emotes = state["emotes"]
		.as_array()
		.map(|ids| ids.iter().filter_map(|id| id.as_str().map(String::from)).collect())
		.unwrap_or_default();
	app_state.counts = (state["count"].clone(), state["totalCount"].clone(), state["dailyCount"].clone());
	state
}

pub(crate) fn broadcast_state(app: &AppHandle, state: &Value) {
	let _ = app.emit("state", state);
}

pub(crate) fn status(shared: &Shared) -> Value {
	let warning = shared.state.lock().unwrap().save_warning.clone();
	json!({ "hook": input::hook_status(shared), "warning": warning })
}

pub(crate) fn broadcast_status(app: &AppHandle, shared: &Shared) {
	let _ = app.emit("status", status(shared));
}

pub(crate) fn save_now(app: &AppHandle, shared: &Shared) -> bool {
	let content = shared.backend.lock().unwrap().save_json();
	match shared.store.save(&content) {
		Ok(()) => true,
		Err(error) => {
			eprintln!("save: {error}");
			shared.state.lock().unwrap().save_warning = SAVE_FAILED.into();
			broadcast_status(app, shared);
			false
		}
	}
}

/// Coalesces frequent changes (taps, dragging) into one save a few seconds later.
pub(crate) fn save_later(app: &AppHandle, shared: &Shared) {
	if shared.save_scheduled.swap(true, Ordering::SeqCst) {
		return;
	}
	let (app, shared) = (app.clone(), shared.clone());
	std::thread::spawn(move || {
		std::thread::sleep(DEFERRED_SAVE);
		shared.save_scheduled.store(false, Ordering::SeqCst);
		save_now(&app, &shared);
	});
}

#[cfg(test)]
mod tests {
	use super::{is_app_url, pointer_delta};

	#[test]
	fn pointer_deltas_are_clamped_so_window_arithmetic_cannot_overflow() {
		assert_eq!(pointer_delta(3.4, 2.0), 7);
		assert_eq!(pointer_delta(1e300, 2.0), 200_000);
		assert_eq!(pointer_delta(-f64::MAX, 4.0), -400_000);
		// The studio's edge resize adds and subtracts these from i32 coordinates.
		assert!(i32::MAX.checked_sub(pointer_delta(-1e300, 4.0)).is_none());
		assert_eq!(i32::MAX.saturating_sub(pointer_delta(-1e300, 4.0)), i32::MAX);
	}

	#[test]
	fn only_tauri_local_origins_may_navigate() {
		assert!(is_app_url(&tauri::Url::parse("tauri://localhost/web/studio.html").unwrap()));
		assert!(is_app_url(&tauri::Url::parse("http://tauri.localhost/web/pet.html").unwrap()));
		assert!(is_app_url(&tauri::Url::parse("https://tauri.localhost/web/room.html").unwrap()));
		assert!(!is_app_url(&tauri::Url::parse("https://example.com/").unwrap()));
		assert!(!is_app_url(&tauri::Url::parse("file:///etc/passwd").unwrap()));
		assert!(!is_app_url(&tauri::Url::parse("javascript:alert(1)").unwrap()));
	}
}
