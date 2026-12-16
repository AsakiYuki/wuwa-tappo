//! Tauri IPC command handlers for online requests, browser login, and multiplayer rooms.

use super::http::{fail, request, LOGOUT_PATH};
use super::{login, room, total_taps};
use crate::app::{Shared, STUDIO_LABEL};
use serde_json::{json, Map, Value};

const WINDOW_DENIED: &str = "Command not allowed from this window";

fn require_studio(window: &tauri::Window) -> Result<(), Value> {
	if window.label() == STUDIO_LABEL { Ok(()) } else { Err(fail(WINDOW_DENIED)) }
}

fn open_in_browser(url: &str) -> Result<(), String> {
	crate::platform::exec::open_url(url)
}

/* ------------------------------ HTTP & status ------------------------------ */

/// Every online call from the studio: `petAPI.online.request(method, endpoint, body)`.
#[tauri::command]
pub(crate) async fn online_request(
	window: tauri::Window,
	app: tauri::AppHandle,
	shared: tauri::State<'_, Shared>,
	method: String,
	endpoint: String,
	body: Option<Value>,
) -> Result<Value, ()> {
	if let Err(reply) = require_studio(&window) {
		return Ok(reply);
	}
	let shared = shared.inner().clone();
	let body = body.unwrap_or(Value::Null);
	// A logout the page asks for also forgets the passport (the original's `logoutAccount`).
	if endpoint == LOGOUT_PATH {
		login::forget_passport(&shared);
		room::disconnect(&app, &shared);
	}
	Ok(tauri::async_runtime::spawn_blocking(move || request(&shared, &method, &endpoint, body))
		.await
		.unwrap_or_else(|_| fail("The request failed")))
}

/// `petAPI.online.status()`: whether a session exists and how many clicks the server has not seen.
#[tauri::command]
pub(crate) fn online_status(window: tauri::Window, shared: tauri::State<Shared>) -> Value {
	if let Err(reply) = require_studio(&window) {
		return reply;
	}
	let pending = shared.online.pending(total_taps(&shared));
	let logged_in = shared.online.token().is_some();
	let mut reply = Map::new();
	reply.insert("ok".into(), json!(true));
	reply.insert("loggedIn".into(), json!(logged_in));
	reply.insert("pendingClicks".into(), json!(pending));
	Value::Object(reply)
}

/* ------------------------------- room commands ------------------------------ */

/// The members of the room as last published; the overlay window asks for it when it opens, since the
/// event that created it was sent before its page could listen.
#[tauri::command]
pub(crate) fn online_room_snapshot(window: tauri::Window) -> Value {
	if window.label() != STUDIO_LABEL && window.label() != room::ROOM_LABEL {
		return fail(WINDOW_DENIED);
	}
	let mut snapshot = room::snapshot();
	snapshot["ok"] = json!(true);
	snapshot
}

/// The studio's equipped skin and accessory (catalog asset ids, 0 for no accessory): remembered, and sent
/// to the room as `rc { b, c }`.
#[tauri::command]
pub(crate) fn online_room_looks(window: tauri::Window, character: i64, accessory: i64) -> Value {
	if let Err(reply) = require_studio(&window) {
		return reply;
	}
	room::looks(character, accessory);
	json!({ "ok": true })
}

/// Connects the room socket for the room the server just created or let this user into.
#[tauri::command]
pub(crate) fn online_room_connect(
	window: tauri::Window,
	app: tauri::AppHandle,
	shared: tauri::State<Shared>,
	room_no: String,
	self_id: i64,
) -> Value {
	if let Err(reply) = require_studio(&window) {
		return reply;
	}
	login::reply(room::connect(&app, &shared, &room_no, self_id))
}

/// Leaves the room on the socket and closes it.
#[tauri::command]
pub(crate) fn online_room_leave(window: tauri::Window) -> Value {
	if let Err(reply) = require_studio(&window) {
		return reply;
	}
	room::leave();
	json!({ "ok": true })
}

/// The eye in the member list: show or hide one member's pet on the desktop.
#[tauri::command]
pub(crate) fn online_room_show_member(
	window: tauri::Window,
	app: tauri::AppHandle,
	shared: tauri::State<Shared>,
	user_id: i64,
	shown: bool,
) -> Value {
	if let Err(reply) = require_studio(&window) {
		return reply;
	}
	room::set_hidden(&app, &shared, user_id, !shown);
	json!({ "ok": true })
}

/// An owner's action on another member: `kick` or `transfer` (host). The server decides if it is allowed.
#[tauri::command]
pub(crate) fn online_room_member(window: tauri::Window, action: String, user_id: i64) -> Value {
	if let Err(reply) = require_studio(&window) {
		return reply;
	}
	login::reply(room::member_action(&action, user_id))
}

/// Tells the room this user's outfit changed (the server reads it from the account).
#[tauri::command]
pub(crate) fn online_room_changed(window: tauri::Window) -> Value {
	if let Err(reply) = require_studio(&window) {
		return reply;
	}
	room::looks_changed();
	json!({ "ok": true })
}

/// Moves one remote player's pet to `(x, y)` on the room overlay and optionally persists it.
#[tauri::command]
pub(crate) fn online_room_move_member(
	window: tauri::Window,
	app: tauri::AppHandle,
	shared: tauri::State<Shared>,
	member_id: i64,
	x: f64,
	y: f64,
	commit: bool,
) -> Value {
	if window.label() != room::ROOM_LABEL {
		return fail(WINDOW_DENIED);
	}
	room::overlay_move_member(&app, &shared, member_id, x, y, commit);
	json!({ "ok": true })
}

/* ------------------------------ login commands ------------------------------ */

/// Starts the browser login: opens the Kuro login page. The result arrives as `online-login` events.
#[tauri::command]
pub(crate) fn online_login_start(
	window: tauri::Window,
	app: tauri::AppHandle,
	shared: tauri::State<Shared>,
	lang: Option<String>,
) -> Value {
	if let Err(reply) = require_studio(&window) {
		return reply;
	}
	// `None`: a role choice was still waiting and has been shown again; no browser is opened.
	login::reply(
		login::start(&app, &shared, lang.as_deref().unwrap_or("en"))
			.and_then(|url| url.map_or(Ok(()), |url| open_in_browser(&url))),
	)
}

/// Changes character without the browser: lists the roles again with the passport of the last login.
#[tauri::command]
pub(crate) fn online_login_switch(window: tauri::Window, app: tauri::AppHandle, shared: tauri::State<Shared>) -> Value {
	if let Err(reply) = require_studio(&window) {
		return reply;
	}
	login::reply(login::switch(&app, &shared))
}

/// Picks one of the roles an `online-login` `choose` event listed.
#[tauri::command]
pub(crate) fn online_login_choose(window: tauri::Window, app: tauri::AppHandle, shared: tauri::State<Shared>, index: usize) -> Value {
	if let Err(reply) = require_studio(&window) {
		return reply;
	}
	login::reply(login::choose(&app, &shared, index))
}

#[tauri::command]
pub(crate) fn online_login_cancel(window: tauri::Window, shared: tauri::State<Shared>) -> Value {
	if let Err(reply) = require_studio(&window) {
		return reply;
	}
	login::cancel(&shared);
	json!({ "ok": true })
}
