<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, useTemplateRef } from "vue"
import { stageScale } from "../../lib/stage"

export interface SelectOption {
	value: string
	label: string
}

const props = defineProps<{
	modelValue: string
	options: readonly SelectOption[]
	label: string
	dataSetting?: string
}>()
const emit = defineEmits<{ "update:modelValue": [value: string] }>()

const POPUP_GAP = 10
const VIEWPORT_MARGIN = 8

const open = ref(false)
const root = useTemplateRef<HTMLDivElement>("root")
const trigger = useTemplateRef<HTMLButtonElement>("trigger")
const popup = useTemplateRef<HTMLDivElement>("popup")

const currentLabel = computed(
	() => props.options.find(option => option.value === props.modelValue)?.label ?? props.modelValue,
)

const isShown = () => popup.value?.matches(":popover-open") ?? false

function show() {
	const element = popup.value
	const anchor = trigger.value?.getBoundingClientRect()
	if (!element || !anchor || isShown()) return
	const scale = stageScale()
	const width = Math.max(anchor.width / scale, 180)
	const left = Math.max(VIEWPORT_MARGIN, Math.min(anchor.left, innerWidth - width * scale - VIEWPORT_MARGIN))
	const spaceBelow = innerHeight - anchor.bottom - 18
	const spaceAbove = anchor.top - 18
	const above = spaceBelow < 180 * scale && spaceAbove > spaceBelow

	Object.assign(element.style, {
		width: `${width}px`,
		minWidth: "0",
		transform: `scale(${scale})`,
		transformOrigin: "top left",
		left: `${left}px`,
		top: "0px",
	})
	element.showPopover()

	const height = element.getBoundingClientRect().height
	const top = above ? anchor.top - height - POPUP_GAP : anchor.bottom + POPUP_GAP
	element.style.top = `${Math.max(VIEWPORT_MARGIN, Math.min(top, innerHeight - height - VIEWPORT_MARGIN))}px`
	element.classList.toggle("popup-above", above)
}

function hide() {
	if (isShown()) popup.value?.hidePopover()
	open.value = false
}

function toggle() {
	if (open.value) hide()
	else {
		open.value = true
		show()
	}
}

function choose(value: string) {
	if (value !== props.modelValue) emit("update:modelValue", value)
	hide()
}

function onDocumentClick(event: MouseEvent) {
	if (!open.value) return
	const target = event.target as Node | null
	if (target && (root.value?.contains(target) || popup.value?.contains(target))) return
	hide()
}

function onKeydown(event: KeyboardEvent) {
	if (event.key === "Escape" && open.value) hide()
}

onMounted(() => {
	document.addEventListener("click", onDocumentClick, true)
	document.addEventListener("keydown", onKeydown)
})
onBeforeUnmount(() => {
	document.removeEventListener("click", onDocumentClick, true)
	document.removeEventListener("keydown", onKeydown)
	hide()
})
</script>

<template>
	<div ref="root" class="select-item setting-select-box" :class="{ 'select-item--open': open }">
		<button
			ref="trigger"
			type="button"
			class="select-input"
			:data-setting="dataSetting"
			:aria-label="label"
			aria-haspopup="listbox"
			:aria-expanded="open"
			@click.stop="toggle"
		>
			<span class="select-input-text">{{ currentLabel }}</span>
		</button>
		<div ref="popup" class="select-option setting-select-option" popover="manual" @toggle="open = isShown()">
			<div class="select-option-list" role="listbox" :aria-label="label">
				<button
					v-for="option in options"
					:key="option.value"
					type="button"
					class="select-option-item"
					:class="{ 'select-option-item--active': modelValue === option.value }"
					role="option"
					:aria-selected="modelValue === option.value"
					@click="choose(option.value)"
				>
					<span class="select-option-item-text">{{ option.label }}</span>
				</button>
			</div>
		</div>
	</div>
</template>
