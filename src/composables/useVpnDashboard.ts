import { computed, onBeforeUnmount, ref, type Ref } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import {
	TRAFFIC_HISTORY_LIMIT,
	defaultDashboardStats,
	type DashboardStats,
	type RawDashboardStats,
	type TrafficPoint,
	type TranslateFn,
} from '../types'
import { formatDuration } from '../utils/format'

export function useVpnDashboard(isRunning: Ref<boolean>, t: TranslateFn) {
	const dashboard = ref<DashboardStats>(defaultDashboardStats())
	const trafficHistory = ref<TrafficPoint[]>([])
	const statsLoading = ref(false)
	const statsError = ref('')
	const connectedSinceMs = ref<number | null>(null)
	const vpnClock = ref(Date.now())

	let statsTimer: number | null = null

	const elapsedSeconds = computed(() =>
		connectedSinceMs.value == null
			? 0
			: Math.max(0, Math.floor((vpnClock.value - connectedSinceMs.value) / 1000)),
	)

	const connectionDuration = computed(() => formatDuration(elapsedSeconds.value))

	function resetDashboardTraffic() {
		trafficHistory.value = []
		dashboard.value.upBps = 0
		dashboard.value.downBps = 0
		dashboard.value.uploadTotal = 0
		dashboard.value.downloadTotal = 0
		dashboard.value.activeConnections = 0
		statsError.value = ''
	}

	async function loadDashboardStats() {
		if (!isRunning.value || statsLoading.value) return
		const history = trafficHistory.value
		statsLoading.value = true
		try {
			const stats = await invoke<RawDashboardStats>('get_dashboard_stats')
			if (!isRunning.value || history !== trafficHistory.value) return

			dashboard.value.upBps = Math.max(0, Number(stats?.upBps) || 0)
			dashboard.value.downBps = Math.max(0, Number(stats?.downBps) || 0)
			dashboard.value.uploadTotal = Number(stats?.uploadTotal) || 0
			dashboard.value.downloadTotal = Number(stats?.downloadTotal) || 0
			dashboard.value.activeConnections = Number(stats?.activeConnections) || 0
			dashboard.value.coreVersion = stats?.coreVersion || '—'
			statsError.value = ''

			history.push({ up: dashboard.value.upBps, down: dashboard.value.downBps })
			if (history.length > TRAFFIC_HISTORY_LIMIT) history.shift()
		} catch (error) {
			if (isRunning.value && history === trafficHistory.value) {
				dashboard.value.upBps = 0
				dashboard.value.downBps = 0
				statsError.value = t('statsUnavailable', { error: String(error) })
			}
		} finally {
			statsLoading.value = false
		}
	}

	function stopStatsPolling() {
		if (statsTimer !== null) {
			clearInterval(statsTimer)
			statsTimer = null
		}
	}

	function startStatsPolling() {
		stopStatsPolling()
		void loadDashboardStats()
		statsTimer = window.setInterval(() => {
			if (isRunning.value) {
				vpnClock.value = Date.now()
				void loadDashboardStats()
			}
		}, 1000)
	}

	onBeforeUnmount(() => {
		stopStatsPolling()
	})

	return {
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
		stopStatsPolling,
	}
}
