import { type LanguagePref, type TranslationKey, normalizeLanguagePref, readLanguagePref } from './i18n'
import { normalizeProxyPort } from './utils/format'

export type Appearance = 'system' | 'light' | 'dark'
export type ActiveTab = 'control' | 'settings'
export type ConnectionMode = 'tun' | 'proxy'
export type VpnAction = 'starting' | 'stopping' | 'restarting'
export type SplitListKey = 'bypassApps' | 'proxyApps' | 'bypassDomains' | 'proxyDomains'
export type AppMatchMode = 'path' | 'name'
export type SettingsSectionId = 'app' | 'routing' | 'dns' | 'logs' | 'license'
export type ProfileCheckStatus = 'pending' | 'checking' | 'success' | 'fail'

export const TRAFFIC_HISTORY_LIMIT = 30
export const SUBSCRIPTION_INTERVALS = [1, 3, 6, 12, 24] as const

export const VPN_ACTION_LABEL_KEYS: Record<VpnAction, TranslationKey> = {
	starting: 'vpnStarting',
	stopping: 'vpnStopping',
	restarting: 'vpnRestarting',
}

export const SETTINGS_SECTIONS: ReadonlyArray<{
	id: SettingsSectionId
	titleKey: TranslationKey
	icon: string
}> = [
	{ id: 'license', titleKey: 'sectionLicense', icon: '⚿' },
	{ id: 'app', titleKey: 'sectionApp', icon: '⚙' },
	{ id: 'routing', titleKey: 'sectionRouting', icon: '⇄' },
	{ id: 'dns', titleKey: 'sectionDns', icon: '◎' },
	{ id: 'logs', titleKey: 'sectionLogs', icon: '☰' },
]

export type TrafficPoint = {
	up: number
	down: number
}

export type DashboardStats = {
	upBps: number
	downBps: number
	uploadTotal: number
	downloadTotal: number
	activeConnections: number
	coreVersion: string
}

export type RawDashboardStats = {
	upBps?: number
	downBps?: number
	uploadTotal?: number
	downloadTotal?: number
	activeConnections?: number
	coreVersion?: string | null
}

export type AppOptions = {
	autoReconnect: boolean
	autoBestServer: boolean
	connectOnLaunch: boolean
	notificationsEnabled: boolean
	subscriptionAutoUpdate: boolean
	subscriptionUpdateHours: number
	bypassLan: boolean
	autoUpdate: boolean
	language: LanguagePref
	connectionMode: ConnectionMode
	proxyPort: number
	systemProxy: boolean
}

export type VpnStatus = {
	running: boolean
	connectedSinceMs?: number | null
	reconnecting: boolean
	starting?: boolean
	profile?: string | null
	message?: string | null
}

export type ConnectionView = {
	id: string
	host: string
	port: string
	destinationIp: string
	network: string
	process: string
	outbound: string
	rule: string
	upload: number
	download: number
	start: string
	closedAt?: number
	recentTraffic?: number
}

export type ConnectionsSnapshot = {
	uploadTotal: number
	downloadTotal: number
	connections: ConnectionView[]
}

export type ReleaseInfo = {
	version: string
	fileName?: string | null
	sizeBytes?: number | null
	sha256?: string | null
	releaseNotes?: string | null
	mandatory: boolean
	publishedAt?: string | null
}

export type UpdateState = {
	currentVersion: string
	supported: boolean
	checking: boolean
	lastCheckedAt?: number | null
	available?: ReleaseInfo | null
	downloading: boolean
	downloadedBytes: number
	totalBytes?: number | null
	ready: boolean
	installing: boolean
	error?: string | null
}

export type SplitRoutingSettings = {
	enabled: boolean
	bypassApps: string[]
	proxyApps: string[]
	bypassDomains: string[]
	proxyDomains: string[]
	domainProfiles?: Record<string, string>
	proxyOutbound: string
	directOutbound: string
}

export type RunningApp = {
	pid: number
	name: string
	path?: string | null
	title?: string | null
	processCount?: number | null
	isAppBundle?: boolean | null
}

export type DetectedBrowser = {
	id: string
	name: string
	supportsDirectInstall: boolean
	alreadyRegistered: boolean
}

export type InstallExtensionResult = {
	method: 'external' | 'store_opened' | string
	browserName: string
}

export type ProfileCheckResult = {
	name: string
	ok: boolean
	ip?: string | null
	error?: string | null
	pingMs?: number | null
	jitterMs?: number | null
	connectMs?: number | null
	downloadMbps?: number | null
	uploadMbps?: number | null
	speedError?: string | null
	speedMeasuredAt?: number | null
	measuredAt?: number | null
	country?: string | null
	city?: string | null
	status?: ProfileCheckStatus
}

export type ProfileItemView = {
	name: string
	state: 'none' | 'pending' | 'checking' | 'ok' | 'fail'
	flag: string
	pingMs: number | null
	down: number | null
	up: number | null
	note: string
}

export type SelectedProfileDetails = {
	flag: string
	pingMs?: number | null
	ip?: string | null
}

export type ProfileCheckProgressEvent = {
	name: string
	index: number
	total: number
	status: 'checking' | 'success' | 'fail' | 'finished'
	ip?: string | null
	error?: string | null
}

export type SpeedServerGroup = {
	name: string
	profiles: string[]
}

export type TranslateFn = (
	key: TranslationKey,
	params?: Record<string, string | number>,
) => string

export function defaultDashboardStats(): DashboardStats {
	return {
		upBps: 0,
		downBps: 0,
		uploadTotal: 0,
		downloadTotal: 0,
		activeConnections: 0,
		coreVersion: '—',
	}
}

export function defaultUpdateState(): UpdateState {
	return {
		currentVersion: '',
		supported: false,
		checking: false,
		lastCheckedAt: null,
		available: null,
		downloading: false,
		downloadedBytes: 0,
		totalBytes: null,
		ready: false,
		installing: false,
		error: null,
	}
}

export function defaultAppOptions(): AppOptions {
	return {
		autoReconnect: true,
		autoBestServer: false,
		connectOnLaunch: false,
		notificationsEnabled: true,
		subscriptionAutoUpdate: true,
		subscriptionUpdateHours: 6,
		bypassLan: true,
		autoUpdate: true,
		language: readLanguagePref(),
		connectionMode: 'tun',
		proxyPort: 10808,
		systemProxy: false,
	}
}

export function normalizeAppOptions(raw?: Partial<AppOptions> | null): AppOptions {
	const merged = { ...defaultAppOptions(), ...(raw ?? {}) }
	merged.language = normalizeLanguagePref(merged.language)
	merged.connectionMode = merged.connectionMode === 'proxy' ? 'proxy' : 'tun'
	merged.proxyPort = normalizeProxyPort(merged.proxyPort)
	return merged
}

export function defaultSplit(): SplitRoutingSettings {
	return {
		enabled: false,
		bypassApps: [],
		proxyApps: [],
		bypassDomains: [],
		proxyDomains: [],
		domainProfiles: {},
		proxyOutbound: 'proxy',
		directOutbound: 'direct',
	}
}
