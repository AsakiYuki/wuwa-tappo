<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, useTemplateRef, watch } from "vue"

export interface AtlasTabOption {
	value: string
	label: string
	id?: string
}

const props = defineProps<{
	tabs: readonly AtlasTabOption[]
	modelValue: string
	role?: string
	tabClass?: string
}>()
const emit = defineEmits<{ "update:modelValue": [value: string] }>()

/*
 * Jelly pill slider ported from original Wuwa Tappo 1.0.5 (`BagAtlasTypeTabs` in index-CeG0o142.js):
 * cubic ease-in-out travel with squash-and-stretch, followed by a damped spring settle.
 */
const MIN_SLIDER_WIDTH = 36
const TRAVEL_BASE_MS = 175
const TRAVEL_MS_PER_PX = 0.331
const TRAVEL_MIN_MS = 215
const TRAVEL_MAX_MS = 452
const SETTLE_MS = 292
const STRETCH_X = 0.22
const SQUASH_Y = 0.16

interface AnimState {
	phase: "travel" | "settle"
	start: number
	fromC: number
	toC: number
	fromW: number
	toW: number
	travelMs: number
	fromScaleX: number
	fromScaleY: number
}

const root = useTemplateRef<HTMLDivElement>("root")
const itemEls = ref<Array<HTMLElement | null>>([])
const hoveredIndex = ref<number | null>(null)

const sliderLeft = ref(0)
const sliderWidth = ref(0)
const scaleX = ref(1)
const scaleY = ref(1)
const ready = ref(false)

let mounted = false
let resizeObserver: ResizeObserver | null = null
let rafId = 0
let center = 0
let width = 0
let anim: AnimState | null = null

const activeIndex = computed(() =>
	Math.max(
		0,
		props.tabs.findIndex(tab => tab.value === props.modelValue),
	),
)
const targetIndex = () => hoveredIndex.value ?? activeIndex.value

const prefersReducedMotion = () =>
	typeof window !== "undefined" && window.matchMedia?.("(prefers-reduced-motion: reduce)").matches

function setItemRef(el: unknown, index: number) {
	itemEls.value[index] = el instanceof HTMLElement ? el : null
}

function measureTarget(): { left: number; width: number } | null {
	const el = itemEls.value[targetIndex()]
	if (!el || el.offsetWidth <= 0) return null
	return { left: el.offsetLeft, width: el.offsetWidth }
}

function stopAnimation() {
	if (rafId) {
		cancelAnimationFrame(rafId)
		rafId = 0
	}
	anim = null
}

const clamp = (value: number, min: number, max: number) => Math.min(max, Math.max(min, value))
const lerp = (from: number, to: number, t: number) => from + (to - from) * t
const easeInOutCubic = (t: number) => (t < 0.5 ? 4 * t * t * t : 1 - Math.pow(-2 * t + 2, 3) / 2)

function applyFrame(nextCenter: number, nextWidth: number, sx: number, sy: number) {
	const clampedW = Math.max(MIN_SLIDER_WIDTH, nextWidth)
	let left = nextCenter - clampedW / 2
	const containerWidth = root.value?.clientWidth ?? 0
	if (containerWidth > 0) {
		const overflow = (clampedW * Math.max(0, sx - 1)) / 2
		left = clamp(left, -overflow, containerWidth - clampedW + overflow)
	}
	center = left + clampedW / 2
	width = clampedW
	sliderLeft.value = left
	sliderWidth.value = clampedW
	scaleX.value = sx
	scaleY.value = sy
	ready.value = true
}

function travelStretch(t: number) {
	const u = clamp(t / 0.32, 0, 1)
	const s = Math.sin((u * Math.PI) / 2)
	return { sx: 1 + STRETCH_X * s, sy: 1 - SQUASH_Y * s }
}

function settleSpring(t: number, fromSx: number, fromSy: number) {
	const dx = fromSx - 1
	const dy = 1 - fromSy
	const decay = Math.exp(-2.6 * t)
	const wave = Math.cos(t * Math.PI * 2.75)
	return { sx: 1 + dx * decay * wave, sy: 1 - dy * decay * wave }
}

function tick(now: number) {
	if (!anim) {
		rafId = 0
		return
	}
	const state = anim
	const elapsed = now - state.start
	if (state.phase === "travel") {
		const t = clamp(elapsed / state.travelMs, 0, 1)
		const eased = easeInOutCubic(t)
		const c = lerp(state.fromC, state.toC, eased)
		const w = lerp(state.fromW, state.toW, eased)
		const { sx, sy } = travelStretch(t)
		applyFrame(c, w, sx, sy)
		if (t >= 1) {
			state.fromScaleX = sx
			state.fromScaleY = sy
			state.phase = "settle"
			state.start = now
		}
		rafId = requestAnimationFrame(tick)
		return
	}
	const t = clamp(elapsed / SETTLE_MS, 0, 1)
	const { sx, sy } = settleSpring(t, state.fromScaleX, state.fromScaleY)
	applyFrame(state.toC, state.toW, sx, sy)
	if (t >= 1) {
		applyFrame(state.toC, state.toW, 1, 1)
		anim = null
		rafId = 0
		return
	}
	rafId = requestAnimationFrame(tick)
}

function moveSlider(instant = false) {
	const target = measureTarget()
	if (!target) return
	const nextW = Math.max(target.width, MIN_SLIDER_WIDTH)
	const nextC = target.left + nextW / 2
	if (instant || !mounted || !ready.value || prefersReducedMotion()) {
		stopAnimation()
		applyFrame(nextC, nextW, 1, 1)
		return
	}
	const fromC = center
	const fromW = width || nextW
	const distance = Math.abs(nextC - fromC)
	if (distance < 0.5 && Math.abs(nextW - fromW) < 0.5) {
		stopAnimation()
		applyFrame(nextC, nextW, 1, 1)
		return
	}
	stopAnimation()
	anim = {
		phase: "travel",
		start: performance.now(),
		fromC,
		toC: nextC,
		fromW,
		toW: nextW,
		travelMs: clamp(TRAVEL_BASE_MS + distance * TRAVEL_MS_PER_PX, TRAVEL_MIN_MS, TRAVEL_MAX_MS),
		fromScaleX: scaleX.value,
		fromScaleY: scaleY.value,
	}
	rafId = requestAnimationFrame(tick)
}

function isDisplaced(): boolean {
	const target = measureTarget()
	if (!target) return false
	const nextW = Math.max(target.width, MIN_SLIDER_WIDTH)
	const nextC = target.left + nextW / 2
	return Math.abs(center - nextC) > 0.5 || Math.abs(width - nextW) > 0.5
}

function onEnter(index: number) {
	if (hoveredIndex.value === index) return
	hoveredIndex.value = index
	moveSlider()
}

function onLeave() {
	const hadHover = hoveredIndex.value !== null
	hoveredIndex.value = null
	if (hadHover || anim !== null || isDisplaced()) moveSlider()
}

function onWindowMouseMove(event: MouseEvent) {
	if (hoveredIndex.value === null && anim === null && !isDisplaced()) return
	const rect = root.value?.getBoundingClientRect()
	if (!rect) {
		onLeave()
		return
	}
	if (
		event.clientX < rect.left ||
		event.clientX > rect.right ||
		event.clientY < rect.top ||
		event.clientY > rect.bottom
	) {
		onLeave()
	}
}

function onWindowMouseOut(event: MouseEvent) {
	if (event.relatedTarget === null) onLeave()
}

const sliderStyle = computed(() => ({
	transform: `translate3d(${sliderLeft.value}px, 0, 0) scale(${scaleX.value}, ${scaleY.value})`,
	width: `${sliderWidth.value}px`,
	opacity: ready.value ? 1 : 0,
}))

watch(
	() => props.modelValue,
	() => {
		if (hoveredIndex.value === null) void nextTick(() => moveSlider())
	},
)
watch(
	() => props.tabs,
	() => {
		itemEls.value = []
		void nextTick(() => moveSlider(true))
	},
)

onMounted(() => {
	window.addEventListener("mousemove", onWindowMouseMove, true)
	window.addEventListener("mouseout", onWindowMouseOut, true)
	window.addEventListener("blur", onLeave)
	void nextTick(() => {
		moveSlider(true)
		mounted = true
	})
	if (typeof ResizeObserver !== "undefined" && root.value) {
		resizeObserver = new ResizeObserver(() => moveSlider(true))
		resizeObserver.observe(root.value)
	}
})

onBeforeUnmount(() => {
	stopAnimation()
	window.removeEventListener("mousemove", onWindowMouseMove, true)
	window.removeEventListener("mouseout", onWindowMouseOut, true)
	window.removeEventListener("blur", onLeave)
	resizeObserver?.disconnect()
	resizeObserver = null
})
</script>

<template>
	<div ref="root" class="atlas-tab" :class="tabClass" :role="role" @mouseleave="onLeave" @pointerleave="onLeave">
		<div class="atlas-tab-slider" :style="sliderStyle" aria-hidden="true" />
		<button
			v-for="(tab, index) in tabs"
			:id="tab.id"
			:key="tab.value"
			:ref="el => setItemRef(el, index)"
			type="button"
			class="atlas-tab-item"
			:class="{ 'atlas-tab-item--active': targetIndex() === index, selected: modelValue === tab.value }"
			:role="role === 'tablist' ? 'tab' : undefined"
			:aria-selected="role === 'tablist' ? modelValue === tab.value : undefined"
			@mouseenter="onEnter(index)"
			@click="emit('update:modelValue', tab.value)"
		>
			{{ tab.label }}
		</button>
	</div>
</template>
