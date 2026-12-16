<script setup lang="ts">
import { computed } from "vue"
import { assetPath, itemName } from "../../shared/assets"
import type { CatalogItem, ChestSide } from "../../shared/types"
import type { ChestBubble, ChestPopup } from "../composables/useChests"

const props = defineProps<{
	bubbles: ChestBubble[]
	busy: boolean
	openingSide: ChestSide | null
	popup: ChestPopup | null
	items: readonly CatalogItem[]
}>()
defineEmits<{ open: [side: ChestSide] }>()

const popupItem = computed(() => {
	const id = props.popup?.assetId
	return id ? props.items.find(item => item.assetId === id) : undefined
})
const popupLabel = computed(() => (popupItem.value ? itemName(popupItem.value) : (props.popup?.name ?? "")))
const popupThumb = computed(() => (popupItem.value ? assetPath(popupItem.value.thumbnail) : ""))
</script>

<template>
	<div v-if="bubbles.length" class="chest-bubbles">
		<template v-for="bubble in bubbles" :key="bubble.side">
			<button
				v-if="bubble.ready"
				type="button"
				class="reward-btn chest-bubble-btn"
				:class="{
					'reward-btn--loading': busy && openingSide !== bubble.side,
					'reward-btn--press reward-btn--open': openingSide === bubble.side,
				}"
				:disabled="busy"
				title="Open Chest"
				aria-label="Open Chest"
				@mousedown.stop
				@pointerdown.stop
				@click.stop="$emit('open', bubble.side)"
			/>
			<div v-else class="chest-bubble countdown" title="Chest Countdown">{{ bubble.text }}</div>
		</template>
	</div>
	<div
		v-if="popup"
		:key="popup.key"
		class="pet-chest-popup"
		:class="{ 'is-error': popup.error, [`rarity-${popupItem?.rarity ?? ''}`]: !!popupItem }"
	>
		<img v-if="popupThumb" class="pet-chest-popup__img" :src="popupThumb" alt="" draggable="false" />
		<span class="pet-chest-popup__label">{{ popupLabel }}</span>
	</div>
</template>
