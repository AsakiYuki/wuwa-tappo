<script setup lang="ts">
import { computed, onBeforeUnmount, ref } from "vue"
import { command } from "../store"
import { toast } from "../toast"
import { attempt } from "./attempt"
import { AGREEMENT_URL, PRIVACY_URL } from "./config"
import * as session from "./session"

const { busy, loginError, loginStage } = session

const uid = ref("")
const code = ref("")
const agreed = ref(false)

/* The wait for another confirmation code ticks once a second. */
const now = ref(Date.now())
const cooldownTimer = setInterval(() => {
	now.value = Date.now()
}, 1000)
onBeforeUnmount(() => clearInterval(cooldownTimer))

const cooldown = computed(() => Math.max(0, Math.ceil((session.codeCooldownEnd.value - now.value) / 1000)))
const cooldownLabel = computed(() =>
	cooldown.value > 60
		? `Sent ${Math.floor(cooldown.value / 60)}m ${cooldown.value % 60}s`
		: `Resend in ${cooldown.value}s`,
)

function sendCode() {
	now.value = Date.now()
	return attempt(() => session.sendCode(uid.value), "Confirmation code sent")
}

async function logIn() {
	if (!agreed.value) return toast("Agree to the User Agreement and Privacy Policy first")
	if (await attempt(() => session.login(uid.value, code.value), "Logged in")) code.value = ""
}
</script>

<template>
	<div class="online-card">
		<p class="online-note">
			Log in with your Kuro Games account: the login page opens in your browser and brings you back here.
		</p>
		<div class="online-row">
			<button
				class="common-btn"
				type="button"
				:disabled="loginStage === 'waiting'"
				@click="attempt(() => session.startBrowserLogin())"
			>
				{{
					loginStage === "browser"
						? "Open the login page again"
						: loginStage === "waiting"
							? "Logging in…"
							: "Log In with Kuro Account"
				}}
			</button>
			<button
				v-if="loginStage !== 'idle'"
				class="common-btn"
				type="button"
				@click="attempt(() => session.cancelBrowserLogin())"
			>
				Cancel
			</button>
		</div>
		<p v-if="loginError" class="online-note">{{ loginError }}</p>
	</div>

	<form class="online-card" @submit.prevent="logIn">
		<p class="online-note">Log in with your in-game UID. A confirmation code is sent to you in the game.</p>
		<div class="online-row">
			<input
				v-model="uid"
				class="online-input"
				aria-label="UID"
				placeholder="UID"
				inputmode="numeric"
				maxlength="15"
				autocomplete="off"
			/>
			<button class="common-btn" type="button" :disabled="busy || cooldown > 0" @click="sendCode">
				{{ cooldown > 0 ? cooldownLabel : "Send Code" }}
			</button>
		</div>
		<div class="online-row">
			<input
				v-model="code"
				class="online-input"
				aria-label="Confirmation code"
				placeholder="6-digit code"
				inputmode="numeric"
				maxlength="6"
				autocomplete="off"
			/>
			<button class="common-btn" type="submit" :disabled="busy || !agreed">Log In</button>
		</div>
		<label class="online-row online-note">
			<input v-model="agreed" type="checkbox" />
			<span>
				I have read and agree to the
				<a :href="AGREEMENT_URL" @click.prevent="command('open-legal', 'agreement')">User Agreement</a> and
				<a :href="PRIVACY_URL" @click.prevent="command('open-legal', 'privacy')">Privacy Policy</a>.
			</span>
		</label>
	</form>
</template>
