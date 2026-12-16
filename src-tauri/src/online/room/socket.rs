//! WebSocket / Engine.IO session loop and reconnect driver for the room connection.

use super::protocol::{
	ack_result, desktop_ack_payload, encode_event, encode_request, id_of, is_nudge, parse_packet, socket_url, Packet,
};
use super::roster::Roster;
use super::{emit_roster, emit_status, is_current, looks_event};
use crate::online::{total_taps, BROWSER_ORIGIN, BROWSER_USER_AGENT};
use crate::app::Shared;
use serde::Serialize;
use serde_json::{json, Value};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter};
use tungstenite::client::IntoClientRequest;
use tungstenite::http::header::{ORIGIN, USER_AGENT};
use tungstenite::http::HeaderValue;
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{client_tls_with_config, Error as SocketError, Message, WebSocket};

/// Engine.IO and the handshake get this long before a connection counts as failed.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// How long a read waits, so commands and a replaced connection are noticed.
const POLL: Duration = Duration::from_millis(250);
/// The original's reconnect delays (5 s, 10 s, 20 s, 40 s, 60 s, then 120 s again and again).
const RECONNECT_SECONDS: [u64; 6] = [5, 10, 20, 40, 60, 120];
/// A request's answer (`rm`, `rd`, `rl`) is waited for this long.
const ACK_TIMEOUT: Duration = Duration::from_secs(8);
/// How often the taps the server has not seen are reported (`cr`).
const CLICK_REPORT_EVERY: Duration = Duration::from_secs(30);

/// The Engine.IO version the next connection speaks. The original bundles socket.io-client 2.5.0, which is
/// Engine.IO 3 (the client pings, the server connects the namespace itself); 4 is the fallback should the
/// server turn out to speak only that. A connection that dies before the room answered switches it.
static EIO: AtomicU8 = AtomicU8::new(3);

type Socket = WebSocket<MaybeTlsStream<TcpStream>>;

pub(super) enum Command {
	/// An event for the server, with or without a payload (`rc` takes none).
	Emit { name: &'static str, payload: Option<Value> },
	/// An owner's action on a member (`rk` kick, `rt` transfer host); the answer is checked.
	Request { name: &'static str, payload: Value },
	Leave,
	Close,
}

#[derive(Serialize, Clone)]
#[serde(tag = "state", rename_all = "camelCase")]
pub(super) enum Status {
	Connecting,
	Connected,
	/// `message`: why the last attempt failed.
	Reconnecting { message: String },
	Ended { reason: &'static str, message: String },
}

/// What a connection attempt ended with.
enum Outcome {
	/// Another connection took over, or the app closed this one.
	Replaced,
	/// The room is over for this user.
	Ended { reason: &'static str, message: String },
	/// The connection dropped; try again after the usual wait.
	Dropped { message: String, was_ready: bool },
}

/// What an ack id was asked for.
#[derive(Clone, Copy, PartialEq)]
enum Pending {
	Snapshot,
	Desktop,
	Leave,
	Action,
	/// A click report (`cr`) of this many taps.
	Clicks(u64),
}

struct Connection<'a> {
	app: &'a AppHandle,
	shared: &'a Shared,
	generation: u64,
	room_no: &'a str,
	self_id: i64,
	roster: Roster,
}

/* ------------------------------ transport helpers ------------------------------ */

fn would_block(error: &std::io::Error) -> bool {
	matches!(error.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut)
}

fn set_read_timeout(socket: &mut Socket, timeout: Duration) {
	let tcp = match socket.get_mut() {
		MaybeTlsStream::Plain(stream) => Some(&*stream),
		MaybeTlsStream::Rustls(stream) => Some(&stream.sock),
		_ => None,
	};
	if let Some(tcp) = tcp {
		let _ = tcp.set_read_timeout(Some(timeout));
	}
}

fn open_socket(url: &url::Url) -> Result<Socket, String> {
	let host = url.host_str().ok_or("The server address has no host")?;
	let port = url.port_or_known_default().unwrap_or(443);
	let address = (host, port)
		.to_socket_addrs()
		.map_err(|error| format!("Could not resolve the server: {error}"))?
		.next()
		.ok_or("The server did not resolve")?;
	let stream = TcpStream::connect_timeout(&address, CONNECT_TIMEOUT).map_err(|error| format!("Could not reach the server: {error}"))?;
	let _ = stream.set_read_timeout(Some(CONNECT_TIMEOUT));
	let _ = stream.set_write_timeout(Some(CONNECT_TIMEOUT));
	let mut request = url.as_str().into_client_request().map_err(|error| error.to_string())?;
	request.headers_mut().insert(ORIGIN, HeaderValue::from_static(BROWSER_ORIGIN));
	request.headers_mut().insert(USER_AGENT, HeaderValue::from_static(BROWSER_USER_AGENT));
	let (mut socket, _) = client_tls_with_config(request, stream, None, None).map_err(|error| format!("The room connection failed: {error}"))?;
	set_read_timeout(&mut socket, POLL);
	Ok(socket)
}

/// Socket.IO's own goodbye (41), then the WebSocket's, so the server marks this user offline at once.
fn goodbye(socket: &mut Socket) {
	let _ = send_text(socket, "41".into());
	let _ = socket.close(None);
}

fn send_text(socket: &mut Socket, text: String) -> Result<(), String> {
	match socket.send(Message::text(text)) {
		Ok(()) => Ok(()),
		Err(SocketError::Io(error)) if would_block(&error) => Ok(()),
		Err(error) => Err(error.to_string()),
	}
}

/* ---------------------------------- session ---------------------------------- */

struct Session<'a, 'b> {
	connection: &'a mut Connection<'b>,
	commands: &'a Receiver<Command>,
	socket: Socket,
	eio: u8,
	next_id: u64,
	pending: Vec<(u64, Pending, Instant)>,
	was_ready: bool,
	leaving_since: Option<Instant>,
	opened: bool,
	quiet_limit: Duration,
	ping_every: Duration,
	next_ping: Instant,
	last_heard: Instant,
	next_report: Instant,
}

impl<'a, 'b> Session<'a, 'b> {
	fn new(connection: &'a mut Connection<'b>, commands: &'a Receiver<Command>, socket: Socket, eio: u8) -> Self {
		let now = Instant::now();
		let ping_every = Duration::from_secs(25);
		Session {
			connection,
			commands,
			socket,
			eio,
			next_id: 0,
			pending: Vec::new(),
			was_ready: false,
			leaving_since: None,
			opened: false,
			quiet_limit: Duration::from_secs(45),
			ping_every,
			next_ping: now + ping_every,
			last_heard: now,
			next_report: now,
		}
	}

	fn dropped(&self, message: impl Into<String>) -> Outcome {
		Outcome::Dropped { message: message.into(), was_ready: self.was_ready }
	}

	fn send_raw(&mut self, text: String) -> Result<(), Outcome> {
		send_text(&mut self.socket, text).map_err(|message| self.dropped(message))
	}

	fn send_request(&mut self, kind: Pending, name: &'static str, payload: Value) -> Result<(), Outcome> {
		self.next_id += 1;
		self.pending.push((self.next_id, kind, Instant::now()));
		self.send_raw(encode_request(self.next_id, name, &payload))
	}

	fn run(mut self) -> Outcome {
		loop {
			if !is_current(self.connection.generation) {
				goodbye(&mut self.socket);
				return Outcome::Replaced;
			}
			if let Some(outcome) = self.drain_commands() {
				return outcome;
			}
			if let Some(outcome) = self.tick_timers() {
				return outcome;
			}
			let text = match self.socket.read() {
				Ok(Message::Text(text)) => text,
				Ok(Message::Close(_)) => return self.dropped("The server closed the connection"),
				Ok(_) => continue,
				Err(SocketError::Io(error)) if would_block(&error) => continue,
				Err(error) => return self.dropped(error.to_string()),
			};
			self.last_heard = Instant::now();
			if let Some(outcome) = self.handle_packet(parse_packet(text.as_str())) {
				return outcome;
			}
		}
	}

	fn drain_commands(&mut self) -> Option<Outcome> {
		loop {
			match self.commands.try_recv() {
				Ok(Command::Emit { name, payload }) if self.was_ready => {
					if let Err(outcome) = self.send_raw(encode_event(name, payload.as_ref())) {
						return Some(outcome);
					}
				}
				Ok(Command::Emit { .. }) => {}
				Ok(Command::Request { name, payload }) if self.was_ready => {
					if let Err(outcome) = self.send_request(Pending::Action, name, payload) {
						return Some(outcome);
					}
				}
				Ok(Command::Request { .. }) => {}
				Ok(Command::Leave) if self.was_ready => {
					self.leaving_since = Some(Instant::now());
					let room_no = self.connection.room_no;
					if let Err(outcome) = self.send_request(Pending::Leave, "rl", json!({ "r": room_no })) {
						return Some(outcome);
					}
				}
				Ok(Command::Leave) | Ok(Command::Close) | Err(TryRecvError::Disconnected) => {
					goodbye(&mut self.socket);
					return Some(if self.leaving_since.is_some() || !self.was_ready {
						Outcome::Ended { reason: "left", message: String::new() }
					} else {
						Outcome::Replaced
					});
				}
				Err(TryRecvError::Empty) => return None,
			}
		}
	}

	fn tick_timers(&mut self) -> Option<Outcome> {
		// A goodbye the server never answers still ends the room for this user.
		if self.pending.iter().any(|(_, kind, asked)| *kind == Pending::Leave && asked.elapsed() > ACK_TIMEOUT) {
			goodbye(&mut self.socket);
			return Some(Outcome::Ended { reason: "left", message: String::new() });
		}
		self.pending.retain(|(_, _, asked)| asked.elapsed() <= ACK_TIMEOUT);

		// The original reports the taps the server has not seen every 30 s (`cr`).
		let now = Instant::now();
		if self.was_ready && now >= self.next_report {
			self.next_report = now + CLICK_REPORT_EVERY;
			let shared = self.connection.shared;
			let taps = shared.online.pending(total_taps(shared));
			if taps > 0 {
				if let Err(outcome) = self.send_request(Pending::Clicks(taps), "cr", json!({ "num": taps })) {
					return Some(outcome);
				}
			}
		}

		// Engine.IO 3: the client pings and the server answers `3`.
		if self.eio < 4 && self.opened && now >= self.next_ping {
			self.next_ping = now + self.ping_every;
			if let Err(outcome) = self.send_raw("2".into()) {
				return Some(outcome);
			}
		}

		if self.last_heard.elapsed() > self.quiet_limit {
			return Some(self.dropped("The room connection went quiet"));
		}
		None
	}

	fn handle_packet(&mut self, packet: Packet) -> Option<Outcome> {
		match packet {
			Packet::Open { ping_interval, ping_timeout } => {
				self.quiet_limit = Duration::from_millis(ping_interval.saturating_add(ping_timeout).saturating_add(5_000));
				self.ping_every = Duration::from_millis(ping_interval.clamp(1_000, 120_000));
				self.next_ping = Instant::now() + self.ping_every;
				self.opened = true;
				// Engine.IO 4 clients connect the namespace; with 3 the server does it on its own.
				if self.eio >= 4 {
					if let Err(outcome) = self.send_raw("40".into()) {
						return Some(outcome);
					}
				}
				None
			}
			Packet::Ping => self.send_raw("3".into()).err(),
			Packet::Connected => {
				let room_no = self.connection.room_no;
				self.send_request(Pending::Snapshot, "rm", json!({ "r": room_no })).err()
			}
			Packet::ConnectError(message) => Some(self.dropped(format!("The server refused the room connection: {message}"))),
			Packet::Disconnected => Some(self.dropped("The server ended the room connection")),
			Packet::Ack { id, data } => self.handle_ack(id, data),
			Packet::Event { name, data } => {
				match handle_event(self.connection, &name, &data) {
					EventAction::None => None,
					EventAction::RequestDesktop => {
						let room_no = self.connection.room_no;
						self.send_request(Pending::Desktop, "rd", json!({ "r": room_no })).err()
					}
					EventAction::End(outcome) => {
						goodbye(&mut self.socket);
						Some(outcome)
					}
				}
			}
			Packet::Other => None,
		}
	}

	fn handle_ack(&mut self, id: u64, data: Value) -> Option<Outcome> {
		let at = self.pending.iter().position(|(pending_id, _, _)| *pending_id == id)?;
		let (_, kind, _) = self.pending.remove(at);
		match kind {
			Pending::Leave => {
				goodbye(&mut self.socket);
				Some(Outcome::Ended { reason: "left", message: String::new() })
			}
			Pending::Snapshot => self.handle_snapshot_ack(&data),
			Pending::Clicks(num) => {
				// The server has counted them; only now are they no longer this side's to report.
				if ack_result(&data).is_ok() {
					self.connection.shared.online.claimed(num);
				}
				None
			}
			Pending::Action => {
				if let Err(code) = ack_result(&data) {
					let _ = self.connection.app.emit("room-error", json!({ "message": format!("The server refused the request (code {code})") }));
				}
				None
			}
			Pending::Desktop => {
				if std::env::var_os("WUWA_TAPPO_DEBUG").is_some() {
					eprintln!("room: rd ack raw = {data}");
				}
				if let Some(desktop) = desktop_ack_payload(&data) {
					self.connection.roster.desktop(desktop);
					emit_roster(self.connection.app, self.connection.shared, &self.connection.roster, self.connection.self_id);
				}
				None
			}
		}
	}

	fn handle_snapshot_ack(&mut self, data: &Value) -> Option<Outcome> {
		let snapshot = match ack_result(data) {
			Ok(snapshot) => snapshot,
			// 80007: the room no longer exists.
			Err(80007) => return Some(Outcome::Ended { reason: "dismissed", message: "The room no longer exists".into() }),
			Err(code) => return Some(self.dropped(format!("The room snapshot failed (code {code})"))),
		};
		if (snapshot["r"].as_str().is_none() && snapshot["r"].as_i64().is_none()) || !snapshot["m"].is_array() {
			return Some(Outcome::Ended {
				reason: "failed",
				message: "The server's room snapshot was not in the expected format".into(),
			});
		}
		self.connection.roster.snapshot(&snapshot["m"]);
		self.connection.roster.public = match snapshot["p"].as_i64() {
			Some(0) => Some(false),
			Some(1) => Some(true),
			_ => None,
		};
		self.was_ready = true;
		emit_status(self.connection.app, &Status::Connected);
		emit_roster(self.connection.app, self.connection.shared, &self.connection.roster, self.connection.self_id);

		let room_no = self.connection.room_no;
		if let Err(outcome) = self.send_request(Pending::Desktop, "rd", json!({ "r": room_no })) {
			return Some(outcome);
		}
		// Tells the room how this user looks (`rc { b, c }`, as `za` does in the original) and
		// reports the taps made so far.
		if let Err(outcome) = self.send_raw(looks_event()) {
			return Some(outcome);
		}
		self.next_report = Instant::now();
		None
	}
}

enum EventAction {
	None,
	RequestDesktop,
	End(Outcome),
}

/// One server event.
fn handle_event(connection: &mut Connection, name: &str, data: &Value) -> EventAction {
	let self_id = connection.self_id;
	let mut request_desktop = false;
	match name {
		"rj" => connection.roster.appearance(data),
		"rd" => connection.roster.desktop(data),
		"rc" => {
			// `{ a: "id|id" }` is somebody tapping; `{ o, a }` is a nudge meaning member `a` is
			// online and desktop state should be refreshed (`rd`); anything else carries looks.
			let Some(object) = data.as_object() else { return EventAction::None };
			if let Some(ids) = object.get("a").and_then(Value::as_str) {
				// Everyone but this user: their own tap already moved their own pet.
				let own = self_id.to_string();
				let others: Vec<&str> = ids.split('|').filter(|id| id.trim() != own).collect();
				connection.roster.tapped(&others.join("|"));
			} else if is_nudge(object) {
				connection.roster.appearance(data);
				request_desktop = true;
			} else {
				connection.roster.appearance(data);
			}
		}
		"rl" => {
			let id = id_of(&data["a"]);
			if id == 0 {
				return EventAction::None;
			}
			if id == self_id {
				return EventAction::End(Outcome::Ended {
					reason: "left",
					message: "You are no longer in the room".into(),
				});
			}
			connection.roster.leave(id);
		}
		"ro" => connection.roster.offline(id_of(&data["a"])),
		"rk" => {
			let Some(list) = data["u"].as_array() else { return EventAction::None };
			let ids: Vec<i64> = list.iter().map(id_of).filter(|id| *id > 0).collect();
			if ids.contains(&self_id) {
				return EventAction::End(Outcome::Ended {
					reason: "kicked",
					message: "You were removed from the room".into(),
				});
			}
			for id in ids {
				connection.roster.leave(id);
			}
		}
		"rt" => {
			let owner = id_of(&data["o"]);
			if owner > 0 {
				connection.roster.set_owner(owner);
			}
		}
		"rs" => {
			return EventAction::End(Outcome::Ended {
				reason: "dismissed",
				message: "The room was dismissed".into(),
			});
		}
		"ru" => {
			let member = id_of(&data["u"]);
			let emote = match &data["e"] {
				Value::Number(number) => number.as_i64().filter(|id| *id > 0).map(Value::from),
				Value::String(text) => Some(text.trim().trim_end_matches(".png").to_string()).filter(|text| !text.is_empty()).map(Value::from),
				_ => None,
			};
			if let (true, Some(emote)) = (member > 0 && member != self_id, emote) {
				let _ = connection.app.emit("room-emote", json!({ "memberId": member, "emote": emote }));
			}
			return EventAction::None;
		}
		"fd" => {
			let code = data["c"].as_i64().unwrap_or(0);
			return EventAction::End(Outcome::Ended {
				reason: "forced",
				message: format!("The server closed your room connection (code {code})"),
			});
		}
		_ => return EventAction::None,
	}
	emit_roster(connection.app, connection.shared, &connection.roster, self_id);
	if request_desktop { EventAction::RequestDesktop } else { EventAction::None }
}

/* ----------------------------- reconnect driver ----------------------------- */

fn run_session(connection: &mut Connection, commands: &Receiver<Command>) -> Outcome {
	let eio = EIO.load(Ordering::Relaxed);
	let Some(token) = connection.shared.online.token() else {
		return Outcome::Ended { reason: "failed", message: "Not logged in".into() };
	};
	let url = match socket_url(&token, connection.room_no, eio) {
		Ok(url) => url,
		Err(message) => return Outcome::Ended { reason: "failed", message },
	};
	let outcome = match open_socket(&url) {
		Ok(socket) => Session::new(connection, commands, socket, eio).run(),
		Err(message) => Outcome::Dropped { message, was_ready: false },
	};
	if let Outcome::Dropped { was_ready: false, message } = &outcome {
		let other = if eio == 3 { 4 } else { 3 };
		EIO.store(other, Ordering::Relaxed);
		eprintln!("room: Engine.IO {eio} failed before the room answered ({message}); next try uses {other}");
	}
	outcome
}

fn wait_for_reconnect(generation: u64, commands: &Receiver<Command>, delay: Duration) -> Option<Outcome> {
	let until = Instant::now() + delay;
	while Instant::now() < until {
		std::thread::sleep(POLL);
		if !is_current(generation) {
			return Some(Outcome::Replaced);
		}
		match commands.try_recv() {
			Ok(Command::Close) | Ok(Command::Leave) | Err(TryRecvError::Disconnected) => return Some(Outcome::Replaced),
			_ => {}
		}
	}
	None
}

pub(super) fn run_loop(app: AppHandle, shared: Shared, generation: u64, room_no: String, self_id: i64, commands: Receiver<Command>) {
	let mut connection = Connection { app: &app, shared: &shared, generation, room_no: &room_no, self_id, roster: Roster::default() };
	let mut attempt = 0usize;
	emit_status(&app, &Status::Connecting);

	let outcome = loop {
		match run_session(&mut connection, &commands) {
			Outcome::Dropped { message, was_ready } => {
				if !is_current(generation) {
					break Outcome::Replaced;
				}
				if was_ready {
					attempt = 0;
				}
				eprintln!("room: {message}");
				emit_status(&app, &Status::Reconnecting { message });
				let wait = Duration::from_secs(RECONNECT_SECONDS[attempt.min(RECONNECT_SECONDS.len() - 1)]);
				attempt += 1;
				if let Some(stop) = wait_for_reconnect(generation, &commands, wait) {
					break stop;
				}
				emit_status(&app, &Status::Connecting);
			}
			other => break other,
		}
	};

	if let Outcome::Ended { reason, message } = outcome {
		if is_current(generation) {
			emit_status(&app, &Status::Ended { reason, message });
			emit_roster(&app, &shared, &Roster::default(), self_id);
		}
	}
}
