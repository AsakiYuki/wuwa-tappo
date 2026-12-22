//! The studio window (collection, atlas, chests, synthesis, presets, settings): frameless, created
//! on demand and destroyed when closed.
//!
//! Closing destroys it rather than hiding it: its WebView runs in a web process of its own, which
//! keeps every image the studio decoded (hundreds of MB once the atlas was scrolled through) for as
//! long as it lives. Reopening loads the page again, which takes a moment.

use crate::app::{is_app_url, page_scripts, pointer_delta, wayland_session, window, Shared, STUDIO_LABEL};
use std::time::Duration;
use tauri::webview::PageLoadEvent;
use tauri::{AppHandle, Emitter, LogicalSize, Manager, PhysicalPosition, PhysicalSize, WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent};

const SIZE: (f64, f64) = (1100.0, 756.0);
const MIN_SIZE: (f64, f64) = (680.0, 468.0);
/// The page is laid out at `SIZE` and scaled to fit, so the window keeps that shape: any other would leave
/// transparent margins between the panel and the window's edges.
const RATIO: f64 = SIZE.0 / SIZE.1;
const ZOOM_STEP: f64 = 1.1;
/// Delay before navigating a studio that has just loaded.
const NAVIGATE_AFTER_LOAD: Duration = Duration::from_millis(300);

type Bounds = (PhysicalPosition<i32>, PhysicalSize<u32>);

/// What the app tracks about the studio window; reset when it is destroyed.
#[derive(Default)]
pub(crate) struct StudioState {
	loaded: bool,
	/// A page the studio should open once it has loaded.
	pending_page: Option<String>,
	/// Bounds to restore when "maximize" is toggled off.
	restore: Option<Bounds>,
}

/// Clamps studio bounds to the minimum size and keeps the window on its screen.
fn fit(monitor: &tauri::Monitor, (position, size): Bounds) -> Bounds {
	let area = monitor.work_area();
	let scale = monitor.scale_factor();
	let (area_width, area_height) = (area.size.width as f64, area.size.height as f64);
	let min_width = (MIN_SIZE.0 * scale).min(area_width);
	let min_height = (MIN_SIZE.1 * scale).min(area_height);
	let width = (size.width as f64).min(area_width).max(min_width).round();
	let height = (size.height as f64).min(area_height).max(min_height).round();
	let x = (position.x as f64).min(area.position.x as f64 + area_width - width).max(area.position.x as f64);
	let y = (position.y as f64).min(area.position.y as f64 + area_height - height).max(area.position.y as f64);
	(PhysicalPosition::new(x.round() as i32, y.round() as i32), PhysicalSize::new(width as u32, height as u32))
}

/// The studio-shaped size closest to `width`, between the minimum size and what fits in `area`.
fn proportional(width: f64, scale: f64, area: PhysicalSize<u32>) -> PhysicalSize<u32> {
	let max = (area.width as f64).min(area.height as f64 * RATIO);
	let width = width.min(max).max((MIN_SIZE.0 * scale).min(max));
	PhysicalSize::new(width.round() as u32, (width / RATIO).round() as u32)
}

/// Bounds after dragging `edge` by a pointer delta. A side edge or corner follows the pointer's x, the top
/// and bottom edges its y; the opposite side stays where it is.
fn dragged((position, size): Bounds, edge: &str, dx: i32, dy: i32, scale: f64, area: PhysicalSize<u32>) -> Bounds {
	let (width, height, dx, dy) = (size.width as f64, size.height as f64, f64::from(dx), f64::from(dy));
	let wanted = if edge.contains('e') {
		width + dx
	} else if edge.contains('w') {
		width - dx
	} else if edge.contains('s') {
		(height + dy) * RATIO
	} else {
		(height - dy) * RATIO
	};
	let new = proportional(wanted, scale, area);
	let mut position = position;
	if edge.contains('w') {
		position.x = position.x.saturating_add(size.width as i32 - new.width as i32);
	}
	if edge.contains('n') {
		position.y = position.y.saturating_add(size.height as i32 - new.height as i32);
	}
	(position, new)
}

/// The size to use when the compositor, resizing a window that was `start`, asks for `asked`: the dimension
/// being dragged decides, and for a corner the one that makes the window larger.
#[cfg(target_os = "linux")]
fn reshaped(asked: (i32, i32), start: (i32, i32)) -> (i32, i32) {
	let (width, from_height) = (f64::from(asked.0), f64::from(asked.1) * RATIO);
	let width = if asked.1 == start.1 {
		width
	} else if asked.0 == start.0 {
		from_height
	} else {
		width.max(from_height)
	}
	.max(MIN_SIZE.0);
	(width.round() as i32, (width / RATIO).round() as i32)
}

/// Wayland: the compositor drags the edges and knows no aspect ratio, so each size it asks for is corrected
/// before GTK lays the window out. Maximized and tiled windows keep the size they are given.
#[cfg(target_os = "linux")]
fn keep_shape(studio: &WebviewWindow) {
	use gtk::gdk::{EventType, WindowState};
	use gtk::glib::Propagation;
	use gtk::prelude::*;
	use std::{cell::Cell, rc::Rc};

	let _ = studio.with_webview(|webview| {
		let webview = webview.inner();
		let Some(studio) = webview.toplevel().and_then(|toplevel| toplevel.downcast::<gtk::Window>().ok()) else { return };
		let start = Rc::new(Cell::new(studio.size()));
		let (pressed, toplevel) = (start.clone(), studio.clone());
		// Presses reach the WebView, not the window. "event" comes before Tauri's own edge handler takes them.
		webview.connect_event(move |_, event| {
			if matches!(event.event_type(), EventType::ButtonPress | EventType::TouchBegin) {
				pressed.set(toplevel.size());
			}
			Propagation::Proceed
		});
		let wanted = Rc::new(Cell::new(start.get()));
		studio.connect_configure_event(move |studio, event| {
			let (width, height) = event.size();
			let asked = (width as i32, height as i32);
			let fixed = WindowState::MAXIMIZED | WindowState::FULLSCREEN | WindowState::TILED;
			let free = studio.window().is_some_and(|window| !window.state().intersects(fixed));
			let size = reshaped(asked, start.get());
			// One pixel off is rounding.
			if free && ((size.0 - asked.0).abs() > 1 || (size.1 - asked.1).abs() > 1) {
				studio.resize(size.0, size.1);
				// When the drag ends the compositor asks for its own size once more, and GTK drops a resize equal
				// to its previous one: then the window itself has to be told.
				wanted.set(size);
				let (studio, wanted) = (studio.clone(), wanted.clone());
				gtk::glib::idle_add_local_once(move || {
					if let Some(window) = studio.window().filter(|_| wanted.get() == size && studio.size() != size) {
						window.resize(size.0, size.1);
					}
				});
			}
			false
		});
	});
}

fn bounds(studio: &WebviewWindow) -> Option<(tauri::Monitor, Bounds)> {
	// Wayland does not always tell which screen a window is on.
	let monitor = studio.current_monitor().ok().flatten().or_else(|| studio.primary_monitor().ok().flatten())?;
	Some((monitor, (studio.outer_position().ok()?, studio.outer_size().ok()?)))
}

fn set_bounds(window: &WebviewWindow, (position, size): Bounds) {
	let _ = window.set_size(size);
	let _ = window.set_position(position);
}

fn navigate(app: &AppHandle, page: String) {
	let _ = app.emit_to(STUDIO_LABEL, "page", page);
}

/// Shows the studio, creating it if needed. Opens `page` if given.
pub(crate) fn show(app: &AppHandle, shared: &Shared, page: Option<String>) {
	if let Some(studio) = window(app, STUDIO_LABEL) {
		let _ = studio.unminimize();
		if let Some((monitor, bounds)) = bounds(&studio) {
			set_bounds(&studio, fit(&monitor, bounds));
		}
		let _ = studio.show();
		let _ = studio.set_focus();
		let loaded = {
			let mut state = shared.state.lock().unwrap();
			if !state.studio.loaded && page.is_some() {
				state.studio.pending_page = page.clone();
			}
			state.studio.loaded
		};
		if let (true, Some(page)) = (loaded, page) {
			navigate(app, page);
		}
		return;
	}

	shared.state.lock().unwrap().studio.pending_page = page;
	let area = app
		.primary_monitor()
		.ok()
		.flatten()
		.map(|monitor| monitor.work_area().size.to_logical::<f64>(monitor.scale_factor()))
		.unwrap_or(LogicalSize::new(SIZE.0, SIZE.1));
	let page_shared = shared.clone();
	let built = WebviewWindowBuilder::new(app, STUDIO_LABEL, WebviewUrl::App("web/studio.html".into()))
		.title("Wuwa Tappo · Studio & Collection")
		.inner_size(SIZE.0.min(area.width - 50.0), SIZE.1.min(area.height - 50.0))
		.min_inner_size(MIN_SIZE.0.min(area.width), MIN_SIZE.1.min(area.height))
		.center()
		.decorations(false)
		.transparent(true)
		// No native shadow: on Windows an undecorated window gets a DWM shadow and border drawn around
		// its whole rectangle, which shows as a grey outline around the page's rounded corners.
		.shadow(false)
		// Windows and macOS would also resize it freely by its outermost pixels; the page's edge handles, which
		// keep its shape, work without this.
		.resizable(cfg!(target_os = "linux"))
		.accept_first_mouse(true)
		// Shown right away: it is transparent, so nothing shows before the page paints. A window
		// created hidden keeps a stale 1×1 size and position in Tauri on Linux/X11, which breaks
		// maximize/restore and the zoom buttons.
		.initialization_script(page_scripts())
		.on_navigation(|url| is_app_url(url))
		.on_new_window(|_, _| tauri::webview::NewWindowResponse::Deny)
		.on_page_load(move |studio, payload| {
			if payload.event() != PageLoadEvent::Finished {
				return;
			}
			let page = {
				let mut state = page_shared.state.lock().unwrap();
				state.studio.loaded = true;
				state.studio.pending_page.take()
			};
			let _ = studio.set_focus();
			if let Some(page) = page {
				let app = studio.app_handle().clone();
				std::thread::spawn(move || {
					std::thread::sleep(NAVIGATE_AFTER_LOAD);
					navigate(&app, page);
				});
			}
		})
		.build();
	match built {
		Ok(studio) => {
			#[cfg(target_os = "linux")]
			if wayland_session() {
				keep_shape(&studio);
			}
			let shared = shared.clone();
			studio.on_window_event(move |event| {
				if let WindowEvent::Destroyed = event {
					shared.state.lock().unwrap().studio = StudioState::default();
				}
			});
		}
		Err(error) => eprintln!("studio: {error}"),
	}
}

/// Closes the studio, freeing its web process; the app keeps running.
/// Requests a full GTK redraw of the studio window on Linux (clears stale damage rects on Wayland).
pub(crate) fn redraw(app: &AppHandle) {
	#[cfg(target_os = "linux")]
	{
		let handle = app.clone();
		let _ = app.run_on_main_thread(move || {
			if let Some(studio) = window(&handle, STUDIO_LABEL) {
				if let Ok(gtk_window) = studio.gtk_window() {
					gtk::prelude::WidgetExt::queue_draw(&gtk_window);
				}
			}
		});
	}
	#[cfg(not(target_os = "linux"))]
	let _ = app;
}

pub(crate) fn close(app: &AppHandle) {
	if let Some(studio) = window(app, STUDIO_LABEL) {
		let _ = studio.destroy();
	}
}

/// The studio's own title-bar buttons: minimize, maximize/restore, smaller, larger.
pub(crate) fn resize(app: &AppHandle, shared: &Shared, action: &str) {
	let Some(studio) = window(app, STUDIO_LABEL) else { return };
	let Some((monitor, (position, size))) = bounds(&studio) else { return };
	match action {
		"minimize" => {
			let _ = studio.minimize();
		}
		// Wayland windows cannot place themselves, so the compositor maximizes and restores.
		"maximize" if wayland_session() => {
			let _ = if studio.is_maximized().unwrap_or(false) { studio.unmaximize() } else { studio.maximize() };
		}
		"maximize" => {
			let restore = shared.state.lock().unwrap().studio.restore.take();
			match restore {
				Some(bounds) => set_bounds(&studio, fit(&monitor, bounds)),
				None => {
					shared.state.lock().unwrap().studio.restore = Some((position, size));
					let area = monitor.work_area();
					set_bounds(&studio, (area.position, area.size));
				}
			}
		}
		"smaller" | "larger" => {
			let factor = if action == "larger" { ZOOM_STEP } else { 1.0 / ZOOM_STEP };
			shared.state.lock().unwrap().studio.restore = None;
			let size = proportional(size.width as f64 * factor, monitor.scale_factor(), monitor.work_area().size);
			set_bounds(&studio, fit(&monitor, (position, size)));
		}
		_ => {}
	}
}

/// The studio is frameless; its edge handles report pointer deltas in CSS pixels.
#[tauri::command]
pub(crate) fn resize_studio_edge(
	app: AppHandle,
	sender: tauri::Window,
	shared: tauri::State<Shared>,
	edge: String,
	dx: f64,
	dy: f64,
) {
	if sender.label() != STUDIO_LABEL {
		return;
	}
	let Some(studio) = window(&app, STUDIO_LABEL) else { return };
	let (Some((monitor, (position, size))), Ok(scale)) = (bounds(&studio), studio.scale_factor()) else {
		return;
	};
	if !dx.is_finite() || !dy.is_finite() {
		return;
	}
	shared.state.lock().unwrap().studio.restore = None;
	let (dx, dy) = (pointer_delta(dx, scale), pointer_delta(dy, scale));
	let bounds = dragged((position, size), &edge, dx, dy, scale, monitor.work_area().size);
	set_bounds(&studio, fit(&monitor, bounds));
}

#[cfg(test)]
mod tests {
	use super::*;

	const AREA: PhysicalSize<u32> = PhysicalSize { width: 1920, height: 1080 };

	#[test]
	fn dragging_an_edge_keeps_the_shape_and_the_opposite_side() {
		let start = (PhysicalPosition::new(100, 50), PhysicalSize::new(1100, 756));
		for edge in ["n", "s", "e", "w", "ne", "nw", "se", "sw"] {
			for delta in [-5000, -120, 60, 5000] {
				let (position, size) = dragged(start, edge, delta, delta, 1.0, AREA);
				assert!((size.width as f64 / size.height as f64 - RATIO).abs() < 0.003, "{edge} {delta}: {size:?}");
				assert!(size.width >= 680 && size.height <= AREA.height, "{edge} {delta}: {size:?}");
				let right = position.x + size.width as i32;
				let bottom = position.y + size.height as i32;
				assert_eq!(if edge.contains('w') { right } else { position.x }, if edge.contains('w') { 1200 } else { 100 });
				assert_eq!(if edge.contains('n') { bottom } else { position.y }, if edge.contains('n') { 806 } else { 50 });
			}
		}
	}

	#[cfg(target_os = "linux")]
	#[test]
	fn the_dragged_dimension_decides_the_compositors_size() {
		let start = (1100, 756);
		assert_eq!(reshaped((1310, 756), start), (1310, 900));
		assert_eq!(reshaped((873, 756), start), (873, 600));
		assert_eq!(reshaped((1100, 600), start), (873, 600));
		assert_eq!(reshaped((1310, 760), start), (1310, 900));
		assert_eq!(reshaped((100, 756), start).0, 680);
		// Its own answers are left alone.
		assert_eq!(reshaped((1310, 900), start), (1310, 900));
	}
}
