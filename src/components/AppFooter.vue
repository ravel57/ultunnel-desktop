<template>
	<footer class="appFooter">
		<div v-if="activeTab === 'control'" class="dashboardControls">
			<time
				v-if="isRunning && connectedSinceMs != null"
				class="vpnDuration"
				:datetime="'PT' + elapsedSeconds + 'S'"
				:aria-label="t('connectionDurationAria')"
			>
				{{ connectionDuration }}
			</time>

			<button
				class="fab"
				type="button"
				:disabled="vpnBusy || checkingProfiles"
				@click="emit('toggleRun')"
				:aria-busy="!!vpnAction"
				:aria-label="vpnButtonLabel"
				:title="vpnButtonLabel"
			>
				<span v-if="vpnAction" class="vpnSpinner" aria-hidden="true"></span>
				<svg v-else class="fabIcon" viewBox="0 0 24 24" aria-hidden="true">
					<rect v-if="vpnActive" x="5" y="5" width="14" height="14" rx="0.5" />
					<path v-else d="M6 4v16l14-8z" />
				</svg>
			</button>

			<button
				v-if="isRunning"
				type="button"
				class="connectionsButton"
				:aria-label="t('activeConnectionsAria', { count: activeConnections })"
				:title="t('activeConnections')"
				@click="emit('openConnections')"
			>
				{{ activeConnections }}
				<svg viewBox="0 0 24 24" aria-hidden="true">
					<path
						d="M6 16v-5a3 3 0 0 1 6 0v5a3 3 0 0 0 6 0V8M4 16h4v4H4zM16 4h4v4h-4zM17 4V2m2 2V2M5 20v2m2-2v2"
					/>
				</svg>
			</button>
		</div>

		<nav class="bottom-nav" :aria-label="t('mainNavigation')">
			<button
				class="nav-btn"
				type="button"
				:class="{ active: activeTab === 'control' }"
				:aria-current="activeTab === 'control' ? 'page' : undefined"
				@click="emit('selectControl')"
			>
				<span class="nav-ico">
					<svg viewBox="0 0 24 24" aria-hidden="true">
						<path d="M3 3h8v8H3zm10 0h8v5h-8zM3 13h8v8H3zm10-3h8v11h-8z" />
					</svg>
				</span>
				<span class="nav-txt">{{ t('dashboard') }}</span>
			</button>

			<button
				class="nav-btn"
				type="button"
				:class="{ active: activeTab === 'settings' }"
				:aria-current="activeTab === 'settings' ? 'page' : undefined"
				@click="emit('selectSettings')"
			>
				<span class="nav-ico">
					<svg viewBox="0 0 24 24" aria-hidden="true">
						<path
							d="M19.43 12.98a8 8 0 0 0 0-1.96l2.11-1.65-2-3.46-2.49 1a7.7 7.7 0 0 0-1.69-.98L15 3h-6l-.36 2.93c-.6.24-1.17.57-1.69.98l-2.49-1-2 3.46 2.11 1.65a8 8 0 0 0 0 1.96l-2.11 1.65 2 3.46 2.49-1c.52.41 1.09.74 1.69.98L9 21h6l.36-2.93c.6-.24 1.17-.57 1.69-.98l2.49 1 2-3.46zM12 15.5a3.5 3.5 0 1 1 0-7 3.5 3.5 0 0 1 0 7z"
							fill-rule="evenodd"
						/>
					</svg>
				</span>
				<span class="nav-txt">{{ t('settings') }}</span>
			</button>
		</nav>
	</footer>
</template>

<script setup lang="ts">
import type { ActiveTab, TranslateFn, VpnAction } from '../types'

defineProps<{
	activeTab: ActiveTab
	isRunning: boolean
	vpnActive: boolean
	vpnBusy: boolean
	vpnAction: VpnAction | null
	vpnButtonLabel: string
	checkingProfiles: boolean
	connectedSinceMs: number | null
	elapsedSeconds: number
	connectionDuration: string
	activeConnections: number
	t: TranslateFn
}>()

const emit = defineEmits<{
	toggleRun: []
	openConnections: []
	selectControl: []
	selectSettings: []
}>()
</script>

<style scoped>
.appFooter {
	flex-shrink: 0;
	background: var(--bg);
}

.dashboardControls {
	display: grid;
	grid-template-columns: minmax(0, 1fr) auto minmax(0, 1fr);
	align-items: end;
	gap: 8px;
	padding: 10px 0 14px;
	color: var(--text-dim);
}

.vpnDuration,
.connectionsButton {
	font-variant-numeric: tabular-nums;
}

.vpnDuration {
	grid-column: 1;
	grid-row: 1;
	line-height: 30px;
}

.fab {
	grid-column: 2;
	grid-row: 1;
	width: clamp(56px, 9.2vw, 82px);
	aspect-ratio: 1;
	display: grid;
	place-items: center;
	padding: 0;
	border: none;
	border-radius: 30%;
	background: var(--vpn-button);
	color: var(--vpn-button-text);
	box-shadow: 0 6px 12px var(--shadow);
	cursor: pointer;
}

.fab:hover:enabled {
	filter: brightness(1.05);
}

.fab:disabled {
	cursor: default;
}

.fab:disabled:not([aria-busy="true"]) {
	opacity: 0.55;
}

.fabIcon {
	width: 31px;
	height: 31px;
	fill: currentColor;
}

.vpnSpinner {
	box-sizing: border-box;
	width: 27px;
	height: 27px;
	border: 2.5px solid currentColor;
	border-right-color: transparent;
	border-radius: 50%;
	animation: vpn-spin 0.8s linear infinite;
}

@keyframes vpn-spin {
	to {
		transform: rotate(360deg);
	}
}

@media (prefers-reduced-motion: reduce) {
	.vpnSpinner {
		animation: none;
	}
}

.connectionsButton {
	grid-column: 3;
	grid-row: 1;
	justify-self: end;
	display: flex;
	align-items: center;
	gap: 8px;
	padding: 4px 0 4px 8px;
	border: 0;
	border-radius: 8px;
	background: transparent;
	color: inherit;
	font: inherit;
	cursor: pointer;
}

.connectionsButton:hover {
	background: var(--hover);
}

.connectionsButton svg {
	width: 22px;
	height: 22px;
	fill: none;
	stroke: currentColor;
	stroke-width: 1.85;
	stroke-linecap: round;
	stroke-linejoin: round;
}

.bottom-nav {
	display: grid;
	grid-template-columns: 1fr 1fr;
	padding: 6px var(--page-gutter) calc(7px + env(safe-area-inset-bottom));
	background: var(--nav-bg);
}

.nav-btn {
	display: flex;
	flex-direction: column;
	align-items: center;
	gap: 3px;
	padding: 2px 6px;
	border: none;
	border-radius: 12px;
	background: transparent;
	color: var(--text-dim);
	cursor: pointer;
}

.nav-btn:hover {
	background: var(--hover);
}

.nav-ico {
	display: grid;
	place-items: center;
	width: 54px;
	height: 28px;
	border-radius: 999px;
}

.nav-ico svg {
	width: 20px;
	height: 20px;
	fill: currentColor;
}

.nav-btn.active .nav-ico {
	background: var(--nav-selected);
	color: var(--nav-selected-text);
}

.nav-txt {
	font-size: 13px;
	font-weight: 600;
	line-height: 1.2;
}
</style>
