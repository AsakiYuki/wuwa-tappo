import { ref, shallowRef } from "vue"
import { isValidCode, isValidUid, parseUser } from "../../../domain/online"
import type { OnlineLoginRole } from "../../../domain/types"
import {
	applyLoadedUser,
	call,
	errorCode,
	exclusive,
	loadAccount,
	loggedIn,
	loginMessage,
	online,
	refreshSessionStatus,
	spentClicks,
	unexpected,
	user,
} from "./client"
import { CODE_COOLDOWN_SECONDS, CODE_RATE_LIMIT_SECONDS, LOGIN_RESTART_DELAY_MS } from "./config"
import { adoptRoom, clearRoomState } from "./room"

/** Where a browser login stands: nothing running, waiting for the callback/server, or choosing a role. */
export const loginStage = ref<"idle" | "browser" | "waiting" | "choose">("idle")
export const loginRoles = shallowRef<OnlineLoginRole[]>([])
export const loginError = ref("")
/** The role choice is for changing character while logged in (no browser login behind it). */
export const loginSwitching = ref(false)

/* When the confirmation code may be asked for again (ms since the epoch; 0 = now). Kept across restarts of the page like the original's countdown. */
const COOLDOWN_KEY = "wuwa-code-cooldown-end"
function loadCooldownEnd(): number {
	try {
		const value = Number(localStorage.getItem(COOLDOWN_KEY))
		return Number.isFinite(value) && value > Date.now() ? value : 0
	} catch {
		return 0
	}
}
export const codeCooldownEnd = ref(loadCooldownEnd())
function setCooldown(seconds: number) {
	codeCooldownEnd.value = Date.now() + seconds * 1000
	try {
		localStorage.setItem(COOLDOWN_KEY, String(codeCooldownEnd.value))
	} catch {
		/* the countdown just does not survive a restart */
	}
}

function resetLoginFlow() {
	loginStage.value = "idle"
	loginRoles.value = []
	loginSwitching.value = false
}

export async function refreshStatus(): Promise<boolean> {
	const ok = await refreshSessionStatus()
	if (ok && !loggedIn.value) clearRoomState()
	return ok
}

export async function fetchUser() {
	await loadAccount()
	await adoptRoom()
}

/** Loads the account for a session that already exists (after a restart, or when online mode is turned on). */
export function refreshAccount() {
	return exclusive(async () => {
		if (!(await refreshStatus()) || !loggedIn.value) return
		await fetchUser()
	})
}

/** Asks for a confirmation code; starts the 60 s wait, or the 15 min wait when the server says "too many requests" (10031). */
export function sendCode(uid: string) {
	if (!isValidUid(uid)) throw new Error("Enter a valid UID (9 to 15 digits)")
	if (codeCooldownEnd.value > Date.now()) throw new Error("Wait before asking for another code")
	return exclusive(async () => {
		try {
			await call("POST", "api/auth/uid-send-code", { playerId: Number(uid.trim()) })
		} catch (error) {
			const message = error instanceof Error ? error.message : String(error)
			if (errorCode(message) === 10031) {
				setCooldown(CODE_RATE_LIMIT_SECONDS)
				throw new Error("Too many requests; wait 15 minutes before asking for another code")
			}
			throw new Error(loginMessage(message))
		}
		setCooldown(CODE_COOLDOWN_SECONDS)
	})
}

export function login(uid: string, code: string) {
	if (!isValidUid(uid)) throw new Error("Enter a valid UID (9 to 15 digits)")
	if (!isValidCode(code)) throw new Error("Enter the 6-digit confirmation code")
	return exclusive(async () => {
		const data = await call<{ user?: unknown }>("POST", "api/auth/uid-login", {
			playerId: Number(uid.trim()),
			code: Number(code.trim()),
		}).catch(error => {
			throw new Error(loginMessage(error instanceof Error ? error.message : String(error)))
		})
		if (!(await refreshStatus()) || !loggedIn.value) throw unexpected("login")
		// The login reply normally carries the account; if not, ask for it.
		const parsed = parseUser(data?.user)
		if (parsed) {
			await applyLoadedUser(parsed)
			await adoptRoom()
		} else {
			await fetchUser()
		}
	})
}

/** Ends the session. The app reports the unseen clicks itself and forgets the token even if the server fails. */
export function logout() {
	return exclusive(async () => {
		try {
			await call("POST", "api/frontend/user/logout")
		} finally {
			await refreshStatus()
			user.value = null
			clearRoomState()
			spentClicks.value = 0
		}
	})
}

export function renewSession() {
	return exclusive(async () => {
		await call("GET", "api/frontend/user/renew-token")
		await refreshStatus()
		await fetchUser()
	})
}

/* ---- Browser (passport) login: the app holds the passport token; this only follows its progress. ---- */

let restartTimer: ReturnType<typeof setTimeout> | undefined

online.onLogin(event => {
	loginError.value = ""
	if (event.stage === "waiting") {
		loginStage.value = "waiting"
		return
	}
	if (event.stage === "choose") {
		loginRoles.value = event.roles
		loginSwitching.value = event.switch
		loginStage.value = "choose"
		return
	}
	resetLoginFlow()
	if (event.stage === "failed") {
		loginError.value = loginMessage(event.message)
		// The login was refused as expired or invalid: the original shows the message and starts over.
		if (event.restart) {
			clearTimeout(restartTimer)
			restartTimer = setTimeout(() => {
				void refreshStatus().then(() => {
					if (!loggedIn.value) void startBrowserLogin().catch(() => undefined)
				})
			}, LOGIN_RESTART_DELAY_MS)
		}
		return
	}
	void refreshAccount().catch(error => {
		loginError.value = error instanceof Error ? error.message : String(error)
	})
})

export async function startBrowserLogin() {
	loginError.value = ""
	const reply = await online.loginStart(navigator.language.split("-")[0] || "en")
	if (!reply.ok) throw new Error(reply.error || "Could not start the login")
	loginStage.value = "browser"
}

export async function chooseRole(index: number) {
	const reply = await online.loginChoose(index)
	if (!reply.ok) throw new Error(reply.error || "Could not choose the role")
	loginStage.value = "waiting"
}

/** Changes character with the last login's passport (the app asks the server for the roles again). */
export async function switchCharacter() {
	loginError.value = ""
	const reply = await online.loginSwitch()
	if (!reply.ok) throw new Error(reply.error || "Could not switch character")
	loginStage.value = "waiting"
}

export async function cancelBrowserLogin() {
	clearTimeout(restartTimer)
	await online.loginCancel()
	resetLoginFlow()
}
