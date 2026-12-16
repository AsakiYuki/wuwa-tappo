//! The room (multiplayer) socket: the other members of a room and what they look like, so their pets
//! can be shown on the desktop as the original client does.
//!
//! Provenance: the transport, the handshake query and every event below are from the original bundle
//! (build 1.0.5, room composable `qy`), read statically; see docs/room-protocol.md. None of it has run
//! against the live server. The value formats are read from the client's own parsers: a member is
//! `{ a: userId, n: nickname, b: characterAssetId, c: accessoryAssetId (0 or "" for none), d: "idle" |
//! "left" | "right" }`, a snapshot member `{ u, n, o, l }`.
//!
//! Socket.IO over Engine.IO 3 (what the original's socket.io-client 2.5.0 speaks; 4 is the fallback),
//! WebSocket only, spoken by hand (`0{...}` open, `40` connect, `42` event, `43` ack, `2`/`3` ping/pong)
//! on top of `tungstenite`, so the login token stays on this side.
//! The reconnect delays are the original's. Remote pets are drawn by the `room` window (`web/room.html`),
//! which follows the pet window; it exists only while there is someone to show.

mod overlay;
mod protocol;
mod roster;
mod socket;

pub(crate) use overlay::{
	feed_cursor as feed_overlay_cursor, follow_pet, hit_test as overlay_hit_test, is_visible as overlay_visible,
	move_member as overlay_move_member, save_positions as overlay_save_positions,
	stop_cursor_feed as stop_overlay_cursor_feed, ROOM_LABEL,
};

use crate::app::{setting_bool, settings, Shared, CATALOG_JSON};
use overlay::{positions_json, resolve_positions, sync_window};
use protocol::{encode_event, looks_payload};
use roster::{Member, Roster, MAX_MEMBERS};
use serde_json::{json, Value};
use socket::{Command, Status};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter};

/// Taps closer together than this are one `rc` for the room: nobody can tell them apart on screen.
const TAP_SPACING: Duration = Duration::from_millis(40);

struct Handle {
	generation: u64,
	commands: Option<Sender<Command>>,
	active: Option<(String, i64)>,
	status: Option<Status>,
}

static ROOM: Mutex<Handle> = Mutex::new(Handle { generation: 0, commands: None, active: None, status: None });
/// Prevents overlapping startup/settings auto-connect probes.
static AUTO_CONNECTING: AtomicBool = AtomicBool::new(false);
/// Room connections still running; the app waits for them to say goodbye when it quits.
static RUNNING: AtomicUsize = AtomicUsize::new(0);
/// The members last reported, this user's id and the room's public flag, to publish them again when a
/// setting or a "hide this pet" choice changes.
static LAST: Mutex<(Vec<Member>, i64, Option<bool>)> = Mutex::new((Vec::new(), 0, None));
/// Members whose pets this user hid. Kept for the run of the app, across rooms.
static HIDDEN: Mutex<Vec<i64>> = Mutex::new(Vec::new());
/// The catalog asset ids of this user's skin and accessory (0 for none), as the studio last reported them.
static LOOKS: Mutex<(i64, i64)> = Mutex::new((0, 0));
static LAST_TAP: Mutex<Option<Instant>> = Mutex::new(None);

fn is_current(generation: u64) -> bool {
	ROOM.lock().unwrap().generation == generation
}

fn online_enabled(shared: &Shared) -> bool {
	setting_bool(&settings(shared), "onlineMode", false)
}

fn send_command(command: Command) {
	if let Some(commands) = ROOM.lock().unwrap().commands.as_ref() {
		let _ = commands.send(command);
	}
}

fn emit_status(app: &AppHandle, status: &Status) {
	ROOM.lock().unwrap().status = Some(status.clone());
	let _ = app.emit("room-status", status);
}

fn clear_active(generation: u64) {
	let mut handle = ROOM.lock().unwrap();
	if handle.generation == generation {
		handle.commands = None;
		handle.active = None;
	}
}

fn publish(app: &AppHandle, shared: &Shared, members: &[Member], self_id: i64, public: Option<bool>) {
	let hidden = HIDDEN.lock().unwrap().clone();
	let marked: Vec<Member> = members.iter().cloned().map(|member| Member { hidden: hidden.contains(&member.id), ..member }).collect();
	*LAST.lock().unwrap() = (marked.clone(), self_id, public);
	let positions = resolve_positions(app, shared, &marked, self_id);
	let _ = app.emit("room-members", json!({ "members": marked, "selfId": self_id, "isPublic": public, "positions": positions }));
	sync_window(app, shared, &marked, self_id);
}

fn emit_roster(app: &AppHandle, shared: &Shared, roster: &Roster, self_id: i64) {
	publish(app, shared, &roster.members, self_id, roster.public);
}

/// `rc { b, c }`: the skin and accessory (`c` left out for none); a bare `rc` while the skin is not known.
fn looks_event() -> String {
	let (character, accessory) = *LOOKS.lock().unwrap();
	encode_event("rc", looks_payload(character, accessory).as_ref())
}

/* --------------------------------- commands --------------------------------- */

/// Connects the room socket for the room the server just put this user in. Replaces any earlier connection.
pub(super) fn connect(app: &AppHandle, shared: &Shared, room_no: &str, self_id: i64) -> Result<(), String> {
	if !online_enabled(shared) {
		return Err("Online mode is off".into());
	}
	if shared.online.token().is_none() {
		return Err("Not logged in".into());
	}
	let room_no = room_no.trim();
	if room_no.is_empty() || room_no.len() > 32 || !room_no.chars().all(|ch| ch.is_ascii_alphanumeric()) {
		return Err("Unknown room number".into());
	}
	// 0 is allowed: the room still works, only this user's own pet cannot be told apart from the others'.
	if self_id < 0 {
		return Err("The account id is not valid".into());
	}
	{
		let handle = ROOM.lock().unwrap();
		if handle.commands.is_some() && handle.active.as_ref().is_some_and(|(r, id)| r == room_no && *id == self_id) {
			let status = handle.status.clone();
			drop(handle);
			if let Some(status) = status {
				let _ = app.emit("room-status", &status);
			}
			let (members, last_self, public) = LAST.lock().unwrap().clone();
			publish(app, shared, &members, last_self, public);
			return Ok(());
		}
	}
	let (sender, receiver) = channel();
	let generation = {
		let mut handle = ROOM.lock().unwrap();
		if let Some(old) = handle.commands.take() {
			let _ = old.send(Command::Close);
		}
		handle.generation += 1;
		handle.commands = Some(sender);
		handle.active = Some((room_no.to_string(), self_id));
		handle.status = Some(Status::Connecting);
		handle.generation
	};
	let (app, shared, room_no) = (app.clone(), shared.clone(), room_no.to_string());
	RUNNING.fetch_add(1, Ordering::SeqCst);
	std::thread::spawn(move || {
		socket::run_loop(app, shared, generation, room_no, self_id, receiver);
		clear_active(generation);
		RUNNING.fetch_sub(1, Ordering::SeqCst);
	});
	Ok(())
}

/// Restores the account's active room in the background on app launch or when online mode is enabled,
/// without waiting for the user to open Studio or click the Multiplayer tab.
pub(crate) fn auto_connect(app: &AppHandle, shared: &Shared) {
	if !online_enabled(shared) || shared.online.token().is_none() {
		return;
	}
	if ROOM.lock().unwrap().commands.is_some() {
		return;
	}
	if AUTO_CONNECTING.swap(true, Ordering::SeqCst) {
		return;
	}
	let (app, shared) = (app.clone(), shared.clone());
	std::thread::spawn(move || {
		let reply = crate::online::http::request(&shared, "GET", "api/frontend/user/me", Value::Null);
		AUTO_CONNECTING.store(false, Ordering::SeqCst);
		if reply["ok"] != json!(true) {
			return;
		}
		let data = &reply["data"];
		let room_no = match &data["room_no"] {
			Value::String(text) => text.trim().to_string(),
			Value::Number(number) => number.to_string(),
			_ => String::new(),
		};
		if room_no.is_empty() || room_no.len() > 32 || !room_no.chars().all(|ch| ch.is_ascii_alphanumeric()) {
			return;
		}
		let self_id = protocol::id_of(&data["id"]);
		let (character, accessory) = {
			let state = shared.backend.lock().unwrap().state();
			let character = state["character"].as_str().and_then(asset_of).unwrap_or(0);
			let accessory = state["accessory"].as_str().and_then(asset_of).unwrap_or(0);
			(character, accessory)
		};
		if character > 0 {
			looks(character, accessory);
		}
		if let Err(error) = connect(&app, &shared, &room_no, self_id) {
			eprintln!("room: auto-connect failed: {error}");
		}
	});
}

/// Leaves the room on the socket (`rl`) and closes it.
pub(super) fn leave() {
	send_command(Command::Leave);
}

/// Tells the room this user's looks changed (`rc` without a payload: the server reads them from the account).
pub(super) fn looks_changed() {
	send_command(Command::Emit { name: "rc", payload: None });
}

/// Drops the connection without a goodbye (logout, online mode turned off). Hides the pets.
pub(crate) fn disconnect(app: &AppHandle, shared: &Shared) {
	{
		let mut handle = ROOM.lock().unwrap();
		if let Some(old) = handle.commands.take() {
			let _ = old.send(Command::Close);
		}
		handle.active = None;
		handle.generation += 1;
	}
	emit_status(app, &Status::Ended { reason: "disconnected", message: String::new() });
	emit_roster(app, shared, &Roster::default(), 0);
}

/// The app is quitting: closes the room connection properly (so the others see this user go offline) and waits a moment for it.
pub(crate) fn shutdown() {
	{
		let mut handle = ROOM.lock().unwrap();
		if let Some(old) = handle.commands.take() {
			let _ = old.send(Command::Close);
		}
		handle.active = None;
	}
	let until = Instant::now() + Duration::from_millis(1500);
	while RUNNING.load(Ordering::SeqCst) > 0 && Instant::now() < until {
		std::thread::sleep(Duration::from_millis(20));
	}
}

/// Settings changed: online mode off ends the room; online mode on auto-connects any active room;
/// "only show my pet" and "passthrough" update the overlay.
pub(crate) fn apply_settings(app: &AppHandle, shared: &Shared) {
	if !online_enabled(shared) {
		disconnect(app, shared);
		return;
	}
	auto_connect(app, shared);
	let (members, self_id, _) = LAST.lock().unwrap().clone();
	sync_window(app, shared, &members, self_id);
}

/// The eye in the member list: show or hide one member's pet on the desktop.
pub(super) fn set_hidden(app: &AppHandle, shared: &Shared, member: i64, hidden: bool) {
	{
		let mut list = HIDDEN.lock().unwrap();
		list.retain(|id| *id != member);
		if hidden && list.len() < MAX_MEMBERS * 4 {
			list.push(member);
		}
	}
	let (members, self_id, public) = LAST.lock().unwrap().clone();
	publish(app, shared, &members, self_id, public);
}

/// An owner's action on another member: `kick` or `transfer` (host).
pub(super) fn member_action(action: &str, member: i64) -> Result<(), String> {
	let name = match action {
		"kick" => "rk",
		"transfer" => "rt",
		_ => return Err("Unknown room action".into()),
	};
	if member <= 0 {
		return Err("Unknown member".into());
	}
	match ROOM.lock().unwrap().commands.as_ref() {
		Some(commands) => commands.send(Command::Request { name, payload: json!({ "u": member }) }).map_err(|_| "The room connection is closed".to_string()),
		None => Err("Not in a room".into()),
	}
}

/* ------------------------- what this user tells the room ------------------------- */

/// The studio's outfit changed (or it joined a room): remembers it and, in a room, tells the others.
pub(super) fn looks(character: i64, accessory: i64) {
	let (character, accessory) = (character.max(0), accessory.max(0));
	*LOOKS.lock().unwrap() = (character, accessory);
	send_command(Command::Emit { name: "rc", payload: looks_payload(character, accessory) });
}

/// A tap of this pet: the room sees its hand move (a bare `rc`, as `syncAction` sends in the original).
pub(crate) fn tap(shared: &Shared) {
	if !online_enabled(shared) {
		return;
	}
	{
		let mut last = LAST_TAP.lock().unwrap();
		if last.is_some_and(|at| at.elapsed() < TAP_SPACING) {
			return;
		}
		*last = Some(Instant::now());
	}
	send_command(Command::Emit { name: "rc", payload: None });
}

/// The catalog's asset id for an item id (`emote:1615` -> 1615), from the same catalog the pages use.
fn asset_of(item_id: &str) -> Option<i64> {
	static ASSETS: OnceLock<HashMap<String, i64>> = OnceLock::new();
	ASSETS
		.get_or_init(|| {
			let catalog: Value = serde_json::from_str(CATALOG_JSON).unwrap_or(Value::Null);
			catalog["items"]
				.as_array()
				.map(|items| items.iter().filter_map(|item| Some((item["id"].as_str()?.to_string(), item["assetId"].as_i64()?))).collect::<HashMap<String, i64>>())
				.unwrap_or_default()
		})
		.get(item_id)
		.copied()
}

/// This pet played an emote: the room sees it (`re { e }`). The value is the emote's catalog asset id; the
/// original sends the emote's own id string, which this app's catalog does not carry (unconfirmed).
pub(crate) fn emote(shared: &Shared, item_id: &str) {
	if !online_enabled(shared) {
		return;
	}
	let Some(asset) = asset_of(item_id) else { return };
	send_command(Command::Emit { name: "re", payload: Some(json!({ "e": asset })) });
}

/// The members last published, for a page that opened after the event (the overlay window).
pub(super) fn snapshot() -> Value {
	let (members, self_id, public) = LAST.lock().unwrap().clone();
	json!({ "members": members, "selfId": self_id, "isPublic": public, "positions": positions_json() })
}
