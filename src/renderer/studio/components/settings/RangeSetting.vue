<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from "vue"
import { state, updateSettings } from "../../store"
import type { RangeSpec } from "./schema"
import SettingRow from "./SettingRow.vue"

const props = defineProps<{ spec: RangeSpec; disabled?: boolean; live?: boolean }>()

const LIVE_THROTTLE_MS = 100

// Dragging updates a local draft immediately; live sliders also push throttled previews to the pet.
const draft = ref(state.value.settings[props.spec.key])
let lastCommitted = draft.value
let throttleTimer: number | undefined
watch(
	() => state.value.settings[props.spec.key],
	value => {
		draft.value = value
		lastCommitted = value
	},
)

const progress = computed(() => ((draft.value - props.spec.min) / (props.spec.max - props.spec.min)) * 100)
const display = computed(() => {
	if (props.spec.unit === "seconds") return `${draft.value.toFixed(2).replace(/0$/, "")} s`
	if (props.spec.unit === "percent-int") return `${Math.round(draft.value)}%`
	return `${Math.round(draft.value * 100)}%`
})

function flush() {
	window.clearTimeout(throttleTimer)
	throttleTimer = undefined
	if (draft.value === lastCommitted) return
	lastCommitted = draft.value
	void updateSettings({ [props.spec.key]: draft.value })
}

function onInput(event: Event) {
	draft.value = Number((event.target as HTMLInputElement).value)
	if (!props.live || throttleTimer !== undefined) return
	throttleTimer = window.setTimeout(() => {
		throttleTimer = undefined
		if (draft.value !== lastCommitted) {
			lastCommitted = draft.value
			void updateSettings({ [props.spec.key]: draft.value })
		}
	}, LIVE_THROTTLE_MS)
}

onBeforeUnmount(() => window.clearTimeout(throttleTimer))
</script>

<template>
	<SettingRow :title="spec.title" :description="spec.description">
		<div class="setting-content">
			<input
				class="setting-range"
				:data-setting="spec.key"
				:aria-label="spec.title"
				type="range"
				:min="spec.min"
				:max="spec.max"
				:step="spec.step"
				:disabled="disabled"
				:value="draft"
				:style="{ '--range-progress': `${progress}%` }"
				@input="onInput"
				@pointerup="flush"
				@keyup="flush"
				@change="flush"
			/>
			<span :id="`${spec.key}Value`" class="setting-value">{{ display }}</span>
		</div>
	</SettingRow>
</template>
