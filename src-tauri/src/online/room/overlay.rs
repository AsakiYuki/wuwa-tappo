//! Room overlay window (`web/room.html`) that draws other members' pets beside the pet window.

use super::online_enabled;
use super::roster::Member;
use crate::app::{is_app_url, layer_pet, room_page_scripts, setting_bool, settings, window, Shared, PET_LABEL};
use std::sync::Mutex;
use tauri::{AppHandle, LogicalSize, PhysicalPosition, WebviewUrl, WebviewWindow, WebviewWindowBuilder};

pub(crate) const ROOM_LABEL: &str = "room";
/// The overlay's size in CSS pixels: a row of pets to the left of the pet window, bottom-aligned with it.
const OVERLAY_SIZE: (f64, f64) = (720.0, 170.0);

/// Whether the overlay has someone to show, kept for `apply_settings` and moves of the pet window.
static VISIBLE: Mutex<bool> = Mutex::new(false);

fn should_show(shared: &Shared, members: &[Member], self_id: i64) -> bool {
	let settings = settings(shared);
	online_enabled(shared)
		&& !setting_bool(&settings, "onlyShowMyPet", false)
		&& members.iter().any(|member| member.id != self_id && member.online && !member.hidden && member.character_asset_id > 0)
}

fn build_window(app: &AppHandle) -> tauri::Result<WebviewWindow> {
	let window = WebviewWindowBuilder::new(app, ROOM_LABEL, WebviewUrl::App("web/room.html".into()))
		.title("Wuwa Tappo Room")
		.inner_size(OVERLAY_SIZE.0, OVERLAY_SIZE.1)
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
	if let Ok(gtk_window) = window.gtk_window() {
		gtk::prelude::WidgetExt::realize(&gtk_window);
	}
	// The pets are only to look at: every click goes through to what is behind them.
	window.set_ignore_cursor_events(true)?;
	Ok(window)
}

/// Shows or hides the overlay for the current members. On a Wayland layer-shell session there is no
/// way to place a window beside the pet, so the overlay is not used there.
pub(super) fn sync_window(app: &AppHandle, shared: &Shared, members: &[Member], self_id: i64) {
	if layer_pet() {
		return;
	}
	let show = should_show(shared, members, self_id);
	*VISIBLE.lock().unwrap() = show;
	let handle = app.clone();
	let _ = app.run_on_main_thread(move || {
		let existing = window(&handle, ROOM_LABEL);
		if !show {
			if let Some(window) = existing {
				let _ = window.hide();
			}
			return;
		}
		let Some(window) = existing.or_else(|| {
			build_window(&handle).map_err(|error| eprintln!("room: could not create the overlay: {error}")).ok()
		}) else {
			return;
		};
		follow_pet(&handle);
		let _ = window.show();
	});
}

/// Puts the overlay directly left of the pet window, bottom-aligned with it.
pub(crate) fn follow_pet(app: &AppHandle) {
	if !*VISIBLE.lock().unwrap() {
		return;
	}
	let (Some(pet), Some(room)) = (window(app, PET_LABEL), window(app, ROOM_LABEL)) else { return };
	let (Ok(position), Ok(size), Ok(scale)) = (pet.outer_position(), pet.outer_size(), pet.scale_factor()) else { return };
	let overlay = LogicalSize::new(OVERLAY_SIZE.0, OVERLAY_SIZE.1).to_physical::<u32>(scale);
	let left = pet.current_monitor().ok().flatten().map_or(i32::MIN, |monitor| monitor.position().x);
	let x = position.x.saturating_sub(overlay.width as i32).max(left);
	let y = position.y.saturating_add(size.height as i32).saturating_sub(overlay.height as i32);
	let _ = room.set_size(LogicalSize::new(OVERLAY_SIZE.0, OVERLAY_SIZE.1));
	let _ = room.set_position(PhysicalPosition::new(x, y));
}
