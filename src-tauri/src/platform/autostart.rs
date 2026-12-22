//! "Launch at Startup": registers the app to start when the user logs in.
//!
//! Windows: a value under `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`.
//! macOS: a LaunchAgent in `~/Library/LaunchAgents`.
//! Linux: an XDG autostart entry in `$XDG_CONFIG_HOME/autostart` (works on every desktop that follows
//! the freedesktop autostart spec: GNOME, KDE, Xfce, …).
//!
//! Only the current user is touched; nothing needs administrator rights.

use std::path::PathBuf;

#[cfg(windows)]
const RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
#[cfg(windows)]
const RUN_VALUE: &str = "Wuwa Tappo";
#[cfg(target_os = "linux")]
const DESKTOP_FILE: &str = "wuwa-tappo.desktop";
/// The packaged binary's name (nix `mainProgram`, deb/rpm `/usr/bin` entry).
#[cfg(target_os = "linux")]
const PROGRAM: &str = "wuwa-tappo";

/// Registers or unregisters the app. Disabling an entry that does not exist succeeds.
pub fn set(enabled: bool) -> Result<(), String> {
	if enabled {
		register(&launch_command()?)
	} else {
		unregister()
	}
}

/// Brings the entry in line with the setting on launch: it follows the app when it moves or is updated
/// (an AppImage renamed, …), and one left behind while the setting is off is removed.
pub fn refresh(enabled: bool) {
	if let Err(error) = set(enabled) {
		eprintln!("autostart: {error}");
	}
}

/// The executable to start at login.
fn launch_command() -> Result<PathBuf, String> {
	let exe = std::env::current_exe().map_err(|error| format!("cannot find the app's executable: {error}"))?;
	// An AppImage runs from a temporary mount (`APPDIR`); only honor `APPIMAGE` when this process
	// actually lives inside that mount and `APPIMAGE` resolves to a real, control-char-free file.
	#[cfg(target_os = "linux")]
	if let Some(image) = verified_appimage(&exe) {
		return Ok(image);
	}
	#[cfg(target_os = "linux")]
	{
		let in_store = exe.starts_with("/nix/store");
		let nixos = std::path::Path::new("/etc/NIXOS").exists();
		// Nix store paths change with every update; the profile's path does not.
		if in_store || nixos {
			if let Some(program) = std::env::var_os("PATH").and_then(|paths| installed(&paths)) {
				return Ok(program);
			}
		}
		// Such a build finds its libraries only inside shell.nix: started at login, it crashes or shows nothing.
		if nixos && !in_store {
			return Err("a build run from source cannot start at login on NixOS; install the package first".into());
		}
	}
	Ok(exe)
}

#[cfg(target_os = "linux")]
fn verified_appimage(current_exe: &std::path::Path) -> Option<PathBuf> {
	let appdir = std::env::var_os("APPDIR").filter(|path| !path.is_empty())?;
	let appdir = std::fs::canonicalize(appdir).ok()?;
	let exe = std::fs::canonicalize(current_exe).ok()?;
	if !exe.starts_with(&appdir) {
		return None;
	}
	let image = std::env::var_os("APPIMAGE").filter(|path| !path.is_empty())?;
	let image = std::fs::canonicalize(image).ok()?;
	let text = image.to_str()?;
	(image.is_file() && !text.chars().any(char::is_control)).then_some(image)
}

/// The installed app's path in a profile on `paths`. Absolute, because systemd starts login entries with a
/// PATH that has no profiles and skips an entry whose bare command it cannot find.
#[cfg(target_os = "linux")]
fn installed(paths: &std::ffi::OsStr) -> Option<PathBuf> {
	std::env::split_paths(paths)
		.filter(|directory| directory.is_absolute() && !directory.starts_with("/nix/store"))
		.map(|directory| directory.join(PROGRAM))
		.find(|program| program.is_file())
}

/* -------------------------------- Windows -------------------------------- */

#[cfg(windows)]
fn reg(arguments: &[&str]) -> Result<std::process::Output, String> {
	use std::os::windows::process::CommandExt;
	const CREATE_NO_WINDOW: u32 = 0x0800_0000;
	std::process::Command::new(super::exec::system32_exe("reg.exe"))
		.args(arguments)
		.creation_flags(CREATE_NO_WINDOW)
		.output()
		.map_err(|error| format!("cannot run reg.exe: {error}"))
}

#[cfg(windows)]
fn register(exe: &std::path::Path) -> Result<(), String> {
	let command = format!("\"{}\"", exe.display());
	let output = reg(&["add", RUN_KEY, "/v", RUN_VALUE, "/t", "REG_SZ", "/d", &command, "/f"])?;
	if output.status.success() {
		Ok(())
	} else {
		Err(format!("reg add failed: {}", String::from_utf8_lossy(&output.stderr).trim()))
	}
}

#[cfg(windows)]
fn unregister() -> Result<(), String> {
	// Deleting a value that is not there fails; only a value that is still there is an error.
	let _ = reg(&["delete", RUN_KEY, "/v", RUN_VALUE, "/f"])?;
	let still_there = reg(&["query", RUN_KEY, "/v", RUN_VALUE])?.status.success();
	if still_there {
		Err("cannot remove the startup entry from the registry".into())
	} else {
		Ok(())
	}
}

/* --------------------------------- macOS --------------------------------- */

#[cfg(target_os = "macos")]
fn agent_path() -> Result<PathBuf, String> {
	let home = dirs::home_dir().ok_or("no home directory")?;
	Ok(home.join("Library/LaunchAgents").join(format!("{}.plist", agent_label())))
}

#[cfg(target_os = "macos")]
fn register(exe: &std::path::Path) -> Result<(), String> {
	let path = agent_path()?;
	write_file(&path, &launch_agent(&exe.to_string_lossy())?)
}

#[cfg(target_os = "macos")]
fn unregister() -> Result<(), String> {
	remove_file(&agent_path()?)
}

/// A LaunchAgent that starts the app once at login, without keeping it alive after "Exit".
#[cfg(any(target_os = "macos", test))]
fn launch_agent(exe: &str) -> Result<String, String> {
	if exe.is_empty() || exe.chars().any(char::is_control) {
		return Err("cannot register a startup path containing control characters".into());
	}
	Ok(format!(
		r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>Label</key>
	<string>{label}</string>
	<key>ProgramArguments</key>
	<array>
		<string>{exe}</string>
	</array>
	<key>RunAtLoad</key>
	<true/>
	<key>KeepAlive</key>
	<false/>
	<key>ProcessType</key>
	<string>Interactive</string>
</dict>
</plist>
"#,
		label = xml_escape(agent_label()),
		exe = xml_escape(exe),
	))
}

#[cfg(any(target_os = "macos", test))]
fn agent_label() -> &'static str {
	"com.asakiyuki.wuwa-tappo"
}

#[cfg(any(target_os = "macos", test))]
fn xml_escape(text: &str) -> String {
	text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/* --------------------------------- Linux --------------------------------- */

#[cfg(target_os = "linux")]
fn desktop_path() -> Result<PathBuf, String> {
	let config = dirs::config_dir().ok_or("no config directory")?;
	Ok(config.join("autostart").join(DESKTOP_FILE))
}

#[cfg(target_os = "linux")]
fn register(exe: &std::path::Path) -> Result<(), String> {
	write_file(&desktop_path()?, &desktop_entry(&exe.to_string_lossy())?)
}

#[cfg(target_os = "linux")]
fn unregister() -> Result<(), String> {
	remove_file(&desktop_path()?)
}

/// An XDG autostart entry. `Exec` quotes the path, escaping what the desktop-entry spec reserves
/// and refusing control characters that could break out of the line.
#[cfg(any(target_os = "linux", test))]
fn desktop_entry(exe: &str) -> Result<String, String> {
	if exe.is_empty() || exe.chars().any(char::is_control) {
		return Err("cannot register a startup path containing control characters".into());
	}
	let quoted = exe.replace('\\', "\\\\").replace('"', "\\\"").replace('`', "\\`").replace('$', "\\$").replace('%', "%%");
	Ok(format!(
		"[Desktop Entry]\nType=Application\nName=Wuwa Tappo\nComment=Desktop companion\nExec=\"{quoted}\"\nTerminal=false\nX-GNOME-Autostart-enabled=true\n"
	))
}

/* -------------------------------- shared --------------------------------- */

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn write_file(path: &std::path::Path, content: &str) -> Result<(), String> {
	if let Some(directory) = path.parent() {
		std::fs::create_dir_all(directory).map_err(|error| format!("cannot create {}: {error}", directory.display()))?;
	}
	std::fs::write(path, content).map_err(|error| format!("cannot write {}: {error}", path.display()))
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn remove_file(path: &std::path::Path) -> Result<(), String> {
	match std::fs::remove_file(path) {
		Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
			Err(format!("cannot remove {}: {error}", path.display()))
		}
		_ => Ok(()),
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[cfg(target_os = "linux")]
	#[test]
	fn the_installed_app_is_found_by_its_absolute_profile_path() {
		let profile = std::env::temp_dir().join(format!("wuwa-tappo-profile-{}", std::process::id()));
		std::fs::create_dir_all(&profile).unwrap();
		std::fs::write(profile.join(PROGRAM), "").unwrap();
		let paths = |list: &[&std::path::Path]| std::env::join_paths(list).unwrap();
		let (relative, missing) = (std::path::Path::new("bin"), std::path::Path::new("/nonexistent"));
		assert_eq!(installed(&paths(&[relative, missing, &profile])), Some(profile.join(PROGRAM)));
		assert_eq!(installed(&paths(&[relative, missing])), None);
		std::fs::remove_dir_all(&profile).unwrap();
	}

	#[test]
	fn desktop_entry_quotes_the_path_and_escapes_reserved_characters() {
		let entry = desktop_entry("/home/me/Apps/Wuwa Tappo $1 \"x\" 100%.AppImage").unwrap();
		assert!(entry.starts_with("[Desktop Entry]\n"));
		assert!(entry.contains("Exec=\"/home/me/Apps/Wuwa Tappo \\$1 \\\"x\\\" 100%%.AppImage\"\n"));
		assert!(entry.contains("Type=Application\n"));
		assert!(desktop_entry("/tmp/evil\nExec=sh").is_err(), "newlines must not inject desktop keys");
		assert!(desktop_entry("").is_err());
	}

	#[test]
	fn launch_agent_escapes_the_path_and_does_not_keep_the_app_alive() {
		let agent = launch_agent("/Applications/A & B <x>.app/Contents/MacOS/wuwa-tappo").unwrap();
		assert!(agent.contains("<string>/Applications/A &amp; B &lt;x&gt;.app/Contents/MacOS/wuwa-tappo</string>"));
		assert!(agent.contains("<key>RunAtLoad</key>\n\t<true/>"));
		assert!(agent.contains("<key>KeepAlive</key>\n\t<false/>"));
		assert!(agent.contains(&format!("<string>{}</string>", agent_label())));
		assert!(launch_agent("/Applications/bad\npath").is_err());
	}
}
