//! Engine.IO / Socket.IO wire framing and field parsers for the room protocol.

use crate::online::API_HOST;
use serde_json::{json, Map, Value};

/// `vn`: a positive id as a number or as its canonical decimal text; 0 for anything else.
pub(super) fn id_of(value: &Value) -> i64 {
	match value {
		Value::Number(number) => number.as_i64().filter(|id| *id > 0).unwrap_or(0),
		Value::String(text) => {
			let text = text.trim();
			text.parse::<i64>().ok().filter(|id| *id > 0 && id.to_string() == text).unwrap_or(0)
		}
		_ => 0,
	}
}

pub(super) fn flag(value: &Value) -> bool {
	value.as_i64() == Some(1) || value.as_bool() == Some(true)
}

pub(super) fn state_of(value: &Value) -> Option<&'static str> {
	match value.as_str()?.trim() {
		"idle" => Some("idle"),
		"left" => Some("left"),
		"right" => Some("right"),
		_ => None,
	}
}

/// Every `{ a, b/c, ... }` desktop entry inside an `rd` answer or event: a list, `{ d: list }`, `{ l: list }`
/// or one entry (`Oy`, `Fy` in the original).
pub(super) fn desktop_entries<'a>(value: &'a Value, out: &mut Vec<&'a Value>, depth: u8) {
	if depth > 4 {
		return;
	}
	match value {
		Value::Array(items) => items.iter().for_each(|item| desktop_entries(item, out, depth + 1)),
		Value::Object(map) => {
			if let Some(Value::Array(list)) = map.get("l") {
				out.extend(list.iter().filter(|item| item.is_object()));
			} else if map.contains_key("a") && (map.contains_key("b") || map.contains_key("c")) {
				out.push(value);
			} else if let Some(inner) = map.get("d") {
				desktop_entries(inner, out, depth + 1);
			}
		}
		_ => {}
	}
}

pub(super) fn is_nudge(object: &Map<String, Value>) -> bool {
	object.len() == 2 && object.contains_key("o") && object.contains_key("a")
}

#[derive(PartialEq, Debug)]
pub(super) enum Packet {
	/// Engine.IO open: the server's ping interval and timeout in milliseconds.
	Open { ping_interval: u64, ping_timeout: u64 },
	Ping,
	Connected,
	Disconnected,
	ConnectError(String),
	Event { name: String, data: Value },
	Ack { id: u64, data: Value },
	Other,
}

pub(super) fn parse_packet(text: &str) -> Packet {
	let mut chars = text.chars();
	match chars.next() {
		Some('0') => {
			let info: Value = serde_json::from_str(chars.as_str()).unwrap_or(Value::Null);
			Packet::Open {
				ping_interval: info["pingInterval"].as_u64().unwrap_or(25_000),
				ping_timeout: info["pingTimeout"].as_u64().unwrap_or(20_000),
			}
		}
		Some('1') => Packet::Disconnected,
		Some('2') => Packet::Ping,
		Some('4') => parse_socket_io_packet(chars.as_str()),
		_ => Packet::Other,
	}
}

fn parse_socket_io_packet(rest: &str) -> Packet {
	match rest.chars().next() {
		Some('0') => Packet::Connected,
		Some('1') => Packet::Disconnected,
		Some('4') => Packet::ConnectError(rest[1..].chars().take(200).collect()),
		Some(kind @ ('2' | '3')) => {
			let body = &rest[1..];
			let json_at = body.find(['[', '{']).unwrap_or(body.len());
			let id = body[..json_at].rsplit(',').next().unwrap_or("").parse::<u64>().ok();
			let Ok(Value::Array(mut items)) = serde_json::from_str::<Value>(&body[json_at..]) else {
				return Packet::Other;
			};
			if items.is_empty() {
				return Packet::Other;
			}
			if kind == '3' {
				return match id {
					Some(id) => Packet::Ack { id, data: items.swap_remove(0) },
					None => Packet::Other,
				};
			}
			let name = items.remove(0);
			match name.as_str() {
				Some(name) => Packet::Event { name: name.to_string(), data: items.into_iter().next().unwrap_or(Value::Null) },
				None => Packet::Other,
			}
		}
		_ => Packet::Other,
	}
}

/// An ack's `{ c, d }`: the data on success (`c` 0 or 200), else the code.
pub(super) fn ack_result(ack: &Value) -> Result<&Value, i64> {
	match ack["c"].as_i64() {
		Some(0) | Some(200) => Ok(&ack["d"]),
		Some(code) => Err(code),
		None => Err(-1),
	}
}

/// Port of original `Fy(r)` for `rd` acks: accepts a bare list, `{ d: list }`, `{ l: list }`,
/// or a standard `{ c: 0|200, d: ... }` envelope.
pub(super) fn desktop_ack_payload(ack: &Value) -> Option<&Value> {
	if ack.is_array() {
		return Some(ack);
	}
	let map = ack.as_object()?;
	if map.get("d").is_some_and(Value::is_array) {
		return map.get("d");
	}
	if map.get("l").is_some_and(Value::is_array) {
		return Some(ack);
	}
	ack_result(ack).ok()
}

pub(super) fn socket_url(token: &str, room_no: &str, eio: u8) -> Result<url::Url, String> {
	let host = API_HOST.replacen("https://", "wss://", 1);
	let mut url = url::Url::parse(&format!("{host}/socket.io/")).map_err(|error| error.to_string())?;
	url.query_pairs_mut()
		.append_pair("EIO", &eio.to_string())
		.append_pair("transport", "websocket")
		.append_pair("token", token)
		.append_pair("rm", room_no);
	Ok(url)
}

/// Payload for `rc` carrying this user's skin and accessory (`c` omitted when none).
pub(super) fn looks_payload(character: i64, accessory: i64) -> Option<Value> {
	match (character > 0, accessory > 0) {
		(true, true) => Some(json!({ "b": character, "c": accessory })),
		(true, false) => Some(json!({ "b": character })),
		_ => None,
	}
}

pub(super) fn encode_event(name: &str, payload: Option<&Value>) -> String {
	match payload {
		Some(payload) => format!("42{}", json!([name, payload])),
		None => format!("42{}", json!([name])),
	}
}

pub(super) fn encode_request(id: u64, name: &str, payload: &Value) -> String {
	format!("42{id}{}", json!([name, payload]))
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn engine_and_socket_io_packets_are_told_apart() {
		assert_eq!(parse_packet(r#"0{"sid":"x","pingInterval":25000,"pingTimeout":20000}"#), Packet::Open { ping_interval: 25_000, ping_timeout: 20_000 });
		assert_eq!(parse_packet("2"), Packet::Ping);
		assert_eq!(parse_packet(r#"40{"sid":"abc"}"#), Packet::Connected);
		assert_eq!(parse_packet("41"), Packet::Disconnected);
		assert_eq!(parse_packet(r#"44{"message":"no"}"#), Packet::ConnectError(r#"{"message":"no"}"#.into()));
		assert_eq!(parse_packet(r#"42["rj",{"a":7,"n":"N","b":3}]"#), Packet::Event { name: "rj".into(), data: json!({ "a": 7, "n": "N", "b": 3 }) });
		assert_eq!(parse_packet(r#"42["rs"]"#), Packet::Event { name: "rs".into(), data: Value::Null });
		assert_eq!(parse_packet(r#"431[{"c":0,"d":{"r":"R1"}}]"#), Packet::Ack { id: 1, data: json!({ "c": 0, "d": { "r": "R1" } }) });
		assert_eq!(parse_packet(r#"4312[{"c":0}]"#), Packet::Ack { id: 12, data: json!({ "c": 0 }) });
		assert_eq!(parse_packet("42not json"), Packet::Other);
		assert_eq!(parse_packet("3"), Packet::Other);
		assert_eq!(parse_packet(""), Packet::Other);
	}

	#[test]
	fn an_ack_is_a_success_only_for_code_0_or_200() {
		assert!(ack_result(&json!({ "c": 0, "d": 1 })).is_ok());
		assert!(ack_result(&json!({ "c": 200 })).is_ok());
		assert_eq!(ack_result(&json!({ "c": 80007 })), Err(80007));
		assert_eq!(ack_result(&json!({})), Err(-1));
		// `rd` acks also accept bare lists and `{ l: [...] }` / `{ d: [...] }` without `c`.
		assert!(desktop_ack_payload(&json!([{ "a": 1, "b": 2 }])).is_some());
		assert!(desktop_ack_payload(&json!({ "l": [{ "a": 1, "b": 2 }] })).is_some());
		assert!(desktop_ack_payload(&json!({ "d": [{ "a": 1, "b": 2 }] })).is_some());
		assert!(desktop_ack_payload(&json!({ "c": 0, "d": { "l": [] } })).is_some());
		assert!(desktop_ack_payload(&json!({ "c": 500 })).is_none());
	}

	#[test]
	fn ids_are_positive_numbers_or_their_canonical_text() {
		assert_eq!(id_of(&json!(42)), 42);
		assert_eq!(id_of(&json!(" 42 ")), 42);
		assert_eq!(id_of(&json!("042")), 0);
		assert_eq!(id_of(&json!(-1)), 0);
		assert_eq!(id_of(&json!("")), 0);
		assert_eq!(id_of(&json!(null)), 0);
	}

	#[test]
	fn the_socket_url_carries_the_token_and_the_room() {
		let url = socket_url("t&k", "R1", 3).unwrap();
		assert_eq!(url.scheme(), "wss");
		assert_eq!(url.path(), "/socket.io/");
		let pairs: Vec<_> = url.query_pairs().map(|(key, value)| (key.to_string(), value.to_string())).collect();
		assert_eq!(pairs, [("EIO".into(), "3".into()), ("transport".into(), "websocket".into()), ("token".into(), "t&k".into()), ("rm".into(), "R1".into())]);
	}
}
