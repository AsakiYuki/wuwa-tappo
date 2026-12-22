// Hides the console window on Windows release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! Wuwa Tappo: desktop companion and studio.
//!
//! Module tree rooted here:
//! - `app`:      core state, QuickJS backend, IPC commands, save persistence, the game's images
//! - `window`:   pet, studio, always-on-top overlay, and system tray
//! - `input`:    global keyboard/mouse/gamepad listeners and key mapping
//! - `online`:   Kuro HTTP client, browser login, desktop chests, multiplayer room
//! - `platform`: autostart and Linux Wayland/KWin/SNI integrations

mod app;
mod input;
mod online;
mod platform;
mod window;

use app::{assets, commands, save_now, setting_bool, Core, Shared};
use platform::autostart;
#[cfg(target_os = "linux")]
use platform::linux::{kwin_cursor, wayland};
use serde_json::json;
use tauri::{AppHandle, Manager, RunEvent};
use window::{overlay, pet, studio, tray};

/// Receives `wuwa-buddy://` links: the one that launched this copy, and later ones (macOS delivers
/// them as events; Windows and Linux start a second copy, which the single-instance plugin forwards).
fn register_login_links(app: &AppHandle, shared: &Shared) {
	use tauri_plugin_deep_link::DeepLinkExt;
	let links = app.deep_link();
	// Windows and Linux installs register the scheme themselves; this also covers a build run from source.
	#[cfg(any(windows, target_os = "linux"))]
	if let Err(error) = links.register(online::LOGIN_SCHEME) {
		eprintln!("online: could not register the {} link: {error}", online::LOGIN_SCHEME);
	}
	let (handle, state) = (app.clone(), shared.clone());
	links.on_open_url(move |event| {
		for url in event.urls() {
			online::handle_login_url(&handle, &state, url.as_str());
		}
	});
	if let Ok(Some(urls)) = links.get_current() {
		for url in urls {
			online::handle_login_url(app, shared, url.as_str());
		}
	}
}

fn setup(app: &mut tauri::App) -> Result<(), Box<dyn std::error::Error>> {
	#[cfg(target_os = "linux")]
	wayland::detect();
	// macOS: a menu-bar app, like the pet's skip_taskbar elsewhere: no Dock icon and no app
	// menu; the tray opens the studio.
	#[cfg(target_os = "macos")]
	app.set_activation_policy(tauri::ActivationPolicy::Accessory);

	let shared = Core::init()?;
	// Keep the login entry pointing at this copy of the app (it may have moved or updated).
	autostart::refresh(setting_bool(&shared.state.lock().unwrap().settings, "autoStart", false));
	app.manage(shared.clone());

	let handle = app.handle().clone();
	save_now(&handle, &shared);
	pet::create(&handle, &shared)?;
	overlay::start(&handle, &shared);
	tray::create(&handle, &shared)?;
	input::start(&handle, &shared);
	online::start_chests(&handle, &shared);
	online::room_auto_connect(&handle, &shared);

	// A fresh profile opens the studio, and so do missing images: it offers the download.
	let state = shared.backend.lock().unwrap().state();
	let first_run =
		state["draws"] == json!(0) && state["presets"].as_array().is_none_or(|presets| presets.is_empty());
	if first_run || !assets::complete() || std::env::args().any(|argument| argument == "--studio") {
		studio::show(&handle, &shared, None);
	}
	pet::start_cursor_feed(&handle, &shared);
	register_login_links(&handle, &shared);
	Ok(())
}

fn main() {
	let app = tauri::Builder::default()
		// Must be the first plugin. A second launch brings this one's pet and studio forward
		// instead of running a second copy that would overwrite the same save.
		.plugin(tauri_plugin_single_instance::init(|app, args, _cwd| {
			if let Some(shared) = app.try_state::<Shared>() {
				let shared = shared.inner().clone();
				// A login callback also arrives as an argument of the second launch (Windows, Linux).
				if let Some(url) = args.iter().find(|argument| argument.starts_with(online::LOGIN_SCHEME)) {
					online::handle_login_url(app, &shared, url);
					return;
				}
				pet::show(app);
				studio::show(app, &shared, None);
			}
		}))
		.plugin(tauri_plugin_deep_link::init())
		.plugin(tauri_plugin_dialog::init())
		.register_asynchronous_uri_scheme_protocol(assets::SCHEME, |_, request, responder| {
			tauri::async_runtime::spawn_blocking(move || responder.respond(assets::serve(request.uri().path())));
		})
		.invoke_handler(tauri::generate_handler![
			commands::init,
			commands::command,
			online::online_request,
			online::online_status,
			online::online_login_start,
			online::online_login_choose,
			online::online_login_switch,
			online::online_login_cancel,
			online::online_room_connect,
			online::online_room_leave,
			online::online_room_changed,
			online::online_room_show_member,
			online::online_room_snapshot,
			online::online_room_looks,
			online::online_room_member,
			online::online_room_move_member,
			pet::begin_pet_drag,
			pet::move_pet,
			pet::end_pet_drag,
			pet::set_hover_area,
			studio::resize_studio_edge
		])
		.setup(setup)
		.build(tauri::generate_context!())
		.expect("error while building Wuwa Tappo");

	app.run(|app, event| {
		// Closing the studio does not quit: the app keeps running until "Exit".
		if let RunEvent::ExitRequested { code: None, api, .. } = &event {
			api.prevent_exit();
		}
		if let RunEvent::Exit = event {
			#[cfg(target_os = "linux")]
			kwin_cursor::stop();
			// Tell the room goodbye first, so the others see this user go offline right away.
			online::room_shutdown();
			if let Some(shared) = app.try_state::<Shared>() {
				save_now(app, &shared);
			}
		}
	});
}
