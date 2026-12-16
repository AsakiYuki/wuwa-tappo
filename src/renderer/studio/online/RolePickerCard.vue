<script setup lang="ts">
import { computed, ref, watch } from "vue"
import { toast } from "../toast"
import { attempt } from "./attempt"
import { SERVER_NAMES } from "./config"
import * as session from "./session"

const { busy, loginRoles, loginSwitching } = session

/* Role choice, as the original's dialog: first the server, then (when it has several) the character. */
const serverId = ref("")
const roleIndex = ref(-1)

const serverName = (id: string) => SERVER_NAMES[id] ?? id
const servers = computed(() => [...new Set(loginRoles.value.map(role => role.serverId))])
const serverRoles = computed(() =>
	loginRoles.value.map((role, index) => ({ role, index })).filter(entry => entry.role.serverId === serverId.value),
)
const chosenRole = computed(() => (roleIndex.value >= 0 ? loginRoles.value[roleIndex.value] : undefined))

watch(loginRoles, () => {
	serverId.value = ""
	roleIndex.value = -1
})
watch(serverId, () => {
	roleIndex.value = serverRoles.value.length === 1 ? serverRoles.value[0].index : -1
})

async function confirmRole() {
	if (!serverId.value) return toast("Select a server")
	if (!chosenRole.value) return toast("Select a character")
	await attempt(() => session.chooseRole(roleIndex.value))
}
</script>

<template>
	<form class="online-card" @submit.prevent="confirmRole">
		<p class="online-note">
			{{
				loginSwitching
					? "Choose the character to switch to."
					: "Choose the server and character to log in with."
			}}
		</p>
		<div class="online-row">
			<select v-model="serverId" class="online-input" aria-label="Server" :disabled="busy">
				<option value="" disabled>Select a server</option>
				<option v-for="id in servers" :key="id" :value="id">{{ serverName(id) }}</option>
			</select>
			<select
				v-if="serverRoles.length > 1"
				v-model.number="roleIndex"
				class="online-input"
				aria-label="Character"
				:disabled="busy"
			>
				<option :value="-1" disabled>Select a character</option>
				<option v-for="entry in serverRoles" :key="entry.role.playerId" :value="entry.index">
					{{ entry.role.name || "Player" }} ({{ entry.role.playerId }})
				</option>
			</select>
		</div>
		<p v-if="chosenRole" class="online-note">
			{{ chosenRole.playerId }}<template v-if="chosenRole.name"> · {{ chosenRole.name }}</template>
		</p>
		<div class="online-row">
			<button class="common-btn" type="submit" :disabled="busy || !chosenRole">Confirm</button>
			<button class="common-btn" type="button" @click="attempt(() => session.cancelBrowserLogin())">
				Cancel
			</button>
		</div>
	</form>
</template>
