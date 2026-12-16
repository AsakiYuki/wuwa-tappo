import { computed, ref, shallowRef } from "vue"
import { clickBalance, parseBag, parsePresetList, parseUser, type OnlineUser } from "../../../domain/online"
import type { ChestClock } from "../../../domain/types"
import type { OnlineReply } from "../../shared/types"
import { command, items, state } from "../store"
import { LOGIN_ERROR_TEXT } from "./config"

/*
 * Shared online transport and account state. The login token never reaches the renderer:
 * src-tauri/src/online/ keeps it and attaches it to requests.
 */

export const online = window.petAPI.online

export const user = shallowRef<OnlineUser | null>(null)
export const loggedIn = ref(false)
/** Taps since login that the server has not been told about, from the app. */
export const pendingClicks = ref(0)
/** Clicks spent on chests since `user` was last fetched (the fetch already counts them). */
export const spentClicks = ref(0)
export const busy = ref(false)
/** Why the account's bag could not be loaded (the online profile then owns only the starter items). */
export const bagNotice = ref("")

/** Live server countdowns for the two desktop chests (updated via `chest-clock`). */
export const chestClock = shallowRef<ChestClock | null>(null)
export const chestClockAt = ref(performance.now())

export const balance = computed(() => clickBalance(user.value, spentClicks.value, pendingClicks.value))

/** The server code inside an error text the app built (`... (code N, HTTP M)` or `Error code: N ...`). */
export function errorCode(message: string): number | null {
	const match = /\(code (-?\d+)[,)]/.exec(message) ?? /^Error code: (-?\d+)/.exec(message)
	return match ? Number(match[1]) : null
}

/** The original's wording for the login-related codes; any other message stays as the server sent it. */
export function loginMessage(message: string): string {
	const code = errorCode(message)
	return (code !== null && LOGIN_ERROR_TEXT[code]) || message
}

export const unexpected = (what: string) =>
	new Error(`The server's ${what} reply was not in the expected format (see "Online" in the README)`)

export const positiveIds = (ids: number[]) => ids.every(id => Number.isSafeInteger(id) && id > 0)

export const isOnlineSession = () => loggedIn.value && state.value?.settings.onlineMode === true

export async function call<T>(method: "GET" | "POST" | "PUT" | "DELETE", endpoint: string, body?: unknown): Promise<T> {
	const reply: OnlineReply<T> = await online.request<T>(method, endpoint, body)
	if (!reply.ok) throw new Error(reply.error || "The request failed")
	return reply.data as T
}

/** Runs one user action with the busy flag set; only one action runs at a time. */
export async function exclusive<T>(action: () => Promise<T>): Promise<T> {
	if (busy.value) throw new Error("Another request is still running")
	busy.value = true
	try {
		return await action()
	} finally {
		busy.value = false
	}
}

/** The equipped outfit as the server knows it: catalog asset ids. Null while the catalog is not loaded. */
export function currentLooks() {
	const current = state.value
	if (!current) return null
	const asset = (id: string) => items.value.find(item => item.id === id)?.assetId
	const character = asset(current.character)
	if (!character) return null
	return {
		character,
		accessory: current.accessory ? (asset(current.accessory) ?? null) : null,
		emotes: current.emotes.map(asset).filter((id): id is number => typeof id === "number" && id > 0),
	}
}

function adoptChestClock(next: ChestClock | null) {
	chestClock.value = next
	chestClockAt.value = performance.now()
}

window.petAPI.onChestClock(adoptChestClock)

export async function refreshChestClock() {
	const reply = await command<ChestClock>("chest-clock")
	if (reply.ok && reply.result) adoptChestClock(reply.result)
}

/**
 * The online profile owns what the account's bag lists, not what the offline collection has: the bag is
 * fetched and handed to the collection (domain/profile.ts). A failure is a notice; the profile stays as it was.
 */
export async function syncBag() {
	bagNotice.value = ""
	try {
		const entries = parseBag(await call("POST", "api/frontend/bags/list", {}))
		if (!entries) {
			bagNotice.value = "The server's bag reply was not in the expected format (see 'Online' in the README)"
			return
		}
		const result = await command("online-bag", entries)
		if (!result.ok) bagNotice.value = result.error || "Could not apply the bag"
	} catch (error) {
		bagNotice.value = error instanceof Error ? error.message : String(error)
	}
}

/** Best-effort fetch of server-saved presets into the online profile. */
export async function syncPresets() {
	try {
		const list = parsePresetList(await call("GET", "api/frontend/presets"))
		if (list) await command("online-presets", list)
	} catch {
		/* non-fatal: local online-profile presets stay intact */
	}
}

export async function applyLoadedUser(parsed: OnlineUser) {
	user.value = parsed
	spentClicks.value = 0
	await syncBag()
	await syncPresets()
	await refreshChestClock()
}

export async function loadAccount() {
	const parsed = parseUser(await call("GET", "api/frontend/user/me"))
	if (!parsed) throw unexpected("account")
	await applyLoadedUser(parsed)
}

/** Reads whether a session exists and the unreported clicks; false if the app cannot say. */
export async function refreshSessionStatus(): Promise<boolean> {
	try {
		const status = await online.status()
		if (!status.ok) return false
		loggedIn.value = status.loggedIn
		pendingClicks.value = Number.isSafeInteger(status.pendingClicks) ? Math.max(0, status.pendingClicks) : 0
		if (!status.loggedIn) user.value = null
		return true
	} catch {
		return false
	}
}
