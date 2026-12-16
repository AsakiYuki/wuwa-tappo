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

const onlyShowMyPet = computed(() => state.value?.settings.onlyShowMyPet === true)
const memberCount = computed(() =>
	roomMembers.value.length > 0 ? roomMembers.value.length : (room.value?.members.length ?? 0),
)
const isOwner = computed(() => roomMembers.value.some(member => member.owner && member.id === user.value?.id))

async function copyRoomId() {
	const id = room.value?.roomNo?.trim()
	if (!id) return
	try {
		await navigator.clipboard.writeText(id)
		toast("Room ID copied")
	} catch {
		toast("Could not copy the room ID")
	}
}
</script>

<template>
	<div class="section-title"><h3>Room</h3></div>
	<template v-if="!room">
		<div class="room-entry-actions">
			<button class="common-btn" type="button" :disabled="busy" @click="attempt(() => session.createRoom())">
				Create Room
			</button>
			<button class="common-btn" type="button" :disabled="busy" @click="attempt(() => session.randomJoinRoom())">
				Join Random
			</button>
		</div>
		<form class="join-rooms" @submit.prevent="attempt(() => session.joinRoom(roomNumber))">
			<input
				v-model.trim="roomNumber"
				class="join-rooms-input"
				type="text"
				aria-label="Room ID"
				placeholder="Enter Room ID"
				maxlength="32"
				autocomplete="off"
				:disabled="busy"
			/>
			<button class="join-rooms-btn" type="submit" :disabled="busy">Join Room</button>
		</form>
		<p v-if="roomNotice" class="room-unavailable-hint">{{ roomNotice }}</p>
	</template>

	<template v-else>
		<div class="room-info">
			<div class="room-qty">Room ({{ memberCount }}/{{ MAX_ROOM_MEMBERS }})</div>
			<div class="room-number">
				Room ID: {{ room.roomNo }}
				<span
					class="room-number-copy"
					role="button"
					tabindex="0"
					title="Copy room ID"
					aria-label="Copy room ID"
					@click="copyRoomId"
					@keydown.enter.prevent="copyRoomId"
				/>
			</div>
			<button class="common-btn leave-room-btn" type="button" @click="session.leaveRoom()">Leave Room</button>
		</div>

		<div v-if="isOwner" class="setting-item room-setting">
			<div class="setting-label">
				<div class="setting-title">Public Room</div>
				<div class="setting-sub">Once enabled, other players can join this room via random matching.</div>
			</div>
			<div class="setting-content">
				<label class="setting-switch">
					<input
						type="checkbox"
						role="switch"
						aria-label="Public Room"
						:checked="room.isPublic"
						:disabled="busy"
						@change="attempt(() => session.setRoomPublic(($event.target as HTMLInputElement).checked))"
					/>
					<span class="setting-slider" />
				</label>
			</div>
		</div>

		<label class="setting-item room-setting">
			<span class="setting-title">Only Show My Desktop Pet</span>
			<span class="setting-content">
				<span class="setting-switch">
					<input
						type="checkbox"
						role="switch"
						aria-label="Only Show My Desktop Pet"
						:checked="onlyShowMyPet"
						@change="updateSettings({ onlyShowMyPet: ($event.target as HTMLInputElement).checked })"
					/>
					<span class="setting-slider" />
				</span>
			</span>
		</label>

		<p v-if="roomLink === 'connecting' || roomLink === 'reconnecting'" class="room-unavailable-hint">
			{{ roomLink === "connecting" ? "Connecting to the room…" : "Reconnecting to the room…" }}
		</p>
		<p v-if="roomNotice" class="room-unavailable-hint">{{ roomNotice }}</p>

		<ul v-if="roomMembers.length > 0" class="room-members">
			<li v-for="member in roomMembers" :key="member.id" :class="{ 'room-owner': member.owner }">
				<span class="room-member-name">
					{{ member.nickname }}
				</span>
				<span v-if="member.id !== user?.id && !member.online" class="room-member-offline">Offline</span>
				<button
					v-else-if="member.id !== user?.id"
					type="button"
					class="room-visible-btn"
					:class="{ 'room-invisible': member.hidden }"
					:disabled="onlyShowMyPet"
					:title="member.hidden ? 'Show this pet' : 'Hide this pet'"
					:aria-label="member.hidden ? 'Show this pet' : 'Hide this pet'"
					:aria-pressed="!member.hidden"
					@click="attempt(() => session.showMember(member.id, member.hidden))"
				/>
				<span v-if="isOwner && member.id !== user?.id" class="room-member-actions">
					<button
						type="button"
						class="room-kick-btn"
						title="Remove from the room"
						aria-label="Remove from the room"
						@click="attempt(() => session.memberAction('kick', member.id))"
					/>
					<button
						type="button"
						class="room-transfer-btn"
						:disabled="!member.online"
						@click="attempt(() => session.memberAction('transfer', member.id))"
					>
						Transfer Host
					</button>
				</span>
			</li>
		</ul>
		<ul v-else-if="room.members.length > 0" class="room-members">
			<li v-for="(member, index) in room.members" :key="`${member.userId}-${index}`">
				<span class="room-member-name">{{ member.nickname }}</span>
			</li>
		</ul>
	</template>
</template>
