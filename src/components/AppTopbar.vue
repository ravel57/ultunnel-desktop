<template>
	<div class="topbar">
		<button
			v-if="showBack"
			type="button"
			class="backBtn"
			@click="emit('back')"
			:title="t('back')"
		>
			<span class="backIco">‹</span>
			<span>{{ t('settings') }}</span>
		</button>
		<div class="titleRow">
			<h1 class="title">{{ title }}</h1>
			<details
				v-if="showDashboardMenu"
				ref="menuRef"
				class="dashboardMenu"
				@focusout="onMenuFocusOut"
			>
				<summary :aria-label="t('actions')" :title="t('actions')">
					<svg viewBox="0 0 24 24" aria-hidden="true">
						<circle cx="12" cy="5" r="2" />
						<circle cx="12" cy="12" r="2" />
						<circle cx="12" cy="19" r="2" />
					</svg>
				</summary>
				<div class="dashboardMenuItems">
					<button
						type="button"
						:disabled="refreshDisabled"
						@click="handleRefreshConfigs"
					>
						{{ t('refreshConfigs') }}
					</button>
					<button type="button" @click="handleOpenLogs">
						{{ t('openLogs') }}
					</button>
				</div>
			</details>
		</div>
	</div>
</template>

<script setup lang="ts">
import { ref } from 'vue'
import type { TranslateFn } from '../types'

defineProps<{
	title: string
	showBack: boolean
	showDashboardMenu: boolean
	refreshDisabled: boolean
	t: TranslateFn
}>()

const emit = defineEmits<{
	back: []
	refreshConfigs: []
	openLogs: []
}>()

const menuRef = ref<HTMLDetailsElement | null>(null)

function closeMenu() {
	if (menuRef.value?.open) {
		menuRef.value.open = false
		menuRef.value.querySelector('summary')?.focus()
	}
}

function onMenuFocusOut(event: FocusEvent) {
	const menu = event.currentTarget as HTMLDetailsElement
	if (!menu.contains(event.relatedTarget as Node | null)) {
		menu.open = false
	}
}

function handleRefreshConfigs() {
	closeMenu()
	emit('refreshConfigs')
}

function handleOpenLogs() {
	closeMenu()
	emit('openLogs')
}

defineExpose({ closeMenu })
</script>

<style scoped>
.topbar {
	position: sticky;
	top: 0;
	z-index: 20;
	padding: 17px 0 13px;
	background: var(--bg);
}

.titleRow {
	display: flex;
	align-items: center;
	justify-content: space-between;
	gap: 12px;
}

.title {
	margin: 0;
	font-size: clamp(22px, 3.4vw, 29px);
	font-weight: 650;
	line-height: 1.15;
	letter-spacing: -0.02em;
}

.dashboardMenu {
	position: relative;
	flex-shrink: 0;
	color: var(--text-dim);
}

.dashboardMenu summary {
	display: grid;
	place-items: center;
	width: 34px;
	height: 34px;
	border-radius: 10px;
	cursor: pointer;
	list-style: none;
}

.dashboardMenu summary::-webkit-details-marker {
	display: none;
}

.dashboardMenu summary:hover {
	background: var(--hover);
}

.dashboardMenu summary svg {
	width: 23px;
	height: 23px;
	fill: currentColor;
}

.dashboardMenuItems {
	position: absolute;
	top: calc(100% + 6px);
	right: 0;
	width: max-content;
	max-width: calc(100vw - 32px);
	padding: 5px;
	border: 1px solid var(--border);
	border-radius: 12px;
	background: var(--surface-sheet);
	box-shadow: 0 8px 22px var(--shadow);
}

.dashboardMenuItems button {
	display: block;
	width: 100%;
	padding: 10px 12px;
	border: 0;
	border-radius: 8px;
	background: transparent;
	color: var(--text);
	font: inherit;
	text-align: left;
	cursor: pointer;
}

.dashboardMenuItems button:hover:enabled {
	background: var(--hover);
}

.dashboardMenuItems button:disabled {
	opacity: 0.55;
	cursor: default;
}

.backBtn {
	display: inline-flex;
	align-items: center;
	gap: 4px;
	margin: 0 0 6px -6px;
	padding: 4px 8px;
	border: none;
	border-radius: 10px;
	background: transparent;
	color: var(--accent);
	font-size: 15px;
	font-weight: 600;
	cursor: pointer;
	transition: background 0.16s ease;
}

.backBtn:hover {
	background: rgba(var(--accent-rgb), 0.10);
}

.backIco {
	font-size: 24px;
	line-height: 0.8;
}
</style>
