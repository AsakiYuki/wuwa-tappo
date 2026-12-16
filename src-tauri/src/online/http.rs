//! HTTP transport, allowed route table, and Kuro envelope parsing for online mode.

use super::total_taps;
use crate::app::{setting_bool, settings, Shared};
use serde_json::{json, Value};
use std::path::Path;
use std::time::Duration;

/// Where the original client sends every request (`ApiHost` in its bundle, build 1.0.5). This is the only place to change it.
pub(crate) const API_HOST: &str = "https://api-wutheringwaves-wuwatappo.kurogames-global.com";
const TIMEOUT: Duration = Duration::from_secs(15);
const MAX_RESPONSE_BYTES: u64 = 2 * 1024 * 1024;
const MAX_REQUEST_BYTES: usize = 16 * 1024;
const SAMPLES_ENV: &str = "WUWA_TAPPO_ONLINE_SAMPLES";

/// The route the original client calls at startup; its reply is what first gives it an `X-BLM-CID`.
pub(super) const CLIENT_ID_PATH: &str = "api/common/activity-config";
const LOGIN_PATH: &str = "api/auth/uid-login";
pub(super) const LOGOUT_PATH: &str = "api/frontend/user/logout";

/// What the original client's requests look like to the server. Its requests are axios/XHR calls made
/// inside the Tauri WebView (no native HTTP plugin), so the server sees a browser's headers.
/// Provenance: the header set is how XHR behaves; the values are ASSUMED, not captured: Tauri 2's
/// Windows origin (`http://tauri.localhost`, `tauri.localhost` is in the app binary, the scheme is
/// not confirmed) and a WebView2 (Edge) user agent whose version is a guess. Replace them with a
/// captured request from the original client if the server turns out to check them.
pub(super) const BROWSER_ORIGIN: &str = "http://tauri.localhost";
pub(super) const BROWSER_USER_AGENT: &str =
	"Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0.0.0 Safari/537.36 Edg/130.0.0.0";
const BROWSER_ACCEPT: &str = "application/json, text/plain, */*";
const BROWSER_ACCEPT_LANGUAGE: &str = "en-US,en;q=0.9";

/// Replies that mean the login token is no longer valid (the official client logs out on them).
const AUTH_LOST_CODES: [i64; 2] = [10002, 10003];

#[derive(Clone, Copy, PartialEq)]
pub(super) enum TokenEffect {
	None,
	/// The reply carries a new login token to keep.
	Store,
	/// The session ends whatever the reply says.
	Clear,
}

pub(super) struct Route {
	pub method: &'static str,
	pub path: &'static str,
	pub token: TokenEffect,
	/// Whether the stored token is sent. The login routes start a session, so they send none.
	pub authenticated: bool,
}

const fn route(method: &'static str, path: &'static str, token: TokenEffect, authenticated: bool) -> Route {
	Route { method, path, token, authenticated }
}

/// Every route the pages may call, and nothing else. The passport login (`api/auth/login`,
/// `api/auth/player/query`) is not here: it needs the passport token, which only `login` (fed by the
/// browser callback) holds, so the pages cannot call it.
const ROUTES: &[Route] = &[
	route("POST", "api/auth/uid-send-code", TokenEffect::None, false),
	route("POST", "api/auth/uid-login", TokenEffect::Store, false),
	route("GET", "api/frontend/user/me", TokenEffect::None, true),
	route("GET", "api/frontend/user/renew-token", TokenEffect::Store, true),
	route("POST", "api/frontend/user/logout", TokenEffect::Clear, true),
	route("GET", CLIENT_ID_PATH, TokenEffect::None, false),
	route("GET", "api/common/atlas", TokenEffect::None, true),
	route("POST", "api/frontend/bags/list", TokenEffect::None, true),
	route("POST", "api/frontend/chests/open", TokenEffect::None, true),
	route("POST", "api/frontend/redeems/use", TokenEffect::None, true),
	route("POST", "api/frontend/rooms", TokenEffect::None, true),
	route("POST", "api/frontend/rooms/join", TokenEffect::None, true),
	route("POST", "api/frontend/rooms/random-join", TokenEffect::None, true),
	route("POST", "api/frontend/rooms/public", TokenEffect::None, true),
	// Appearance, presets, favorites and synthesis: wrappers `updateUserAppearance`, `getPresetList`,
	// `createPreset`, `updatePreset` (added in 1.0.6), `deletePreset`, `favoriteAsset`,
	// `unfavoriteAsset`, `synthesisAtlas`, `synthesisAtlasSame` in the original bundle.
	route("PUT", "api/frontend/user/me/appearance", TokenEffect::None, true),
	route("GET", "api/frontend/presets", TokenEffect::None, true),
	route("POST", "api/frontend/presets", TokenEffect::None, true),
	route("PUT", "api/frontend/presets", TokenEffect::None, true),
	route("DELETE", "api/frontend/presets", TokenEffect::None, true),
	route("POST", "api/frontend/assets/favorites", TokenEffect::None, true),
	route("POST", "api/frontend/assets/favorites/cancel", TokenEffect::None, true),
	route("POST", "api/frontend/assets/synthesis", TokenEffect::None, true),
	route("POST", "api/frontend/assets/synthesis/same-level", TokenEffect::None, true),
];

fn find_route(method: &str, path: &str) -> Option<&'static Route> {
	ROUTES.iter().find(|route| route.method == method && route.path == path)
}

pub(super) struct Reply {
	pub status: u16,
	pub text: String,
	/// The reply's `x-request-id` header.
	pub request_id: Option<String>,
}

pub(super) fn fail(error: impl Into<String>) -> Value {
	json!({ "ok": false, "error": error.into() })
}

/// What a route's reply means: the data on success, else the server's message.
pub(super) fn read_envelope(status: u16, body: &str) -> Result<Value, String> {
	let envelope: Value = serde_json::from_str(body).map_err(|_| format!("HTTP {status}"))?;
	let code = envelope["code"].as_i64().unwrap_or(i64::from(status));
	if code != 0 && code != 200 {
		let message = envelope["message"].as_str().or(envelope["msg"].as_str()).unwrap_or("");
		// The code and HTTP status go with the message, so "Access forbidden" can be traced to a request.
		let message: String = message.chars().take(200).collect();
		return Err(if message.is_empty() {
			format!("Error code: {code} (HTTP {status})")
		} else {
			format!("{message} (code {code}, HTTP {status})")
		});
	}
	Ok(envelope)
}

/// `data` of the envelope, or the whole envelope when there is none (as the original client did).
pub(super) fn payload(envelope: &Value) -> Value {
	envelope.get("data").cloned().unwrap_or_else(|| envelope.clone())
}

/// The login token of a reply, and the reply without it: pages never receive the token.
pub(super) fn take_token(mut data: Value) -> (Option<String>, Value) {
	let token = data.get("token").and_then(Value::as_str).filter(|token| !token.is_empty()).map(String::from);
	if let Some(object) = data.as_object_mut() {
		object.remove("token");
	}
	(token, data)
}

/// A fresh 32-hex-digit id for the `X-BLM-FRID` header, which the official client sets to a random
/// UUID-like value on every request. Not a secret, so std's randomly seeded hasher is enough.
pub(super) fn request_id() -> String {
	use std::hash::{BuildHasher, Hasher};
	let hex = |salt: u64| {
		let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
		hasher.write_u64(salt);
		format!("{:016x}", hasher.finish())
	};
	format!("{}{}", hex(1), hex(2))
}

/// A server-issued request id that is safe to store and send back as a header value.
pub(super) fn valid_client_id(id: &str) -> bool {
	!id.is_empty() && id.len() <= 128 && id.bytes().all(|byte| byte.is_ascii_graphic())
}

fn apply_headers<B>(mut request: ureq::RequestBuilder<B>, headers: &[(&str, &str)]) -> ureq::RequestBuilder<B> {
	for (name, value) in headers {
		request = request.header(*name, *value);
	}
	request
}

pub(super) fn send(route: &Route, token: Option<&str>, client_id: &str, body: &str) -> Result<Reply, String> {
	let agent: ureq::Agent = ureq::Agent::config_builder().timeout_global(Some(TIMEOUT)).http_status_as_error(false).build().into();
	let url = format!("{API_HOST}/{}", route.path);
	let bearer = token.map(|token| format!("Bearer {token}"));
	let frid = request_id();
	let referer = format!("{BROWSER_ORIGIN}/");
	let mut headers: Vec<(&str, &str)> = vec![
		("Content-Type", "application/json"),
		("Accept", BROWSER_ACCEPT),
		("Accept-Language", BROWSER_ACCEPT_LANGUAGE),
		("User-Agent", BROWSER_USER_AGENT),
		("Origin", BROWSER_ORIGIN),
		("Referer", referer.as_str()),
		("X-BLM-CID", client_id),
		("X-BLM-FRID", frid.as_str()),
	];
	if let Some(bearer) = &bearer {
		headers.push(("Authorization", bearer.as_str()));
	}

	let mut response = match route.method {
		"GET" => apply_headers(agent.get(&url), &headers).call(),
		// The original client's axios `delete` sends its payload as the request body.
		"DELETE" => apply_headers(agent.delete(&url).force_send_body(), &headers).send(body),
		"PUT" => apply_headers(agent.put(&url), &headers).send(body),
		_ => apply_headers(agent.post(&url), &headers).send(body),
	}
	.map_err(|error| format!("Could not reach the server: {error}"))?;

	let status = response.status().as_u16();
	let request_id = response.headers().get("x-request-id").and_then(|value| value.to_str().ok()).map(String::from);
	let text = response
		.body_mut()
		.with_config()
		.limit(MAX_RESPONSE_BYTES)
		.read_to_string()
		.map_err(|error| format!("Could not read the server's reply: {error}"))?;
	Ok(Reply { status, text, request_id })
}

fn should_skip_sample(route: &Route) -> bool {
	route.token == TokenEffect::Store || route.path.starts_with("api/auth/")
}

fn write_sample(directory: &Path, route: &Route, body: &str) -> std::io::Result<()> {
	use std::io::Write;
	let folder = directory.join("online-samples");
	#[cfg(unix)]
	{
		use std::os::unix::fs::DirBuilderExt;
		std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&folder)?;
	}
	#[cfg(not(unix))]
	std::fs::create_dir_all(&folder)?;

	let path = folder.join(format!("{}.json", route.path.replace('/', "_")));
	let mut options = std::fs::OpenOptions::new();
	options.write(true).create(true).truncate(true);
	#[cfg(unix)]
	std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
	options.open(&path)?.write_all(body.as_bytes())
}

fn save_sample(directory: &Path, route: &Route, body: &str) {
	// Auth and token-issuing routes are never written to disk, regardless of body shape.
	if std::env::var_os(SAMPLES_ENV).is_none() || should_skip_sample(route) {
		return;
	}
	if write_sample(directory, route, body).is_err() {
		eprintln!("online: could not write a sample");
	}
}

/// Best-effort bootstrap of `X-BLM-CID` via `activity-config`, matching the original client's startup call.
fn ensure_client_id(shared: &Shared, path: &str) {
	if !shared.online.client_id().is_empty() || path == CLIENT_ID_PATH {
		return;
	}
	let Some(first) = find_route("GET", CLIENT_ID_PATH) else { return };
	if let Ok(reply) = send(first, None, "", "{}") {
		if (200..300).contains(&reply.status) {
			if let Some(id) = &reply.request_id {
				shared.online.remember_client_id(id);
			}
		}
	}
}

/// Runs one request for a page. Blocking: call it from a worker thread.
pub(super) fn request(shared: &Shared, method: &str, path: &str, mut body: Value) -> Value {
	let online = &shared.online;
	let Some(route) = find_route(method, path) else { return fail("This request is not allowed") };
	if !setting_bool(&settings(shared), "onlineMode", false) {
		// Leaving a session needs no network when online mode is off: just forget the token.
		if path == LOGOUT_PATH {
			online.set_session(None, total_taps(shared));
			return json!({ "ok": true, "data": Value::Null });
		}
		return fail("Online mode is off");
	}
	let token = if route.authenticated { online.token() } else { None };
	if route.authenticated && token.is_none() {
		return fail("Not logged in");
	}

	if path == LOGOUT_PATH {
		// The server is told how many clicks it has not seen; this side counts them, not the page.
		body = json!({ "click_num": online.pending(total_taps(shared)) });
	}
	let text = if body.is_null() { "{}".to_string() } else { body.to_string() };
	if text.len() > MAX_REQUEST_BYTES {
		return fail("The request is too large");
	}

	ensure_client_id(shared, path);
	let result = send(route, token.as_deref(), &online.client_id(), &text);
	if route.token == TokenEffect::Clear {
		// The session ends here even if the server could not be told.
		online.set_session(None, total_taps(shared));
	}
	let Reply { status, text: reply, request_id } = match result {
		Ok(reply) => reply,
		Err(error) => return fail(error),
	};
	if (200..300).contains(&status) {
		if let Some(id) = &request_id {
			online.remember_client_id(id);
		}
	}
	save_sample(shared.store.directory(), route, &reply);

	let envelope = match read_envelope(status, &reply) {
		Ok(envelope) => envelope,
		Err(error) => {
			let code = serde_json::from_str::<Value>(&reply).ok().and_then(|reply| reply["code"].as_i64());
			if route.authenticated && code.is_some_and(|code| AUTH_LOST_CODES.contains(&code)) {
				online.set_session(None, total_taps(shared));
			}
			return fail(error);
		}
	};

	let (token, data) = take_token(payload(&envelope));
	if route.token == TokenEffect::Store {
		match token {
			Some(token) => online.set_session(Some(token), total_taps(shared)),
			// A login that returns no token is not a login; stay as before.
			None if path == LOGIN_PATH => return fail("The server did not return a login token"),
			None => {}
		}
	}
	json!({ "ok": true, "data": data })
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn only_listed_routes_with_their_method_are_allowed() {
		assert!(find_route("POST", "api/frontend/chests/open").is_some());
		assert!(find_route("GET", "api/frontend/chests/open").is_none(), "wrong method");
		assert!(find_route("PUT", "api/frontend/user/me/appearance").is_some());
		assert!(find_route("PUT", "api/frontend/presets").is_some());
		assert!(find_route("DELETE", "api/frontend/presets").is_some());
		assert!(find_route("POST", "api/frontend/user/me/appearance").is_none(), "wrong method");
		assert!(find_route("POST", "api/auth/login").is_none(), "the passport login is only reachable through login.rs");
		assert!(find_route("POST", "api/frontend/chests/open/../../admin").is_none());
		assert!(find_route("POST", "https://example.com/api/frontend/chests/open").is_none());
		let mut seen = std::collections::HashSet::new();
		assert!(ROUTES.iter().all(|route| seen.insert((route.method, route.path))), "no duplicate routes");
	}

	#[test]
	fn the_envelope_is_read_like_the_original_client_did() {
		assert_eq!(read_envelope(200, r#"{"code":0,"data":{"a":1}}"#).unwrap()["data"]["a"], 1);
		assert!(read_envelope(200, r#"{"code":200}"#).is_ok());
		assert_eq!(read_envelope(200, r#"{"code":1001,"message":"bad code"}"#).unwrap_err(), "bad code (code 1001, HTTP 200)");
		assert_eq!(read_envelope(403, r#"{"code":403,"msg":"old field"}"#).unwrap_err(), "old field (code 403, HTTP 403)");
		assert_eq!(read_envelope(200, r#"{"code":7}"#).unwrap_err(), "Error code: 7 (HTTP 200)");
		assert_eq!(read_envelope(502, "<html>").unwrap_err(), "HTTP 502");
		let long = format!(r#"{{"code":1,"message":"{}"}}"#, "x".repeat(500));
		assert!(read_envelope(200, &long).unwrap_err().len() < 240, "a hostile message is bounded");
		let envelope = json!({ "code": 0, "token": "t" });
		assert_eq!(payload(&envelope), envelope, "no data: the whole reply, as the original client did");
	}

	#[test]
	fn request_ids_are_32_hex_digits_and_differ() {
		let (first, second) = (request_id(), request_id());
		assert_eq!(first.len(), 32);
		assert!(first.bytes().all(|byte| byte.is_ascii_hexdigit()));
		assert_ne!(first, second);
	}

	#[test]
	fn the_token_never_reaches_the_page() {
		let (token, data) = take_token(json!({ "token": "secret", "user": { "user_id": "1" } }));
		assert_eq!(token.as_deref(), Some("secret"));
		assert!(data.get("token").is_none());
		assert_eq!(data["user"]["user_id"], "1");
		assert_eq!(take_token(json!({ "token": "" })).0, None);
	}

	#[test]
	fn auth_and_token_routes_are_never_sampled_and_samples_are_private() {
		assert!(should_skip_sample(find_route("POST", "api/auth/uid-login").unwrap()));
		assert!(should_skip_sample(find_route("POST", "api/auth/uid-send-code").unwrap()));
		assert!(should_skip_sample(find_route("GET", "api/frontend/user/renew-token").unwrap()));
		let atlas = find_route("GET", "api/common/atlas").unwrap();
		assert!(!should_skip_sample(atlas));

		let directory = std::env::temp_dir().join(format!("wuwa-tappo-samples-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&directory);
		write_sample(&directory, atlas, "{}").unwrap();
		#[cfg(unix)]
		{
			use std::os::unix::fs::PermissionsExt;
			assert_eq!(std::fs::metadata(directory.join("online-samples")).unwrap().permissions().mode() & 0o077, 0);
			assert_eq!(
				std::fs::metadata(directory.join("online-samples/api_common_atlas.json")).unwrap().permissions().mode() & 0o077,
				0
			);
		}
		std::fs::remove_dir_all(&directory).unwrap();
	}
}
