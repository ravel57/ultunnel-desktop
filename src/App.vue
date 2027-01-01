<template>
	<div class="app" ref="appRoot">
		<AppTopbar
			ref="topbarRef"
			:title="pageTitle"
			:show-back="activeTab === 'settings' && !!settingsSection"
			:show-dashboard-menu="activeTab === 'control'"
			:refresh-disabled="loadingConfigs || checkingProfiles"
			:t="t"
			@back="openSettingsSection(null)"
			@refresh-configs="refreshConfigs"
			@open-logs="openLogs"
		/>

		<DashboardTab
			v-if="activeTab === 'control'"
			:is-running="isRunning"
			:vpn-reconnecting="vpnReconnecting"
			:vpn-message="vpnMessage"
			:dashboard="dashboard"
			:traffic-history="trafficHistory"
			:stats-error="statsError"
			:app-options="appOptions"
			:update="update"
			:show-update-banner="showUpdateBanner"
			:update-percent="updatePercent"
			:update-busy="updateBusy"
			:profiles-count="profiles.length"
			:selected-profile="selectedProfile"
			:selected-profile-details="selectedProfileDetails"
			:loading-profiles="loadingProfiles"
			:profile-sheet-open="profileSheetOpen"
			:error-text="errorText"
			:proxy-address="proxyAddress"
			:proxy-copied="proxyCopied"
			:t="t"
			@install-update="installUpdate"
			@dismiss-update="dismissUpdate"
			@open-profile-sheet="openProfileSheet"
			@copy-proxy-address="copyProxyAddress"
		/>

		<SettingsTab
			v-else
			:section="settingsSection"
			:access-key="accessKey"
			:loading-configs="loadingConfigs"
			:checking-profiles="checkingProfiles"
		:measurement-cancelling="measurementCancelling"
			:error-text="errorText"
			:appearance="appearance"
			:app-options="appOptions"
			:platform="platform"
			:normalized-proxy-port="normalizedProxyPort"
			:proxy-address="proxyAddress"
			:proxy-copied="proxyCopied"
			:autostart-enabled="autostartEnabled"
			:autostart-loading="autostartLoading"
			:autostart-note="autostartNote"
			:core-version="dashboard.coreVersion"
			:update="update"
			:update-busy="updateBusy"
			:update-status-text="updateStatusText"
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
			:dns-servers="dnsServers"
			:dns-error="dnsError"
			:on-add-dns-server="addDnsServer"
			:t="t"
			@update:access-key="accessKey = $event"
			@save-access-key="saveAccessKey"
			@refresh-configs="refreshConfigs"
			@open-section="openSettingsSection"
			@update:appearance="appearance = $event"
			@change-language="onLanguageChange"
			@update-option="onUpdateAppOption"
			@toggle-autostart="saveAutostart"
			@copy-proxy-address="copyProxyAddress"
			@check-updates="checkUpdates"
			@install-update="installUpdate"
			@toggle-split="onToggleSplit"
			@open-apps-picker="openAppsPicker"
			@add-split-item="addSplitItem"
			@remove-split-item="removeSplitItem"
			@set-domain-profile="setDomainProfile"
			@toggle-socks5="saveSocks5Inbound"
			@update:selected-browser-id="selectedBrowserId = $event"
			@install-chrome-extension="installChromeExtension"
			@open-chrome-extension-store="openChromeExtensionStore"
			@export-routing="exportRouting"
			@import-routing="importRouting"
			@remove-dns-server="removeDnsServer"
			@open-logs="openLogs"
		/>
	</div>

	<AppFooter
		:active-tab="activeTab"
		:is-running="isRunning"
		:vpn-active="vpnActive"
		:vpn-busy="effectiveVpnBusy"
		:vpn-action="effectiveVpnAction"
		:vpn-button-label="vpnButtonLabel"
		:checking-profiles="checkingProfiles"
		:connected-since-ms="connectedSinceMs"
		:elapsed-seconds="elapsedSeconds"
		:connection-duration="connectionDuration"
		:active-connections="dashboard.activeConnections"
		:t="t"
		@toggle-run="toggleRun"
		@open-connections="openConnections"
		@select-control="activeTab = 'control'"
		@select-settings="openSettingsTab"
	/>

	<AppsPickerModal
		:open="appsModalOpen"
		:apps="runningApps"
		:configured-apps="configuredApps"
		:loading="appsLoading"
		:error="appsError"
		:t="t"
		@close="closeAppsPicker"
		@refresh="refreshRunningApps"
		@add="addRunningAppValue"
	/>

	<ConnectionsModal
		:open="connectionsOpen"
		:connections="connections"
		:loaded="connectionsLoaded"
		:error="connectionsError"
		:split="split"
		:t="t"
		@close="closeConnections"
		@close-connection="closeConnection"
		@close-all="closeAllConnections"
		@add-domain="(domain) => addSplitItem('proxyDomains', domain)"
	/>

	<ProfileSheet
		:auto-best-server="appOptions.autoBestServer"
		:open="profileSheetOpen"
		:profiles="profiles"
		:selected-profile="selectedProfile"
		:profile-items="profileItems"
		:profile-check-results="profileCheckResults"
		:checking-profiles="checkingProfiles"
		:check-disabled="checkDisabled"
		:profile-check-progress="profileCheckProgress"
		:profile-check-total="profileCheckTotal"
		:error-text="errorText"
		:t="t"
		@close="closeProfileSheet"
		@choose-profile="chooseProfile"
		@choose-best-profile="chooseBestProfile"
		@check-profiles="(full, selected) => checkProfiles(full, selected)"
		@cancel-measurement="cancelMeasurement"
	/>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import {
	type LanguagePref,
	type ResolvedLang,
	type TranslationKey,
	detectBrowserLanguage,
	normalizeLanguagePref,
	resolveLanguage,
	saveLanguagePref,
	translate,
} from './i18n'
import {
	SETTINGS_SECTIONS,
	VPN_ACTION_LABEL_KEYS,
	defaultAppOptions,
	defaultSplit,
	normalizeAppOptions,
	type ActiveTab,
	type AppOptions,
	type DetectedBrowser,
	type InstallExtensionResult,
	type RunningApp,
	type SettingsSectionId,
	type SplitListKey,
	type SplitRoutingSettings,
	type UpdateState,
	type VpnAction,
	type VpnStatus,
} from './types'
import { copyTextToClipboard, normalizeProxyPort } from './utils/format'
import { useAppearance } from './composables/useAppearance'
import { useConnections } from './composables/useConnections'
import { useProfileCheck } from './composables/useProfileCheck'
import { useUpdater } from './composables/useUpdater'
import { useVpnDashboard } from './composables/useVpnDashboard'
import AppFooter from './components/AppFooter.vue'
import AppTopbar from './components/AppTopbar.vue'
import AppsPickerModal from './components/AppsPickerModal.vue'
import ConnectionsModal from './components/ConnectionsModal.vue'
import DashboardTab from './components/DashboardTab.vue'
import ProfileSheet from './components/ProfileSheet.vue'
import SettingsTab from './components/SettingsTab.vue'

const appRoot = ref<HTMLElement | null>(null)
const topbarRef = ref<InstanceType<typeof AppTopbar> | null>(null)

const { appearance } = useAppearance()

const systemLanguage = ref<ResolvedLang>(detectBrowserLanguage())
const platform = ref('')
const activeTab = ref<ActiveTab>('control')
const settingsSection = ref<SettingsSectionId | null>(null)
const profileSheetOpen = ref(false)

const appOptions = ref<AppOptions>(defaultAppOptions())
const resolvedLanguage = computed<ResolvedLang>(() =>
	resolveLanguage(appOptions.value.language, systemLanguage.value),
)

function t(key: TranslationKey, params?: Record<string, string | number>): string {
	return translate(resolvedLanguage.value, key, params)
}

watch(
	resolvedLanguage,
	(lang) => {
		document.documentElement.lang = lang
	},
	{ immediate: true },
)

const isRunning = ref(false)
const vpnReconnecting = ref(false)
const vpnStarting = ref(false)
const vpnMessage = ref('')
const vpnBusy = ref(false)
const vpnAction = ref<VpnAction | null>(null)

const profiles = ref<string[]>([])
const selectedProfile = ref('')
const selectingBestProfile = ref(false)
let autoBestAttemptKey: string | null = null
const accessKey = ref('')
const loadingProfiles = ref(false)
const loadingConfigs = ref(false)
const errorText = ref('')

const split = ref<SplitRoutingSettings>(defaultSplit())
const profileSocksPorts = ref<Record<string, number>>({})
const chromiumBrowsers = ref<DetectedBrowser[]>([])
const selectedBrowserId = ref('')
const extensionBusy = ref(false)
const extensionNote = ref('')
const extensionError = ref(false)
const socks5Inbound = ref(false)
const dnsServers = ref<string[]>([])
const dnsError = ref('')

const routingIoBusy = ref(false)
const routingIoNote = ref('')
const routingIoError = ref(false)

const autostartEnabled = ref(false)
const autostartOsEnabled = ref(false)
const autostartLoading = ref(false)
const autostartNote = ref('')

const runningApps = ref<RunningApp[]>([])
const appsLoading = ref(false)
const appsError = ref('')
const appsModalOpen = ref(false)
const appsModalTarget = ref<SplitListKey | null>(null)

const proxyCopied = ref(false)
let proxyCopyTimer: number | null = null
let appUnlisteners: UnlistenFn[] = []

const {
	dashboard,
	trafficHistory,
	statsError,
	connectedSinceMs,
	vpnClock,
	elapsedSeconds,
	connectionDuration,
	resetDashboardTraffic,
	loadDashboardStats,
	startStatsPolling,
} = useVpnDashboard(isRunning, t)

const {
	checkingProfiles,
	measurementCancelling,
	profileCheckProgress,
	profileCheckTotal,
	profileCheckResults,
	checkDisabled,
	profileItems,
	selectedProfileDetails,
	rankedWorkingProfiles,
	bestProfile,
	registerEvents: registerProfileCheckEvents,
	checkProfiles,
	cancelMeasurement,
} = useProfileCheck({
	profiles,
	selectedProfile,
	isRunning,
	vpnBusy,
	vpnReconnecting,
	loadingProfiles,
	loadingConfigs,
	errorText,
	t,
})

const {
	open: connectionsOpen,
	loaded: connectionsLoaded,
	connections,
	error: connectionsError,
	openModal: openConnections,
	closeModal: closeConnections,
	closeConnection,
	closeAllConnections,
} = useConnections(isRunning)

const {
	update,
	updateBusy,
	showUpdateBanner,
	updatePercent,
	updateStatusText,
	applyUpdateState,
	loadUpdateState,
	checkUpdates,
	installUpdate,
	dismissUpdate,
} = useUpdater(resolvedLanguage, t)

const normalizedProxyPort = computed(() => normalizeProxyPort(appOptions.value.proxyPort))
const proxyAddress = computed(() => `127.0.0.1:${normalizedProxyPort.value}`)

const vpnActive = computed(() => isRunning.value || vpnReconnecting.value)
const effectiveVpnAction = computed<VpnAction | null>(
	() => vpnAction.value ?? (vpnStarting.value && !isRunning.value ? 'starting' : null),
)
const effectiveVpnBusy = computed(() => vpnBusy.value || vpnStarting.value)

const vpnButtonLabel = computed(() => {
	if (effectiveVpnAction.value) return t(VPN_ACTION_LABEL_KEYS[effectiveVpnAction.value])
	return vpnActive.value ? t('vpnStop') : t('vpnStart')
})

const pageTitle = computed(() => {
	if (activeTab.value === 'control') return t('dashboard')
	const section = SETTINGS_SECTIONS.find((s) => s.id === settingsSection.value)
	return section ? t(section.titleKey) : t('settings')
})

const configuredApps = computed(() =>
	appsModalTarget.value ? split.value[appsModalTarget.value] : [],
)

function openProfileSheet() {
	profileSheetOpen.value = true
}

function closeProfileSheet() {
	profileSheetOpen.value = false
}

function openSettingsTab() {
	activeTab.value = 'settings'
	openSettingsSection(null)
}

function openSettingsSection(id: SettingsSectionId | null) {
	settingsSection.value = id
	errorText.value = ''
	if (id === 'routing') {
		void loadChromiumBrowsers()
	}
	if (appRoot.value) appRoot.value.scrollTop = 0
}

function onGlobalKeydown(e: KeyboardEvent) {
	if (e.key !== 'Escape') return
	if (connectionsOpen.value) closeConnections()
	else if (appsModalOpen.value) closeAppsPicker()
	else if (profileSheetOpen.value) closeProfileSheet()
	else topbarRef.value?.closeMenu()
}

async function copyProxyAddress() {
	await copyTextToClipboard(proxyAddress.value)
	proxyCopied.value = true
	if (proxyCopyTimer !== null) clearTimeout(proxyCopyTimer)
	proxyCopyTimer = window.setTimeout(() => {
		proxyCopied.value = false
		proxyCopyTimer = null
	}, 1600)
}

function applyVpnStatus(status: VpnStatus) {
	const now = Date.now()
	const started = status.running ? status.connectedSinceMs ?? connectedSinceMs.value ?? now : null
	if (isRunning.value !== status.running || connectedSinceMs.value !== started) {
		resetDashboardTraffic()
	}
	isRunning.value = status.running
	connectedSinceMs.value = started
	vpnClock.value = now
	vpnReconnecting.value = status.reconnecting
	vpnStarting.value = Boolean(status.starting) && !status.running
	vpnMessage.value = status.reconnecting ? status.message || '' : ''
	if (status.profile) selectedProfile.value = status.profile
	if (!status.running && !status.reconnecting && status.message && !vpnBusy.value) {
		errorText.value = status.message
	}
	void loadProfileSocksPorts()
}

async function registerVpnEvents() {
	appUnlisteners.push(
		await listen<VpnStatus>('vpn-status', (event) => {
			if (event.payload) applyVpnStatus(event.payload)
		}),
	)
	appUnlisteners.push(
		await listen<string>('profile-selected', (event) => {
			if (event.payload) selectedProfile.value = event.payload
		}),
	)
	appUnlisteners.push(
		await listen<string[]>('profiles-updated', (event) => {
			void applyLoadedProfiles(event.payload)
		}),
	)
	appUnlisteners.push(
		await listen<UpdateState>('update-state', (event) => {
			if (event.payload) applyUpdateState(event.payload)
		}),
	)
	appUnlisteners.push(
		await listen<AppOptions>('app-options-changed', (event) => {
			if (event.payload) {
				appOptions.value = normalizeAppOptions(event.payload)
				saveLanguagePref(appOptions.value.language)
			}
		}),
	)
	appUnlisteners.push(
		await listen<SplitRoutingSettings>('split-routing-changed', (event) => {
			if (event.payload) {
				split.value = {
					...defaultSplit(),
					...event.payload,
					domainProfiles: event.payload.domainProfiles ?? {},
				}
				void loadSocks5Inbound()
				void loadProfileSocksPorts()
			}
		}),
	)
}

async function bootstrap() {
	try {
		errorText.value = ''
		loadingProfiles.value = true
		isRunning.value = await invoke<boolean>('get_state')
		accessKey.value = await invoke<string>('get_access_key')
		const list = await invoke<string[]>('get_profiles')
		profiles.value = Array.isArray(list) ? list : []
		const selected = await invoke<string | null>('get_selected_profile')
		if (selected) selectedProfile.value = selected
	} catch (e) {
		errorText.value = String(e)
	} finally {
		loadingProfiles.value = false
	}
}

async function loadAppOptions() {
	try {
		platform.value = await invoke<string>('get_platform').catch(() => '')
		const sysLang = await invoke<string>('get_system_language').catch(() => '')
		if (sysLang === 'ru' || sysLang === 'en') systemLanguage.value = sysLang
		const opts = await invoke<AppOptions>('get_app_options')
		appOptions.value = normalizeAppOptions(opts)
		saveLanguagePref(appOptions.value.language)
		const st = await invoke<VpnStatus>('get_vpn_status')
		if (st) applyVpnStatus(st)
	} catch (e) {
		console.warn('Настройки приложения недоступны:', e)
	}
}

async function saveAppOptions(applyVpn = false) {
	try {
		errorText.value = ''
		await invoke('set_app_options', { options: appOptions.value })
		if (applyVpn) await restartVpnToApply()
	} catch (e) {
		errorText.value = String(e)
	}
}

function onLanguageChange(value: LanguagePref) {
	appOptions.value.language = normalizeLanguagePref(value)
	saveLanguagePref(appOptions.value.language)
	void saveAppOptions()
}

function onUpdateAppOption(patch: Partial<AppOptions>, applyVpn: boolean) {
	appOptions.value = normalizeAppOptions({ ...appOptions.value, ...patch })
	void saveAppOptions(applyVpn)
}

async function restartVpnToApply() {
	if (!isRunning.value || vpnBusy.value) return
	vpnBusy.value = true
	try {
		vpnAction.value = 'restarting'
		await invoke('vpn_restart')
		isRunning.value = true
	} catch (e) {
		errorText.value = String(e)
		isRunning.value = await invoke<boolean>('get_state').catch(() => false)
	} finally {
		vpnAction.value = null
		vpnBusy.value = false
	}
}

async function toggleRun() {
	if (vpnBusy.value || checkingProfiles.value || selectingBestProfile.value) return
	vpnBusy.value = true
	try {
		errorText.value = ''
		if (vpnActive.value) {
			vpnAction.value = 'stopping'
			await invoke('vpn_disconnect')
			isRunning.value = false
			vpnReconnecting.value = false
			connectedSinceMs.value = null
			resetDashboardTraffic()
			return
		}
		if (!selectedProfile.value && !(appOptions.value.autoBestServer && profiles.value.length)) {
			errorText.value = t('selectProfile')
			return
		}
		vpnAction.value = 'starting'
		const profile = await invoke<string>('vpn_connect')
		if (profile) selectedProfile.value = profile
		isRunning.value = true
		void loadDashboardStats()
	} catch (e) {
		errorText.value = String(e)
		isRunning.value = await invoke<boolean>('get_state').catch(() => false)
	} finally {
		vpnAction.value = null
		vpnBusy.value = false
	}
}

// A virtual profile enables the existing setting; only real server names go to storage.
async function chooseBestProfile() {
	if (selectingBestProfile.value || checkingProfiles.value || vpnBusy.value || vpnReconnecting.value || !profiles.value.length) return
	selectingBestProfile.value = true
	vpnBusy.value = true
	autoBestAttemptKey = JSON.stringify(profiles.value)
	const wasRunning = isRunning.value
	try {
		errorText.value = ''
		const options = { ...appOptions.value, autoBestServer: true }
		await invoke('set_app_options', { options })
		appOptions.value = options
		closeProfileSheet()
		if (!bestProfile.value) {
			vpnBusy.value = false
			await checkProfiles(false)
		}
		if (!appOptions.value.autoBestServer) return
		const best = bestProfile.value
		if (!best) {
			errorText.value = t('bestProfileUnavailable')
			return
		}
		vpnBusy.value = true
		// Await ranking persistence before restarting: vpn_connect reads the saved order.
		await invoke('set_profile_ranking', { names: rankedWorkingProfiles.value })
		const changed = selectedProfile.value !== best
		await invoke('set_selected_profile', { profile: best })
		selectedProfile.value = best
		if (changed && wasRunning && isRunning.value) {
			vpnAction.value = 'restarting'
			await invoke('vpn_restart')
			isRunning.value = await invoke<boolean>('get_state')
		}
	} catch (error) {
		errorText.value = String(error)
		isRunning.value = await invoke<boolean>('get_state').catch(() => false)
	} finally {
		vpnAction.value = null
		vpnBusy.value = false
		selectingBestProfile.value = false
	}
}

// Cover enabling the same setting from Settings/tray and restoring it on app launch.
// One automatic attempt per profile list avoids retry loops when every server is offline.
watch(
	() => [appOptions.value.autoBestServer, JSON.stringify(profiles.value), loadingProfiles.value, loadingConfigs.value, vpnBusy.value, vpnReconnecting.value, checkingProfiles.value, selectingBestProfile.value],
	() => {
		if (!appOptions.value.autoBestServer) { autoBestAttemptKey = null; return }
		if (loadingProfiles.value || loadingConfigs.value || selectingBestProfile.value || checkingProfiles.value || vpnBusy.value || vpnReconnecting.value || bestProfile.value || !profiles.value.length) return
		const key = JSON.stringify(profiles.value)
		if (autoBestAttemptKey === key) return
		autoBestAttemptKey = key
		void chooseBestProfile()
	},
)

async function chooseProfile(name: string) {
	if (checkingProfiles.value || vpnBusy.value || selectingBestProfile.value) return
	vpnBusy.value = true
	errorText.value = ''
	if (isRunning.value) vpnAction.value = 'restarting'
	try {
		if (await invoke<boolean>('vpn_select_profile', { profile: name })) {
			selectedProfile.value = name
			appOptions.value.autoBestServer = false
			closeProfileSheet()
		}
	} catch (error) {
		errorText.value = String(error)
	} finally {
		vpnAction.value = null
		vpnBusy.value = false
	}
}

async function saveAccessKey() {
	try {
		errorText.value = ''
		const key = (accessKey.value || '').trim()
		accessKey.value = key
		await invoke('set_access_key', { key })
	} catch (e) {
		errorText.value = String(e)
	}
}

async function applyLoadedProfiles(list: string[]) {
	profiles.value = Array.isArray(list) ? list : []
	if (selectedProfile.value && !profiles.value.includes(selectedProfile.value)) {
		selectedProfile.value = ''
		await invoke('set_selected_profile', { profile: '' }).catch(() => {})
	}
}

async function autoRefreshConfigs() {
	if (!(accessKey.value || '').trim() || loadingConfigs.value) return
	loadingConfigs.value = true
	try {
		const list = await invoke<string[]>('load_configs')
		await applyLoadedProfiles(list)
	} catch (e) {
		console.warn('Автообновление конфигов не удалось:', e)
	} finally {
		loadingConfigs.value = false
	}
}

async function refreshConfigs() {
	try {
		errorText.value = ''
		loadingConfigs.value = true
		await saveAccessKey()
		const list = await invoke<string[]>('load_configs')
		await applyLoadedProfiles(list)
		activeTab.value = 'control'
	} catch (e) {
		errorText.value = String(e)
	} finally {
		loadingConfigs.value = false
	}
}

async function openLogs() {
	errorText.value = ''
	try {
		await invoke('open_logs')
	} catch (e) {
		errorText.value = String(e)
	}
}

async function loadChromiumBrowsers() {
	try {
		const list = await invoke<DetectedBrowser[]>('list_chromium_browsers')
		chromiumBrowsers.value = list
		if (!list.length) {
			selectedBrowserId.value = ''
		} else if (!list.some((b) => b.id === selectedBrowserId.value)) {
			selectedBrowserId.value = list[0].id
		}
	} catch {
		chromiumBrowsers.value = []
		selectedBrowserId.value = ''
	}
}

async function installChromeExtension(browserId: string) {
	extensionBusy.value = true
	extensionNote.value = ''
	extensionError.value = false
	try {
		const res = await invoke<InstallExtensionResult>('install_chrome_extension', {
			browserId: browserId || null,
		})
		if (res.method === 'external') {
			extensionNote.value = t('browserExtensionExternalDone', { browser: res.browserName })
			await loadChromiumBrowsers()
		} else {
			extensionNote.value = t('browserExtensionStoreOpened', { browser: res.browserName })
		}
	} catch (e) {
		extensionError.value = true
		extensionNote.value = String(e)
	} finally {
		extensionBusy.value = false
	}
}

async function openChromeExtensionStore(browserId: string) {
	extensionNote.value = ''
	extensionError.value = false
	try {
		await invoke('open_chrome_extension', {
			browserId: browserId || null,
		})
	} catch (e) {
		extensionError.value = true
		extensionNote.value = String(e)
	}
}

async function loadSplit() {
	try {
		const loaded = await invoke<SplitRoutingSettings>('get_split_routing')
		split.value = loaded
			? { ...defaultSplit(), ...loaded, domainProfiles: loaded.domainProfiles ?? {} }
			: defaultSplit()
	} catch (e) {
		console.warn('Не удалось загрузить настройки маршрутизации:', e)
	}
}

async function loadProfileSocksPorts() {
	try {
		const ports = await invoke<Record<string, number>>('get_profile_socks_ports')
		profileSocksPorts.value = ports && typeof ports === 'object' ? ports : {}
	} catch {
		profileSocksPorts.value = {}
	}
}

async function saveSplit() {
	try {
		errorText.value = ''
		await invoke('set_split_routing', { split: split.value })
		await restartVpnToApply()
		await loadProfileSocksPorts()
	} catch (e) {
		errorText.value = String(e)
	}
}

function onToggleSplit(enabled: boolean) {
	split.value.enabled = enabled
	void saveSplit()
}

function addSplitItem(list: SplitListKey, value: string) {
	const trimmed = value.trim()
	if (!trimmed || split.value[list].includes(trimmed)) return
	split.value[list].push(trimmed)
	void saveSplit()
}

function removeSplitItem(list: SplitListKey, item: string) {
	split.value[list] = split.value[list].filter((x) => x !== item)
	if (list === 'proxyDomains' && split.value.domainProfiles) {
		const next: Record<string, string> = {}
		const target = item.trim().replace(/^\.+|\.+$/g, '').toLowerCase().replace(/^www\./, '')
		for (const [k, v] of Object.entries(split.value.domainProfiles)) {
			const norm = k.trim().replace(/^\.+|\.+$/g, '').toLowerCase().replace(/^www\./, '')
			if (norm !== target) next[k] = v
		}
		split.value.domainProfiles = next
	}
	void saveSplit()
}

function setDomainProfile(domain: string, profile: string | null) {
	const norm = domain.trim().replace(/^\.+|\.+$/g, '').toLowerCase().replace(/^www\./, '')
	if (!norm) return
	const next: Record<string, string> = {}
	for (const [k, v] of Object.entries(split.value.domainProfiles ?? {})) {
		const kNorm = k.trim().replace(/^\.+|\.+$/g, '').toLowerCase().replace(/^www\./, '')
		if (kNorm !== norm) next[k] = v
	}
	if (profile && profile.trim()) {
		next[norm] = profile.trim()
	}
	split.value.domainProfiles = next
	void saveSplit()
}

async function loadSocks5Inbound() {
	try {
		socks5Inbound.value = await invoke<boolean>('get_socks5_inbound')
	} catch (e) {
		console.warn('Не удалось загрузить состояние SOCKS5 inbound:', e)
	}
}

async function saveSocks5Inbound(enabled: boolean) {
	const prev = socks5Inbound.value
	socks5Inbound.value = enabled
	try {
		errorText.value = ''
		await invoke('set_socks5_inbound', { enabled })
		await restartVpnToApply()
	} catch (e) {
		socks5Inbound.value = prev
		errorText.value = String(e)
	}
}

async function openAppsPicker(target: SplitListKey) {
	appsModalTarget.value = target
	appsModalOpen.value = true
	appsError.value = ''
	if (!runningApps.value.length) {
		await refreshRunningApps()
	}
}

async function refreshRunningApps() {
	appsError.value = ''
	try {
		appsLoading.value = true
		runningApps.value = await invoke<RunningApp[]>('list_running_apps')
	} catch (e) {
		appsError.value = String(e)
	} finally {
		appsLoading.value = false
	}
}

function closeAppsPicker() {
	appsModalOpen.value = false
	appsModalTarget.value = null
}

function addRunningAppValue(value: string) {
	if (!appsModalTarget.value) return
	addSplitItem(appsModalTarget.value, value)
}

async function loadDnsServers() {
	try {
		dnsServers.value = await invoke<string[]>('get_dns_servers')
	} catch (e) {
		dnsError.value = String(e)
	}
}

async function saveDnsServers(next: string[]): Promise<boolean> {
	dnsError.value = ''
	try {
		await invoke('set_dns_servers', { servers: next })
	} catch (e) {
		dnsError.value = String(e)
		return false
	}
	dnsServers.value = next
	await restartVpnToApply()
	return true
}

async function addDnsServer(server: string): Promise<boolean> {
	return saveDnsServers([...dnsServers.value, server])
}

async function removeDnsServer(item: string) {
	await saveDnsServers(dnsServers.value.filter((x) => x !== item))
}

async function loadAutostart() {
	autostartNote.value = ''
	autostartLoading.value = true
	try {
		const st = await invoke<{ desired: boolean; enabled: boolean }>('get_autostart_status')
		const desired = !!st?.desired
		const enabled = !!st?.enabled
		autostartEnabled.value = enabled
		autostartOsEnabled.value = enabled
		if (enabled !== desired) {
			autostartNote.value = desired ? t('autostartMismatchOn') : t('autostartMismatchOff')
		} else {
			autostartNote.value = enabled ? t('autostartSystemOn') : t('autostartSystemOff')
		}
	} catch (e) {
		autostartNote.value = String(e)
	} finally {
		autostartLoading.value = false
	}
}

async function saveAutostart(enabled: boolean) {
	autostartEnabled.value = enabled
	autostartNote.value = ''
	autostartLoading.value = true
	try {
		await invoke<void>('set_autostart_enabled', { enabled })
		await loadAutostart()
	} catch (e) {
		autostartEnabled.value = autostartOsEnabled.value
		autostartNote.value = String(e)
	} finally {
		autostartLoading.value = false
	}
}

async function exportRouting() {
	routingIoBusy.value = true
	routingIoNote.value = ''
	routingIoError.value = false
	try {
		if (await invoke<boolean>('export_routing_settings')) {
			routingIoNote.value = t('routingExported')
		}
	} catch (e) {
		routingIoNote.value = String(e)
		routingIoError.value = true
	} finally {
		routingIoBusy.value = false
	}
}

async function importRouting() {
	routingIoBusy.value = true
	routingIoNote.value = ''
	routingIoError.value = false
	try {
		if (!(await invoke<boolean>('import_routing_settings'))) return
		await loadSplit()
		await loadSocks5Inbound()
		await loadDnsServers()
		await loadAppOptions()
		routingIoNote.value = t('routingImported')
		await restartVpnToApply()
		await loadProfileSocksPorts()
	} catch (e) {
		routingIoNote.value = String(e)
		routingIoError.value = true
	} finally {
		routingIoBusy.value = false
	}
}

async function initApp() {
	await registerProfileCheckEvents()
	await registerVpnEvents()
	await bootstrap()
	await loadAppOptions()
	await loadUpdateState()
	void autoRefreshConfigs()
	await loadSplit()
	await loadSocks5Inbound()
	await loadProfileSocksPorts()
	await loadDnsServers()
	await loadAutostart()
	startStatsPolling()
}

onMounted(() => {
	window.addEventListener('keydown', onGlobalKeydown)
	void initApp()
})

onBeforeUnmount(() => {
	window.removeEventListener('keydown', onGlobalKeydown)
	if (proxyCopyTimer !== null) {
		clearTimeout(proxyCopyTimer)
		proxyCopyTimer = null
	}
	appUnlisteners.forEach((unlisten) => unlisten())
	appUnlisteners = []
})
</script>

<style scoped>
.app {
	flex: 1;
	min-height: 0;
	overflow-y: auto;
	background: var(--bg);
	color: var(--text);
}
</style>
