//! Room member model and roster state transitions.

use super::protocol::{desktop_entries, flag, id_of, state_of};
use serde::Serialize;
use serde_json::Value;

pub(super) const MAX_MEMBERS: usize = 64;
const DEFAULT_NICKNAME: &str = "Rover";

#[derive(Clone, Serialize, PartialEq, Debug)]
#[serde(rename_all = "camelCase")]
pub(super) struct Member {
	pub id: i64,
	pub nickname: String,
	pub owner: bool,
	pub online: bool,
	pub character_asset_id: i64,
	pub part_asset_id: i64,
	pub state: &'static str,
	/// This user chose not to see this member's pet (the eye in the member list). Local only.
	pub hidden: bool,
	/// Counts the taps this member made (the rc event with a, from the server); the overlay moves a hand on each.
	pub tap: u32,
}

impl Member {
	fn new(id: i64) -> Self {
		Member {
			id,
			nickname: DEFAULT_NICKNAME.into(),
			owner: false,
			online: true,
			character_asset_id: 0,
			part_asset_id: 0,
			state: "idle",
			hidden: false,
			tap: 0,
		}
	}
}

#[derive(Default)]
pub(super) struct Roster {
	pub members: Vec<Member>,
	/// The room's public flag (the rm answer's p), once known.
	pub public: Option<bool>,
}

impl Roster {
	fn upsert(&mut self, id: i64) -> Option<&mut Member> {
		if let Some(at) = self.members.iter().position(|member| member.id == id) {
			return self.members.get_mut(at);
		}
		if self.members.len() >= MAX_MEMBERS {
			return None;
		}
		self.members.push(Member::new(id));
		self.members.last_mut()
	}

	/// The `rm` answer's `m`: who is in the room, who owns it and who is online. Looks are kept.
	pub(super) fn snapshot(&mut self, list: &Value) {
		let Some(list) = list.as_array() else { return };
		let previous = std::mem::take(&mut self.members);
		for entry in list.iter().take(MAX_MEMBERS) {
			let id = id_of(&entry["u"]);
			if id == 0 {
				continue;
			}
			let mut member = previous.iter().find(|member| member.id == id).cloned().unwrap_or_else(|| Member::new(id));
			member.owner = flag(&entry["o"]);
			member.online = flag(&entry["l"]);
			if let Some(name) = entry["n"].as_str().map(str::trim).filter(|name| !name.is_empty()) {
				member.nickname = name.chars().take(64).collect();
			}
			self.members.push(member);
		}
	}

	/// A member's looks and hand (`rj`, `rc`, and the entries of `rd`). The member is online by it.
	pub(super) fn appearance(&mut self, entry: &Value) {
		let id = id_of(&entry["a"]);
		if id == 0 {
			return;
		}
		let Some(member) = self.upsert(id) else { return };
		member.online = true;
		if let Some(name) = entry["n"].as_str().map(str::trim).filter(|name| !name.is_empty()) {
			member.nickname = name.chars().take(64).collect();
		}
		let character = id_of(&entry["b"]);
		if character > 0 {
			member.character_asset_id = character;
		}
		// No `c`, or an empty or zero one, means no accessory (`co`).
		if entry.get("c").is_some() {
			member.part_asset_id = id_of(&entry["c"]);
		}
		if let Some(state) = state_of(&entry["d"]) {
			member.state = state;
		}
	}

	pub(super) fn desktop(&mut self, data: &Value) {
		let mut entries = Vec::new();
		desktop_entries(data, &mut entries, 0);
		for entry in entries {
			self.appearance(entry);
		}
	}

	/// Members tapped: ids is the server's id|id|....
	pub(super) fn tapped(&mut self, ids: &str) {
		for id in ids.split('|').map(|id| id_of(&Value::String(id.trim().to_string()))).filter(|id| *id > 0) {
			if let Some(member) = self.members.iter_mut().find(|member| member.id == id) {
				member.tap = member.tap.wrapping_add(1);
			}
		}
	}

	pub(super) fn leave(&mut self, id: i64) {
		self.members.retain(|member| member.id != id);
	}

	pub(super) fn offline(&mut self, id: i64) {
		if let Some(member) = self.members.iter_mut().find(|member| member.id == id) {
			member.online = false;
			member.state = "idle";
		}
	}

	pub(super) fn set_owner(&mut self, owner: i64) {
		for member in &mut self.members {
			member.owner = member.id == owner;
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use serde_json::json;

	#[test]
	fn a_snapshot_lists_the_room_and_keeps_known_looks() {
		let mut roster = Roster::default();
		roster.appearance(&json!({ "a": 2, "n": "B", "b": 11, "c": 22, "d": "left" }));
		roster.snapshot(&json!([{ "u": 1, "n": "A", "o": 1, "l": 1 }, { "u": 2, "n": "B", "o": 0, "l": 0 }, { "u": 0 }]));
		assert_eq!(roster.members.len(), 2);
		assert!(roster.members[0].owner && roster.members[0].online);
		let two = &roster.members[1];
		assert!(!two.online && !two.owner);
		assert_eq!((two.character_asset_id, two.part_asset_id, two.state), (11, 22, "left"));
	}

	#[test]
	fn looks_come_from_lists_wrappers_and_single_entries() {
		let mut roster = Roster::default();
		roster.desktop(&json!({ "c": 0, "d": [{ "a": 5, "b": 1, "c": 2, "d": "idle" }, { "a": 6, "b": "3", "c": "", "d": "right" }] }));
		assert_eq!(
			roster.members.iter().map(|member| (member.id, member.character_asset_id, member.part_asset_id, member.state)).collect::<Vec<_>>(),
			[(5, 1, 2, "idle"), (6, 3, 0, "right")]
		);
		roster.desktop(&json!({ "l": [{ "a": 5, "b": 9 }] }));
		assert_eq!(roster.members[0].character_asset_id, 9);
		assert_eq!(roster.members[0].part_asset_id, 2, "a missing `c` leaves the accessory alone");
		roster.appearance(&json!({ "a": 5, "c": 0, "d": "sideways" }));
		assert_eq!((roster.members[0].part_asset_id, roster.members[0].state), (0, "idle"), "`c` 0 takes it off, an unknown hand is ignored");
		roster.desktop(&json!("nothing"));
		assert_eq!(roster.members.len(), 2);
	}

	#[test]
	fn members_leave_go_offline_and_pass_ownership() {
		let mut roster = Roster::default();
		roster.snapshot(&json!([{ "u": 1, "o": 1, "l": 1 }, { "u": 2, "o": 0, "l": 1 }]));
		roster.appearance(&json!({ "a": 2, "b": 4, "d": "left" }));
		roster.set_owner(2);
		assert_eq!((roster.members[0].owner, roster.members[1].owner), (false, true));
		roster.offline(2);
		assert_eq!((roster.members[1].online, roster.members[1].state), (false, "idle"));
		roster.leave(1);
		assert_eq!(roster.members.len(), 1);
	}

	#[test]
	fn taps_count_for_the_members_named_and_for_nobody_else() {
		let mut roster = Roster::default();
		roster.snapshot(&json!([{ "u": 1 }, { "u": 2 }]));
		roster.tapped("2|2| 1 |9|x||");
		assert_eq!((roster.members[0].tap, roster.members[1].tap), (1, 2));
	}
}
