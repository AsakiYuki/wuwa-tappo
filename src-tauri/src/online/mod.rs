//! Online mode: a client for the Kuro Games Wuwa Tappo server. The app's only other network access is
//! the image download the user starts (app/assets.rs).
//!
//! Off by default (`onlineMode` setting). While it is off, `http::request` refuses to touch the network,
//! so the offline app never talks to that server. The pages never see the login token: it is stored here
//! (`online.json`, next to the save but not inside it, so exporting a save cannot leak it) and added
//! to requests by this side.
//!
//! Provenance: the host, the routes, the envelope (`{ code, message, data }`, success when `code` is
//! 0 or 200), the `Authorization: Bearer` header, `X-BLM-FRID`, `X-BLM-CID` (the `x-request-id` of the
//! first successful reply, sent on every later request, empty before that; the client's first request
//! is `api/common/activity-config`) and the logout on codes 10002/10003 are from the real client's
//! bundle (extracted-frontend `index-*.js`, build 1.0.5). The browser-style headers (`Origin`,
//! `Referer`, `User-Agent`, `Accept*`) are assumed; see `http::BROWSER_ORIGIN`. Reply bodies of
//! most routes are still unchecked against live traffic.
//!
//! To record real replies for checking the shapes the renderer expects, start the app with
//! `WUWA_TAPPO_ONLINE_SAMPLES=1`: each reply's raw JSON is then written to `online-samples/` in the
//! save folder (never the login replies, which carry the token). The samples hold account data;
//! look before sharing one.

mod chest;
mod commands;
mod http;
mod login;
mod room;

pub(crate) use chest::{open as chest_open, snapshot as chest_clock, start as start_chests};
pub(crate) use commands::*;
pub(crate) use http::API_HOST;
pub(crate) use login::{handle_url as handle_login_url, SCHEME as LOGIN_SCHEME};
pub(crate) use room::{
	apply_settings as apply_room_settings, auto_connect as room_auto_connect, emote as room_emote,
	feed_overlay_cursor as room_feed_cursor, follow_pet as follow_room_pet, overlay_hit_test as room_hit_test,
	overlay_move_member as room_move_member, overlay_save_positions as room_save_positions,
	overlay_visible as room_visible, shutdown as room_shutdown, stop_overlay_cursor_feed as room_stop_cursor_feed,
	tap as room_tap, ROOM_LABEL,
};

use crate::app::{setting_bool, settings, Shared};
use http::{
	fail, payload, read_envelope, request, send, take_token, valid_client_id, Reply, Route, TokenEffect,
	BROWSER_ORIGIN, BROWSER_USER_AGENT, CLIENT_ID_PATH, LOGOUT_PATH,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

#[derive(Default, Serialize, Deserialize)]
struct Saved {
	token: Option<String>,
	/// The tap total when this session started or its clicks were last reported. Taps since then are
	/// the clicks the server has not seen.
	baseline: u64,
	/// `X-BLM-CID`: the `x-request-id` of the first successful reply, kept for every later request.
	#[serde(default)]
	client_id: Option<String>,
}

pub(crate) struct Online {
	file: PathBuf,
	saved: Mutex<Saved>,
	/// The browser login in progress (see `login`). Memory only.
	flow: login::FlowState,
}

impl Online {
	pub(crate) fn new(directory: &Path) -> Self {
		let file = directory.join("online.json");
		let saved = std::fs::read_to_string(&file).ok().and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default();
		Online { file, saved: Mutex::new(saved), flow: Default::default() }
	}

	fn persist(&self, saved: &Saved) {
		let write = || -> std::io::Result<()> {
			use std::io::Write;
			let temp = self.file.with_extension("json.tmp");
			let mut options = std::fs::OpenOptions::new();
			options.write(true).create(true).truncate(true);
			#[cfg(unix)]
			std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
			options.open(&temp)?.write_all(serde_json::to_string(saved)?.as_bytes())?;
			std::fs::rename(temp, &self.file)
		};
		if let Err(error) = write() {
			eprintln!("online: could not save the session: {error}");
		}
	}

	fn token(&self) -> Option<String> {
		self.saved.lock().unwrap().token.clone()
	}

	fn client_id(&self) -> String {
		self.saved.lock().unwrap().client_id.clone().unwrap_or_default()
	}

	/// Keeps the first usable id only, as the original client does.
	fn remember_client_id(&self, id: &str) {
		let mut saved = self.saved.lock().unwrap();
		if saved.client_id.is_none() && valid_client_id(id) {
			saved.client_id = Some(id.to_string());
			self.persist(&saved);
		}
	}

	/// The server counted `taps` taps (a click report was answered): they are no longer pending.
	fn claimed(&self, taps: u64) {
		let mut saved = self.saved.lock().unwrap();
		saved.baseline = saved.baseline.saturating_add(taps);
		self.persist(&saved);
	}

	fn set_session(&self, token: Option<String>, total_taps: u64) {
		let mut saved = self.saved.lock().unwrap();
		saved.token = token;
		saved.baseline = total_taps;
		self.persist(&saved);
	}

	/// Taps since the session started. A save that went backwards (reset, import) pulls the baseline
	/// down with it, so new taps are not hidden behind a stale one.
	fn pending(&self, total_taps: u64) -> u64 {
		let mut saved = self.saved.lock().unwrap();
		if saved.token.is_none() {
			return 0;
		}
		if total_taps < saved.baseline {
			saved.baseline = total_taps;
			self.persist(&saved);
		}
		total_taps - saved.baseline
	}

	/// After an import: only the taps the server had not seen stay pending, not the imported save's history.
	fn rebase(&self, total_taps: u64, pending: u64) {
		let mut saved = self.saved.lock().unwrap();
		if saved.token.is_some() {
			saved.baseline = total_taps.saturating_sub(pending);
			self.persist(&saved);
		}
	}
}

/// The taps the server has not seen; taken before an import so `keep_pending` can carry them over.
pub(crate) fn pending_clicks(shared: &Shared) -> u64 {
	shared.online.pending(total_taps(shared))
}

pub(crate) fn keep_pending(shared: &Shared, pending: u64) {
	shared.online.rebase(total_taps(shared), pending);
}

fn total_taps(shared: &Shared) -> u64 {
	shared.state.lock().unwrap().counts.1.as_u64().unwrap_or(0)
}

/// Saves a changed outfit to the online account and tells the room (used by the pet's 30-minute
/// random outfit scheduler when the studio window is closed). Blocking.
pub(crate) fn sync_appearance(shared: &Shared, character: i64, accessory: i64, emotes: Vec<i64>) {
	if character <= 0 || !setting_bool(&settings(shared), "onlineMode", false) || shared.online.token().is_none() {
		return;
	}
	let accessory = accessory.max(0);
	let body = json!({
		"character_asset_id": character,
		"accessory_asset_id": accessory,
		"emote_asset_ids": emotes.into_iter().filter(|id| *id > 0).take(16).collect::<Vec<_>>(),
	});
	let _ = request(shared, "PUT", "api/frontend/user/me/appearance", body);
	room::looks(character, accessory);
}

#[cfg(test)]
mod tests {
	use super::*;

	fn online(name: &str) -> (Online, PathBuf) {
		let directory = std::env::temp_dir().join(format!("wuwa-tappo-online-{name}-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&directory);
		std::fs::create_dir_all(&directory).unwrap();
		(Online::new(&directory), directory)
	}

	#[test]
	fn the_client_id_is_the_first_usable_request_id_and_survives_a_restart() {
		assert!(valid_client_id("00100016fd2f8856599fd8caa74d932a"));
		assert!(!valid_client_id("") && !valid_client_id("has space") && !valid_client_id("line\nbreak") && !valid_client_id(&"x".repeat(129)));
		let (online, directory) = online("client-id");
		assert_eq!(online.client_id(), "", "empty before the first reply, as the original client sends it");
		online.remember_client_id("bad id");
		assert_eq!(online.client_id(), "");
		online.remember_client_id("first");
		online.remember_client_id("second");
		assert_eq!(online.client_id(), "first");
		online.set_session(Some("t".into()), 0);
		online.set_session(None, 0);
		assert_eq!(Online::new(&directory).client_id(), "first", "kept across login, logout and restart");
		std::fs::remove_dir_all(directory).unwrap();
	}

	#[test]
	fn pending_clicks_are_the_taps_since_login_and_survive_a_save_going_backwards() {
		let (online, directory) = online("pending");
		assert_eq!(online.pending(500), 0, "no session, no pending clicks");
		online.set_session(Some("t".into()), 500);
		assert_eq!(online.pending(512), 12);
		assert_eq!(online.pending(100), 0, "a reset save lowers the baseline");
		assert_eq!(online.pending(103), 3);
		// The session outlives a restart; the token file is private.
		let reopened = Online::new(&directory);
		assert_eq!(reopened.token().as_deref(), Some("t"));
		#[cfg(unix)]
		{
			use std::os::unix::fs::PermissionsExt;
			assert_eq!(std::fs::metadata(directory.join("online.json")).unwrap().permissions().mode() & 0o077, 0);
		}
		reopened.rebase(10_000, 3);
		assert_eq!(reopened.pending(10_000), 3, "an import with more taps does not inflate the pending clicks");
		reopened.set_session(None, 103);
		assert_eq!(Online::new(&directory).token(), None);
		std::fs::remove_dir_all(directory).unwrap();
	}
}
