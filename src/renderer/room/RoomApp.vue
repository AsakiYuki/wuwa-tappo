<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, shallowRef } from "vue"
import type { RoomEmoteEvent, RoomPositionEvent, RoomSocketMember } from "../../domain/types"
import { assetPath } from "../shared/assets"
import type { CatalogItem } from "../shared/types"

/*
 * Full-monitor room overlay: draws each other member's pet independently at their saved (x, y)
 * monitor-local position (src-tauri/src/online/room/overlay.rs). Empty space is click-through.
 */

const BLINK_INTERVAL_MS = 4200
const BLINK_DURATION_MS = 180
const EMOTE_MS = 1050
/** How long a tap keeps a hand down. */
const TAP_MS = 220
const MAX_PETS = 20

const api = window.petAPI
const items = shallowRef<CatalogItem[]>([])
const members = shallowRef<RoomSocketMember[]>([])
const positions = ref<Record<number, { x: number; y: number }>>({})
const selfId = ref(0)
const face = ref<1 | 2>(1)
const emotes = ref<Record<number, { key: number; image: string }>>({})
const emoteTimers = new Map<number, number>()
/** The hand a member's last tap moved (2 left, 3 right), for a moment. */
const tapHand = ref<Record<number, 2 | 3>>({})
const tapTimers = new Map<number, number>()
const nextHand = new Map<number, 2 | 3>()
const lastTaps = new Map<number, number>()
const petEls = new Map<number, HTMLElement>()
const hoveredId = ref<number | null>(null)
const draggingId = ref<number | null>(null)

function setPetEl(id: number, el: unknown) {
	if (el instanceof HTMLElement) petEls.set(id, el)
	else petEls.delete(id)
}

function handleCursor(cursor: { x: number; y: number } | null) {
	if (!cursor) {
		hoveredId.value = null
		return
	}
	for (const [id, el] of petEls) {
		const rect = el.getBoundingClientRect()
		if (cursor.x >= rect.left && cursor.x < rect.right && cursor.y >= rect.top && cursor.y < rect.bottom) {
			hoveredId.value = id
			return
		}
	}
	hoveredId.value = null
}

/* Direct mouse drag for X11/Windows/macOS (on KDE Wayland, Rust drives dragging via KWin + evdev). */
let dragState: { id: number; startX: number; startY: number; origX: number; origY: number; moved: boolean } | null =
	null

function onDragMove(event: MouseEvent) {
	if (!dragState) return
	const dx = event.clientX - dragState.startX
	const dy = event.clientY - dragState.startY
	if (!dragState.moved && Math.abs(dx) + Math.abs(dy) < 4) return
	dragState.moved = true
	const x = dragState.origX + dx
	const y = dragState.origY + dy
	positions.value = { ...positions.value, [dragState.id]: { x, y } }
	api.online.roomMoveMember?.(dragState.id, x, y, false)
}

function onDragEnd() {
	if (!dragState) return
	const finished = dragState
	dragState = null
	draggingId.value = null
	window.removeEventListener("mousemove", onDragMove, true)
	window.removeEventListener("mouseup", onDragEnd, true)
	if (finished.moved) {
		const finalPos = positions.value[finished.id]
		if (finalPos) api.online.roomMoveMember?.(finished.id, finalPos.x, finalPos.y, true)
	}
}

function startDrag(pet: RemotePet, event: MouseEvent) {
	if (event.button !== 0 || window.__WUWA_WAYLAND__) return
	event.preventDefault()
	dragState = {
		id: pet.id,
		startX: event.clientX,
		startY: event.clientY,
		origX: pet.x,
		origY: pet.y,
		moved: false,
	}
	draggingId.value = pet.id
	window.addEventListener("mousemove", onDragMove, true)
	window.addEventListener("mouseup", onDragEnd, true)
}

const byAsset = computed(() => new Map(items.value.map(item => [`${item.type}:${item.assetId}`, item])))
const defaultCharacter = computed(
	() =>
		items.value.find(item => item.id === "character:602") ??
		items.value.find(item => item.id === "character:590") ??
		items.value.find(item => item.type === "character"),
)

interface RemotePet {
	id: number
	name: string
	head: string
	body: string
	accessory: string
	accessoryOffset: { x: number; y: number }
	x: number
	y: number
}

const pets = computed<RemotePet[]>(() => {
	const shown: RemotePet[] = []
	for (const member of members.value) {
		if (member.id === selfId.value || !member.online || member.hidden) continue
		const character = byAsset.value.get(`character:${member.characterAssetId}`) ?? defaultCharacter.value
		if (!character) continue
		const layers = character.layers ?? {}
		const hand = tapHand.value[member.id] ?? (member.state === "left" ? 2 : member.state === "right" ? 3 : 1)
		const part = member.partAssetId > 0 ? byAsset.value.get(`accessory:${member.partAssetId}`) : undefined
		const pos = positions.value[member.id] ?? { x: 40 + shown.length * 212, y: 40 }
		shown.push({
			id: member.id,
			name: member.nickname,
			head: assetPath(layers[`head${face.value}`] ?? character.image),
			body: assetPath(layers[`body${hand}`] ?? character.image),
			accessory: part ? assetPath(part.image) : "",
			accessoryOffset: { x: character.offsetX ?? 0, y: character.offsetY ?? 0 },
			x: pos.x,
			y: pos.y,
		})
		if (shown.length >= MAX_PETS) break
	}
	return shown
})

/** A member whose tap count went up moved a hand: left, then right, then left again, each for a moment. */
function noteTaps(list: RoomSocketMember[]) {
	for (const member of list) {
		const before = lastTaps.get(member.id)
		lastTaps.set(member.id, member.tap)
		if (before === undefined || member.tap === before) continue
		const side = nextHand.get(member.id) ?? 2
		nextHand.set(member.id, side === 2 ? 3 : 2)
		window.clearTimeout(tapTimers.get(member.id))
		tapHand.value = { ...tapHand.value, [member.id]: side }
		tapTimers.set(
			member.id,
			window.setTimeout(() => {
				const { [member.id]: _gone, ...rest } = tapHand.value
				tapHand.value = rest
			}, TAP_MS),
		)
	}
}

function adoptPositions(map?: Record<string, { x: number; y: number }>) {
	if (!map) return
	const next = { ...positions.value }
	for (const [key, pos] of Object.entries(map)) {
		const id = Number(key)
		if (Number.isSafeInteger(id) && id > 0 && Number.isFinite(pos.x) && Number.isFinite(pos.y)) {
			next[id] = { x: pos.x, y: pos.y }
		}
	}
	positions.value = next
}

function setMembers(list: RoomSocketMember[], self: number, posMap?: Record<string, { x: number; y: number }>) {
	noteTaps(list)
	members.value = list
	selfId.value = self
	adoptPositions(posMap)
}

function handlePosition(event: RoomPositionEvent) {
	if (Number.isFinite(event.x) && Number.isFinite(event.y)) {
		positions.value = { ...positions.value, [event.memberId]: { x: event.x, y: event.y } }
	}
}

function playEmote(event: RoomEmoteEvent) {
	const emote =
		typeof event.emote === "number"
			? byAsset.value.get(`emote:${event.emote}`)
			: items.value.find(item => item.type === "emote" && (item.id === event.emote || item.name === event.emote))
	if (!emote) return
	window.clearTimeout(emoteTimers.get(event.memberId))
	emotes.value = { ...emotes.value, [event.memberId]: { key: Date.now(), image: assetPath(emote.image) } }
	emoteTimers.set(
		event.memberId,
		window.setTimeout(() => {
			const { [event.memberId]: _gone, ...rest } = emotes.value
			emotes.value = rest
		}, EMOTE_MS),
	)
}

function preventContextMenu(event: Event) {
	event.preventDefault()
}

let blinkTimer: number | undefined
onMounted(() => {
	window.addEventListener("contextmenu", preventContextMenu, true)
	api.online.onRoomMembers(event => {
		setMembers(event.members, event.selfId, event.positions)
	})
	api.online.onRoomEmote(playEmote)
	api.online.onRoomCursor(handleCursor)
	api.online.onRoomPosition?.(handlePosition)
	// This window is created when the first member to show appears, after the event that told so.
	void api.online.roomSnapshot().then(reply => {
		if (!reply.ok || !reply.members) return
		setMembers(reply.members, reply.selfId ?? 0, reply.positions)
	})
	void api.init().then(payload => (items.value = payload.items))
	blinkTimer = window.setInterval(() => {
		face.value = 2
		window.setTimeout(() => (face.value = 1), BLINK_DURATION_MS)
	}, BLINK_INTERVAL_MS)
})
onBeforeUnmount(() => {
	window.removeEventListener("contextmenu", preventContextMenu, true)
	onDragEnd()
	window.clearInterval(blinkTimer)
	emoteTimers.forEach(timer => window.clearTimeout(timer))
	tapTimers.forEach(timer => window.clearTimeout(timer))
})
</script>

<template>
	<main id="roomRoot" @contextmenu.prevent>
		<div
			v-for="pet in pets"
			:key="pet.id"
			:ref="el => setPetEl(pet.id, el)"
			class="room-cat-shell"
			:class="{
				'room-cat-shell--hover-auto-hidden': hoveredId === pet.id,
				'room-cat-shell--dragging': draggingId === pet.id,
			}"
			:style="{ transform: `translate3d(${pet.x}px, ${pet.y}px, 0)` }"
			@mousedown="startDrag(pet, $event)"
		>
			<div class="cat-friend cat-friend--stack">
				<img class="cat cat-friend__face" :src="pet.head" alt="" draggable="false" />
				<img class="cat cat-friend__base" :src="pet.body" alt="" draggable="false" />
				<img
					v-if="pet.accessory"
					class="cat cat-friend__part"
					:src="pet.accessory"
					:style="{ transform: `translate(${pet.accessoryOffset.x}px, ${pet.accessoryOffset.y}px)` }"
					alt=""
					draggable="false"
				/>
				<div class="local-emotion-bubble-layer">
					<div v-if="emotes[pet.id]" :key="emotes[pet.id].key" class="local-emotion-bubble">
						<img class="local-emotion-bubble__img" :src="emotes[pet.id].image" alt="" draggable="false" />
					</div>
				</div>
			</div>
			<div class="cat-friend__nickname">{{ pet.name }}</div>
		</div>
	</main>
</template>
