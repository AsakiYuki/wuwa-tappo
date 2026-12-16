<script setup lang="ts">
import { computed, onBeforeUnmount, ref } from "vue"
import { itemForAsset } from "../../../domain/online"
import type { ChestReward, ChestSide } from "../../../domain/types"
import { clockText } from "../../pet/composables/useChests"
import { assetPath, itemName } from "../../shared/assets"
import { items } from "../store"
import { toast } from "../toast"
import { attempt } from "./attempt"
import { CHEST_MIN_CLICKS, ONLINE_CHESTS } from "./config"
import * as session from "./session"

const { balance, busy, chestClock, chestClockAt } = session

const redeemCode = ref("")
const lastChest = ref<ChestReward | null>(null)

const perfNow = ref(performance.now())
const clockTimer = setInterval(() => {
	perfNow.value = performance.now()
}, 1000)
onBeforeUnmount(() => clearInterval(clockTimer))

const chestCards = computed(() => {
	const clock = chestClock.value
	const elapsed = Math.max(0, perfNow.value - chestClockAt.value)
	return ONLINE_CHESTS.map(slot => {
		const raw = clock?.loggedIn ? clock[slot.side] : null
		const remaining = raw === null || raw === undefined ? null : Math.max(0, raw - elapsed)
		const ready = remaining !== null && remaining <= 0 && balance.value >= slot.cost
		const statusText =
			remaining === null
				? "Checking server clock…"
				: remaining > 0
					? `Cooldown ${clockText(remaining)}`
					: balance.value < slot.cost
						? `Needs ${CHEST_MIN_CLICKS.toLocaleString()} clicks`
						: `Ready · ${slot.cost.toLocaleString()} clicks`
		return { ...slot, ready, statusText }
	})
})

const rewardCard = computed(() => {
	const reward = lastChest.value
	if (!reward) return null
	const item = itemForAsset(items.value, reward.assetId)
	return {
		key: `${reward.assetId}-${reward.side}`,
		name: item ? itemName(item) : reward.name || `Item ${reward.assetId}`,
		thumbnail: item ? assetPath(item.thumbnail) : "",
		rarity: item?.rarity ?? "",
	}
})

async function openChest(side: ChestSide) {
	try {
		lastChest.value = await session.openChest(side)
		toast(`Opened ${lastChest.value.name}`)
	} catch (error) {
		toast(error instanceof Error ? error.message : String(error))
	}
}

async function redeem() {
	if (await attempt(() => session.redeem(redeemCode.value), "Code redeemed")) redeemCode.value = ""
}
</script>

<template>
	<div class="section-title"><h3>Chests</h3></div>
	<div class="online-chests">
		<button
			v-for="chest in chestCards"
			:key="chest.side"
			class="online-chest"
			:disabled="busy || !chest.ready"
			@click="openChest(chest.side)"
		>
			<span class="reward-btn online-chest__icon" aria-hidden="true" />
			<span>{{ chest.label }}</span>
			<small>{{ chest.statusText }}</small>
		</button>
	</div>
	<div v-if="rewardCard" class="online-rewards">
		<article :key="rewardCard.key" class="online-reward" :class="`online-reward--${rewardCard.rarity}`">
			<img v-if="rewardCard.thumbnail" :src="rewardCard.thumbnail" draggable="false" />
			<span>{{ rewardCard.name }}</span>
		</article>
	</div>
	<p v-if="lastChest" class="online-note">
		Rewards belong to your online account and have been synced to your online bag.
	</p>

	<div class="section-title"><h3>Redeem Code</h3></div>
	<form class="online-row" @submit.prevent="redeem">
		<input
			v-model="redeemCode"
			class="online-input"
			aria-label="Redeem code"
			placeholder="Code"
			maxlength="64"
			autocomplete="off"
		/>
		<button class="common-btn" type="submit" :disabled="busy">Redeem</button>
	</form>
</template>

<style scoped>
.online-chests {
	display: flex;
	flex-wrap: wrap;
	gap: 12px;
}
.online-chest {
	display: flex;
	flex-direction: column;
	align-items: center;
	gap: 2px;
	width: 120px;
	padding: 10px;
	border: 1px solid #e7b77c;
	border-radius: 8px;
	background: #fff3dd;
	color: #8e5e43;
	cursor: pointer;
}
.online-chest:disabled {
	opacity: 0.45;
	cursor: not-allowed;
}
.online-chest__icon {
	margin: 6px 0 4px;
	pointer-events: none;
}
.online-chest:hover:not(:disabled) .online-chest__icon:after {
	transform: rotate(-14deg);
}
.online-rewards {
	display: flex;
	flex-wrap: wrap;
	gap: 8px;
}
.online-reward {
	display: flex;
	flex-direction: column;
	align-items: center;
	width: 84px;
	padding: 6px;
	border: 1px solid #e7c398;
	border-radius: 6px;
	background: #fff3dd;
	font-size: 12px;
	text-align: center;
	color: #8e5e43;
}
.online-reward img {
	width: 56px;
	height: 56px;
	object-fit: contain;
}
</style>
