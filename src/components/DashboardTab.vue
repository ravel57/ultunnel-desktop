<template>
	<div class="page">
		<div v-if="showUpdateBanner" class="card updateCard">
			<div class="updateHead">
				<span class="updateTitle">
					{{ t('updateAvailable', { version: update.available?.version || '' }) }}
				</span>
				<span v-if="update.available?.mandatory" class="updateBadge">
					{{ t('updateMandatory') }}
				</span>
			</div>
			<div v-if="update.available?.releaseNotes" class="muted updateNotes">
				{{ update.available.releaseNotes }}
			</div>

			<template v-if="update.downloading">
				<div class="progressBar">
					<div class="progressFill" :style="{ width: updatePercent + '%' }"></div>
				</div>
				<div class="muted updateProgressText">
					{{ t('updateDownloadingProgress', { downloaded: formatBytes(update.downloadedBytes) }) }}
					<template v-if="update.totalBytes">
						{{ t('updateDownloadingOf', { total: formatBytes(update.totalBytes) }) }}
					</template>
				</div>
			</template>
			<div v-else-if="update.installing" class="muted">{{ t('updateInstalling') }}</div>

			<div v-if="!update.installing" class="actions">
				<button
					type="button"
					class="btn"
					@click="emit('installUpdate')"
					:disabled="update.downloading || updateBusy"
				>
					{{ update.ready ? t('updateInstallRestart') : t('updateNow') }}
				</button>
				<button
					v-if="!update.available?.mandatory"
					type="button"
					class="btn btn-ghost"
					@click="emit('dismissUpdate')"
				>
					{{ t('later') }}
				</button>
			</div>
			<div v-if="appOptions.autoUpdate && !update.installing" class="muted updateHint">
				{{ t('updateAutoHint') }}
			</div>
			<div v-if="update.error" class="error">{{ update.error }}</div>
		</div>

		<div v-if="vpnReconnecting" class="card reconnectCard">
			<span class="pingDot busy"></span>
			<span>{{ vpnMessage || t('reconnecting') }}</span>
		</div>

		<div v-if="isRunning" class="statsGrid">
			<section v-for="traffic in trafficCards" :key="traffic.direction" class="card trafficCard">
				<h2 class="cardHeadTitle">
					<svg class="cardHeadIco" viewBox="0 0 24 24" aria-hidden="true">
						<path v-if="traffic.direction === 'up'" d="M12 17V3m-6 6 6-6 6 6M4 21h16" />
						<path v-else d="M12 3v14m-6-6 6 6 6-6M4 21h16" />
					</svg>
					{{ traffic.label }}
				</h2>
				<div class="statValue">{{ formatSpeed(traffic.speed) }}</div>
				<div class="statTotal">{{ formatBytes(traffic.total) }}</div>
				<svg
					class="trafficSparkline"
					viewBox="0 0 300 48"
					preserveAspectRatio="none"
					aria-hidden="true"
				>
					<path :d="traffic.path" vector-effect="non-scaling-stroke" />
				</svg>
			</section>
		</div>
		<p v-if="isRunning && statsError" class="muted trafficError" role="status">{{ statsError }}</p>

		<div class="card profileCard">
			<h2 class="cardHeadTitle">
				<svg class="cardHeadIco" viewBox="0 0 24 24" aria-hidden="true">
					<path d="M7 3h7l5 5v12a1 1 0 0 1-1 1H7a1 1 0 0 1-1-1V4a1 1 0 0 1 1-1z" />
					<path d="M14 3v5h5M9.5 13h6M9.5 17h6" />
				</svg>
				{{ t('profiles') }}
			</h2>

			<button
				type="button"
				class="profileSelect"
				@click="emit('openProfileSheet')"
				:disabled="loadingProfiles"
			>
				<span class="profileSelectText" :class="{ placeholder: !selectedProfile && !appOptions.autoBestServer }">
					{{
						loadingProfiles
							? t('loading')
							: appOptions.autoBestServer && profilesCount ? t('bestProfile') : selectedProfile || (profilesCount ? t('selectProfile') : t('profilesNotLoaded'))
					}}
				</span>
				<svg class="profileSelectChevron" viewBox="0 0 24 24" aria-hidden="true">
					<path d="M8 9.5l4-4 4 4M8 14.5l4 4 4-4" />
				</svg>
			</button>

			<div v-if="selectedProfileDetails" class="profileMeta selectedProfileMeta">
				<span v-if="selectedProfileDetails.flag" class="metaFlag">
					{{ selectedProfileDetails.flag }}
				</span>
				<span v-if="selectedProfileDetails.pingMs != null" class="metaPing">
					<span class="pingDot" :class="pingClass(selectedProfileDetails.pingMs)"></span>
					{{ selectedProfileDetails.pingMs }} {{ t('ms') }}
				</span>
				<span v-if="selectedProfileDetails.ip">{{ selectedProfileDetails.ip }}</span>
			</div>

			<div v-if="appOptions.autoBestServer && profilesCount" class="muted autoBestHint">
				{{ t('autoBestHint') }}
			</div>
			<div v-if="!profilesCount && !loadingProfiles" class="muted noProfilesHint">
				{{ t('noProfilesHint') }}
			</div>
			<div v-if="errorText && !profileSheetOpen" class="error">{{ errorText }}</div>
		</div>

		<div v-if="appOptions.connectionMode === 'proxy'" class="card proxyBanner">
			<div class="proxyBannerHead">
				<span class="proxyBadge">{{ t('proxyModeBadge') }}</span>
				<span v-if="appOptions.systemProxy" class="proxySubBadge">
					{{ t('proxyModeSystemBadge') }}
				</span>
			</div>
			<div class="proxyAddressRow">
				<div class="proxyAddressInfo">
					<span class="proxyAddressCode">{{ proxyAddress }}</span>
					<span class="muted proxyProtocols">{{ t('proxyProtocols') }}</span>
				</div>
				<button type="button" class="btn btn-ghost proxyCopyBtn" @click="emit('copyProxyAddress')">
					{{ proxyCopied ? t('copied') : t('copy') }}
				</button>
			</div>
		</div>
	</div>
</template>

<script setup lang="ts">
import { computed } from 'vue'
import {
	TRAFFIC_HISTORY_LIMIT,
	type AppOptions,
	type DashboardStats,
	type SelectedProfileDetails,
	type TrafficPoint,
	type TranslateFn,
	type UpdateState,
} from '../types'
import { formatBytes, formatSpeed, pingClass, trafficPath } from '../utils/format'

const props = defineProps<{
	isRunning: boolean
	vpnReconnecting: boolean
	vpnMessage: string
	dashboard: DashboardStats
	trafficHistory: TrafficPoint[]
	statsError: string
	appOptions: AppOptions
	update: UpdateState
	showUpdateBanner: boolean
	updatePercent: number
	updateBusy: boolean
	profilesCount: number
	selectedProfile: string
	selectedProfileDetails: SelectedProfileDetails | null
	loadingProfiles: boolean
	profileSheetOpen: boolean
	errorText: string
	proxyAddress: string
	proxyCopied: boolean
	t: TranslateFn
}>()

const emit = defineEmits<{
	installUpdate: []
	dismissUpdate: []
	openProfileSheet: []
	copyProxyAddress: []
}>()

const trafficCards = computed(() => [
	{
		direction: 'up' as const,
		label: props.t('upload'),
		speed: props.dashboard.upBps,
		total: props.dashboard.uploadTotal,
		path: trafficPath(
			props.trafficHistory.map((point) => point.up),
			TRAFFIC_HISTORY_LIMIT,
		),
	},
	{
		direction: 'down' as const,
		label: props.t('download'),
		speed: props.dashboard.downBps,
		total: props.dashboard.downloadTotal,
		path: trafficPath(
			props.trafficHistory.map((point) => point.down),
			TRAFFIC_HISTORY_LIMIT,
		),
	},
])
</script>

<style scoped>
.updateCard {
	border: 1px solid rgba(var(--accent-rgb), 0.35);
}

.updateHead {
	display: flex;
	align-items: center;
	gap: 10px;
	margin-bottom: 6px;
}

.updateTitle {
	font-weight: 700;
	font-size: 16px;
}

.updateBadge {
	padding: 1px 8px;
	border-radius: 999px;
	font-size: 12px;
	font-weight: 600;
	background: rgba(248, 113, 113, 0.15);
	color: var(--error-text);
}

.updateNotes {
	white-space: pre-line;
	margin-bottom: 10px;
}

.updateProgressText {
	margin-top: 6px;
}

.updateHint {
	margin-top: 8px;
	font-size: 12.5px;
}

.reconnectCard {
	display: flex;
	align-items: center;
	gap: 10px;
	color: var(--text-dim);
}

.statsGrid {
	display: grid;
	grid-template-columns: repeat(2, minmax(0, 1fr));
	gap: 12px;
}

.trafficCard {
	min-width: 0;
	padding: 14px 18px 12px;
}

.statValue,
.statTotal {
	font-variant-numeric: tabular-nums;
}

.statValue {
	font-size: clamp(22px, 3.8vw, 32px);
	font-weight: 600;
	line-height: 1.15;
	overflow-wrap: anywhere;
}

.statTotal {
	margin-top: 3px;
	color: var(--text-dim);
	font-size: clamp(14px, 2.1vw, 17px);
}

.trafficSparkline {
	display: block;
	width: 100%;
	height: clamp(36px, 6vw, 57px);
	margin-top: 5px;
	fill: none;
	stroke: var(--accent);
	stroke-width: 2;
	stroke-linecap: round;
	stroke-linejoin: round;
}

.trafficError {
	margin: 0;
}

.profileSelect {
	width: 100%;
	display: flex;
	align-items: center;
	justify-content: space-between;
	gap: 12px;
	min-height: 43px;
	padding: 9px 16px;
	border: none;
	border-radius: 10px;
	background: var(--surface-2);
	color: var(--text);
	font: inherit;
	text-align: left;
	cursor: pointer;
	transition: background 0.16s ease;
}

.profileSelect:hover:not(:disabled) {
	background: var(--surface-3);
}

.profileSelect:disabled {
	cursor: default;
	opacity: 0.7;
}

.profileSelectText {
	font-size: clamp(15px, 2.4vw, 18px);
	font-weight: 650;
	letter-spacing: 0.01em;
	white-space: nowrap;
	overflow: hidden;
	text-overflow: ellipsis;
}

.profileSelectText.placeholder {
	color: var(--text-faint);
}

.profileSelectChevron {
	flex: 0 0 auto;
	width: 22px;
	height: 22px;
	fill: none;
	stroke: var(--text-dim);
	stroke-width: 1.8;
	stroke-linecap: round;
	stroke-linejoin: round;
}

.selectedProfileMeta {
	margin-top: 10px;
	overflow-wrap: anywhere;
}

.autoBestHint {
	margin-top: 10px;
}

.noProfilesHint {
	margin-top: 12px;
}

.proxyBanner {
	display: flex;
	flex-direction: column;
	gap: 10px;
}

.proxyBannerHead {
	display: flex;
	align-items: center;
	flex-wrap: wrap;
	gap: 8px;
}

.proxyBadge {
	padding: 2px 10px;
	border-radius: 999px;
	font-size: 12px;
	font-weight: 600;
	background: var(--accent-soft);
	color: var(--accent);
}

.proxySubBadge {
	padding: 2px 8px;
	border-radius: 999px;
	font-size: 12px;
	font-weight: 600;
	background: var(--hover);
	color: var(--good);
}

.proxyAddressRow {
	display: flex;
	align-items: center;
	justify-content: space-between;
	gap: 10px;
}

.proxyAddressInfo {
	display: flex;
	align-items: baseline;
	flex-wrap: wrap;
	gap: 8px;
	min-width: 0;
}

.proxyProtocols {
	font-size: 12px;
}
</style>
