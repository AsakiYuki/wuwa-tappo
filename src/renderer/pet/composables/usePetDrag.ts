import { onBeforeUnmount, type Ref } from "vue"
import type { CollectionState } from "../../shared/types"

interface ActiveDrag {
	x: number
	y: number
	distance: number
}

/** Pointer movement below this many pixels counts as a click on the pet. */
const CLICK_DISTANCE = 4
const NON_DRAG_TARGETS = "button, #counter, .key, .emotion-dot, #emoteBar"

/**
 * Moves the pet window by dragging, and reports short drags as clicks.
 * Uses mousedown/mousemove/mouseup on window (matching the original client and Studio drag)
 * because unfocused Wayland WebKitGTK layer surfaces can drop pointer capture on drag start.
 */
export function usePetDrag(state: Ref<CollectionState | null>, onClick: (pressedAt: number) => void) {
	let drag: ActiveDrag | null = null
	let pressedAt = 0

	const mousePos = (event: MouseEvent) =>
		window.__WUWA_WAYLAND__ ? { x: event.clientX, y: event.clientY } : { x: event.screenX, y: event.screenY }

	function detachWindowListeners() {
		window.removeEventListener("mousemove", onMouseMove, true)
		window.removeEventListener("mouseup", onMouseUp, true)
		window.removeEventListener("blur", cancelDrag)
	}

	function cancelDrag() {
		if (!drag) return
		detachWindowListeners()
		drag = null
		pressedAt = 0
	}

	function onMouseDown(event: MouseEvent) {
		if (!state.value || event.button !== 0 || state.value.settings.lockDrag || state.value.settings.passthrough)
			return
		if ((event.target as HTMLElement).closest(NON_DRAG_TARGETS)) return
		event.preventDefault()
		pressedAt = Date.now()
		const pos = mousePos(event)
		drag = { x: pos.x, y: pos.y, distance: 0 }
		// On KDE Wayland, anchor the KWin global-cursor drag immediately on press so dragging works
		// even if WebKitGTK does not deliver `mousemove` events to an unfocused layer surface.
		if (window.__WUWA_WAYLAND__) window.petAPI.beginDrag()
		window.addEventListener("mousemove", onMouseMove, true)
		window.addEventListener("mouseup", onMouseUp, true)
		window.addEventListener("blur", cancelDrag)
	}

	function onMouseMove(event: MouseEvent) {
		if (!drag) return
		const pos = mousePos(event)
		const dx = pos.x - drag.x
		const dy = pos.y - drag.y
		drag.x = pos.x
		drag.y = pos.y
		drag.distance += Math.abs(dx) + Math.abs(dy)
		if (dx || dy) window.petAPI.move(dx, dy)
	}

	function onMouseUp() {
		if (!drag) return
		detachWindowListeners()
		if (drag.distance < CLICK_DISTANCE) onClick(pressedAt)
		drag = null
		pressedAt = 0
	}

	onBeforeUnmount(detachWindowListeners)

	return { onMouseDown }
}
