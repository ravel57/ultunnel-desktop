import { computed, ref, type Ref } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import type { ResolvedLang } from '../i18n'
import { defaultUpdateState, type TranslateFn, type UpdateState } from '../types'
import { readDismissedUpdate, saveDismissedUpdate } from '../utils/storage'

export function useUpdater(resolvedLanguage: Ref<ResolvedLang>, t: TranslateFn) {
	const update = ref<UpdateState>(defaultUpdateState())
	const updateBusy = ref(false)
	const dismissedVersion = ref(readDismissedUpdate())

	const showUpdateBanner = computed(() => {
		const a = update.value.available
		if (!a) return false
		return (
			a.mandatory ||
			update.value.downloading ||
			update.value.installing ||
			a.version !== dismissedVersion.value
		)
	})

	const updatePercent = computed(() => {
		const total = update.value.totalBytes || 0
		if (!total) return 0
		return Math.min(100, Math.round((update.value.downloadedBytes / total) * 100))
	})

	const updateStatusText = computed(() => {
		const u = update.value
		if (u.checking) return t('updateChecking')
		if (u.installing) return t('updateInstallingShort')
		if (u.downloading) return t('updateDownloadingPercent', { percent: updatePercent.value })
		if (u.available) {
			return u.ready
				? t('updateReadyToInstall', { version: u.available.version })
				: t('updateAvailable', { version: u.available.version })
		}
		if (u.lastCheckedAt) {
			const locale = resolvedLanguage.value === 'ru' ? 'ru-RU' : 'en-US'
			return t('updateUpToDate', {
				time: new Date(u.lastCheckedAt * 1000).toLocaleString(locale),
			})
		}
		return t('updateAutoCheckNote')
	})

	function applyUpdateState(payload: UpdateState) {
		update.value = { ...defaultUpdateState(), ...payload }
	}

	async function loadUpdateState() {
		try {
			const state = await invoke<UpdateState>('get_update_state')
			applyUpdateState(state)
		} catch (e) {
			console.warn('Состояние обновлений недоступно:', e)
		}
	}

	async function checkUpdates() {
		try {
			const state = await invoke<UpdateState>('check_for_updates')
			applyUpdateState(state)
		} catch (e) {
			console.warn('Проверка обновлений не удалась:', e)
		}
	}

	async function installUpdate() {
		if (updateBusy.value) return
		updateBusy.value = true
		try {
			await invoke('install_update')
		} catch (e) {
			update.value.error = String(e)
		} finally {
			updateBusy.value = false
		}
	}

	function dismissUpdate() {
		const version = update.value.available?.version || ''
		dismissedVersion.value = version
		saveDismissedUpdate(version)
	}

	return {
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
	}
}
