import { appearanceBody, cleanRedeemCode, parsePresetList, type OnlinePreset } from "../../../domain/online"
import type { ChestReward, ChestSide } from "../../../domain/types"
import { command } from "../store"
import {
	call,
	currentLooks,
	exclusive,
	isOnlineSession,
	positiveIds,
	syncBag,
	syncPresets,
	unexpected,
	user,
} from "./client"
import { fetchUser, refreshStatus } from "./login"

// A chest opened on the desktop put an item in the account's bag.
window.petAPI.onChestOpened(() => {
	if (user.value) void syncBag()
})

export function openChest(side: ChestSide): Promise<ChestReward> {
	return exclusive(async () => {
		const reply = await command<ChestReward>("chest", side)
		if (!reply.ok || !reply.result) throw new Error(reply.error || "The chest could not be opened")
		await refreshStatus()
		await fetchUser()
		return reply.result
	})
}

export function redeem(code: string) {
	const clean = cleanRedeemCode(code)
	if (!clean) throw new Error("Enter a valid redeem code")
	return exclusive(() => call("POST", "api/frontend/redeems/use", { code: clean }))
}

/** The account's presets on the server (not merged into the studio's own presets). */
export function listPresets(): Promise<OnlinePreset[]> {
	return exclusive(async () => {
		const presets = parsePresetList(await call("GET", "api/frontend/presets"))
		if (!presets) throw unexpected("presets")
		return presets
	})
}

export function createPreset(character: number, accessory: number | null, emotes: number[]) {
	const body = appearanceBody(character, accessory, emotes)
	if (!body) throw new Error("Pick a character first")
	return exclusive(() => call("POST", "api/frontend/presets", body))
}

/** Updates an existing preset on the server in place (`PUT api/frontend/presets`, added in 1.0.6). */
export function updatePreset(presetId: number, character: number, accessory: number | null, emotes: number[]) {
	if (!Number.isSafeInteger(presetId) || presetId < 0) throw new Error("Unknown preset")
	const body = appearanceBody(character, accessory, emotes)
	if (!body) throw new Error("Pick a character first")
	return exclusive(() => call("PUT", "api/frontend/presets", { preset_id: presetId, ...body }))
}

export function deletePreset(presetId: number) {
	if (!Number.isSafeInteger(presetId) || presetId < 0) throw new Error("Unknown preset")
	return exclusive(() => call("DELETE", "api/frontend/presets", { preset_id: presetId }))
}

function parseServerPresetId(presetId: string): number | null {
	if (!/^[0-9]{1,15}$/.test(presetId)) return null
	const id = Number(presetId)
	return Number.isSafeInteger(id) && id >= 0 ? id : null
}

/** Best-effort server sync when toggling favorites from the Bag/Atlas in online mode. */
export async function syncFavorite(assetId: number, favorite: boolean) {
	if (!isOnlineSession() || !positiveIds([assetId])) return
	await call("POST", favorite ? "api/frontend/assets/favorites" : "api/frontend/assets/favorites/cancel", {
		asset_id: assetId,
	}).catch(() => undefined)
}

/** Best-effort server sync when creating a preset in online mode. */
export async function syncCreatePreset() {
	const looks = currentLooks()
	if (!isOnlineSession() || !looks) return
	const body = appearanceBody(looks.character, looks.accessory, looks.emotes)
	if (!body) return
	await call("POST", "api/frontend/presets", body)
		.then(() => syncPresets())
		.catch(() => undefined)
}

/** Best-effort server sync when updating a preset in place (`PUT api/frontend/presets`) in online mode. */
export async function syncUpdatePreset(presetId: string) {
	const looks = currentLooks()
	const id = parseServerPresetId(presetId)
	if (!isOnlineSession() || !looks || id === null) return
	const body = appearanceBody(looks.character, looks.accessory, looks.emotes)
	if (!body) return
	await call("PUT", "api/frontend/presets", { preset_id: id, ...body }).catch(() => undefined)
}

/** Best-effort server sync when deleting a preset in online mode. */
export async function syncDeletePreset(presetId: string) {
	const id = parseServerPresetId(presetId)
	if (!isOnlineSession() || id === null) return
	await call("DELETE", "api/frontend/presets", { preset_id: id }).catch(() => undefined)
}

/** Tells the server which outfit and emotes the account wears (what other room members see). */
export function saveAppearance(character: number, accessory: number | null, emotes: number[]) {
	const body = appearanceBody(character, accessory, emotes)
	if (!body) throw new Error("Pick a character first")
	return exclusive(() => call("PUT", "api/frontend/user/me/appearance", body))
}

export function setFavorite(assetId: number, favorite: boolean) {
	if (!positiveIds([assetId])) throw new Error("Unknown item")
	return exclusive(() =>
		call("POST", favorite ? "api/frontend/assets/favorites" : "api/frontend/assets/favorites/cancel", {
			asset_id: assetId,
		}),
	)
}

export interface OnlineSynthesisReward {
	assetId: number
	name: string
	rarity: string
	type: string
}

/** Trades duplicates for a new item. `sameLevel` picks the original's same-rarity route over the next-rarity one. */
export function synthesize(assetIds: number[], sameLevel: boolean): Promise<OnlineSynthesisReward> {
	if (assetIds.length === 0 || assetIds.length > 20 || !positiveIds(assetIds))
		throw new Error("Pick the items to trade")
	return exclusive(async () => {
		const raw = await call<Record<string, unknown>>(
			"POST",
			sameLevel ? "api/frontend/assets/synthesis/same-level" : "api/frontend/assets/synthesis",
			{ asset_ids: assetIds },
		)
		await syncBag()
		const assetId = Number(raw?.asset_id ?? raw?.id ?? 0)
		return {
			assetId: Number.isSafeInteger(assetId) && assetId > 0 ? assetId : 0,
			name: typeof raw?.asset_name === "string" ? raw.asset_name : typeof raw?.name === "string" ? raw.name : "",
			rarity: typeof raw?.rarity_type === "string" ? raw.rarity_type : "",
			type: typeof raw?.asset_type === "string" ? raw.asset_type : "",
		}
	})
}
