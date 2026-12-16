import { ref, shallowRef, watch } from "vue"
import { appearanceBody, cleanRoomNumber, parseRoom, type OnlineRoom } from "../../../domain/online"
import type { RoomSocketMember } from "../../../domain/types"
import { state } from "../store"
import { call, currentLooks, errorCode, exclusive, loadAccount, loggedIn, online, user } from "./client"

export const room = shallowRef<OnlineRoom | null>(null)
/** The room's members as the room socket reports them (empty until it is connected). */
export const roomMembers = shallowRef<RoomSocketMember[]>([])
export const roomLink = ref<"idle" | "connecting" | "connected" | "reconnecting">("idle")
/** Why the room socket could not be used or ended, for the page to show. */
export const roomNotice = ref("")

export function clearRoomState() {
	room.value = null
	roomMembers.value = []
	roomLink.value = "idle"
}

/**
 * Opens the room socket for a room the server just let this user into. The outfit is saved to the account
 * first, so the others see it (the server reads it from there); every failure here is only a notice, the
 * room itself already exists.
 */
async function connectRoom(roomNo: string) {
	roomNotice.value = ""
	const looks = currentLooks()
	const body = looks && appearanceBody(looks.character, looks.accessory, looks.emotes)
	if (body) {
		await call("PUT", "api/frontend/user/me/appearance", body).catch(error => {
			roomNotice.value = `Your outfit could not be saved to the accoadasdasdasasasdasdasdasdsadasdsfdsfdsfdsfdsfdsfasunt: ${error instanceof Error ? error.message : error}`
		})
	}
	// Told to the room as soon as the socket is ready (rc with b and c).
	if (looks) await online.roomLooks(looks.character, looks.accessory ?? 0)
	// Without the account's numeric id the room still works, but this user's own pet cannot be left out of the others'.
	const reply = await online.roomConnect(roomNo, user.value?.id ?? 0)
	if (!reply.ok) roomNotice.value = reply.error || "Could not connect to the room"
	else if (roomLink.value === "idle") roomLink.value = "connecting"
}

/**
 * The server still has this account in a room (it was left open, or the app restarted): take that room
 * up again, as the original does at login and on code 80003. False if there is none.
 */
export async function adoptRoom(): Promise<boolean> {
	const roomNo = user.value?.roomNo
	if (!roomNo) return false
	if (room.value?.roomNo !== roomNo || roomLink.value === "idle") {
		room.value = { roomNo, isPublic: room.value?.isPublic ?? true, members: [] }
		await connectRoom(roomNo)
	}
	return true
}

async function enter(endpoint: string, body: unknown) {
	let reply: unknown
	try {
		reply = await call("POST", endpoint, body)
	} catch (error) {
		// 80003: still in a room. Not a failure: that room is the one to be in.
		if (errorCode(error instanceof Error ? error.message : String(error)) === 80003) {
			await loadAccount()
			if (await adoptRoom()) {
				roomNotice.value = `You are already in room ${room.value?.roomNo}`
				return
			}
		}
		throw error
	}
	const parsed = parseRoom(reply)
	if (!parsed) {
		// The server may have put this account in a room without naming it in the reply: its account says which.
		await loadAccount()
		if (await adoptRoom()) return
		const keys =
			reply && typeof reply === "object" ? Object.keys(reply).slice(0, 8).join(", ") || "no fields" : typeof reply
		throw new Error(`The server's room reply had no room number (it held: ${keys})`)
	}
	room.value = parsed
	await connectRoom(parsed.roomNo)
}

export const createRoom = () => exclusive(() => enter("api/frontend/rooms", {}))
export const randomJoinRoom = () => exclusive(() => enter("api/frontend/rooms/random-join", {}))

export function joinRoom(number: string) {
	const clean = cleanRoomNumber(number)
	if (!clean) throw new Error("Enter a valid room number")
	return exclusive(() => enter("api/frontend/rooms/join", { room_no: clean }))
}

export function setRoomPublic(isPublic: boolean) {
	const current = room.value
	if (!current) throw new Error("You are not in a room")
	return exclusive(async () => {
		await call("POST", "api/frontend/rooms/public", { room_no: current.roomNo, is_public: isPublic })
		room.value = { ...current, isPublic }
	})
}

/** The eye in the member list: show or hide one member's pet on the desktop. */
export async function showMember(userId: number, shown: boolean) {
	const reply = await online.roomShowMember(userId, shown)
	if (!reply.ok) throw new Error(reply.error || "Could not change the pet's visibility")
}

/** The owner's actions on another member (`kick`, `transfer` host). The server's answer arrives as a notice. */
export async function memberAction(action: "kick" | "transfer", userId: number) {
	const reply = await online.roomMember(action, userId)
	if (!reply.ok) throw new Error(reply.error || "Could not send the request")
}

/** Leaves the room: the socket says goodbye (`rl`) and closes; the pets disappear. */
export function leaveRoom() {
	void online.roomLeave()
	clearRoomState()
}

online.onRoomError(event => {
	roomNotice.value = event.message
})

online.onRoomMembers(event => {
	roomMembers.value = event.members
	const current = room.value
	if (current && event.isPublic !== null && current.isPublic !== event.isPublic)
		room.value = { ...current, isPublic: event.isPublic }
})

online.onRoomStatus(event => {
	if (event.state !== "ended") {
		roomLink.value = event.state
		// Why the last attempt failed, so a room that never connects is not silent.
		if (event.state === "reconnecting") roomNotice.value = event.message
		else if (event.state === "connected") roomNotice.value = ""
		return
	}
	roomLink.value = "idle"
	roomMembers.value = []
	// Leaving oneself is not news; being removed or the room ending is.
	if (event.message) {
		roomNotice.value = event.message
		if (event.reason === "dismissed" || event.reason === "kicked" || event.reason === "forced") room.value = null
	}
})

/*
 * What this user wears is told to the account and the room whenever it changes (the original sends
 * `rc { b, c }` after saving the appearance). Only the online profile's outfit counts.
 */
let looksTimer: ReturnType<typeof setTimeout> | undefined
async function announceLooks() {
	const looks = currentLooks()
	if (!loggedIn.value || !state.value?.settings.onlineMode || !looks) return
	const body = appearanceBody(looks.character, looks.accessory, looks.emotes)
	if (body) await call("PUT", "api/frontend/user/me/appearance", body).catch(() => undefined)
	await online.roomLooks(looks.character, looks.accessory ?? 0)
}
watch(
	() => {
		const current = state.value
		return current
			? `${current.settings.onlineMode}|${current.character}|${current.accessory}|${current.emotes.join(",")}`
			: ""
	},
	() => {
		clearTimeout(looksTimer)
		looksTimer = setTimeout(() => void announceLooks(), 600)
	},
)
