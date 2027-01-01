import { computed, onBeforeUnmount, ref, watch, type Ref } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import {
	bestProfile as findBestProfile,
	loadMeasurements,
	mergeMeasurement as mergeStoredMeasurement,
	rankProfiles,
	serverScore,
} from '../serverRating.js'
import type {
	ProfileCheckProgressEvent,
	ProfileCheckResult,
	ProfileCheckStatus,
	ProfileItemView,
	SelectedProfileDetails,
	TranslateFn,
} from '../types'
import { countryFlag, formatMbps } from '../utils/format'
import { persistMeasurements } from '../utils/storage'

export function useProfileCheck(params: {
	profiles: Ref<string[]>
	selectedProfile: Ref<string>
	isRunning: Ref<boolean>
	vpnBusy: Ref<boolean>
	vpnReconnecting: Ref<boolean>
	loadingProfiles: Ref<boolean>
	loadingConfigs: Ref<boolean>
	errorText: Ref<string>
	t: TranslateFn
}) {
	const {
		profiles,
		selectedProfile,
		isRunning,
		vpnBusy,
		vpnReconnecting,
		loadingProfiles,
		loadingConfigs,
		errorText,
		t,
	} = params

	const checkingProfiles = ref(false)
	const measuringFull = ref(false)
	const measurementCancelling = ref(false)
	const measurementsBeforeRun = ref<ProfileCheckResult[]>([])
	const profileCheckProgress = ref(0)
	const profileCheckTotal = ref(0)
	const profileCheckResults = ref<ProfileCheckResult[]>(loadMeasurements())
	const speedProgress = ref<Record<string, string>>({})

	let lastRankingKey: string | null = null
	let unlisteners: UnlistenFn[] = []

	function getResult(name: string): ProfileCheckResult {
		return (
			profileCheckResults.value.find((x) => x.name === name) || {
				name,
				ok: false,
				ip: null,
				error: null,
				status: 'pending',
			}
		)
	}

	function upsertResult(result: ProfileCheckResult) {
		const idx = profileCheckResults.value.findIndex((x) => x.name === result.name)
		if (idx >= 0) {
			profileCheckResults.value.splice(idx, 1, {
				...profileCheckResults.value[idx],
				...result,
			})
		} else {
			profileCheckResults.value.push(result)
		}
	}

	function mergeResult(result: ProfileCheckResult, preserveSpeed: boolean): ProfileCheckResult {
		const lowerErr = result.error?.toLowerCase() ?? ''
		if (
			measurementCancelling.value &&
			(result.error?.includes('прерван') || lowerErr.includes('cancel') || lowerErr.includes('abort'))
		) {
			return (
				measurementsBeforeRun.value.find((r) => r.name === result.name) || {
					name: result.name,
					ok: false,
					status: 'pending',
				}
			)
		}
		return mergeStoredMeasurement(result, getResult(result.name), preserveSpeed)
	}

	function shouldShowState(name: string): boolean {
		return (
			checkingProfiles.value ||
			profileCheckResults.value.some((x) => x.name === name && x.status !== 'pending')
		)
	}

	const rankedProfiles = computed(() =>
		rankProfiles(profiles.value, profileCheckResults.value),
	)

	const rankedWorkingProfiles = computed(() =>
		rankedProfiles.value.filter((name) => serverScore(getResult(name)) !== null),
	)
	const bestProfile = computed(() => findBestProfile(profiles.value, profileCheckResults.value))

	const checkDisabled = computed(
		() =>
			checkingProfiles.value ||
			vpnBusy.value ||
			vpnReconnecting.value ||
			loadingProfiles.value ||
			loadingConfigs.value ||
			!profiles.value.length,
	)

	const profileItems = computed<ProfileItemView[]>(() =>
		rankedProfiles.value.map((name) => {
			const r = getResult(name)
			const shown = shouldShowState(name)
			const ok = r.status === 'success' || (!r.status && r.ok)
			const state: ProfileItemView['state'] = !shown
				? 'none'
				: r.status === 'pending'
					? 'pending'
					: r.status === 'checking'
						? 'checking'
						: ok
							? 'ok'
							: 'fail'
			const live = speedProgress.value[name] || ''
			const note =
				state === 'ok'
					? live || r.speedError || ''
					: state === 'checking'
						? live || t('checking')
						: state === 'fail'
							? r.error || t('checkError')
							: ''
			return {
				name,
				state,
				flag: countryFlag(r.country),
				pingMs: r.pingMs ?? null,
				down: formatMbps(r.downloadMbps),
				up: formatMbps(r.uploadMbps),
				note,
			}
		}),
	)

	const selectedProfileDetails = computed<SelectedProfileDetails | null>(() => {
		const result = getResult(selectedProfile.value)
		if (!result.ok) return null
		const flag = countryFlag(result.country)
		if (!flag && result.pingMs == null && !result.ip) return null
		return { flag, pingMs: result.pingMs, ip: result.ip }
	})

	function pushProfileRanking() {
		if (checkingProfiles.value) return
		const scored = rankedProfiles.value.filter(
			(name) => serverScore(getResult(name)) !== null,
		)
		const key = scored.join('\n')
		if (key === lastRankingKey) return
		lastRankingKey = key
		invoke('set_profile_ranking', { names: scored }).catch((e) =>
			console.warn('Рейтинг серверов не сохранён:', e),
		)
	}

	watch(rankedProfiles, () => {
		pushProfileRanking()
	})

	async function registerEvents() {
		if (unlisteners.length) return

		unlisteners.push(
			await listen<ProfileCheckResult>('server-measurement', (event) => {
				upsertResult(
					mergeResult(
						event.payload,
						!measuringFull.value || !event.payload.speedMeasuredAt,
					),
				)
				if (measuringFull.value && event.payload.ok && !event.payload.speedMeasuredAt) {
					speedProgress.value[event.payload.name] = t('waitingSpeedTest')
				} else {
					delete speedProgress.value[event.payload.name]
				}
				persistMeasurements(profileCheckResults.value)
			}),
		)

		unlisteners.push(
			await listen<{ name: string; phase: string; liveMbps: number }>(
				'server-speed-progress',
				(event) => {
					const p = event.payload
					speedProgress.value[p.name] = t('mbpsLive', {
						arrow: p.phase === 'download' ? '↓' : '↑',
						mbps: p.liveMbps.toFixed(1),
					})
				},
			),
		)

		unlisteners.push(
			await listen<ProfileCheckProgressEvent>('profile-check-progress', (event) => {
				const payload = event.payload
				if (!payload) return

				profileCheckTotal.value = Number(
					payload.total || profileCheckTotal.value || profiles.value.length || 0,
				)
				profileCheckProgress.value = Number(payload.index || profileCheckProgress.value || 0)

				if (payload.status === 'finished') {
					if (!measurementCancelling.value) profileCheckProgress.value = profileCheckTotal.value
					return
				}

				if (payload.status !== 'checking' && getResult(payload.name).measuredAt) return
				upsertResult({
					name: payload.name,
					ok: payload.status === 'success',
					ip: payload.ip ?? null,
					error: payload.error ?? null,
					status:
						payload.status === 'checking'
							? 'checking'
							: payload.status === 'success'
								? 'success'
								: 'fail',
				})
			}),
		)
	}

	async function cancelMeasurement() {
		if (!checkingProfiles.value || measurementCancelling.value) return
		measurementCancelling.value = true
		try {
			await invoke('cancel_profile_measurement')
		} catch (e) {
			measurementCancelling.value = false
			errorText.value = String(e)
		}
	}

	async function checkProfiles(full = false, selectedProfiles?: string[]) {
		if (checkingProfiles.value || vpnBusy.value || vpnReconnecting.value) return
		const targetList =
			selectedProfiles && selectedProfiles.length > 0 ? selectedProfiles : profiles.value
		const targetSet = new Set(targetList)
		try {
			errorText.value = ''
			checkingProfiles.value = true
			measuringFull.value = full
			measurementCancelling.value = false
			measurementsBeforeRun.value = [...profileCheckResults.value]
			profileCheckProgress.value = 0
			profileCheckTotal.value = targetList.length
			speedProgress.value = {}
			profileCheckResults.value = profiles.value
				.map((name) => {
					const existing = getResult(name)
					if (!targetSet.has(name)) {
						return existing
					}
					return {
						...existing,
						name,
						ok: false,
						ip: null,
						error: null,
						status: 'pending' as ProfileCheckStatus,
					}
				})
				.filter((r) => targetSet.has(r.name) || r.status !== 'pending')

			const wasRunning = isRunning.value

			const payload: { full: boolean; profiles?: string[] } = { full }
			if (selectedProfiles && selectedProfiles.length > 0) {
				payload.profiles = selectedProfiles
			}
			const results = await invoke<ProfileCheckResult[]>('check_profiles', payload)
			if (Array.isArray(results)) {
				const byName = new Map<string, ProfileCheckResult>()
				for (const prev of profileCheckResults.value) {
					if (!targetSet.has(prev.name) && prev.status !== 'pending') {
						byName.set(prev.name, prev)
					}
				}
				if (measurementCancelling.value) {
					for (const previous of measurementsBeforeRun.value) {
						if (targetSet.has(previous.name) && previous.status !== 'pending') byName.set(previous.name, previous)
					}
					for (const current of profileCheckResults.value) {
						if (targetSet.has(current.name) && current.status === 'success') byName.set(current.name, current)
					}
				}
				for (const r of results) {
					const merged = mergeResult(r, !full || !r.speedMeasuredAt)
					if (merged.status !== 'pending') {
						byName.set(merged.name, merged)
					}
				}
				profileCheckResults.value = Array.from(byName.values())
			}
			persistMeasurements(profileCheckResults.value)
			if (!measurementCancelling.value) {
				profileCheckProgress.value = profileCheckTotal.value || profileCheckResults.value.length
			}
			isRunning.value = await invoke<boolean>('get_state').catch(() => wasRunning)
		} catch (e) {
			errorText.value = String(e)
			isRunning.value = await invoke<boolean>('get_state').catch(() => false)
		} finally {
			checkingProfiles.value = false
			measurementCancelling.value = false
			speedProgress.value = {}
			pushProfileRanking()
		}
	}

	onBeforeUnmount(() => {
		unlisteners.forEach((unlisten) => unlisten())
		unlisteners = []
	})

	return {
		checkingProfiles,
		measurementCancelling,
		profileCheckProgress,
		profileCheckTotal,
		profileCheckResults,
		checkDisabled,
		rankedProfiles,
		rankedWorkingProfiles,
		bestProfile,
		profileItems,
		selectedProfileDetails,
		registerEvents,
		checkProfiles,
		cancelMeasurement,
	}
}
