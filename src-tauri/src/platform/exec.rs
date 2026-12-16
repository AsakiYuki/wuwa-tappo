//! Verified system executable resolution and OS launcher helpers (never relying on untrusted CWD or $PATH).

use std::path::Path;
use std::process::Command;

#[cfg(windows)]
use std::path::PathBuf;

#[cfg(windows)]
#[link(name = "kernel32")]
extern "system" {
	fn GetSystemDirectoryW(buffer: *mut u16, size: u32) -> u32;
	fn GetWindowsDirectoryW(buffer: *mut u16, size: u32) -> u32;
}

#[cfg(windows)]
fn win_directory(query: unsafe extern "system" fn(*mut u16, u32) -> u32) -> Option<PathBuf> {
	use std::ffi::OsString;
	use std::os::windows::ffi::OsStringExt;
	let mut buffer = vec![0u16; 260];
	// SAFETY: `buffer` has length `buffer.len()` and is valid for writes up to that capacity.
	let len = unsafe { query(buffer.as_mut_ptr(), buffer.len() as u32) } as usize;
	if len == 0 || len >= buffer.len() {
		return None;
	}
	Some(PathBuf::from(OsString::from_wide(&buffer[..len])))
}

/// Absolute path to a binary in `%SystemRoot%\System32` (never resolved from the app directory or CWD).
#[cfg(windows)]
pub(crate) fn system32_exe(name: &str) -> PathBuf {
	win_directory(GetSystemDirectoryW)
		.or_else(|| std::env::var_os("SystemRoot").map(|root| PathBuf::from(root).join("System32")))
		.unwrap_or_else(|| PathBuf::from(r"C:\Windows\System32"))
		.join(name)
}

/// Absolute path to a binary in `%SystemRoot%` (e.g., `explorer.exe`).
#[cfg(windows)]
pub(crate) fn windows_exe(name: &str) -> PathBuf {
	win_directory(GetWindowsDirectoryW)
		.or_else(|| std::env::var_os("SystemRoot").map(PathBuf::from))
		.unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
		.join(name)
}

/// Opens an `https://` URL in the system browser using a verified OS executable.
pub(crate) fn open_url(url: &str) -> Result<(), String> {
	if !url.starts_with("https://") {
		return Err("Refusing to open a non-https address".into());
	}
	if url.chars().any(char::is_control) {
		return Err("Refusing to open a malformed address".into());
	}
	#[cfg(windows)]
	let mut command = {
		let mut cmd = Command::new(system32_exe("rundll32.exe"));
		cmd.arg("url.dll,FileProtocolHandler");
		cmd
	};
	#[cfg(target_os = "macos")]
	let mut command = Command::new("/usr/bin/open");
	#[cfg(target_os = "linux")]
	let mut command = {
		let opener = super::linux::input_access::system_executable("xdg-open")
			.ok_or_else(|| "Could not find a trusted xdg-open binary".to_string())?;
		Command::new(opener)
	};
	command.arg(url).spawn().map(|_| ()).map_err(|error| format!("Could not open the browser: {error}"))
}

/// Opens a local folder in the OS file manager using a verified system executable.
pub(crate) fn open_folder(path: &Path) {
	#[cfg(windows)]
	let _ = Command::new(windows_exe("explorer.exe")).arg(path).spawn();
	#[cfg(target_os = "macos")]
	let _ = Command::new("/usr/bin/open").arg(path).spawn();
	#[cfg(target_os = "linux")]
	if let Some(opener) = super::linux::input_access::system_executable("xdg-open") {
		let _ = Command::new(opener).arg(path).spawn();
	}
}
