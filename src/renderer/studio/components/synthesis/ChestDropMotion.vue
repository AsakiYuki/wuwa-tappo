<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from "vue"
import { assetPath } from "../../../shared/assets"
import type { ItemType, Rarity } from "../../../shared/types"

const props = defineProps<{
	prizeSrc: string
	rarity: Rarity
	assetType: ItemType
	label?: string
	fresh?: boolean
}>()

const ANIM_MS = 1200

const RARITY_LEVEL: Record<Rarity, number> = {
	common: 1,
	uncommon: 2,
	rare: 3,
	epic: 4,
}

const ASSET_CLASS: Record<ItemType, string> = {
	character: "character_skin",
	accessory: "accessory",
	emote: "emote",
}

const FX = {
	purpleRay: assetPath("assets/ui/chest/purple-ray.png"),
	goldRay: assetPath("assets/ui/chest/gold-ray.png"),
	greenStar: assetPath("assets/ui/chest/green-star.png"),
	blueStar: assetPath("assets/ui/chest/blue-star.png"),
	purpleStar: assetPath("assets/ui/chest/purple-star.png"),
	goldStar: assetPath("assets/ui/chest/gold-star.png"),
	ribbonsBlue: assetPath("assets/ui/chest/ribbons-blue.png"),
	ribbonsPurple: assetPath("assets/ui/chest/ribbons-purple.png"),
	ribbonsGold: assetPath("assets/ui/chest/ribbons-gold.png"),
}

const playing = ref(true)
const settled = ref(false)
let timer: number | undefined

function play() {
	window.clearTimeout(timer)
	playing.value = true
	settled.value = false
	timer = window.setTimeout(() => {
		playing.value = false
		settled.value = true
	}, ANIM_MS)
}

watch(
	() => [props.prizeSrc, props.rarity, props.assetType],
	() => play(),
	{ immediate: true },
)
onBeforeUnmount(() => window.clearTimeout(timer))

const classes = computed(() => [
	"chest-drop-motion-root",
	"chest-reward-popup",
	"chest-drop-motion",
	"active",
	`level-${RARITY_LEVEL[props.rarity] ?? 1}`,
	`chest-reward-popup--${props.rarity}`,
	`chest-reward-popup--${ASSET_CLASS[props.assetType] ?? props.assetType}`,
	"chest-drop-motion--pop",
	{ playing: playing.value, settled: settled.value },
])
</script>

<template>
	<div :class="classes" role="img" :aria-label="label || undefined">
		<div class="drop-group">
			<div class="quality-layer purple-rays">
				<div class="ray-spin"><img :src="FX.purpleRay" alt="" draggable="false" /></div>
			</div>
			<div class="quality-layer gold-rays">
				<div class="ray-spin"><img :src="FX.goldRay" alt="" draggable="false" /></div>
			</div>
			<div class="quality-layer green-stars">
				<div class="piece star-piece"><img :src="FX.greenStar" alt="" draggable="false" /></div>
			</div>
			<div class="quality-layer blue-stars">
				<div class="piece star-piece"><img :src="FX.blueStar" alt="" draggable="false" /></div>
			</div>
			<div class="quality-layer purple-stars">
				<div class="piece star-piece"><img :src="FX.purpleStar" alt="" draggable="false" /></div>
			</div>
			<div class="quality-layer gold-stars">
				<div class="piece star-piece"><img :src="FX.goldStar" alt="" draggable="false" /></div>
			</div>
			<div class="layer base-layer base-green" />
			<div class="layer base-layer base-blue" />
			<div class="layer base-layer base-purple" />
			<div class="layer base-layer base-gold" />
			<div class="quality-layer blue-ribbons">
				<div class="piece ribbon-piece"><img :src="FX.ribbonsBlue" alt="" draggable="false" /></div>
			</div>
			<div class="quality-layer purple-ribbons">
				<div class="piece ribbon-piece"><img :src="FX.ribbonsPurple" alt="" draggable="false" /></div>
			</div>
			<div class="quality-layer gold-ribbons">
				<div class="piece ribbon-piece"><img :src="FX.ribbonsGold" alt="" draggable="false" /></div>
			</div>
			<div class="layer prize-layer">
				<img class="prize-image" :src="prizeSrc" alt="" draggable="false" />
			</div>
			<div class="layer base-layer icon-layer" />
		</div>
		<div v-if="label" class="chest-reward-popup__label" :class="{ 'chest-reward-popup__label--new-type': fresh }">
			{{ label }}
		</div>
	</div>
</template>
