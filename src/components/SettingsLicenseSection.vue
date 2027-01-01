<template>
	<div class="card licenseCard">
		<div class="licenseHeader">
			<div class="licenseHeaderLeft">
				<div class="card-title licenseTitle">{{ t('sectionLicense') }}</div>
				<div v-if="status" class="licenseSummary">
					<span class="licenseCountText">{{ t('licenseActivations') }}</span>
					<span class="licenseQuotaBadge" :class="{ full: status.used >= status.limit }">
						{{ status.used }} / {{ status.limit }}
					</span>
				</div>
			</div>
			<button
				v-if="accessKey.trim()"
				type="button"
				class="btn btn-ghost licenseRefreshBtn"
				:disabled="busy"
				@click="load()"
			>
				{{ t(busy ? 'refreshing' : 'licenseRefresh') }}
			</button>
		</div>

		<div v-if="status" class="licenseProgressTrack" aria-hidden="true">
			<div
				class="licenseProgressBar"
				:class="{ full: status.used >= status.limit }"
				:style="{ width: `${Math.min(100, status.limit > 0 ? (status.used / status.limit) * 100 : 0)}%` }"
			/>
		</div>

		<p v-if="!accessKey.trim()" class="muted licenseMessage">{{ t('accessKeyPlaceholder') }}</p>
		<p v-else-if="busy && !status" class="muted licenseMessage">{{ t('refreshing') }}</p>

		<div v-if="status" class="licenseTableWrap">
			<table v-if="status.devices.length > 0" class="licenseTable">
				<thead>
					<tr>
						<th>{{ t('licenseColDevice') }}</th>
						<th>{{ t('licenseColActivated') }}</th>
						<th>{{ t('licenseColStatus') }}</th>
						<th v-if="canRevoke" class="colAction">{{ t('licenseColAction') }}</th>
					</tr>
				</thead>
				<tbody>
					<tr v-for="device in status.devices" :key="device.id" :class="{ isCurrentRow: device.current }">
						<td class="cellDevice">
							<div class="cellDeviceInner">
								<span class="platformName">{{ formatPlatform(device.platform) }}</span>
								<span v-if="device.current" class="badge badgeCurrent">{{ t('licenseCurrent') }}</span>
							</div>
						</td>
						<td class="cellDate">{{ formatDate(device.activatedAt) }}</td>
						<td class="cellStatus">
							<span class="badge" :class="device.revocationPending ? 'badgePending' : 'badgeActive'">
								{{ t(device.revocationPending ? 'licenseStatusPending' : 'licenseStatusActive') }}
							</span>
						</td>
						<td v-if="canRevoke" class="colAction">
							<button
								type="button"
								class="tableActionBtn"
								:class="{ pending: device.revocationPending }"
								:disabled="busy"
								@click="pending = device"
							>
								{{ t(device.revocationPending ? 'licensePending' : 'licenseRevoke') }}
							</button>
						</td>
					</tr>
				</tbody>
			</table>
			<div v-else class="licenseEmpty">{{ t('licenseEmpty') }}</div>
		</div>

		<div v-if="pending" class="licenseConfirmBox" role="region">
			<span class="licenseConfirmText">
				{{ t('licenseConfirm', { device: `${formatPlatform(pending.platform)} (${formatDate(pending.activatedAt)})` }) }}
			</span>
			<div class="licenseConfirmActions">
				<button type="button" class="tableActionBtn confirmDanger" :disabled="busy" @click="revoke">
					{{ t('licenseRevoke') }}
				</button>
				<button type="button" class="tableActionBtn confirmCancel" :disabled="busy" @click="pending = null">
					{{ t('licenseCancel') }}
				</button>
			</div>
		</div>

		<p v-if="error" class="error" role="alert">{{ error }}</p>
	</div>
</template>

<script setup lang="ts">
import { invoke } from '@tauri-apps/api/core'
import { computed, onMounted, ref } from 'vue'
import type { TranslationKey } from '../i18n'

type Device = { id: string; platform: string; activatedAt: string; current: boolean; revocationPending: boolean }
type Status = { used: number; limit: number; devices: Device[] }

const props = defineProps<{
	accessKey: string
	t: (key: TranslationKey, params?: Record<string, string | number>) => string
}>()

const status = ref<Status>()
const busy = ref(false)
const error = ref('')
const pending = ref<Device | null>(null)

const canRevoke = computed(() => Boolean(status.value?.devices.some((entry) => entry.current)))

function formatPlatform(platform: string): string {
	switch (platform.toLowerCase()) {
		case 'android': return 'Android'
		case 'ios': return 'iOS'
		case 'tvos': return 'tvOS'
		case 'macos': return 'macOS'
		case 'windows': return 'Windows'
		case 'linux': return 'Linux'
		case 'desktop': return 'Desktop'
		default: return platform
	}
}

function formatDate(iso: string): string {
	return iso ? iso.slice(0, 10) : '—'
}

async function load(id?: string) {
	if (busy.value || !props.accessKey.trim()) return
	busy.value = true
	error.value = ''
	try {
		status.value = await invoke<Status>('get_license', { revoke: id ?? null })
	} catch (failure) {
		const message = String(failure)
		error.value = props.t(
			message === 'HTTP 409'
				? 'licenseLimit'
				: message === 'HTTP 410'
					? 'licenseRevoked'
					: message === 'HTTP 403'
						? 'licenseDisabled'
						: 'licenseLoadError',
		)
	} finally {
		busy.value = false
	}
}

async function revoke() {
	const target = pending.value
	pending.value = null
	if (target) await load(target.id)
}

onMounted(() => load())
</script>

<style scoped>
.licenseCard {
	display: flex;
	flex-direction: column;
	gap: 14px;
}

.licenseHeader {
	display: flex;
	align-items: flex-start;
	justify-content: space-between;
	gap: 12px;
	flex-wrap: wrap;
}

.licenseHeaderLeft {
	display: flex;
	flex-direction: column;
	gap: 6px;
}

.licenseTitle {
	margin-bottom: 0;
}

.licenseSummary {
	display: flex;
	align-items: center;
	gap: 8px;
}

.licenseCountText {
	font-size: 14px;
	color: var(--text-dim);
}

.licenseQuotaBadge {
	display: inline-flex;
	align-items: center;
	padding: 2px 9px;
	border-radius: 999px;
	font-size: 12px;
	font-weight: 700;
	font-variant-numeric: tabular-nums;
	background: var(--accent-soft);
	color: var(--accent);
}

.licenseQuotaBadge.full {
	background: rgba(239, 68, 68, 0.16);
	color: var(--error-text);
}

.licenseRefreshBtn {
	min-height: 36px;
	padding: 7px 14px;
	font-size: 13.5px;
	font-weight: 600;
}

.licenseProgressTrack {
	height: 5px;
	border-radius: 999px;
	background: var(--surface-2);
	overflow: hidden;
}

.licenseProgressBar {
	height: 100%;
	border-radius: 999px;
	background: var(--accent);
	transition: width 0.25s ease;
}

.licenseProgressBar.full {
	background: #ef4444;
}

.licenseMessage {
	margin: 0;
}

.licenseTableWrap {
	border: 1px solid var(--border);
	border-radius: 12px;
	overflow-x: auto;
	background: var(--surface-sheet);
}

.licenseTable {
	width: 100%;
	border-collapse: collapse;
	border-spacing: 0;
	font-size: 14px;
}

.licenseTable thead th {
	text-align: left;
	padding: 10px 12px;
	font-size: 11.5px;
	font-weight: 650;
	letter-spacing: 0.03em;
	text-transform: uppercase;
	color: var(--text-dim);
	background: var(--surface-2);
	border-bottom: 1px solid var(--border);
	white-space: nowrap;
}

.licenseTable thead th.colAction {
	text-align: right;
}

.licenseTable tbody td {
	padding: 11px 12px;
	border-bottom: 1px solid var(--divider);
	vertical-align: middle;
	color: var(--text);
}

.licenseTable tbody tr:last-child td {
	border-bottom: none;
}

.licenseTable tbody tr:hover td {
	background: var(--hover);
}

.licenseTable tbody tr.isCurrentRow td {
	background: rgba(var(--accent-rgb), 0.05);
}

.licenseTable tbody tr.isCurrentRow:hover td {
	background: rgba(var(--accent-rgb), 0.09);
}

.cellDevice {
	white-space: nowrap;
}

.cellDeviceInner {
	display: inline-flex;
	align-items: center;
	gap: 8px;
	flex-wrap: wrap;
}

.platformName {
	font-weight: 600;
}

.cellDate {
	font-variant-numeric: tabular-nums;
	color: var(--text-dim);
	white-space: nowrap;
}

.cellStatus {
	white-space: nowrap;
}

.colAction {
	text-align: right;
	white-space: nowrap;
}

.badge {
	display: inline-flex;
	align-items: center;
	padding: 2px 8px;
	border-radius: 999px;
	font-size: 11.5px;
	font-weight: 650;
	line-height: 1.4;
}

.badgeCurrent {
	background: var(--accent-soft);
	color: var(--accent);
}

.badgeActive {
	background: rgba(113, 187, 145, 0.16);
	color: var(--good);
}

.badgePending {
	background: rgba(232, 195, 106, 0.18);
	color: var(--warning);
}

.tableActionBtn {
	appearance: none;
	border: 1px solid rgba(239, 68, 68, 0.35);
	background: rgba(239, 68, 68, 0.1);
	color: var(--error-text);
	border-radius: 8px;
	padding: 6px 12px;
	font-size: 13px;
	font-weight: 600;
	cursor: pointer;
	transition: background 0.15s ease, border-color 0.15s ease, opacity 0.15s ease;
}

.tableActionBtn:hover:not(:disabled) {
	background: rgba(239, 68, 68, 0.2);
	border-color: rgba(239, 68, 68, 0.55);
}

.tableActionBtn:disabled {
	opacity: 0.5;
	cursor: default;
}

.tableActionBtn.confirmDanger {
	background: #dc2626;
	border-color: #dc2626;
	color: #ffffff;
}

.tableActionBtn.confirmDanger:hover:not(:disabled) {
	background: #b91c1c;
	border-color: #b91c1c;
}

.tableActionBtn.confirmCancel {
	border-color: var(--border);
	background: var(--surface-2);
	color: var(--text);
}

.tableActionBtn.confirmCancel:hover:not(:disabled) {
	background: var(--surface-3);
}

.licenseEmpty {
	padding: 24px 16px;
	text-align: center;
	color: var(--text-dim);
	font-size: 14px;
}

.licenseConfirmBox {
	display: flex;
	align-items: center;
	justify-content: space-between;
	gap: 12px;
	flex-wrap: wrap;
	padding: 12px 14px;
	border-radius: 12px;
	background: rgba(239, 68, 68, 0.1);
	border: 1px solid rgba(239, 68, 68, 0.3);
}

.licenseConfirmText {
	font-size: 13.5px;
	color: var(--text);
	line-height: 1.4;
}

.licenseConfirmActions {
	display: flex;
	align-items: center;
	gap: 8px;
}
</style>
