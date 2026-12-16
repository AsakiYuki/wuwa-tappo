<script setup lang="ts">
import { computed, onBeforeUnmount, watch } from "vue"
import { state } from "../store"
import { toast } from "../toast"
import { attempt } from "./attempt"
import ChestsSection from "./ChestsSection.vue"
import { STATUS_POLL_MS } from "./config"
import LoginSection from "./LoginSection.vue"
import RolePickerCard from "./RolePickerCard.vue"
import RoomSection from "./RoomSection.vue"
import * as session from "./session"

const props = defineProps<{ visible: boolean }>()

const { bagNotice, balance, busy, loggedIn, loginError, loginRoles, loginStage, pendingClicks, user } = session

const enabled = computed(() => state.value?.settings.onlineMode === true)
const choosing = computed(() => loginStage.value === "choose" && loginRoles.value.length > 0)

watch(loginError, message => {
	if (message && loggedIn.value) toast(message)
})

/* While the page is open the app is asked how many clicks the server has not seen. */
let poll: ReturnType<typeof setInterval> | undefined
function stopPolling() {
	clearInterval(poll)
	poll = undefined
}
watch(
	() => props.visible && enabled.value,
	active => {
		stopPolling()
		if (!active) return
		void attempt(() => session.refreshAccount())
		poll = setInterval(() => void session.refreshStatus(), STATUS_POLL_MS)
	},
	{ immediate: true },
)
onBeforeUnmount(stopPolling)
</script>

<template>
	<section id="page-online" class="page module-block room-module online-page" :hidden="!visible">
		<div class="panel-content online-content">
			<div class="section-title">
				<h3>Online Account</h3>
				<span v-if="loggedIn && user">UID {{ user.userId }}</span>
			</div>

			<RolePickerCard v-if="choosing" />

			<LoginSection v-if="!loggedIn && !choosing" />

			<template v-else>
				<div class="online-card">
					<div class="online-row online-row--between">
						<div>
							<strong>{{ user?.nickname ?? "Loading…" }}</strong>
							<p class="online-note">
								Clicks available: <strong>{{ balance.toLocaleString() }}</strong>
								<span v-if="pendingClicks > 0">
									({{ pendingClicks.toLocaleString() }} not yet reported)</span
								>
							</p>
						</div>
						<div class="online-row">
							<button
								class="common-btn"
								:disabled="busy"
								@click="attempt(() => session.refreshAccount())"
							>
								Refresh
							</button>
							<button
								class="common-btn"
								:disabled="busy || loginStage !== 'idle'"
								title="Pick another character of your Kuro account"
								@click="attempt(() => session.switchCharacter())"
							>
								Switch Character
							</button>
							<button
								class="common-btn"
								:disabled="busy"
								title="Ask the server for a new login token"
								@click="attempt(() => session.renewSession(), 'Session renewed')"
							>
								Renew
							</button>
							<button
								class="common-btn"
								:disabled="busy"
								@click="attempt(() => session.logout(), 'Logged out')"
							>
								Log Out
							</button>
						</div>
					</div>
				</div>

				<p v-if="bagNotice" class="online-note">{{ bagNotice }}</p>
				<ChestsSection />
				<RoomSection />
			</template>
		</div>
	</section>
</template>

<style scoped>
.online-content {
	display: flex;
	flex-direction: column;
	gap: 12px;
	overflow-y: auto;
}
.online-page :deep(.online-card) {
	display: flex;
	flex-direction: column;
	gap: 10px;
	padding: 12px 14px;
	border: 1px solid #e7c398;
	border-radius: 8px;
	background: #fdf5df;
	color: #8e5e43;
}
.online-page :deep(.online-note) {
	margin: 0;
	font-size: 13px;
	color: #8e7b6a;
}
.online-page :deep(.online-row) {
	display: flex;
	flex-wrap: wrap;
	align-items: center;
	gap: 8px;
}
.online-page :deep(.online-row--between) {
	justify-content: space-between;
}
.online-page :deep(.online-input) {
	flex: 1 1 180px;
	min-width: 0;
	height: 34px;
	padding: 0 10px;
	border: 1px solid #e7b77c;
	border-radius: 6px;
	background: #fff3dd;
	color: #8e5e43;
	font: inherit;
}
</style>
