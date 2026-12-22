//! The game's images (characters, accessories, emotes). The app does not ship them: the user downloads
//! them from Kuro Games' CDN, once, when they press Download in the studio. After that everything is
//! read from disk, and nothing here touches the network on its own.
//!
//! asset-manifest.json maps each image to its CDN address. Two kinds are changed on the way in:
//! thumbnails are shrunk, and `body4.png` (both hands down), which the game does not have, is composed
//! from the three poses it does.

use image::codecs::png::{CompressionType, FilterType as PngFilter, PngEncoder};
use image::{imageops, ImageFormat, RgbaImage};
use serde_json::{json, Value};
use std::borrow::Cow;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::Duration;
use tauri::http::{header, Response, StatusCode};
use tauri::{AppHandle, Emitter, Manager};

/// The pages' image origin: `wuwa-asset://localhost/<key>` (`http://wuwa-asset.localhost/<key>` on Windows).
pub(crate) const SCHEME: &str = "wuwa-asset";
/// Tried in order. The first is the `assets_host` of the game's `activity-config` reply (2026-12-23);
/// the second, which the manifest's addresses name, does not answer from every network.
const HOSTS: [&str; 2] =
	["https://wutheringwaves-wuwatappo.kurogames-global.com", "https://mc-wuwatappo.kurogames-global.com"];
const WORKERS: usize = 8;
const ATTEMPTS: usize = 2;
/// Stop early when this many images failed: the network or the CDN is down.
const MAX_FAILURES: usize = 20;
const MAX_IMAGE_BYTES: u64 = 8 * 1024 * 1024;
/// Thumbnails are shown at most ~120 CSS px, and a WebView keeps every image it showed decoded at full
/// size: at the original 560×560 the atlas alone held hundreds of MB.
const THUMBNAIL_SIZE: u32 = 256;
/// Progress is sent to the studio every this many images.
const PROGRESS_STEP: usize = 20;

/// Image key (`characters/<id>/body1.png`) to its address on the CDN, without the host.
static SOURCES: LazyLock<HashMap<String, String>> = LazyLock::new(|| {
	let manifest: HashMap<String, String> =
		serde_json::from_str(include_str!("../../../asset-manifest.json")).expect("asset-manifest.json is valid JSON");
	manifest
		.into_iter()
		.map(|(key, address)| {
			let path = address.splitn(4, '/').nth(3).expect("manifest addresses have a path").to_string();
			(key, path)
		})
		.collect()
});

#[derive(Default)]
struct Progress {
	running: bool,
	done: usize,
	total: usize,
	error: Option<String>,
}

static PROGRESS: LazyLock<Mutex<Progress>> = LazyLock::new(Mutex::default);

fn directory() -> Option<PathBuf> {
	Some(dirs::data_local_dir()?.join("wuwa-tappo").join("assets"))
}

fn poses(key: &str) -> Option<[String; 3]> {
	let folder = key.strip_suffix("body4.png")?;
	Some(["body1", "body2", "body3"].map(|pose| format!("{folder}{pose}.png")))
}

/// Where an image is kept, or `None` for a key the catalog does not have (so a page cannot ask for
/// other files). The name carries a hash of the image's CDN address: when an app update brings a new
/// address, the old file no longer counts and the image is downloaded again.
fn file(directory: &Path, key: &str) -> Option<PathBuf> {
	let sources = match poses(key) {
		Some(poses) => poses.iter().map(|pose| SOURCES.get(pose)).collect::<Option<Vec<_>>>()?,
		None => vec![SOURCES.get(key)?],
	};
	// FNV-1a: the name must stay the same across app and Rust versions, which std's hasher does not promise.
	let hash = sources
		.iter()
		.flat_map(|source| source.bytes())
		.fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3));
	Some(directory.join(format!("{}.{hash:016x}.png", key.strip_suffix(".png")?)))
}

/// The images not on disk yet: the ones to download, and the `body4.png` to compose from them.
fn missing(directory: &Path) -> (Vec<String>, Vec<String>) {
	let absent = |key: &String| file(directory, key).is_some_and(|file| !file.is_file());
	let composed = SOURCES.keys().filter_map(|key| Some(format!("{}body4.png", key.strip_suffix("body1.png")?)));
	(SOURCES.keys().filter(|key| absent(key)).cloned().collect(), composed.filter(absent).collect())
}

pub(crate) fn complete() -> bool {
	directory().is_some_and(|directory| {
		let (downloads, composed) = missing(&directory);
		downloads.is_empty() && composed.is_empty()
	})
}

/// `{ missing, running, done, total, error }`, for the studio's download dialog.
pub(crate) fn status() -> Value {
	let missing = directory().map_or(0, |directory| {
		let (downloads, composed) = missing(&directory);
		downloads.len() + composed.len()
	});
	let progress = PROGRESS.lock().unwrap();
	json!({
		"missing": missing,
		"running": progress.running,
		"done": progress.done,
		"total": progress.total,
		"error": progress.error,
	})
}

/// Downloads what is missing in the background; "assets" events carry the status to the studio.
/// Images already on disk are kept, so a stopped download continues where it was.
pub(crate) fn download(app: &AppHandle) -> Result<(), String> {
	let directory = directory().ok_or("no data directory")?;
	{
		let mut progress = PROGRESS.lock().unwrap();
		if progress.running {
			return Ok(());
		}
		*progress = Progress { running: true, ..Progress::default() };
	}
	let app = app.clone();
	std::thread::spawn(move || {
		let error = fetch_missing(&directory, &|done, total| {
			{
				let mut progress = PROGRESS.lock().unwrap();
				(progress.done, progress.total) = (done, total);
			}
			let _ = app.emit("assets", status());
		})
		.err();
		let failed = error.is_some();
		{
			let mut progress = PROGRESS.lock().unwrap();
			progress.running = false;
			progress.error = error;
		}
		let _ = app.emit("assets", status());
		// The pages already failed to load these images and would not ask again.
		if !failed {
			for window in app.webview_windows().values() {
				let _ = window.reload();
			}
		}
	});
	Ok(())
}

fn fetch_missing(directory: &Path, report: &(dyn Fn(usize, usize) + Sync)) -> Result<(), String> {
	let agent: ureq::Agent = ureq::Agent::config_builder()
		.timeout_connect(Some(Duration::from_secs(8)))
		.timeout_global(Some(Duration::from_secs(30)))
		.build()
		.into();
	let (downloads, composed) = missing(directory);
	let total = downloads.len() + composed.len();
	report(0, total);
	run(&downloads, 0, total, report, &|key| {
		let bytes = fetch(&agent, &SOURCES[key])?;
		// Decoded even when kept as it is, so a broken download is never saved.
		let image = decode(&bytes)?;
		let bytes = if key.ends_with("/thumbnail.png") { encode(&shrink(&image))? } else { bytes };
		save(directory, key, &bytes)
	})?;
	run(&composed, downloads.len(), total, report, &|key| {
		let read = |pose: &String| {
			let file = file(directory, pose).ok_or("unknown image")?;
			decode(&std::fs::read(file).map_err(|error| error.to_string())?)
		};
		let [body1, body2, body3] = poses(key).ok_or("unknown image")?;
		save(directory, key, &encode(&both_hands_down(&read(&body1)?, &read(&body2)?, &read(&body3)?)?)?)
	})
}

/// Runs `job` for every key on a few threads.
fn run(
	keys: &[String],
	before: usize,
	total: usize,
	report: &(dyn Fn(usize, usize) + Sync),
	job: &(dyn Fn(&str) -> Result<(), String> + Sync),
) -> Result<(), String> {
	let (next, done) = (AtomicUsize::new(0), AtomicUsize::new(before));
	let stop = AtomicBool::new(false);
	let failures: Mutex<Vec<String>> = Mutex::default();
	std::thread::scope(|scope| {
		for _ in 0..WORKERS {
			scope.spawn(|| {
				while !stop.load(Ordering::Relaxed) {
					let Some(key) = keys.get(next.fetch_add(1, Ordering::Relaxed)) else { return };
					if let Err(error) = job(key) {
						let mut failures = failures.lock().unwrap();
						failures.push(format!("{key}: {error}"));
						if failures.len() >= MAX_FAILURES {
							stop.store(true, Ordering::Relaxed);
						}
						continue;
					}
					let done = done.fetch_add(1, Ordering::Relaxed) + 1;
					if done % PROGRESS_STEP == 0 {
						report(done, total);
					}
				}
			});
		}
	});
	let failures = failures.into_inner().unwrap();
	match failures.first() {
		None => Ok(()),
		Some(first) => {
			eprintln!("assets: {} failed\n{}", failures.len(), failures.join("\n"));
			Err(format!("{} images failed ({first})", failures.len()))
		}
	}
}

fn fetch(agent: &ureq::Agent, path: &str) -> Result<Vec<u8>, String> {
	let mut last = String::new();
	for _ in 0..ATTEMPTS {
		for host in HOSTS {
			let reply = agent
				.get(format!("{host}/{path}"))
				.call()
				.and_then(|mut response| response.body_mut().with_config().limit(MAX_IMAGE_BYTES).read_to_vec());
			match reply {
				Ok(bytes) => return Ok(bytes),
				Err(error) => last = error.to_string(),
			}
		}
	}
	Err(last)
}

/// Through a temporary file, so quitting halfway never leaves a partial image that counts as downloaded.
fn save(directory: &Path, key: &str, bytes: &[u8]) -> Result<(), String> {
	let file = file(directory, key).ok_or("unknown image")?;
	let temp = file.with_extension("tmp");
	std::fs::create_dir_all(file.parent().expect("images are in folders"))
		.and_then(|()| std::fs::write(&temp, bytes))
		.and_then(|()| std::fs::rename(&temp, &file))
		.map_err(|error| error.to_string())
}

/// Answers a page's image request from disk.
pub(crate) fn serve(path: &str) -> Response<Cow<'static, [u8]>> {
	let image = directory()
		.and_then(|directory| file(&directory, path.trim_start_matches('/')))
		.and_then(|file| std::fs::read(file).ok());
	let (status, body) = match image {
		Some(bytes) => (StatusCode::OK, bytes),
		None => (StatusCode::NOT_FOUND, Vec::new()),
	};
	Response::builder()
		.status(status)
		.header(header::CONTENT_TYPE, "image/png")
		.body(Cow::Owned(body))
		.expect("a valid response")
}

/* ---------------------------------- images ---------------------------------- */

fn decode(bytes: &[u8]) -> Result<RgbaImage, String> {
	let image = image::load_from_memory_with_format(bytes, ImageFormat::Png).map_err(|error| error.to_string())?;
	Ok(image.into_rgba8())
}

fn encode(image: &RgbaImage) -> Result<Vec<u8>, String> {
	let mut bytes = Vec::new();
	image
		.write_with_encoder(PngEncoder::new_with_quality(&mut bytes, CompressionType::Best, PngFilter::Adaptive))
		.map_err(|error| error.to_string())?;
	Ok(bytes)
}

fn premultiplied(pixel: &image::Rgba<u8>) -> [i32; 4] {
	let [r, g, b, a] = pixel.0.map(i32::from);
	[r * a / 255, g * a / 255, b * a / 255, a]
}

/// Resized with premultiplied colour: the hidden colour of transparent pixels would bleed into the edges.
fn shrink(image: &RgbaImage) -> RgbaImage {
	if image.width().max(image.height()) <= THUMBNAIL_SIZE {
		return image.clone();
	}
	let mut flat = image.clone();
	for pixel in flat.pixels_mut() {
		pixel.0 = premultiplied(pixel).map(|channel| channel as u8);
	}
	let scale = f64::from(THUMBNAIL_SIZE) / f64::from(image.width().max(image.height()));
	let side = |length: u32| ((f64::from(length) * scale).round() as u32).max(1);
	let mut small =
		imageops::resize(&flat, side(image.width()), side(image.height()), imageops::FilterType::Lanczos3);
	for pixel in small.pixels_mut() {
		let [r, g, b, a] = pixel.0;
		if a > 0 {
			let restore = |channel: u8| (u32::from(channel) * 255 / u32::from(a)).min(255) as u8;
			pixel.0 = [restore(r), restore(g), restore(b), a];
		}
	}
	small
}

/// Differences up to this (0–255) are re-encoding noise between the poses, not movement.
const THRESHOLD: i32 = 24;
/// Erosion steps that strip thin slivers (outlines, small shifts) off a hand's core.
const CORE_STEPS: usize = 4;
/// A region belongs to one hand outright when its changes outnumber the other's this many times.
const DOMINANT: usize = 3;

/// A pixel mask of an image, row by row.
#[derive(Clone)]
struct Mask {
	width: usize,
	pixels: Vec<bool>,
}

impl Mask {
	fn neighbours(&self, index: usize) -> [Option<usize>; 4] {
		let x = index % self.width;
		[
			(x > 0).then(|| index - 1),
			(x + 1 < self.width).then(|| index + 1),
			index.checked_sub(self.width),
			(index + self.width < self.pixels.len()).then(|| index + self.width),
		]
	}

	/// The mask one pixel thinner (`grow` false, the image's border counts as empty) or thicker.
	fn step(&self, grow: bool) -> Mask {
		let pixels = (0..self.pixels.len())
			.map(|index| {
				let around = self.neighbours(index).map(|neighbour| neighbour.is_some_and(|n| self.pixels[n]));
				if grow {
					self.pixels[index] || around.contains(&true)
				} else {
					self.pixels[index] && !around.contains(&false)
				}
			})
			.collect();
		Mask { width: self.width, pixels }
	}

	/// The thick parts of the mask, or all of it when it has none, as the points on their outline.
	fn core_outline(&self) -> (Mask, Vec<(i64, i64)>) {
		let mut core = self.clone();
		for grow in [false, true] {
			for _ in 0..CORE_STEPS {
				core = core.step(grow);
			}
		}
		if !core.pixels.contains(&true) {
			core = self.clone();
		}
		let inner = core.step(false);
		let outline = (0..core.pixels.len())
			.filter(|&index| core.pixels[index] && !inner.pixels[index])
			.map(|index| point(index, self.width))
			.collect();
		(core, outline)
	}
}

fn point(index: usize, width: usize) -> (i64, i64) {
	((index % width) as i64, (index / width) as i64)
}

/// Squared distance to the nearest pixel of a core; `MAX` when it is empty.
fn distance((core, outline): &(Mask, Vec<(i64, i64)>), index: usize) -> i64 {
	if core.pixels[index] {
		return 0;
	}
	let (x, y) = point(index, core.width);
	outline.iter().map(|(cx, cy)| (cx - x).pow(2) + (cy - y).pow(2)).min().unwrap_or(i64::MAX)
}

/// Where two poses visibly differ. Compared premultiplied, so colour under transparent pixels does not count.
fn changed(a: &RgbaImage, b: &RgbaImage) -> Mask {
	let differs = |(a, b)| {
		let (a, b) = (premultiplied(a), premultiplied(b));
		(0..4).any(|channel| (a[channel] - b[channel]).abs() > THRESHOLD)
	};
	Mask { width: a.width() as usize, pixels: a.pixels().zip(b.pixels()).map(differs).collect() }
}

/// The pose with both hands down. The game ships body1 (both hands up), body2 (left hand down) and
/// body3 (right hand down); this is body1 with the left hand's move taken from body2 and the right
/// hand's from body3.
///
/// Changed pixels are grouped into connected regions. A region dominated by one pose's changes belongs
/// wholly to that hand: some characters (the "spinning" ones) also nudge the other hand a few pixels,
/// which would otherwise leave a ghost outline of the raised hand. Where both hands' changes touch (an
/// arm crossing the body), each pixel goes to the hand whose core, its exclusive and thick changes, is nearest.
fn both_hands_down(body1: &RgbaImage, body2: &RgbaImage, body3: &RgbaImage) -> Result<RgbaImage, String> {
	if body1.dimensions() != body2.dimensions() || body1.dimensions() != body3.dimensions() {
		return Err("the poses differ in size".into());
	}
	let (left, right) = (changed(body1, body2), changed(body1, body3));
	let only = |a: &Mask, b: &Mask| Mask {
		width: a.width,
		pixels: a.pixels.iter().zip(&b.pixels).map(|(a, b)| *a && !*b).collect(),
	};
	let (left_only, right_only) = (only(&left, &right), only(&right, &left));
	let (left_core, right_core) = (left_only.core_outline(), right_only.core_outline());

	let (width, size) = (left.width as i64, left.pixels.len());
	let is_changed = |index: usize| left.pixels[index] || right.pixels[index];
	let mut result = body1.clone();
	let mut seen = vec![false; size];
	for start in 0..size {
		if seen[start] || !is_changed(start) {
			continue;
		}
		// One region, diagonal neighbours included.
		seen[start] = true;
		let mut region = vec![start];
		let mut visited = 0;
		while let Some(&index) = region.get(visited) {
			visited += 1;
			let (x, y) = point(index, left.width);
			for (nx, ny) in (-1..=1).flat_map(|dy| (-1..=1).map(move |dx| (x + dx, y + dy))) {
				if nx < 0 || nx >= width || ny < 0 || ny * width >= size as i64 {
					continue;
				}
				let next = (ny * width + nx) as usize;
				if !seen[next] && is_changed(next) {
					seen[next] = true;
					region.push(next);
				}
			}
		}
		let count = |mask: &Mask| region.iter().filter(|&&index| mask.pixels[index]).count();
		let (lefts, rights) = (count(&left_only), count(&right_only));
		for &index in &region {
			let from_left = if lefts >= DOMINANT * rights {
				true
			} else if rights >= DOMINANT * lefts {
				false
			} else {
				distance(&left_core, index) <= distance(&right_core, index)
			};
			let (x, y) = ((index % left.width) as u32, (index / left.width) as u32);
			result.put_pixel(x, y, *(if from_left { body2 } else { body3 }).get_pixel(x, y));
		}
	}
	Ok(result)
}

#[cfg(test)]
mod tests {
	use super::*;
	use image::Rgba;

	const BODY: Rgba<u8> = Rgba([200, 100, 50, 255]);
	const LEFT: Rgba<u8> = Rgba([0, 0, 255, 255]);
	const RIGHT: Rgba<u8> = Rgba([0, 255, 0, 255]);

	fn painted(areas: &[(std::ops::Range<u32>, std::ops::Range<u32>, Rgba<u8>)]) -> RgbaImage {
		RgbaImage::from_fn(80, 40, |x, y| {
			let area = areas.iter().find(|(columns, rows, _)| columns.contains(&x) && rows.contains(&y));
			area.map_or(BODY, |(_, _, colour)| *colour)
		})
	}

	#[test]
	fn both_hands_down_takes_each_hand_from_its_own_pose() {
		// Each pose also nudges the other hand by a sliver, which must not survive as a ghost.
		let body2 = painted(&[(5..25, 10..30, LEFT), (70..71, 10..30, LEFT)]);
		let body3 = painted(&[(50..70, 10..30, RIGHT)]);
		let both = both_hands_down(&painted(&[]), &body2, &body3).unwrap();
		assert_eq!(*both.get_pixel(10, 20), LEFT);
		assert_eq!(*both.get_pixel(60, 20), RIGHT);
		assert_eq!(*both.get_pixel(70, 20), BODY, "the sliver belongs to the right hand's region");
		assert_eq!(*both.get_pixel(40, 20), BODY);

		// Touching hands: pixels both poses change go to the nearer hand.
		let body2 = painted(&[(10..42, 10..30, LEFT)]);
		let body3 = painted(&[(38..70, 10..30, RIGHT)]);
		let both = both_hands_down(&painted(&[]), &body2, &body3).unwrap();
		assert_eq!(*both.get_pixel(38, 20), LEFT);
		assert_eq!(*both.get_pixel(41, 20), RIGHT);
		assert!(both_hands_down(&painted(&[]), &body2, &RgbaImage::new(1, 1)).is_err());
	}

	#[test]
	fn shrinking_keeps_the_hidden_colour_of_transparent_pixels_out() {
		let image = RgbaImage::from_fn(560, 280, |x, _| if x < 280 { BODY } else { Rgba([0, 255, 0, 0]) });
		let small = shrink(&image);
		assert_eq!(small.dimensions(), (256, 128));
		assert_eq!(*small.get_pixel(10, 10), BODY);
		assert!(small.pixels().all(|pixel| pixel[3] < 32 || pixel[1] < 120), "no green edge");
	}

	#[test]
	fn every_catalog_image_has_a_source_and_other_paths_have_none() {
		let catalog: Value = serde_json::from_str(crate::app::CATALOG_JSON).unwrap();
		let root = Path::new("root");
		for item in catalog["items"].as_array().unwrap() {
			let layers = item["layers"].as_object().into_iter().flat_map(|layers| layers.values());
			for image in [&item["image"], &item["thumbnail"]].into_iter().chain(layers) {
				let key = image.as_str().unwrap().strip_prefix("assets/").unwrap();
				assert!(file(root, key).is_some_and(|file| file.starts_with(root)), "{key}");
			}
		}
		for path in ["", "../online.json", "characters/../../online.json", "/etc/passwd", "../body4.png", "body4.png"] {
			assert!(file(root, path).is_none(), "{path}");
		}
	}

	/// The whole download, against the real CDN: `WUWA_ASSETS_DIR=<folder> cargo test -- --ignored live_download`.
	#[test]
	#[ignore = "downloads every image from the CDN"]
	fn live_download() {
		let directory = PathBuf::from(std::env::var_os("WUWA_ASSETS_DIR").expect("WUWA_ASSETS_DIR is set"));
		fetch_missing(&directory, &|_, _| ()).unwrap();
		let (downloads, composed) = missing(&directory);
		assert!(downloads.is_empty() && composed.is_empty());
	}
}
