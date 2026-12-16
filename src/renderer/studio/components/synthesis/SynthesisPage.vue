<script setup lang="ts">
import { computed, ref, watch } from "vue"
import { itemForAsset } from "../../../../domain/online"
import { assetPath, itemName } from "../../../shared/assets"
import type { CatalogItem, HistoryEntry, ItemType, Rarity, SynthesisMode } from "../../../shared/types"
import { RARITIES, RARITY_LABELS, TYPE_LABELS } from "../../lib/constants"
import { loggedIn, synthesize as onlineSynthesize } from "../../online/session"
import { command, itemMap, items, state } from "../../store"
import { toast } from "../../toast"
import AtlasTabBar from "../AtlasTabBar.vue"
import SelectSetting from "../settings/SelectSetting.vue"
import ChestDropMotion from "./ChestDropMotion.vue"

/*
 * 1:1 port of original Wuwa Tappo 1.0.6 `MainPanelExchangeTab` (index-BEU0bKg4.js):
 * individual slot material selection, `.synthesis-atlas-pop` visual picker with category/rarity
 * filters, smart Auto Select, and `ChestDropMotion` pop inside the synthesis circle.
 */

const props = defineProps<{ visible: boolean }>()

const COST: Record<SynthesisMode, number> = { same: 5, upgrade: 10 }
const TYPE_ORDER: ItemType[] = ["character", "accessory", "emote"]
const RARITY_ORDER: Rarity[] = ["epic", "rare", "uncommon", "common"]

const modes = [
	{ value: "upgrade", label: "Upgrade Synthesis" },
	{ value: "same", label: "Same-tier Synthesis" },
]
const categoryOptions = TYPE_ORDER.map(type => ({ value: type, label: TYPE_LABELS[type] }))
const rarityOptions = [
	{ value: "all", label: "All Rarities" },
	...RARITY_ORDER.map(rarity => ({ value: rarity, label: RARITY_LABELS[rarity] })),
]

interface SynthesisReward {
	prizeSrc: string
	rarity: Rarity
	assetType: ItemType
	label: string
	fresh: boolean
}

const mode = ref<SynthesisMode>("upgrade")
const slotIds = ref<Array<string | null>>(Array.from({ length: COST.upgrade }, () => null))
const pickerOpen = ref(false)
const pickerType = ref<ItemType>("character")
const pickerRarity = ref<string>("all")
const working = ref(false)
const lastReward = ref<SynthesisReward | null>(null)
const rewardKey = ref(0)
let lastFailedFillKey: string | null = null

const onlineMode = computed(() => state.value?.settings.onlineMode === true)
const cost = computed(() => COST[mode.value])

const spareOf = (item: CatalogItem) => Math.max(0, (state.value?.owned[item.id] ?? 0) - 1)
const selectedCount = (id: string) => slotIds.value.filter(entry => entry === id).length
const remainingQty = (item: CatalogItem) => Math.max(0, spareOf(item) - selectedCount(item.id))

function isEligible(item: CatalogItem): boolean {
	if (mode.value === "upgrade" && item.rarity === "epic") return false
	return true
}

const filledSlots = computed(() => slotIds.value.map(id => (id ? (itemMap.value.get(id) ?? null) : null)))
const filledIds = computed(() => slotIds.value.filter((id): id is string => id !== null))
const anchorItem = computed(() => filledSlots.value.find(item => item !== null) ?? null)

const canSubmit = computed(() => !working.value && filledIds.value.length === cost.value)

/** Sort order matching original 1.0.6 (`Nt`): rarity high→low, then favorite/name. */
function sortMaterials(list: CatalogItem[]): CatalogItem[] {
	return [...list].sort((a, b) => {
		const rd = RARITIES.indexOf(b.rarity) - RARITIES.indexOf(a.rarity)
		if (rd !== 0) return rd
		return itemName(a).localeCompare(itemName(b))
	})
}

const eligibleBagItems = computed(() =>
	items.value.filter(item => isEligible(item) && (remainingQty(item) > 0 || selectedCount(item.id) > 0)),
)

const pickerItems = computed(() => {
	let list = eligibleBagItems.value.filter(item => item.type === pickerType.value)
	if (pickerRarity.value !== "all") list = list.filter(item => item.rarity === pickerRarity.value)
	return sortMaterials(list)
})

function compactSlots(next: Array<string | null>): Array<string | null> {
	const compacted = next.filter((id): id is string => id !== null)
	while (compacted.length < cost.value) compacted.push(null)
	return compacted.slice(0, cost.value)
}

function clearSlots() {
	slotIds.value = Array.from({ length: cost.value }, () => null)
	lastFailedFillKey = null
}

function closePicker() {
	pickerOpen.value = false
}

function openPicker() {
	if (onlineMode.value && !loggedIn.value) {
		toast("Log in on the Multiplayer tab to synthesize online items")
		return
	}
	pickerType.value = anchorItem.value?.type ?? "character"
	pickerRarity.value = anchorItem.value?.rarity ?? "all"
	pickerOpen.value = true
}

function onSlotClick(index: number) {
	if (onlineMode.value && !loggedIn.value) {
		toast("Log in on the Multiplayer tab to synthesize online items")
		return
	}
	if (slotIds.value[index] !== null) {
		lastReward.value = null
		const next = [...slotIds.value]
		next[index] = null
		slotIds.value = compactSlots(next)
		lastFailedFillKey = null
		return
	}
	openPicker()
}

function addMaterial(item: CatalogItem) {
	lastReward.value = null
	if (filledIds.value.length >= cost.value) return
	const anchor = anchorItem.value
	if (anchor && (item.type !== anchor.type || item.rarity !== anchor.rarity)) {
		toast("Select items of the same type and rarity")
		return
	}
	if (remainingQty(item) <= 0) return
	const emptyAt = slotIds.value.indexOf(null)
	if (emptyAt === -1) return
	const next = [...slotIds.value]
	next[emptyAt] = item.id
	slotIds.value = next
	lastFailedFillKey = null
}

function removeMaterial(item: CatalogItem) {
	lastReward.value = null
	const at = slotIds.value.lastIndexOf(item.id)
	if (at === -1) return
	const next = [...slotIds.value]
	next[at] = null
	slotIds.value = compactSlots(next)
	lastFailedFillKey = null
}

function fillFromPool(pool: CatalogItem[]): boolean {
	let need = cost.value - filledIds.value.length
	const available = pool.reduce((sum, item) => sum + remainingQty(item), 0)
	if (available < need) return false
	const next = [...slotIds.value]
	for (const item of sortMaterials(pool)) {
		const take = Math.min(remainingQty(item), need)
		for (let i = 0; i < take; i++) {
			const at = next.indexOf(null)
			if (at === -1) break
			next[at] = item.id
		}
		need -= take
		if (need <= 0) break
	}
	slotIds.value = next
	return true
}

/** Exact 1.0.6 Auto Select: finishes partial selection first, else picks best complete group. */
function autoSelect() {
	if (working.value) return
	if (onlineMode.value && !loggedIn.value) {
		toast("Log in on the Multiplayer tab to synthesize online items")
		return
	}
	const anchor = anchorItem.value
	const key = slotIds.value.join(",")
	if (anchor && lastFailedFillKey !== key) {
		const matching = items.value.filter(
			item => isEligible(item) && item.type === anchor.type && item.rarity === anchor.rarity && spareOf(item) > 0,
		)
		if (!fillFromPool(matching)) {
			lastFailedFillKey = key
			toast("Not enough duplicate items of this type and rarity")
			return
		}
		lastReward.value = null
		lastFailedFillKey = null
		return
	}
	// Group all eligible items by type+rarity and sort by TYPE_ORDER then highest rarity first.
	const grouped = new Map<string, CatalogItem[]>()
	for (const item of items.value) {
		if (!isEligible(item) || spareOf(item) <= 0) continue
		const gk = `${item.type}:${item.rarity}`
		const arr = grouped.get(gk) ?? []
		arr.push(item)
		grouped.set(gk, arr)
	}
	const best = [...grouped.values()]
		.filter(group => group.reduce((sum, item) => sum + spareOf(item), 0) >= cost.value)
		.sort((a, b) => {
			const td = TYPE_ORDER.indexOf(a[0].type) - TYPE_ORDER.indexOf(b[0].type)
			return td !== 0 ? td : RARITIES.indexOf(b[0].rarity) - RARITIES.indexOf(a[0].rarity)
		})[0]
	if (!best) {
		toast("Not enough duplicate items for synthesis")
		return
	}
	lastReward.value = null
	clearSlots()
	fillFromPool(best)
}

async function submitSynthesis() {
	if (!canSubmit.value) return
	const anchor = anchorItem.value
	if (!anchor) return

	if (onlineMode.value) {
		if (!loggedIn.value) {
			toast("Log in on the Multiplayer tab to synthesize online items")
			return
		}
		const assetIds = filledSlots.value
			.filter((item): item is CatalogItem => item !== null)
			.map(item => item.assetId)
		if (assetIds.length !== cost.value) return
		const ownedBefore = { ...(state.value?.owned ?? {}) }
		working.value = true
		try {
			const reward = await onlineSynthesize(assetIds, mode.value === "same")
			const matched = reward.assetId ? itemForAsset(items.value, reward.assetId) : undefined
			if (matched) {
				lastReward.value = {
					prizeSrc: assetPath(matched.thumbnail),
					rarity: matched.rarity,
					assetType: matched.type,
					label: itemName(matched),
					fresh: !ownedBefore[matched.id],
				}
				rewardKey.value++
			} else if (reward.name) {
				toast(`Synthesized ${reward.name}`)
			}
			clearSlots()
		} catch (error) {
			toast(error instanceof Error ? error.message : String(error))
		} finally {
			working.value = false
		}
		return
	}

	working.value = true
	try {
		const result = await command<HistoryEntry[]>("synthesize", {
			n: 1,
			rarity: anchor.rarity,
			type: anchor.type,
			mode: mode.value,
			itemIds: filledIds.value,
		})
		if (result.ok && result.result?.length) {
			const entry = result.result[0]
			const matched = itemMap.value.get(entry.id)
			if (matched) {
				lastReward.value = {
					prizeSrc: assetPath(matched.thumbnail),
					rarity: matched.rarity,
					assetType: matched.type,
					label: itemName(matched),
					fresh: entry.fresh,
				}
				rewardKey.value++
			}
			clearSlots()
		}
	} finally {
		working.value = false
	}
}

watch(mode, () => {
	lastReward.value = null
	clearSlots()
	closePicker()
})

watch(
	() => props.visible,
	visible => {
		if (!visible) closePicker()
	},
)

// Drop any selected slots whose duplicates were spent or disappeared after a bag sync.
watch(
	() => state.value?.owned,
	() => {
		const counts = new Map<string, number>()
		const next = slotIds.value.map(id => {
			if (!id) return null
			const item = itemMap.value.get(id)
			if (!item || !isEligible(item)) return null
			const used = counts.get(id) ?? 0
			if (used >= spareOf(item)) return null
			counts.set(id, used + 1)
			return id
		})
		if (next.some((id, idx) => id !== slotIds.value[idx])) slotIds.value = compactSlots(next)
	},
)
</script>

<template>
	<section id="page-synthesis" class="page module-block synthesis-panel" :hidden="!visible" @click="closePicker">
		<div class="panel-content" @click="closePicker">
			<AtlasTabBar :model-value="mode" :tabs="modes" @update:model-value="mode = $event as SynthesisMode" />
			<div class="synthesis-body">
				<div class="synthesis-main">
					<div id="synthesisCircle" class="synthesis-success">
						<ChestDropMotion
							v-if="lastReward"
							:key="rewardKey"
							:prize-src="lastReward.prizeSrc"
							:rarity="lastReward.rarity"
							:asset-type="lastReward.assetType"
							:label="lastReward.label"
							:fresh="lastReward.fresh"
						/>
					</div>
					<div id="synthesisSlots" class="synthesis-list">
						<button
							v-for="(item, index) in filledSlots"
							:key="index"
							type="button"
							class="synthesis-item"
							:class="{ 'synthesis-item--filled': !!item }"
							@click.stop="onSlotClick(index)"
						>
							<div v-if="item" class="synthesis-thumb" :class="`synthesis-thumb--${item.rarity}`">
								<img :src="assetPath(item.thumbnail)" :alt="itemName(item)" draggable="false" />
							</div>
							<div v-else class="synthesis-add" />
						</button>
					</div>
					<div class="synthesis-tip" aria-live="polite">
						Combine {{ cost }} items of the same type and rarity to synthesize 1 random
						{{ mode === "same" ? "same-tier" : "higher-tier" }} item.
					</div>
					<div class="synthesis-btns">
						<button
							id="autoSelect"
							type="button"
							class="common-btn"
							:class="{ 'common-btn--disabled': working }"
							:disabled="working"
							@click.stop="autoSelect"
						>
							Auto Select
						</button>
						<button
							type="button"
							class="common-btn"
							:class="{ 'common-btn--disabled': !canSubmit }"
							:disabled="!canSubmit"
							data-synth-count="1"
							@click.stop="submitSynthesis"
						>
							Synthesize
						</button>
					</div>
				</div>
			</div>
		</div>

		<Teleport v-if="pickerOpen" to="#replicaRoot" defer>
			<div class="synthesis-atlas-pop" @click.stop="closePicker">
				<div class="synthesis-atlas-pop-content" @click.stop>
					<button
						type="button"
						class="popup-close"
						aria-label="Close material picker"
						@click.stop="closePicker"
					/>
					<div class="atlas-select">
						<SelectSetting
							:model-value="pickerType"
							:options="categoryOptions"
							label="Category"
							@update:model-value="pickerType = $event as ItemType"
						/>
						<SelectSetting
							:model-value="pickerRarity"
							:options="rarityOptions"
							label="Rarity"
							@update:model-value="pickerRarity = $event"
						/>
					</div>
					<section class="atlas-section common-scrollbar2">
						<div v-if="pickerItems.length === 0" class="empty">No duplicate items available</div>
						<div v-else class="atlas-list">
							<div
								v-for="item in pickerItems"
								:key="item.id"
								class="atlas-item"
								:class="{
									'atlas-item--active': selectedCount(item.id) > 0,
									[`atlas-item--${item.type}`]: true,
								}"
								@click="addMaterial(item)"
							>
								<div class="atlas-thumb" :class="`atlas-thumb--${item.rarity}`">
									<img
										:src="assetPath(item.thumbnail)"
										:alt="itemName(item)"
										loading="lazy"
										decoding="async"
										draggable="false"
									/>
								</div>
								<div class="atlas-name">{{ itemName(item) }}</div>
								<span class="atlas-qty">{{
									remainingQty(item) > 99 ? "99+" : remainingQty(item)
								}}</span>
								<span class="atlas-type-icon" />
								<span
									v-if="selectedCount(item.id) > 0"
									class="atlas-remove"
									title="Remove one"
									@click.stop="removeMaterial(item)"
								/>
							</div>
						</div>
					</section>
				</div>
			</div>
		</Teleport>
	</section>
</template>
