<template>
	<div class="page">
		<template v-if="!section">
			<div class="card">
				<div class="card-title">{{ t('accessKey') }}</div>

				<input
					class="input"
					type="text"
					:placeholder="t('accessKeyPlaceholder')"
					:value="accessKey"
					@input="emit('update:accessKey', ($event.target as HTMLInputElement).value)"
					@blur="emit('saveAccessKey')"
					@keyup.enter="emit('saveAccessKey')"
				/>

				<div class="actions">
					<button
						type="button"
						class="btn"
						@click="emit('refreshConfigs')"
						:disabled="loadingConfigs || checkingProfiles"
					>
						{{ loadingConfigs ? t('refreshing') : t('refreshConfigs') }}
					</button>
				</div>

				<div v-if="errorText" class="error">{{ errorText }}</div>
			</div>

			<div class="card menuCard">
				<button
					v-for="s in SETTINGS_SECTIONS"
					:key="s.id"
					type="button"
					class="menuRow"
					@click="emit('openSection', s.id)"
				>
					<span class="menuIco">{{ s.icon }}</span>
					<span class="menuText">
						<span class="menuTitle">{{ t(s.titleKey) }}</span>
						<span class="menuSub">{{ sectionSummary(s.id) }}</span>
					</span>
					<span class="menuChevron">›</span>
				</button>
			</div>
			<div class="muted versionFooter">ULtunnel {{ update.currentVersion || '—' }}</div>
		</template>

		<SettingsLicenseSection
			v-else-if="section === 'license'"
			:access-key="accessKey"
			:t="t"
		/>

		<SettingsAppSection
			v-else-if="section === 'app'"
			:appearance="appearance"
			:app-options="appOptions"
			:platform="platform"
			:normalized-proxy-port="normalizedProxyPort"
			:proxy-address="proxyAddress"
			:proxy-copied="proxyCopied"
			:autostart-enabled="autostartEnabled"
			:autostart-loading="autostartLoading"
			:autostart-note="autostartNote"
			:core-version="coreVersion"
			:update="update"
			:update-busy="updateBusy"
			:update-status-text="updateStatusText"
			:t="t"
			@update:appearance="emit('update:appearance', $event)"
			@change-language="emit('changeLanguage', $event)"
			@update-option="(patch, applyVpn) => emit('updateOption', patch, applyVpn)"
			@toggle-autostart="emit('toggleAutostart', $event)"
			@copy-proxy-address="emit('copyProxyAddress')"
			@check-updates="emit('checkUpdates')"
			@install-update="emit('installUpdate')"
		/>

		<SettingsRoutingSection
			v-else-if="section === 'routing'"
			:bypass-lan="appOptions.bypassLan"
			:split="split"
			:profiles="profiles"
			:selected-profile="selectedProfile"
			:profile-socks-ports="profileSocksPorts"
			:socks5-inbound="socks5Inbound"
			:chromium-browsers="chromiumBrowsers"
			:selected-browser-id="selectedBrowserId"
			:extension-busy="extensionBusy"
			:extension-note="extensionNote"
			:extension-error="extensionError"
			:routing-io-busy="routingIoBusy"
			:routing-io-note="routingIoNote"
			:routing-io-error="routingIoError"
			:error-text="errorText"
			:t="t"
			@toggle-bypass-lan="(enabled) => emit('updateOption', { bypassLan: enabled }, true)"
			@toggle-split="emit('toggleSplit', $event)"
			@open-apps-picker="emit('openAppsPicker', $event)"
			@add-split-item="(list, value) => emit('addSplitItem', list, value)"
			@remove-split-item="(list, value) => emit('removeSplitItem', list, value)"
			@set-domain-profile="(domain, profile) => emit('setDomainProfile', domain, profile)"
			@toggle-socks5="emit('toggleSocks5', $event)"
			@update:selected-browser-id="emit('update:selectedBrowserId', $event)"
			@install-chrome-extension="emit('installChromeExtension', $event)"
			@open-chrome-extension-store="emit('openChromeExtensionStore', $event)"
			@export-routing="emit('exportRouting')"
			@import-routing="emit('importRouting')"
		/>

		<SettingsDnsSection
			v-else-if="section === 'dns'"
			:dns-servers="dnsServers"
			:dns-error="dnsError"
			:on-add="onAddDnsServer"
			:t="t"
			@remove="emit('removeDnsServer', $event)"
		/>

		<SettingsLogsSection
			v-else-if="section === 'logs'"
			:error-text="errorText"
			:t="t"
			@open-logs="emit('openLogs')"
		/>
	</div>
</template>

<script setup lang="ts">
import type { LanguagePref } from '../i18n'
import {
	SETTINGS_SECTIONS,
	type AppOptions,
	type Appearance,
	type DetectedBrowser,
	type SettingsSectionId,
	type SplitListKey,
	type SplitRoutingSettings,
	type TranslateFn,
	type UpdateState,
} from '../types'
import SettingsLicenseSection from './SettingsLicenseSection.vue'
import SettingsAppSection from './SettingsAppSection.vue'
import SettingsDnsSection from './SettingsDnsSection.vue'
import SettingsLogsSection from './SettingsLogsSection.vue'
import SettingsRoutingSection from './SettingsRoutingSection.vue'

const props = defineProps<{
	section: SettingsSectionId | null
	accessKey: string
	loadingConfigs: boolean
	checkingProfiles: boolean
	errorText: string
	appearance: Appearance
	appOptions: AppOptions
	platform: string
	normalizedProxyPort: number
	proxyAddress: string
	proxyCopied: boolean
	autostartEnabled: boolean
	autostartLoading: boolean
	autostartNote: string
	coreVersion: string
	update: UpdateState
	updateBusy: boolean
	updateStatusText: string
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
	dnsServers: string[]
	dnsError: string
	onAddDnsServer: (server: string) => Promise<boolean>
	t: TranslateFn
}>()

const emit = defineEmits<{
	'update:accessKey': [value: string]
	saveAccessKey: []
	refreshConfigs: []
	openSection: [id: SettingsSectionId]
	'update:appearance': [value: Appearance]
	changeLanguage: [value: LanguagePref]
	updateOption: [patch: Partial<AppOptions>, applyVpn: boolean]
	toggleAutostart: [enabled: boolean]
	copyProxyAddress: []
	checkUpdates: []
	installUpdate: []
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
	removeDnsServer: [server: string]
	openLogs: []
}>()

function sectionSummary(id: SettingsSectionId): string {
	switch (id) {
		case 'app': {
			const parts = [
				props.t('summaryVersion', { version: props.update.currentVersion || '—' }),
				props.t(props.autostartEnabled ? 'summaryAutostartOn' : 'summaryAutostartOff'),
			]
			if (props.appOptions.connectionMode === 'proxy') {
				parts.push(props.t('summaryProxyMode', { port: props.normalizedProxyPort }))
			}
			if (props.update.available) {
				parts.push(props.t('summaryUpdateAvailable', { version: props.update.available.version }))
			}
			if (props.appOptions.autoReconnect) parts.push(props.t('summaryAutoReconnect'))
			if (props.appOptions.autoBestServer) parts.push(props.t('summaryAutoBest'))
			return parts.join(' · ')
		}
		case 'routing': {
			const lan = props.appOptions.bypassLan ? props.t('summaryLanDirect') : ''
			if (!props.split.enabled) return props.t('summarySplitOff') + lan
			return (
				props.t('summarySplitOn', {
					apps: props.split.proxyApps.length,
					domains: props.split.proxyDomains.length,
				}) + lan
			)
		}
		case 'dns':
			return props.dnsServers.length
				? props.t('summaryDnsServers', {
						count: props.dnsServers.length,
						primary: props.dnsServers[0],
					})
				: props.t('summaryDnsFromProfile')
		case 'license':
			return ''
		case 'logs':
			return props.t('summaryLogs')
	}
}
</script>

<style scoped>
.menuCard {
	padding: 6px;
}

.menuRow {
	width: 100%;
	display: flex;
	align-items: center;
	gap: 14px;
	padding: 14px 12px;
	border: none;
	border-radius: 14px;
	background: transparent;
	color: inherit;
	text-align: left;
	cursor: pointer;
	transition: background 0.16s ease;
}

.menuRow + .menuRow {
	box-shadow: inset 0 1px 0 var(--divider);
}

.menuRow:hover {
	background: var(--hover);
}

.menuIco {
	flex: 0 0 auto;
	width: 40px;
	height: 40px;
	border-radius: 12px;
	display: flex;
	align-items: center;
	justify-content: center;
	background: var(--accent-soft);
	color: var(--accent);
	font-size: 19px;
}

.menuText {
	flex: 1 1 auto;
	min-width: 0;
	display: flex;
	flex-direction: column;
	gap: 3px;
}

.menuTitle {
	font-size: 16px;
	font-weight: 700;
	color: var(--text);
}

.menuSub {
	font-size: 13px;
	color: var(--text-dim);
	white-space: nowrap;
	overflow: hidden;
	text-overflow: ellipsis;
}

.menuChevron {
	flex: 0 0 auto;
	font-size: 24px;
	line-height: 1;
	color: var(--text-faint);
}

.versionFooter {
	text-align: center;
	margin: 4px 0 12px;
	font-size: 12.5px;
}
</style>
