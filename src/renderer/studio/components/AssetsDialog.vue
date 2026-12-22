<script setup lang="ts">
import { computed, onMounted, ref, shallowRef } from "vue"
import type { AssetStatus } from "../../shared/types"
import { command } from "../store"
import ModalDialog from "./ModalDialog.vue"

/** Offers to download the game's images, which the app does not ship, while any are missing. */
const status = shallowRef<AssetStatus | null>(null)
const open = ref(false)
const percent = computed(() => (status.value?.total ? Math.floor((status.value.done / status.value.total) * 100) : 0))

onMounted(async () => {
	window.petAPI.onAssets(next => (status.value = next))
	const reply = await command<AssetStatus>("assets-status")
	status.value = reply.result ?? null
	open.value = (status.value?.missing ?? 0) > 0
})
</script>

<template>
	<ModalDialog id="assetsDialog" v-model:open="open">
		<template v-if="status">
			<h2>Download game images</h2>
			<p>
				Characters, accessories and emotes belong to Kuro Games and are not part of this app. Download them from
				Kuro Games' server to this computer; all of them are about 110 MB. Afterwards the app works offline.
			</p>
			<p>Missing images: {{ status.missing }}</p>
			<template v-if="status.running">
				<progress :value="status.done" :max="status.total || 1" aria-label="Download progress" />
				<p role="status">{{ percent }}% · {{ status.done }} / {{ status.total }}</p>
			</template>
			<p v-else-if="status.error" role="alert">
				{{ status.error }}. Check your connection and try again; finished images are kept.
			</p>
			<div class="result-footer">
				<button class="common-btn" @click="open = false">{{ status.running ? "Hide" : "Later" }}</button>
				<button class="common-btn" :disabled="status.running" @click="command('assets-download')">
					{{ status.error ? "Try Again" : "Download" }}
				</button>
			</div>
		</template>
	</ModalDialog>
</template>
