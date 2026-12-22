//! The pet window: creation, placement, dragging, and the cursor feed behind hover-fade.

use super::{overlay, tray};
use crate::app::{
	broadcast_state, is_app_url, layer_pet, page_scripts, pointer_delta, refresh_cache, save_later, save_now, setting_bool,
	setting_f64, settings, wayland_session, window, Shared, PET_LABEL,
};
#[cfg(target_os = "linux")]
use crate::platform::linux::{kwin_cursor, wayland};
use serde::Deserialize;
use serde_json::{json, Value};
use std::time::Duration;
use tauri::{
	AppHandle, Emitter, LogicalPosition, LogicalSize, PhysicalPosition, WebviewUrl, Window, WebviewWindow, WebviewWindowBuilder,
};

/// Window sizes in logical pixels, with and without the keyboard.
const SIZE_KEYBOARD: (f64, f64) = (320.0, 350.0);
const SIZE_COMPACT: (f64, f64) = (225.0, 215.0);
const CORNER_MARGIN: (f64, f64) = (24.0, 12.0);
const CURSOR_POLL: Duration = Duration::from_millis(80);

/// The pet's visible content box, as fractions (0–1) of the pet window's size.
#[derive(Clone, Copy, Deserialize)]
pub(crate) struct HoverArea {
	left: f64,
	top: f64,
	right: f64,
	bottom: f64,
}

impl HoverArea {
	/// Same test as the page's own (PetApp.vue `handleCursor`), for a point relative to the window.
	fn contains(&self, (x, y): (f64, f64), (width, height): (f64, f64)) -> bool {
		x >= self.left * width && x < self.right * width && y >= self.top * height && y < self.bottom * height
	}
}

/// Whether the pet page is being fed the cursor for hover-fade (a click-through pet gets no pointer
/// events). Only changes of the hover state are sent: the cursor moves up to 60 times a second
/// anywhere on screen, and the page only cares whether it is over the pet.
#[derive(Clone, Copy, Default, PartialEq)]
pub(crate) enum CursorFeed {
	#[default]
	Off,
	/// The last hover state sent; `None` while the page has not reported its hover area yet, so
	/// every position is passed on for the page to hit-test.
	On(Option<bool>),
}

/// Pet window size in logical pixels for the current settings.
pub(crate) fn size(settings: &Value) -> (f64, f64) {
	let scale = setting_f64(settings, "scale", 1.0);
	let (width, height) = if setting_bool(settings, "showKeyboard", true) { SIZE_KEYBOARD } else { SIZE_COMPACT };
	((width * scale).round(), (height * scale).round())
}

/// The screen chosen in settings (F8 / "Cycle Screen"), else the primary one.
pub(crate) fn active_monitor(app: &AppHandle, settings: &Value) -> Option<tauri::Monitor> {
	let index = settings["monitor"].as_u64().unwrap_or(0) as usize;
	let monitors = app.available_monitors().unwrap_or_default();
	monitors.into_iter().nth(index).or_else(|| app.primary_monitor().ok().flatten())
}

/// Bottom-right corner of the active screen's work area.
fn corner_position(app: &AppHandle, settings: &Value, (width, height): (f64, f64)) -> LogicalPosition<f64> {
	let Some(monitor) = active_monitor(app, settings) else { return LogicalPosition::new(0.0, 0.0) };
	let area = monitor.work_area().size.to_logical::<f64>(monitor.scale_factor());
	let origin = monitor.work_area().position.to_logical::<f64>(monitor.scale_factor());
	LogicalPosition::new(origin.x + area.width - width - CORNER_MARGIN.0, origin.y + area.height - height - CORNER_MARGIN.1)
}

/// Where the pet goes: its saved spot, or the corner (always, when `reset`).
fn position(app: &AppHandle, settings: &Value, size: (f64, f64), reset: bool) -> LogicalPosition<f64> {
	let saved = &settings["petPosition"];
	match (saved["x"].as_f64(), saved["y"].as_f64()) {
		(Some(x), Some(y)) if !reset => LogicalPosition::new(x, y),
		_ => corner_position(app, settings, size),
	}
}

pub(crate) fn create(app: &AppHandle, shared: &Shared) -> tauri::Result<WebviewWindow> {
	let settings = settings(shared);
	let (width, height) = size(&settings);
	let position = position(app, &settings, (width, height), false);
	let always_on_top = setting_bool(&settings, "alwaysOnTop", true);
	let window = WebviewWindowBuilder::new(app, PET_LABEL, WebviewUrl::App("web/pet.html".into()))
		.title("Wuwa Tappo")
		.inner_size(width, height)
		.position(position.x, position.y)
		.transparent(true)
		.decorations(false)
		.shadow(false)
		.resizable(false)
		.skip_taskbar(true)
		.always_on_top(always_on_top)
		.visible_on_all_workspaces(true)
		.focused(false)
		// macOS: the first click on the (never focused) pet reaches the page instead of only
		// activating the window, so it can be dragged and tapped right away.
		.accept_first_mouse(true)
		// On Wayland it must stay unmapped until it has become a layer surface, and on X11 until it is
		// override-redirect (`overlay.rs`), if it is to be on top.
		.visible(!(wayland_session() || cfg!(target_os = "linux") && always_on_top))
		.initialization_script(page_scripts())
		.on_navigation(|url| is_app_url(url))
		.on_new_window(|_, _| tauri::webview::NewWindowResponse::Deny)
		.build()?;
	#[cfg(target_os = "linux")]
	report_pointer_left(app, &window);
	#[cfg(target_os = "linux")]
	if wayland_session() {
		if wayland::init_pet(&window, (width, height)) {
			place(app, shared, false);
			wayland::set_passthrough(app, setting_bool(&settings, "passthrough", false));
			wayland::show(app);
			return Ok(window);
		}
		window.show()?;
	} else if let Ok(gtk_window) = window.gtk_window() {
		// Tauri panics when asked for click-through on a window that has no native one yet.
		gtk::prelude::WidgetExt::realize(&gtk_window);
	}
	let _ = window.set_size(LogicalSize::new(width, height));
	window.set_ignore_cursor_events(setting_bool(&settings, "passthrough", false))?;
	Ok(window)
}

/// Tells the page when the pointer leaves the window. A Wayland leave event repeats the last position, which
/// is often still over the pet, so WebKitGTK keeps the page hovered and fires no `pointerleave`.
#[cfg(target_os = "linux")]
fn report_pointer_left(app: &AppHandle, pet: &WebviewWindow) {
	use gtk::prelude::WidgetExt;
	let app = app.clone();
	let _ = pet.with_webview(move |webview| {
		webview.inner().connect_leave_notify_event(move |_, event| {
			// Grabs (pressing a button) also send leave events, with the pointer still inside.
			if event.mode() == gtk::gdk::CrossingMode::Normal {
				let _ = app.emit_to(PET_LABEL, "pointer-left", ());
			}
			gtk::glib::Propagation::Proceed
		});
	});
}

/// Sizes the pet for the current settings and moves it to its saved spot or the corner.
pub(crate) fn place(app: &AppHandle, shared: &Shared, reset: bool) {
	let Some(window) = window(app, PET_LABEL) else { return };
	let settings = settings(shared);
	let size = size(&settings);
	#[cfg(target_os = "linux")]
	if layer_pet() {
		let Some(monitor) = active_monitor(app, &settings) else { return };
		let saved = &settings["petPosition"];
		let saved = saved["x"].as_f64().zip(saved["y"].as_f64()).filter(|_| !reset);
		let index = settings["monitor"].as_u64().unwrap_or(0) as usize;
		let margins = wayland::margins_for(saved, &monitor, size);
		wayland::place(app, index, setting_bool(&settings, "alwaysOnTop", true), size, margins);
		let (x, y) = wayland::saved_position(&monitor, size);
		shared.backend.lock().unwrap().set_pet_position(x, y);
		refresh_cache(shared);
		return;
	}
	let _ = window.set_size(LogicalSize::new(size.0, size.1));
	let position = position(app, &settings, size, reset);
	let _ = window.set_position(position);
	crate::online::follow_room_pet(app);
	shared.backend.lock().unwrap().set_pet_position(position.x, position.y);
	refresh_cache(shared);
}

/// Applies window-level settings to the pet; `previous` tells what changed.
pub(crate) fn apply_settings(app: &AppHandle, shared: &Shared, previous: Option<&Value>) {
	let settings = settings(shared);
	if let Some(window) = window(app, PET_LABEL) {
		if layer_pet() {
			#[cfg(target_os = "linux")]
			{
				kwin_cursor::end_drag();
				wayland::set_passthrough(app, setting_bool(&settings, "passthrough", false));
			}
		} else {
			let always_on_top = setting_bool(&settings, "alwaysOnTop", true);
			let _ = window.set_always_on_top(always_on_top);
			overlay::apply(app, always_on_top);
			let _ = window.set_ignore_cursor_events(setting_bool(&settings, "passthrough", false));
		}
		let changed = |key: &str| previous.is_some_and(|previous| previous[key] != settings[key]);
		// The keyboard is laid out at load, so toggling it reloads the page.
		if changed("showKeyboard") {
			let _ = window.reload();
		}
		// A layer surface's layer (overlay or below windows) follows "always on top".
		if changed("showKeyboard") || changed("scale") || changed("monitor") || layer_pet() {
			place(app, shared, changed("monitor"));
		}
	}
	shared.state.lock().unwrap().pressed.clear();
	crate::online::apply_room_settings(app, shared);
	tray::refresh(app, shared);
}

/// Shows the pet (on Wayland it may live in a layer-surface window that Tauri does not know).
pub(crate) fn show(app: &AppHandle) {
	#[cfg(target_os = "linux")]
	if layer_pet() {
		return wayland::show(app);
	}
	if let Some(window) = window(app, PET_LABEL) {
		let _ = window.show();
	}
}

/// Shows the pet again and moves it back to the screen corner (it may have been dragged off-screen).
pub(crate) fn reset(app: &AppHandle, shared: &Shared) {
	show(app);
	place(app, shared, true);
	save_now(app, shared);
	broadcast_state(app, &refresh_cache(shared));
}

/* ------------------------------ cursor feed ------------------------------ */

/// Passes the cursor, relative to the pet window in logical pixels, to the page's hover-fade, when
/// it changes whether the cursor is over the pet.
pub(crate) fn feed_cursor(app: &AppHandle, shared: &Shared, x: f64, y: f64) {
	let (pet_size, hovered) = {
		let mut state = shared.state.lock().unwrap();
		let pet_size = size(&state.settings);
		let hovered = state.hover_area.map(|area| area.contains((x, y), pet_size));
		if hovered.is_some() && state.cursor == CursorFeed::On(hovered) {
			drop(state);
			crate::online::room_feed_cursor(app, shared, x, y, pet_size);
			return;
		}
		state.cursor = CursorFeed::On(hovered);
		(pet_size, hovered)
	};
	let _ = app.emit_to(PET_LABEL, "cursor", json!({ "x": x, "y": y, "hovered": hovered }));
	crate::online::room_feed_cursor(app, shared, x, y, pet_size);
}

/// Stops the cursor feed; the page goes back to its own hover events.
fn stop_cursor_feed(app: &AppHandle, shared: &Shared) {
	if std::mem::take(&mut shared.state.lock().unwrap().cursor) != CursorFeed::Off {
		let _ = app.emit_to(PET_LABEL, "cursor", Value::Null);
	}
	crate::online::room_stop_cursor_feed(app);
}

/// Starts what feeds hover-fade the cursor: KWin on KDE Wayland, else a poll of the window system.
pub(crate) fn start_cursor_feed(app: &AppHandle, shared: &Shared) {
	#[cfg(target_os = "linux")]
	if wayland_session() {
		kwin_cursor::start(app, shared);
	}
	let (app, shared) = (app.clone(), shared.clone());
	std::thread::spawn(move || poll_cursor(app, shared));
}

/// Click-through windows get no hover events, so hover-fade is fed the cursor position instead.
fn poll_cursor(app: AppHandle, shared: Shared) {
	loop {
		std::thread::sleep(CURSOR_POLL);
		let Some(window) = window(&app, PET_LABEL) else { continue };
		// No lock is held while asking the window: on Linux that waits for the main thread, which may
		// itself be waiting for the lock.
		let settings = settings(&shared);
		let hover_fade = setting_bool(&settings, "hoverFade", true);
		// Wayland gives apps no global cursor position: on KDE, KWin sends it (kwin_cursor), for the
		// layer-surface pet, whose position the app knows. It is used even without passthrough, since
		// WebKitGTK sometimes misses the pointer leaving a layer surface and `:hover` sticks.
		#[cfg(target_os = "linux")]
		if wayland_session() {
			let passthrough = setting_bool(&settings, "passthrough", false);
			let lock_drag = setting_bool(&settings, "lockDrag", false);
			let drag_ready = layer_pet() && !passthrough && !lock_drag;
			let wanted_hover = hover_fade && layer_pet();
			kwin_cursor::set_active(wanted_hover || drag_ready || kwin_cursor::dragging());
			if !wanted_hover {
				stop_cursor_feed(&app, &shared);
			}
			continue;
		}
		let passthrough = setting_bool(&settings, "passthrough", false);
		let room_needs_cursor = hover_fade && crate::online::room_visible();
		if !(passthrough && hover_fade) {
			if std::mem::take(&mut shared.state.lock().unwrap().cursor) != CursorFeed::Off {
				let _ = app.emit_to(PET_LABEL, "cursor", Value::Null);
			}
			if !room_needs_cursor {
				crate::online::room_stop_cursor_feed(&app);
				continue;
			}
			crate::online::room_feed_cursor(&app, &shared, 0.0, 0.0, size(&settings));
			continue;
		}
		let (Ok(cursor), Ok(origin), Ok(scale)) = (window.cursor_position(), window.inner_position(), window.scale_factor())
		else {
			continue;
		};
		feed_cursor(&app, &shared, (cursor.x - origin.x as f64) / scale, (cursor.y - origin.y as f64) / scale);
	}
}

/* -------------------------------- commands -------------------------------- */

/// Starts a Wayland KWin drag directly from global `MouseLeft` press when the cursor is over
/// the pet's character body (`#stage`) on an Overlay layer surface, so dragging still works even
/// if WebKitGTK fails to deliver mouse events to an unfocused layer surface.
pub(crate) fn maybe_begin_wayland_drag(app: &AppHandle, shared: &Shared) {
	#[cfg(target_os = "linux")]
	{
		if !layer_pet() {
			return;
		}
		let settings = settings(shared);
		if !setting_bool(&settings, "alwaysOnTop", true)
			|| setting_bool(&settings, "passthrough", false)
			|| setting_bool(&settings, "lockDrag", false)
		{
			return;
		}
		let Some((cx, cy)) = kwin_cursor::last_pos() else {
			return;
		};
		if let Some((ox, oy)) = wayland::origin() {
			let scale = setting_f64(&settings, "scale", 1.0);
			let show_keyboard = setting_bool(&settings, "showKeyboard", true);
			let (rx, ry) = ((cx - ox) / scale, (cy - oy) / scale);
			// `#stage` bounds in unscaled CSS pixels (above `.desk`), matching `src/styles/pet.scss`.
			let in_stage = if show_keyboard {
				(70.0..=270.0).contains(&rx) && (100.0..=278.0).contains(&ry)
			} else {
				(20.0..=220.0).contains(&rx) && (0.0..=178.0).contains(&ry)
			};
			if in_stage {
				if let Some(monitor) = active_monitor(app, &settings) {
					kwin_cursor::drag(monitor, size(&settings));
				}
				return;
			}
		}
		if let Some((member_id, pos)) = crate::online::room_hit_test(cx, cy) {
			kwin_cursor::drag_remote(member_id, pos);
		}
	}
	let _ = (app, shared);
}

/// Starts a cursor-driven drag on Wayland right on mouse-down so dragging does not depend on
/// WebKitGTK continuing to deliver `mousemove` events to an unfocused layer surface.
#[tauri::command]
pub(crate) fn begin_pet_drag(app: AppHandle, sender: Window, shared: tauri::State<Shared>) {
	if sender.label() != PET_LABEL {
		return;
	}
	let settings = settings(&shared);
	if setting_bool(&settings, "passthrough", false) || setting_bool(&settings, "lockDrag", false) {
		return;
	}
	#[cfg(target_os = "linux")]
	if layer_pet() {
		if let Some(monitor) = active_monitor(&app, &settings) {
			kwin_cursor::drag(monitor, size(&settings));
		}
	}
	let _ = &app;
}

/// Ends any active Wayland cursor-driven drag and persists the pet's (or remote member's) new position.
pub(crate) fn finish_wayland_drag(app: &AppHandle, shared: &Shared) {
	#[cfg(target_os = "linux")]
	if let Some((target, last_pos)) = kwin_cursor::end_drag() {
		match target {
			kwin_cursor::DragTarget::Pet => {
				if let Some((x, y)) = wayland::origin() {
					shared.backend.lock().unwrap().set_pet_position(x, y);
					save_later(app, shared);
				}
			}
			kwin_cursor::DragTarget::Remote(member_id) => {
				if let Some((x, y)) = last_pos {
					crate::online::room_move_member(app, shared, member_id, x, y, true);
				} else {
					crate::online::room_save_positions(shared);
				}
			}
		}
	}
	let _ = (app, shared);
}

/// The pointer was released (Wayland): ends a cursor-driven drag and remembers where the pet is.
#[tauri::command]
pub(crate) fn end_pet_drag(app: AppHandle, sender: Window, shared: tauri::State<Shared>) {
	if sender.label() != PET_LABEL {
		return;
	}
	finish_wayland_drag(&app, &shared);
}

/// Drag delta from the pet page, in CSS pixels; the new spot is remembered.
#[tauri::command]
pub(crate) fn move_pet(app: AppHandle, sender: Window, shared: tauri::State<Shared>, dx: f64, dy: f64) {
	if sender.label() != PET_LABEL || !dx.is_finite() || !dy.is_finite() {
		return;
	}
	let settings = settings(&shared);
	if setting_bool(&settings, "passthrough", false) || setting_bool(&settings, "lockDrag", false) {
		return;
	}
	if std::env::var_os("WUWA_TAPPO_DEBUG").is_some() {
		eprintln!("pet: move_pet dx={dx} dy={dy} layer_pet={}", layer_pet());
	}
	let Some(window) = window(&app, PET_LABEL) else { return };
	#[cfg(target_os = "linux")]
	if layer_pet() {
		let Some(monitor) = active_monitor(&app, &settings) else { return };
		// On KDE the real cursor drives the drag (kwin_cursor); these deltas fall short on Wayland.
		if kwin_cursor::drag(monitor.clone(), size(&settings)) {
			return;
		}
		let (x, y) = wayland::drag(&app, &monitor, size(&settings), dx, dy);
		shared.backend.lock().unwrap().set_pet_position(x, y);
		save_later(&app, &shared);
		return;
	}
	let (Ok(position), Ok(scale)) = (window.outer_position(), window.scale_factor()) else { return };
	let next = PhysicalPosition::new(
		position.x.saturating_add(pointer_delta(dx, scale)),
		position.y.saturating_add(pointer_delta(dy, scale)),
	);
	let _ = window.set_position(next);
	crate::online::follow_room_pet(&app);
	let logical = next.to_logical::<f64>(scale);
	shared.backend.lock().unwrap().set_pet_position(logical.x, logical.y);
	save_later(&app, &shared);
}

/// The pet page's visible content box, for hover-fade.
#[tauri::command]
pub(crate) fn set_hover_area(sender: Window, shared: tauri::State<Shared>, area: HoverArea) {
	if sender.label() != PET_LABEL {
		return;
	}
	let valid = [area.left, area.top, area.right, area.bottom].iter().all(|v| v.is_finite() && (0.0..=1.0).contains(v));
	if !valid {
		return;
	}
	let mut state = shared.state.lock().unwrap();
	state.hover_area = Some(area);
	// The next cursor position is sent whatever it is, since the pet's box has moved under it.
	if state.cursor != CursorFeed::Off {
		state.cursor = CursorFeed::On(None);
	}
}
