//! The global cursor position on KDE Plasma (Wayland), for hover-fade and for dragging the pet.
//!
//! Wayland gives apps no global cursor position. KWin always knows it: while it is needed, a small
//! KWin script sends it to this app over D-Bus (`io.github.WuwaTappo`).
//!
//! - Hover-fade: it goes to the same cursor feed the X11 build polls for (`pet::feed_cursor`, which
//!   tells the page only when the cursor enters or leaves the pet): a click-through pet gets no
//!   pointer events, and WebKitGTK's `:hover` can stick.
//! - Dragging: the page only sees positions relative to the pet's own surface, which moves with the
//!   drag, so its deltas fall short and the pet trails the cursor. While dragging, the pet is put at
//!   its start position plus how far the cursor has moved since.
//!
//! Everything runs on Tauri's (Tokio) async runtime; nothing here blocks.

use crate::app::Shared;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use tauri::{AppHandle, Monitor};
use zbus::Connection;

const SERVICE: &str = "io.github.WuwaTappo";
const PATH: &str = "/Cursor";
const INTERFACE: &str = "io.github.WuwaTappo.Cursor";
const SCRIPT_NAME: &str = "wuwa-tappo-cursor";

static CONNECTION: OnceLock<Connection> = OnceLock::new();
/// Whether the KWin script should be (and, once the call went out, is) loaded.
static ACTIVE: AtomicBool = AtomicBool::new(false);
static DRAG: Mutex<Option<Drag>> = Mutex::new(None);
static LAST_POS: Mutex<Option<(f64, f64)>> = Mutex::new(None);

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum DragTarget {
	Pet,
	Remote(i64),
}

struct Drag {
	target: DragTarget,
	monitor: Option<Monitor>,
	size: (f64, f64),
	/// The cursor and the pet's top-left when the drag anchored.
	anchor: Option<((f64, f64), (f64, f64))>,
	/// True once pointer movement exceeded the click threshold and actually moved the pet.
	moved: bool,
	/// Last position computed during a remote pet drag, so end_drag can commit it.
	last_pos: Option<(f64, f64)>,
}

const DRAG_THRESHOLD: f64 = 4.0;

/// Sends the cursor at most once per frame (KWin reports every pointer motion). KWin only runs the
/// reply callback on success, so if the app was killed without unloading the script, the script
/// stops itself once a call has gone unanswered for a few seconds.
fn script() -> String {
	format!(
		r#"let waitingSince = 0
const timer = new QTimer()
timer.singleShot = true
timer.interval = 16
timer.timeout.connect(() => {{
	if (waitingSince && Date.now() - waitingSince > 3000) return workspace.cursorPosChanged.disconnect(moved)
	if (!waitingSince) waitingSince = Date.now()
	const cursor = workspace.cursorPos
	callDBus("{SERVICE}", "{PATH}", "{INTERFACE}", "Move", cursor.x + "," + cursor.y, () => {{ waitingSince = 0 }})
}})
function moved() {{
	if (!timer.active) timer.start()
}}
workspace.cursorPosChanged.connect(moved)
timer.start()
"#
	)
}

struct Cursor {
	app: AppHandle,
	shared: Shared,
}

#[zbus::interface(name = "io.github.WuwaTappo.Cursor")]
impl Cursor {
	/// The cursor in KWin's global logical coordinates, as "x,y".
	#[zbus(name = "Move")]
	fn moved(&self, position: &str) -> bool {
		if !ACTIVE.load(Ordering::Relaxed) {
			return true;
		}
		let Some((x, y)) = position.split_once(',').and_then(|(x, y)| Some((x.parse::<f64>().ok()?, y.parse::<f64>().ok()?)))
		else {
			return true;
		};
		*LAST_POS.lock().unwrap() = Some((x, y));
		if let Some(drag) = DRAG.lock().unwrap().as_mut() {
			match drag.anchor {
				None => {
					if drag.target == DragTarget::Pet {
						drag.anchor = super::wayland::origin().map(|origin| ((x, y), origin));
					}
					if std::env::var_os("WUWA_TAPPO_DEBUG").is_some() {
						eprintln!("kwin_cursor: drag anchor = {:?}", drag.anchor);
					}
				}
				Some(((press_x, press_y), (left, top))) => {
					if !drag.moved && (x - press_x).abs() + (y - press_y).abs() < DRAG_THRESHOLD {
						// Ignore tiny jitter during a normal click.
					} else {
						drag.moved = true;
						let target_pos = (left + x - press_x, top + y - press_y);
						drag.last_pos = Some(target_pos);
						match drag.target {
							DragTarget::Pet => {
								if let Some(monitor) = &drag.monitor {
									super::wayland::move_to(&self.app, monitor, drag.size, target_pos);
								}
							}
							DragTarget::Remote(member_id) => {
								crate::online::room_move_member(&self.app, &self.shared, member_id, target_pos.0, target_pos.1, false);
							}
						}
					}
				}
			}
		}
		// The pet's top-left in the same logical coordinates, kept current while it is dragged.
		let Some((left, top)) = super::wayland::origin() else { return true };
		crate::window::pet::feed_cursor(&self.app, &self.shared, x - left, y - top);
		// The reply tells the script the app is still alive.
		true
	}
}

/// Whether this is a KDE Plasma session (where KWin scripting exists).
pub fn available() -> bool {
	std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|desktop| desktop.to_uppercase().contains("KDE"))
}

/// Publishes the D-Bus service the script talks to. A no-op outside KDE.
pub fn start(app: &AppHandle, shared: &Shared) {
	if !available() {
		return;
	}
	let cursor = Cursor { app: app.clone(), shared: shared.clone() };
	tauri::async_runtime::spawn(async move {
		let built = async {
			zbus::connection::Builder::session()?.name(SERVICE)?.serve_at(PATH, cursor)?.build().await
		}
		.await;
		match built {
			Ok(connection) => {
				let _ = CONNECTION.set(connection.clone());
				// A crash may have left the script loaded by a previous run.
				let _ = unload_script(&connection).await;
				if ACTIVE.load(Ordering::Relaxed) {
					let _ = load_script(&connection).await;
				}
			}
			Err(error) => eprintln!("hover-fade: D-Bus service unavailable ({error})"),
		}
	});
}

async fn kwin(connection: &Connection, path: &str, interface: &str, method: &str, body: &(impl serde::Serialize + zbus::zvariant::DynamicType)) -> zbus::Result<zbus::Message> {
	connection.call_method(Some("org.kde.KWin"), path, Some(interface), method, body).await
}

/// Writes the KWin script into a verified owner-only (`0700`) directory with mode `0600` using
/// atomic rename so another local user cannot plant or swap the file.
fn write_private_script(base: &std::path::Path, content: &str) -> std::io::Result<std::path::PathBuf> {
	use std::io::Write;
	use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};

	let directory = base.join("wuwa-tappo");
	std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&directory)?;
	let meta = std::fs::symlink_metadata(&directory)?;
	let uid = super::input_access::user_id()
		.ok_or_else(|| std::io::Error::new(std::io::ErrorKind::PermissionDenied, "unknown user id"))?;
	if !meta.is_dir() || meta.uid() != uid || (meta.permissions().mode() & 0o022 != 0) {
		return Err(std::io::Error::new(
			std::io::ErrorKind::PermissionDenied,
			"script directory is not private to this user",
		));
	}

	let target = directory.join(format!("{SCRIPT_NAME}.js"));
	let tmp = directory.join(format!("{SCRIPT_NAME}.{}.tmp", std::process::id()));
	let _ = std::fs::remove_file(&tmp);
	let mut file = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&tmp)?;
	file.write_all(content.as_bytes())?;
	file.sync_all()?;
	std::fs::rename(&tmp, &target)?;
	Ok(target)
}

async fn load_script(connection: &Connection) -> zbus::Result<()> {
	// KWin reads the file itself, so it lives in the user's private runtime or cache directory
	// (never shared `/tmp`). Unload any stale script first so there is no async gap between
	// writing the script and handing its path to KWin.
	unload_script(connection).await?;
	let base = dirs::runtime_dir()
		.or_else(dirs::cache_dir)
		.ok_or_else(|| zbus::Error::Failure("no private runtime or cache directory available".into()))?;
	let file = write_private_script(&base, &script()).map_err(|error| zbus::Error::Failure(error.to_string()))?;
	let reply = kwin(connection, "/Scripting", "org.kde.kwin.Scripting", "loadScript", &(file.to_string_lossy().as_ref(), SCRIPT_NAME)).await?;
	let id: i32 = reply.body().deserialize()?;
	if id < 0 {
		return Err(zbus::Error::Failure("KWin refused the script".into()));
	}
	kwin(connection, &format!("/Scripting/Script{id}"), "org.kde.kwin.Script", "run", &()).await?;
	Ok(())
}

async fn unload_script(connection: &Connection) -> zbus::Result<()> {
	kwin(connection, "/Scripting", "org.kde.kwin.Scripting", "unloadScript", &(SCRIPT_NAME,)).await?;
	Ok(())
}

/// Most recent global cursor position reported by KWin, in logical pixels.
pub fn last_pos() -> Option<(f64, f64)> {
	*LAST_POS.lock().unwrap()
}

/// Starts following the cursor for a drag; until its first position arrives, the caller moves the
/// pet itself. Returns true once the cursor drives the drag (the caller then ignores its deltas).
pub fn drag(monitor: Monitor, size: (f64, f64)) -> bool {
	if CONNECTION.get().is_none() {
		return false;
	}
	let mut drag = DRAG.lock().unwrap();
	if let Some(drag) = drag.as_ref() {
		return drag.anchor.is_some();
	}
	let anchor = (*LAST_POS.lock().unwrap()).zip(super::wayland::origin());
	*drag = Some(Drag { target: DragTarget::Pet, monitor: Some(monitor), size, anchor, moved: false, last_pos: None });
	drop(drag);
	set_active(true);
	anchor.is_some()
}

/// Starts dragging a specific remote player's pet by its member id from its current monitor-local position.
pub fn drag_remote(member_id: i64, origin: (f64, f64)) -> bool {
	if CONNECTION.get().is_none() {
		return false;
	}
	let mut drag = DRAG.lock().unwrap();
	if drag.is_some() {
		return true;
	}
	let Some(cursor) = *LAST_POS.lock().unwrap() else { return false };
	*drag = Some(Drag {
		target: DragTarget::Remote(member_id),
		monitor: None,
		size: (0.0, 0.0),
		anchor: Some((cursor, origin)),
		moved: false,
		last_pos: Some(origin),
	});
	drop(drag);
	set_active(true);
	true
}

/// Ends a drag; returns the dragged target and final position if it actually moved.
pub fn end_drag() -> Option<(DragTarget, Option<(f64, f64)>)> {
	DRAG.lock().unwrap().take().filter(|drag| drag.moved).map(|drag| (drag.target, drag.last_pos))
}

pub fn dragging() -> bool {
	DRAG.lock().unwrap().is_some()
}

/// Loads or unloads the script when it starts or stops being needed. Cheap to call often.
pub fn set_active(active: bool) {
	if ACTIVE.swap(active, Ordering::Relaxed) == active {
		return;
	}
	let Some(connection) = CONNECTION.get().cloned() else { return };
	tauri::async_runtime::spawn(async move {
		let result = if active { load_script(&connection).await } else { unload_script(&connection).await };
		if let Err(error) = result {
			eprintln!("hover-fade: KWin script {} failed ({error})", if active { "load" } else { "unload" });
		}
	});
}

/// Removes the script on quit; KWin would otherwise keep it until it restarts.
pub fn stop() {
	if !ACTIVE.swap(false, Ordering::Relaxed) {
		return;
	}
	if let Some(connection) = CONNECTION.get().cloned() {
		let _ = tauri::async_runtime::block_on(unload_script(&connection));
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use std::os::unix::fs::PermissionsExt;

	#[test]
	fn private_script_rejects_shared_directory_and_enforces_0600() {
		let root = std::env::temp_dir().join(format!("wuwa-tappo-kwin-test-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&root);
		std::fs::create_dir_all(&root).unwrap();

		let path = write_private_script(&root, "console.log(1);").unwrap();
		assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o077, 0);
		assert_eq!(std::fs::metadata(path.parent().unwrap()).unwrap().permissions().mode() & 0o077, 0);

		std::fs::set_permissions(path.parent().unwrap(), std::fs::Permissions::from_mode(0o777)).unwrap();
		assert!(write_private_script(&root, "console.log(2);").is_err(), "world-writable dir must be refused");

		std::fs::remove_dir_all(&root).unwrap();
	}
}
