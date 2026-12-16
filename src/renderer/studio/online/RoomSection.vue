<script setup lang="ts">
import { computed, ref } from "vue"
import { state, updateSettings } from "../store"
import { toast } from "../toast"
import { attempt } from "./attempt"
import * as session from "./session"

/** The server's cap on members per room (the original shows "n/20"). */
const MAX_ROOM_MEMBERS = 20

const { busy, room, roomLink, roomMembers, roomNotice, user } = session

const roomNumber = ref("")

const memberCount = computed(() =>
	roomMembers.value.length > 0 ? roomMembers.value.length : (room.value?.members.length ?? 0),
)
const isOwner = computed(() => roomMembers.value.some(member => member.owner && member.id === user.value?.id))

async function copyRoomId() {
	try {
		await navigator.clipboard.writeText(room.value?.roomNo ?? "")
		toast("Room ID copied")
	} catch {
		toast("Could not copy the room ID")
	}
}
</script>

<template>
	<div class="section-title"><h3>Room</h3></div>
	<div v-if="!room" class="online-card">
		<div class="online-row">
			<button class="common-btn" :disabled="busy" @click="attempt(() => session.createRoom())">
				Create Room
			</button>
			<button class="common-btn" :disabled="busy" @click="attempt(() => session.randomJoinRoom())">
				Join Random
			</button>
		</div>
		<form class="online-row" @submit.prevent="attempt(() => session.joinRoom(roomNumber))">
			<input
				v-model="roomNumber"
				class="online-input"
				aria-label="Room number"
				placeholder="Room number"
				maxlength="32"
				autocomplete="off"
			/>
			<button class="common-btn" type="submit" :disabled="busy">Join</button>
		</form>
	</div>
	<div v-else class="online-card room-card">
		<div class="room-head">
			<div>
				<strong class="room-title">Room ({{ memberCount }}/{{ MAX_ROOM_MEMBERS }})</strong>
				<p class="online-note room-id">
					Room ID: {{ room.roomNo }}
					<button
						class="icon-btn"
						type="button"
						title="Copy room ID"
						aria-label="Copy room ID"
						@click="copyRoomId"
					>
						<svg viewBox="0 0 24 24" width="16" height="16" aria-hidden="true">
							<path
								fill="currentColor"
								d="M16 1H4a2 2 0 0 0-2 2v14h2V3h12V1zm3 4H8a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h11a2 2 0 0 0 2-2V7a2 2 0 0 0-2-2zm0 16H8V7h11v14z"
							/>
						</svg>
					</button>
				</p>
			</div>
			<button class="common-btn" type="button" @click="session.leaveRoom()">Leave Room</button>
		</div>

		<div v-if="isOwner" class="room-row">
			<div>
				<strong>Public Room</strong>
				<p class="online-note">Once enabled, other players can join this room via random matching.</p>
			</div>
			<label class="setting-switch">
				<input
					type="checkbox"
					aria-label="Public Room"
					:checked="room.isPublic"
					:disabled="busy"
					@change="attempt(() => session.setRoomPublic(($event.target as HTMLInputElement).checked))"
				/>
				<span class="setting-slider" />
			</label>
		</div>

		<div class="room-row">
			<strong>Only Show My Desktop Pet</strong>
			<label class="setting-switch">
				<input
					type="checkbox"
					aria-label="Only Show My Desktop Pet"
					:checked="state?.settings.onlyShowMyPet === true"
					@change="updateSettings({ onlyShowMyPet: ($event.target as HTMLInputElement).checked })"
				/>
				<span class="setting-slider" />
			</label>
		</div>

		<p v-if="roomLink === 'connecting' || roomLink === 'reconnecting'" class="online-note">
			{{ roomLink === "connecting" ? "Connecting to the room…" : "Reconnecting to the room…" }}
		</p>
		<p v-if="roomNotice" class="online-note">{{ roomNotice }}</p>

		<ul v-if="roomMembers.length > 0" class="room-members">
			<li
				v-for="member in roomMembers"
				:key="member.id"
				class="room-member"
				:class="{ 'is-offline': !member.online }"
			>
				<span class="room-crown" :title="member.owner ? 'Host' : ''">{{ member.owner ? "👑" : "" }}</span>
				<span class="room-name">
					{{ member.nickname }}
					<em v-if="member.id === user?.id">(you)</em>
					<em v-else-if="!member.online">(offline)</em>
				</span>
				<template v-if="member.id !== user?.id">
					<button
						class="icon-btn"
						type="button"
						:class="{ 'is-off': member.hidden }"
						:title="member.hidden ? 'Show this pet' : 'Hide this pet'"
						:aria-label="member.hidden ? 'Show this pet' : 'Hide this pet'"
						:aria-pressed="!member.hidden"
						@click="attempt(() => session.showMember(member.id, member.hidden))"
					>
						<svg v-if="!member.hidden" viewBox="0 0 24 24" width="18" height="18" aria-hidden="true">
							<path
								fill="currentColor"
								d="M12 5C7 5 2.7 8.1 1 12c1.7 3.9 6 7 11 7s9.3-3.1 11-7c-1.7-3.9-6-7-11-7zm0 11.5A4.5 4.5 0 1 1 12 7.5a4.5 4.5 0 0 1 0 9zm0-7.2a2.7 2.7 0 1 0 0 5.4 2.7 2.7 0 0 0 0-5.4z"
							/>
						</svg>
						<svg v-else viewBox="0 0 24 24" width="18" height="18" aria-hidden="true">
							<path
								fill="currentColor"
								d="M2.4 3.8 1 5.2l3.2 3.2C2.9 9.5 1.8 10.7 1 12c1.7 3.9 6 7 11 7 1.7 0 3.3-.4 4.7-1l3.1 3.1 1.4-1.4L2.4 3.8zM12 16.5A4.5 4.5 0 0 1 7.5 12c0-.6.1-1.1.3-1.6l1.6 1.6a2.7 2.7 0 0 0 2.6 2.6l1.6 1.6c-.5.2-1 .3-1.6.3zM12 5c-.9 0-1.7.1-2.5.4l2 2c.2 0 .3-.1.5-.1a4.5 4.5 0 0 1 4.5 4.5c0 .2 0 .3-.1.5l3 3c1.3-1 2.4-2.3 3.1-3.9-1.7-3.9-6-7-11-7z"
							/>
						</svg>
					</button>
					<template v-if="isOwner">
						<button
							class="icon-btn"
							type="button"
							title="Remove from the room"
							aria-label="Remove from the room"
							@click="attempt(() => session.memberAction('kick', member.id))"
						>
							<svg viewBox="0 0 24 24" width="18" height="18" aria-hidden="true">
								<path
									fill="currentColor"
									d="M19 6.4 17.6 5 12 10.6 6.4 5 5 6.4l5.6 5.6L5 17.6 6.4 19l5.6-5.6 5.6 5.6 1.4-1.4-5.6-5.6L19 6.4z"
								/>
							</svg>
						</button>
						<button
							class="common-btn room-transfer"
							type="button"
							:disabled="!member.online"
							@click="attempt(() => session.memberAction('transfer', member.id))"
						>
							Transfer Host
						</button>
					</template>
				</template>
			</li>
		</ul>
		<ul v-else class="room-members">
			<li v-for="(member, index) in room.members" :key="`${member.userId}-${index}`" class="room-member">
				<span class="room-crown"></span>
				<span class="room-name">{{ member.nickname }}</span>
			</li>
		</ul>
	</div>
</template>

<style scoped>
.room-head {
	display: flex;
	align-items: flex-start;
	justify-content: space-between;
	gap: 12px;
}
.room-title {
	font-size: 18px;
}
.room-id {
	display: flex;
	align-items: center;
	gap: 6px;
}
.room-row {
	display: flex;
	align-items: center;
	justify-content: space-between;
	gap: 12px;
	padding: 8px 10px;
	border-radius: 6px;
	background: #fff3dd;
}
.room-members {
	display: flex;
	flex-direction: column;
	gap: 6px;
	margin: 0;
	padding: 0;
	list-style: none;
}
.room-member {
	display: flex;
	align-items: center;
	gap: 8px;
	padding: 6px 10px;
	border-radius: 6px;
	background: #fff3dd;
	font-size: 14px;
}
.room-member.is-offline {
	opacity: 0.55;
}
.room-crown {
	width: 22px;
	text-align: center;
}
.room-name {
	flex: 1;
	min-width: 0;
	overflow: hidden;
	text-overflow: ellipsis;
	white-space: nowrap;
}
.room-name em {
	margin-left: 4px;
	font-style: normal;
	opacity: 0.7;
}
.icon-btn {
	display: inline-flex;
	align-items: center;
	justify-content: center;
	width: 28px;
	height: 28px;
	padding: 0;
	border: 0;
	border-radius: 50%;
	background: transparent;
	color: #8e5e43;
	cursor: pointer;
}
.icon-btn:hover {
	background: #f7dcb4;
}
.icon-btn.is-off {
	opacity: 0.5;
}
.room-transfer {
	height: 28px;
	padding: 0 12px;
	font-size: 13px;
}
</style>
