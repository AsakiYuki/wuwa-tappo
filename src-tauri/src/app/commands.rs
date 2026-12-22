//! The pages' IPC: `petAPI.init()` and every `petAPI.command(name, argument)`.

use crate::app::{
	assets, broadcast_state, refresh_cache, save_now, setting_bool, settings, status, Shared, CATALOG_JSON, PET_LABEL, SAVE_FAILED,
	STUDIO_LABEL,
};
use crate::input;
use crate::platform::{autostart, exec};
use crate::window::{pet, studio};
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter};
use tauri_plugin_dialog::DialogExt;

/// The pet window may only open the studio, play emotes, report clicks, randomize its outfit and use its two chests.
const PET_COMMANDS: [&str; 6] = ["tap", "emote", "open", "chest", "chest-clock", "random-outfit"];
/// Saves are ~30 KB; anything far larger is not one, and is not read into memory.
const MAX_IMPORT_BYTES: u64 = 8 * 1024 * 1024;

#[tauri::command]
pub(crate) fn init(app: AppHandle, window: tauri::Window, shared: tauri::State<Shared>) -> Value {
	// Parsed per call (once per page load) rather than kept: the catalog is only needed here.
	let catalog: Value = serde_json::from_str(CATALOG_JSON).expect("catalog.json is valid JSON");
	// The room overlay draws other players' data and only needs the static catalog items.
	if window.label() == crate::online::ROOM_LABEL {
		return json!({ "items": catalog["items"] });
	}
	if window.label() != STUDIO_LABEL && window.label() != PET_LABEL {
		return Value::Null;
	}
	let monitors: Vec<Value> = app
		.available_monitors()
		.unwrap_or_default()
		.iter()
		.enumerate()
		.map(|(index, monitor)| {
			let size = monitor.size();
			json!({ "id": index, "label": format!("Screen {} · {}×{}", index + 1, size.width, size.height) })
		})
		.collect();
	let state = shared.backend.lock().unwrap().state();
	json!({
		"state": state,
		"items": catalog["items"],
		"filters": catalog["filters"],
		"monitors": monitors,
		"status": status(&shared),
	})
}

/// Every `petAPI.command(name, argument)` call, from either window.
#[tauri::command]
pub(crate) async fn command(
	app: AppHandle,
	window: tauri::Window,
	shared: tauri::State<'_, Shared>,
	name: String,
	argument: Value,
) -> Result<Value, ()> {
	let shared = shared.inner().clone();
	// Explicit allowlist by window label: studio gets all commands, pet gets only PET_COMMANDS,
	// and every other window (including the room overlay) is denied.
	let allowed = match window.label() {
		STUDIO_LABEL => true,
		PET_LABEL => PET_COMMANDS.contains(&name.as_str()),
		_ => false,
	};
	if !allowed {
		return Ok(json!({ "ok": false, "error": "Command not allowed from this window" }));
	}
	if name == "chest-clock" {
		return Ok(json!({ "ok": true, "result": crate::online::chest_clock(&shared) }));
	}
	if name == "chest" {
		let side = argument.as_str().unwrap_or("").to_string();
		let (app, shared) = (app.clone(), shared.clone());
		let result = tauri::async_runtime::spawn_blocking(move || crate::online::chest_open(&app, &shared, &side))
			.await
			.unwrap_or_else(|_| Err("The request failed".to_string()));
		return Ok(match result {
			Ok(result) => json!({ "ok": true, "result": result }),
			Err(error) => json!({ "ok": false, "error": error }),
		});
	}
	if let Some(result) = action_command(&app, &shared, &name, &argument) {
		return Ok(match result {
			Ok(result) => json!({ "ok": true, "result": result }),
			Err(error) => json!({ "ok": false, "error": error }),
		});
	}

	let argument = if name == "import-data" {
		let chosen = app.dialog().file().set_title("Import Wuwa Tappo Data").add_filter("JSON", &["json"]).blocking_pick_file();
		let Some(path) = chosen.and_then(|path| path.into_path().ok()) else {
			return Ok(json!({ "ok": true, "result": "cancelled" }));
		};
		let not_a_save = || Ok(json!({ "ok": false, "error": "This file is not a valid Wuwa Tappo save" }));
		if std::fs::metadata(&path).map_or(true, |metadata| metadata.len() > MAX_IMPORT_BYTES) {
			return not_a_save();
		}
		match std::fs::read_to_string(path) {
			Ok(text) => Value::String(text),
			Err(_) => return not_a_save(),
		}
	} else {
		argument
	};
	let pending = (name == "import-data").then(|| crate::online::pending_clicks(&shared));
	let reply = shared.backend.lock().unwrap().command(&name, &argument);
	let reply = finish_state_command(&app, &shared, &name, &reply);
	if let Some(pending) = pending {
		crate::online::keep_pending(&shared, pending);
	}
	Ok(reply)
}

/// Commands that only act on windows or the OS; `None` means `name` changes the collection instead.
fn action_command(app: &AppHandle, shared: &Shared, name: &str, argument: &Value) -> Option<Result<Value, String>> {
	let done = Some(Ok(Value::Null));
	match name {
		"open" => {
			studio::show(app, shared, argument.as_str().map(String::from));
			done
		}
		"hide" => {
			studio::close(app);
			done
		}
		"window" => {
			studio::resize(app, shared, argument.as_str().unwrap_or(""));
			done
		}
		"emote" => {
			let id = argument.as_str().unwrap_or("");
			if !shared.backend.lock().unwrap().can_play_emote(id) {
				return Some(Err("Emote not owned".into()));
			}
			let _ = app.emit_to(PET_LABEL, "emote", id);
			crate::online::room_emote(shared, id);
			done
		}
		"recenter" => {
			pet::reset(app, shared);
			done
		}
		// Clicking the pet counts as a tap only when no global hook already reported the click.
		"tap" => {
			if !input::hook_status(shared).contains("connected") {
				input::handle(app, shared, "MouseLeft".into(), true, "left");
				input::handle(app, shared, "MouseLeft".into(), false, "left");
			}
			done
		}
		"folder" => {
			exec::open_folder(shared.store.directory());
			done
		}
		"assets-status" => Some(Ok(assets::status())),
		"assets-download" => Some(assets::download(app).map(|()| Value::Null)),
		"open-legal" => {
			let url = match argument.as_str().unwrap_or("") {
				"agreement" => "https://sdk.kurogames.com/p/agreement_public.html",
				"privacy" => "https://sdk.kurogames.com/p/personal_privacy.html",
				_ => return Some(Err("Unknown legal document".into())),
			};
			Some(exec::open_url(url).map(|()| Value::Null))
		}
		"quit" => {
			// The save is flushed on RunEvent::Exit.
			app.exit(0);
			done
		}
		"export-data" => {
			let target = app
				.dialog()
				.file()
				.set_title("Export Wuwa Tappo Data")
				.set_file_name("wuwa-tappo-data.json")
				.set_directory(dirs::download_dir().unwrap_or_default())
				.add_filter("JSON", &["json"])
				.blocking_save_file();
			let Some(path) = target.and_then(|path| path.into_path().ok()) else {
				return Some(Ok(json!("cancelled")));
			};
			let content = shared.backend.lock().unwrap().save_json();
			Some(std::fs::write(path, content).map(|_| json!("exported")).map_err(|error| error.to_string()))
		}
		_ => None,
	}
}

/// After a collection command: save, sync every window and apply what changed.
fn finish_state_command(app: &AppHandle, shared: &Shared, name: &str, reply: &Value) -> Value {
	if reply["ok"] != json!(true) {
		return reply.clone();
	}
	let mut autostart_error = None;
	match name {
		"settings" => {
			let previous = reply.get("previousSettings");
			autostart_error = sync_autostart(shared, previous.map(|previous| setting_bool(previous, "autoStart", false)));
			refresh_cache(shared);
			pet::apply_settings(app, shared, previous);
			if previous.is_some_and(|prev| prev["onlineMode"] != settings(shared)["onlineMode"]) {
				studio::redraw(app);
			}
		}
		// A reset turns auto-start off; an import keeps the current choice. Either way the entry is
		// brought in line with the setting.
		"import-data" | "reset-data" => {
			autostart_error = sync_autostart(shared, None);
			refresh_cache(shared);
			pet::apply_settings(app, shared, None);
			pet::place(app, shared, name == "reset-data");
		}
		"random-outfit" => {
			let result = &reply["result"];
			if result["changed"] == json!(true) {
				let character = result["characterAssetId"].as_i64().unwrap_or(0);
				let accessory = result["accessoryAssetId"].as_i64().unwrap_or(0);
				let emotes = result["emoteAssetIds"]
					.as_array()
					.map(|list| list.iter().filter_map(|v| v.as_i64()).collect::<Vec<_>>())
					.unwrap_or_default();
				if character > 0 {
					let shared = shared.clone();
					tauri::async_runtime::spawn_blocking(move || {
						crate::online::sync_appearance(&shared, character, accessory, emotes);
					});
				}
			}
		}
		_ => {}
	}
	let saved = save_now(app, shared);
	broadcast_state(app, &refresh_cache(shared));
	let warning = match (autostart_error, saved) {
		(Some(error), _) => error,
		(None, false) => SAVE_FAILED.to_string(),
		(None, true) => String::new(),
	};
	json!({ "ok": true, "result": reply["result"], "warning": warning })
}

/// Registers or removes the login entry to match the "autoStart" setting. `previous` is the value
/// before the change, when known; nothing is touched if it did not change. If the OS refuses, the
/// setting goes back to `previous` (so the switch shows what is really registered) and the error
/// is returned for the page to show.
fn sync_autostart(shared: &Shared, previous: Option<bool>) -> Option<String> {
	let enabled = setting_bool(&shared.backend.lock().unwrap().state()["settings"], "autoStart", false);
	if previous == Some(enabled) {
		return None;
	}
	let error = autostart::set(enabled).err()?;
	eprintln!("autostart: {error}");
	if let Some(previous) = previous {
		let _ = shared.backend.lock().unwrap().command("settings", &json!({ "autoStart": previous }));
	}
	Some(format!("Could not change Launch at Startup: {error}"))
}

/// Changes a boolean setting (from the tray), saves it and syncs every window.
pub(crate) fn toggle_setting(app: &AppHandle, shared: &Shared, key: &str) {
	let enabled = !setting_bool(&settings(shared), key, key != "passthrough");
	let reply = shared.backend.lock().unwrap().command("settings", &json!({ key: enabled }));
	finish_state_command(app, shared, "settings", &reply);
}
