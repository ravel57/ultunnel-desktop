<template>
	<div class="card">
		<label class="row">
			<input
				type="checkbox"
				:checked="bypassLan"
				@change="emit('toggleBypassLan', ($event.target as HTMLInputElement).checked)"
			/>
			<span>{{ t('bypassLan') }}</span>
		</label>
		<div class="muted optionHint">{{ t('bypassLanHint') }}</div>
	</div>

	<div class="card">
		<label class="row">
			<input
				type="checkbox"
				:checked="split.enabled"
				@change="emit('toggleSplit', ($event.target as HTMLInputElement).checked)"
			/>
			<span>{{ t('splitRouting') }}</span>
		</label>
	</div>

	<div class="card">
		<div class="card-title">{{ t('proxyApps') }}</div>
		<div class="splitBlock">
			<div class="row">
				<button type="button" class="btn btn-ghost" @click="emit('openAppsPicker', 'proxyApps')">
					{{ t('pickRunningApps') }}
				</button>
			</div>
			<div class="chips">
				<span v-for="a in split.proxyApps" :key="a" class="chip" :title="a">
					{{ a }}
					<button type="button" class="chipX" @click="emit('removeSplitItem', 'proxyApps', a)">
						×
					</button>
				</span>
			</div>
			<div v-if="!split.proxyApps.length" class="muted">{{ t('listEmpty') }}</div>
		</div>
	</div>

	<div class="card">
		<div class="card-title">{{ t('proxyDomains') }}</div>
		<div class="splitBlock">
			<div class="row">
				<input
					class="input"
					v-model="newProxyDomain"
					:placeholder="t('domainPlaceholder')"
					@keyup.enter="addProxyDomain"
				/>
				<button type="button" class="btn" @click="addProxyDomain">{{ t('add') }}</button>
			</div>
			<div v-if="split.proxyDomains.length" class="domainRows">
				<div v-for="d in split.proxyDomains" :key="d" class="domainRow">
					<span class="domainName">{{ d }}</span>
					<select
						v-if="profiles.length"
						class="domainProfileSelect"
						:aria-label="t('domainProfileSelectAria', { domain: d })"
						:value="assignedProfile(d)"
						@change="
							emit(
								'setDomainProfile',
								d,
								($event.target as HTMLSelectElement).value || null,
							)
						"
					>
						<option value="">{{ t('domainProfileActive') }}</option>
						<option v-for="p in profiles" :key="p" :value="p">{{ p }}</option>
					</select>
					<button
						type="button"
						class="chipX"
						@click="emit('removeSplitItem', 'proxyDomains', d)"
					>
						×
					</button>
				</div>
			</div>
			<div v-else class="muted">{{ t('listEmpty') }}</div>
		</div>
	</div>

	<div class="card">
		<div class="card-title">{{ t('browserProxy') }}</div>
		<label class="row">
			<input
				type="checkbox"
				:checked="socks5Inbound"
				:disabled="!split.enabled"
				@change="emit('toggleSocks5', ($event.target as HTMLInputElement).checked)"
			/>
			<span>{{ t('enableBrowserProxy') }}</span>
		</label>
		<div v-if="!split.enabled" class="muted browserProxyHint">{{ t('browserProxyHint') }}</div>
		<div v-else-if="socks5Inbound && socksPortEntries.length" class="socksPortsList">
			<div class="muted socksPortsTitle">{{ t('browserProxyActivePorts') }}</div>
			<div class="chips">
				<span v-for="entry in socksPortEntries" :key="entry.profile" class="chip socksPortChip">
					<span class="socksPortName">{{ entry.profile }}</span>
					<code class="socksPortCode">127.0.0.1:{{ entry.port }}</code>
				</span>
			</div>
		</div>
		<div class="browserExtensionBlock">
			<template v-if="chromiumBrowsers.length">
				<label class="setting-row browserExtensionRow">
					<span class="setting-label">{{ t('browserExtensionSelectLabel') }}</span>
					<select
						class="select"
						:value="selectedBrowserId"
						:disabled="extensionBusy"
						@change="emit('update:selectedBrowserId', ($event.target as HTMLSelectElement).value)"
					>
						<option v-for="b in chromiumBrowsers" :key="b.id" :value="b.id">
							{{ b.name }}{{ b.alreadyRegistered ? ` (${t('browserExtensionRegistered')})` : '' }}
						</option>
					</select>
				</label>
				<div class="actions browserExtensionActions">
					<button
						type="button"
						class="btn"
						:disabled="extensionBusy"
						@click="emit('installChromeExtension', selectedBrowserId)"
					>
						{{ t('installChromeExtension') }}
					</button>
					<button
						type="button"
						class="btn btn-ghost browserStoreLinkBtn"
						:disabled="extensionBusy"
						@click="emit('openChromeExtensionStore', selectedBrowserId)"
					>
						{{ t('openChromeWebStore') }}
					</button>
				</div>
			</template>
			<div v-else class="actions browserExtensionActions">
				<button
					type="button"
					class="btn btn-ghost"
					:disabled="extensionBusy"
					@click="emit('openChromeExtensionStore', '')"
				>
					{{ t('openChromeWebStore') }}
				</button>
			</div>
			<div v-if="extensionNote" :class="extensionError ? 'error' : 'muted'" class="browserExtensionNote">
				{{ extensionNote }}
			</div>
		</div>
	</div>

	<div class="card">
		<div class="card-title">{{ t('importExport') }}</div>
		<div class="muted importExportHint">{{ t('importExportHint') }}</div>
		<div class="actions">
			<button
				type="button"
				class="btn btn-ghost"
				@click="emit('exportRouting')"
				:disabled="routingIoBusy"
			>
				{{ t('exportBtn') }}
			</button>
			<button
				type="button"
				class="btn btn-ghost"
				@click="emit('importRouting')"
				:disabled="routingIoBusy"
			>
				{{ t('importBtn') }}
			</button>
		</div>
		<div v-if="routingIoNote" :class="routingIoError ? 'error' : 'muted'" class="routingIoNote">
			{{ routingIoNote }}
		</div>
	</div>

	<div v-if="errorText" class="error">{{ errorText }}</div>
</template>

<script setup lang="ts">
import { computed, ref } from 'vue'
import type { DetectedBrowser, SplitListKey, SplitRoutingSettings, TranslateFn } from '../types'

const props = defineProps<{
	bypassLan: boolean
	split: SplitRoutingSettings
	profiles: string[]
	selectedProfile: string
	profileSocksPorts: Record<string, number>
	socks5Inbound: boolean
	chromiumBrowsers: DetectedBrowser[]
	selectedBrowserId: string
	extensionBusy: boolean
	extensionNote: string
	extensionError: boolean
	routingIoBusy: boolean
	routingIoNote: string
	routingIoError: boolean
	errorText: string
	t: TranslateFn
}>()

const emit = defineEmits<{
	toggleBypassLan: [enabled: boolean]
	toggleSplit: [enabled: boolean]
	openAppsPicker: [target: SplitListKey]
	addSplitItem: [list: SplitListKey, value: string]
	removeSplitItem: [list: SplitListKey, value: string]
	setDomainProfile: [domain: string, profile: string | null]
	toggleSocks5: [enabled: boolean]
	'update:selectedBrowserId': [browserId: string]
	installChromeExtension: [browserId: string]
	openChromeExtensionStore: [browserId: string]
	exportRouting: []
	importRouting: []
}>()

const newProxyDomain = ref('')

function normalizeDomain(d: string): string {
	const cleaned = d.trim().replace(/^\.+|\.+$/g, '').toLowerCase()
	return cleaned.startsWith('www.') ? cleaned.slice(4) : cleaned
}

function assignedProfile(domain: string): string {
	const map = props.split.domainProfiles ?? {}
	if (map[domain]) return map[domain]
	const norm = normalizeDomain(domain)
	for (const [k, v] of Object.entries(map)) {
		if (normalizeDomain(k) === norm) return v
	}
	return ''
}

const socksPortEntries = computed(() =>
	Object.entries(props.profileSocksPorts ?? {})
		.map(([profile, port]) => ({ profile, port }))
		.sort((a, b) => a.port - b.port),
)

function addProxyDomain() {
	const value = newProxyDomain.value.trim()
	if (!value) return
	emit('addSplitItem', 'proxyDomains', value)
	newProxyDomain.value = ''
}
</script>

<style scoped>
.splitBlock {
	display: flex;
	flex-direction: column;
	gap: 10px;
	padding: 14px 0 0;
}

.domainRows {
	display: flex;
	flex-direction: column;
	gap: 8px;
}

.domainRow {
	display: flex;
	align-items: center;
	gap: 8px;
	padding: 6px 10px;
	border-radius: 10px;
	background: var(--chip-bg, var(--hover));
	border: 1px solid var(--divider);
}

.domainName {
	flex: 1 1 auto;
	min-width: 0;
	overflow: hidden;
	text-overflow: ellipsis;
	white-space: nowrap;
	font-size: 13.5px;
	font-weight: 500;
}

.domainProfileSelect {
	flex: 0 1 170px;
	max-width: 190px;
	padding: 4px 8px;
	border-radius: 8px;
	border: 1px solid var(--divider);
	background: var(--surface, transparent);
	color: var(--text);
	font-size: 12.5px;
	cursor: pointer;
}

.browserProxyHint {
	margin-top: 6px;
}

.socksPortsList {
	margin-top: 10px;
	display: flex;
	flex-direction: column;
	gap: 6px;
}

.socksPortsTitle {
	font-size: 12.5px;
}

.socksPortChip {
	gap: 6px;
}

.socksPortCode {
	font-size: 12px;
	opacity: 0.85;
}

.browserExtensionBlock {
	margin-top: 14px;
	padding-top: 14px;
	border-top: 1px solid var(--divider);
	display: flex;
	flex-direction: column;
	gap: 10px;
}

.browserExtensionRow {
	padding: 0;
}

.browserExtensionActions {
	margin-top: 0;
	flex-wrap: wrap;
}

.browserStoreLinkBtn {
	font-size: 13px;
}

.browserExtensionNote {
	font-size: 13px;
	line-height: 1.45;
}

.importExportHint {
	margin-bottom: 12px;
}

.routingIoNote {
	margin-top: 8px;
}
</style>
