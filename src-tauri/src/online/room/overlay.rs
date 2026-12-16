//! Full-monitor room overlay (`web/room.html`) with independent, persistent per-player pet positions.

use super::online_enabled;
use super::roster::Member;
use crate::app::{is_app_url, layer_pet, room_page_scripts, setting_bool, settings, window, Shared, PET_LABEL};
#[cfg(target_os = "linux")]
use crate::platform::linux::wayland;
use crate::window::pet;
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use tauri::{AppHandle, Emitter, LogicalPosition, LogicalSize, WebviewUrl, WebviewWindow, WebviewWindowBuilder};

pub(crate) const ROOM_LABEL: &str = "room";
const PET_W: f64 = 200.0;
const PET_H: f64 = 211.0;
const SLOT_STEP: f64 = 212.0;
const MAX_SAVED_POSITIONS: usize = 512;

/// Whether the overlay has someone to show.
static VISIBLE: Mutex<bool> = Mutex::new(false);
/// Active monitor logical bounds `(origin_x, origin_y, width, height)`.
static MONITOR_BOUNDS: Mutex<(f64, f64, f64, f64)> = Mutex::new((0.0, 0.0, 1920.0, 1080.0));
/// Persisted monitor-local `(x, y)` top-left positions keyed by member id (`room-positions.json`).
static SAVED_POSITIONS: Mutex<Option<HashMap<i64, (f64, f64)>>> = Mutex::new(None);
/// Currently displayed remote pet positions (in draw order) for hit-testing and input regions.
static LIVE_PETS: Mutex<Vec<(i64, f64, f64)>> = Mutex::new(Vec::new());
/// Whether the room page currently has a non-null cursor position (so leaving emits `null` once).
static CURSOR_INSIDE: AtomicBool = AtomicBool::new(false);
/// On non-Wayland platforms, tracks whether the room window currently ignores cursor events.
static IGNORING_CURSOR: AtomicBool = AtomicBool::new(true);

pub(crate) fn is_visible() -> bool {
	*VISIBLE.lock().unwrap()
}

fn positions_file(shared: &Shared) -> PathBuf {
	shared.store.directory().join("room-positions.json")
}

fn ensure_loaded(shared: &Shared) {
	let mut guard = SAVED_POSITIONS.lock().unwrap();
	if guard.is_some() {
		return;
	}
	let mut map = HashMap::new();
	if let Ok(text) = std::fs::read_to_string(positions_file(shared)) {
		if let Ok(Value::Object(entries)) = serde_json::from_str::<Value>(&text) {
			for (key, value) in entries.into_iter().take(MAX_SAVED_POSITIONS) {
				let Ok(id) = key.parse::<i64>() else { continue };
				if id <= 0 {
					continue;
				}
				if let (Some(x), Some(y)) = (value["x"].as_f64(), value["y"].as_f64()) {
					if x.is_finite() && y.is_finite() {
						map.insert(id, (x, y));
					}
				}
			}
		}
	}
	*guard = Some(map);
}

pub(crate) fn save_positions(shared: &Shared) {
	ensure_loaded(shared);
	let snapshot = SAVED_POSITIONS.lock().unwrap().clone().unwrap_or_default();
	let mut object = Map::new();
	for (id, (x, y)) in snapshot.into_iter().take(MAX_SAVED_POSITIONS) {
		object.insert(id.to_string(), json!({ "x": x.round(), "y": y.round() }));
	}
	let path = positions_file(shared);
	let tmp = path.with_extension("json.tmp");
	if let Ok(text) = serde_json::to_string(&Value::Object(object)) {
		if std::fs::write(&tmp, text).and_then(|()| std::fs::rename(&tmp, &path)).is_err() {
			eprintln!("room: could not save member positions");
		}
	}
}

fn refresh_monitor_bounds(app: &AppHandle, shared: &Shared) -> (f64, f64, f64, f64) {
	let settings = settings(shared);
	if let Some(monitor) = pet::active_monitor(app, &settings) {
		let scale = monitor.scale_factor();
		let origin = monitor.position().to_logical::<f64>(scale);
		let size = monitor.size().to_logical::<f64>(scale);
		let bounds = (origin.x, origin.y, size.width.max(PET_W), size.height.max(PET_H));
		*MONITOR_BOUNDS.lock().unwrap() = bounds;
		return bounds;
	}
	*MONITOR_BOUNDS.lock().unwrap()
}

fn clamp_pos((x, y): (f64, f64), (_, _, screen_w, screen_h): (f64, f64, f64, f64)) -> (f64, f64) {
	(x.clamp(0.0, (screen_w - PET_W).max(0.0)), y.clamp(0.0, (screen_h - PET_H).max(0.0)))
}

fn pet_local_rect(shared: &Shared, (mon_x, mon_y, screen_w, screen_h): (f64, f64, f64, f64)) -> (f64, f64, f64, f64) {
	let settings = settings(shared);
	let (pet_w, pet_h) = pet::size(&settings);
	#[cfg(target_os = "linux")]
	if let Some((ox, oy)) = wayland::origin() {
		return (ox - mon_x, oy - mon_y, pet_w, pet_h);
	}
	let saved = &settings["petPosition"];
	match (saved["x"].as_f64(), saved["y"].as_f64()) {
		(Some(x), Some(y)) => (x - mon_x, y - mon_y, pet_w, pet_h),
		_ => ((screen_w - pet_w - 24.0).max(0.0), (screen_h - pet_h - 12.0).max(0.0), pet_w, pet_h),
	}
}

/// Computes and caches each visible remote member's monitor-local `(x, y)` position.
pub(super) fn resolve_positions(app: &AppHandle, shared: &Shared, members: &[Member], self_id: i64) -> Value {
	ensure_loaded(shared);
	let bounds = refresh_monitor_bounds(app, shared);
	let (pet_x, pet_y, _, pet_h) = pet_local_rect(shared, bounds);
	let saved = SAVED_POSITIONS.lock().unwrap().clone().unwrap_or_default();

	let mut live = Vec::new();
	let mut json_map = Map::new();
	let mut default_slot = 0usize;
	for member in members {
		if member.id == self_id || !member.online || member.hidden {
			continue;
		}
		let pos = match saved.get(&member.id).copied() {
			Some(pos) => clamp_pos(pos, bounds),
			None => {
				default_slot += 1;
				let raw = (pet_x - (default_slot as f64) * SLOT_STEP, pet_y + pet_h - PET_H);
				clamp_pos(raw, bounds)
			}
		};
		live.push((member.id, pos.0, pos.1));
		json_map.insert(member.id.to_string(), json!({ "x": pos.0.round(), "y": pos.1.round() }));
	}
	*LIVE_PETS.lock().unwrap() = live;
	Value::Object(json_map)
}

pub(super) fn positions_json() -> Value {
	let live = LIVE_PETS.lock().unwrap();
	let mut map = Map::new();
	for &(id, x, y) in live.iter() {
		map.insert(id.to_string(), json!({ "x": x.round(), "y": y.round() }));
	}
	Value::Object(map)
}

fn live_rects() -> Vec<(i32, i32, i32, i32)> {
	LIVE_PETS
		.lock()
		.unwrap()
		.iter()
		.map(|&(_, x, y)| (x.round() as i32, y.round() as i32, PET_W as i32, PET_H as i32))
		.collect()
}

/// Returns the remote member id and its monitor-local top-left if global cursor `(cx, cy)` is over it.
pub(crate) fn hit_test(cx: f64, cy: f64) -> Option<(i64, (f64, f64))> {
	if !is_visible() {
		return None;
	}
	let (mon_x, mon_y, _, _) = *MONITOR_BOUNDS.lock().unwrap();
	let (lx, ly) = (cx - mon_x, cy - mon_y);
	let live = LIVE_PETS.lock().unwrap();
	// Reverse order so the front-most pet wins when pets overlap.
	for &(id, x, y) in live.iter().rev() {
		if lx >= x && lx < x + PET_W && ly >= y && ly < y + PET_H {
			return Some((id, (x, y)));
		}
	}
	None
}

/// Updates one remote member's position; `commit` updates OS input regions and saves `room-positions.json`.
pub(crate) fn move_member(app: &AppHandle, shared: &Shared, member_id: i64, x: f64, y: f64, commit: bool) {
	if member_id <= 0 || !x.is_finite() || !y.is_finite() {
		return;
	}
	ensure_loaded(shared);
	let bounds = *MONITOR_BOUNDS.lock().unwrap();
	let (cx, cy) = clamp_pos((x, y), bounds);
	{
		let mut saved = SAVED_POSITIONS.lock().unwrap();
		if let Some(map) = saved.as_mut() {
			if map.len() < MAX_SAVED_POSITIONS || map.contains_key(&member_id) {
				map.insert(member_id, (cx, cy));
			}
		}
	}
	{
		let mut live = LIVE_PETS.lock().unwrap();
		if let Some(entry) = live.iter_mut().find(|(id, _, _)| *id == member_id) {
			entry.1 = cx;
			entry.2 = cy;
		}
	}
	let _ = app.emit_to(ROOM_LABEL, "room-position", json!({ "memberId": member_id, "x": cx.round(), "y": cy.round() }));
	if commit {
		#[cfg(target_os = "linux")]
		if layer_pet() {
			wayland::update_room_rects(app, live_rects());
		}
		save_positions(shared);
	}
}

/// Feeds cursor coordinates (relative to the pet window's top-left in logical pixels) into the
/// room overlay for per-pet hover-fade (and non-Wayland per-pet click-through gating).
pub(crate) fn feed_cursor(app: &AppHandle, shared: &Shared, pet_x: f64, pet_y: f64, _pet_size: (f64, f64)) {
	if !is_visible() {
		stop_cursor_feed(app);
		return;
	}
	let current = settings(shared);
	let hover_fade = setting_bool(&current, "hoverFade", true);
	let passthrough = setting_bool(&current, "passthrough", false);

	let (lx, ly) = if layer_pet() {
		#[cfg(target_os = "linux")]
		let Some((ox, oy)) = wayland::origin() else { return };
		#[cfg(not(target_os = "linux"))]
		let (ox, oy) = (0.0, 0.0);
		let (mon_x, mon_y, _, _) = *MONITOR_BOUNDS.lock().unwrap();
		(ox + pet_x - mon_x, oy + pet_y - mon_y)
	} else if let Some(room) = window(app, ROOM_LABEL) {
		let (Ok(cursor), Ok(origin), Ok(scale)) = (room.cursor_position(), room.inner_position(), room.scale_factor())
		else {
			return;
		};
		((cursor.x - origin.x as f64) / scale, (cursor.y - origin.y as f64) / scale)
	} else {
		return;
	};

	let over_pet = LIVE_PETS
		.lock()
		.unwrap()
		.iter()
		.any(|&(_, x, y)| lx >= x && lx < x + PET_W && ly >= y && ly < y + PET_H);

	// On X11/Windows/macOS, only accept mouse input while the cursor is over a remote pet and
	// passthrough is off, keeping the rest of the full-monitor overlay click-through.
	if !layer_pet() {
		let want_ignore = passthrough || !over_pet;
		if IGNORING_CURSOR.swap(want_ignore, Ordering::Relaxed) != want_ignore {
			if let Some(room) = window(app, ROOM_LABEL) {
				let _ = room.set_ignore_cursor_events(want_ignore);
			}
		}
	}

	if !hover_fade {
		stop_cursor_feed(app);
		return;
	}
	if over_pet {
		CURSOR_INSIDE.store(true, Ordering::Relaxed);
		let _ = app.emit_to(ROOM_LABEL, "room-cursor", json!({ "x": lx, "y": ly }));
	} else if CURSOR_INSIDE.swap(false, Ordering::Relaxed) {
		let _ = app.emit_to(ROOM_LABEL, "room-cursor", Value::Null);
	}
}

pub(crate) fn stop_cursor_feed(app: &AppHandle) {
	if CURSOR_INSIDE.swap(false, Ordering::Relaxed) {
		let _ = app.emit_to(ROOM_LABEL, "room-cursor", Value::Null);
	}
}

fn build_window(app: &AppHandle, (mon_x, mon_y, screen_w, screen_h): (f64, f64, f64, f64)) -> tauri::Result<WebviewWindow> {
	let window = WebviewWindowBuilder::new(app, ROOM_LABEL, WebviewUrl::App("web/room.html".into()))
		.title("Wuwa Tappo Room")
		.inner_size(screen_w, screen_h)
		.position(mon_x, mon_y)
		.transparent(true)
		.decorations(false)
		.shadow(false)
		.resizable(false)
		.skip_taskbar(true)
		.always_on_top(true)
		.visible_on_all_workspaces(true)
		.focused(false)
		.visible(false)
		.initialization_script(room_page_scripts())
		.on_navigation(|url| is_app_url(url))
		.on_new_window(|_, _| tauri::webview::NewWindowResponse::Deny)
		.build()?;
	#[cfg(target_os = "linux")]
	if layer_pet() {
		if wayland::init_room(&window, (screen_w, screen_h)) {
			return Ok(window);
		}
	} else if let Ok(gtk_window) = window.gtk_window() {
		gtk::prelude::WidgetExt::realize(&gtk_window);
	}
	IGNORING_CURSOR.store(true, Ordering::Relaxed);
	window.set_ignore_cursor_events(true)?;
	Ok(window)
}

/// Shows or hides the full-monitor room overlay and syncs its clickable pet rectangles.
pub(super) fn sync_window(app: &AppHandle, shared: &Shared, members: &[Member], self_id: i64) {
	let current = settings(shared);
	let show = online_enabled(shared)
		&& !setting_bool(&current, "onlyShowMyPet", false)
		&& members.iter().any(|member| member.id != self_id && member.online && !member.hidden);
	let bounds = refresh_monitor_bounds(app, shared);
	let rects = if show { live_rects() } else { Vec::new() };
	*VISIBLE.lock().unwrap() = show;
	let handle = app.clone();
	let _ = app.run_on_main_thread(move || {
		let existing = window(&handle, ROOM_LABEL);
		if !show {
			#[cfg(target_os = "linux")]
			if layer_pet() {
				wayland::set_room_visible(false, (bounds.2, bounds.3), Vec::new());
				return;
			}
			if let Some(window) = existing {
				let _ = window.hide();
			}
			return;
		}
		let Some(window) = existing.or_else(|| {
			build_window(&handle, bounds)
				.map_err(|error| eprintln!("room: could not create the overlay: {error}"))
				.ok()
		}) else {
			return;
		};
		#[cfg(target_os = "linux")]
		if layer_pet() {
			wayland::set_room_visible(true, (bounds.2, bounds.3), rects);
			return;
		}
		let _ = window.set_size(LogicalSize::new(bounds.2, bounds.3));
		let _ = window.set_position(LogicalPosition::new(bounds.0, bounds.1));
		let _ = window.show();
	});
}

/// Keeps the full-monitor room overlay aligned with the active monitor when the pet moves or changes screen.
pub(crate) fn follow_pet(app: &AppHandle) {
	if !*VISIBLE.lock().unwrap() || layer_pet() {
		return;
	}
	let (Some(pet), Some(room)) = (window(app, PET_LABEL), window(app, ROOM_LABEL)) else { return };
	let Ok(Some(monitor)) = pet.current_monitor() else { return };
	let scale = monitor.scale_factor();
	let origin = monitor.position().to_logical::<f64>(scale);
	let size = monitor.size().to_logical::<f64>(scale);
	*MONITOR_BOUNDS.lock().unwrap() = (origin.x, origin.y, size.width.max(PET_W), size.height.max(PET_H));
	let _ = room.set_size(LogicalSize::new(size.width, size.height));
	let _ = room.set_position(LogicalPosition::new(origin.x, origin.y));
}
