import { computed, onBeforeUnmount, watch, type Ref } from "vue"
import type { PetAPI, Settings } from "../../shared/types"

/*
 * Official Wuwa Tappo 1.0.6's 30-minute Random Desktop Pet Outfit scheduler.
 * Keeps the next trigger deadline in localStorage so restarting the app preserves the countdown.
 */

export const RANDOM_OUTFIT_INTERVAL_MS = 30 * 60 * 1000
const DEADLINE_KEY = "wuwatappo-random-outfit-deadline"

function readDeadline(): number | null {
	try {
		const raw = Number(localStorage.getItem(DEADLINE_KEY))
		return Number.isFinite(raw) && raw > 0 ? raw : null
	} catch {
		return null
	}
}

function writeDeadline(deadline: number | null) {
	try {
		if (deadline === null) localStorage.removeItem(DEADLINE_KEY)
		else localStorage.setItem(DEADLINE_KEY, String(deadline))
	} catch {
		/* localStorage unavailable; the timer still works for the current session */
	}
}

export function useRandomOutfit(api: PetAPI, settings: Ref<Settings | undefined>) {
	const enabled = computed(() => Boolean(settings.value?.randomCharacter || settings.value?.randomAccessory))
	let timer: number | undefined
	let running = false

	function stop() {
		if (timer !== undefined) {
			window.clearTimeout(timer)
			timer = undefined
		}
	}

	function schedule(delayMs: number) {
		stop()
		timer = window.setTimeout(() => void trigger(), Math.max(0, delayMs))
	}

	async function trigger() {
		if (!enabled.value || running) return
		running = true
		try {
			await api.command("random-outfit")
		} finally {
			running = false
			if (enabled.value) {
				const next = Date.now() + RANDOM_OUTFIT_INTERVAL_MS
				writeDeadline(next)
				schedule(RANDOM_OUTFIT_INTERVAL_MS)
			}
		}
	}

	function sync() {
		if (!enabled.value) {
			stop()
			writeDeadline(null)
			return
		}
		const now = Date.now()
		const saved = readDeadline()
		if (saved !== null) {
			if (saved <= now) {
				schedule(0)
				return
			}
			const remaining = Math.min(saved - now, RANDOM_OUTFIT_INTERVAL_MS)
			if (remaining !== saved - now) writeDeadline(now + remaining)
			schedule(remaining)
			return
		}
		const next = now + RANDOM_OUTFIT_INTERVAL_MS
		writeDeadline(next)
		schedule(RANDOM_OUTFIT_INTERVAL_MS)
	}

	watch(enabled, sync, { immediate: true })
	onBeforeUnmount(stop)
}
