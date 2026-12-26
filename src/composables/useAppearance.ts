import { onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { isTauri } from '@tauri-apps/api/core'
import { getCurrentWindow } from '@tauri-apps/api/window'
import type { Appearance } from '../types'
import { readAppearance, saveAppearance } from '../utils/storage'

const systemAppearance = window.matchMedia('(prefers-color-scheme: dark)')

export function useAppearance() {
	const appearance = ref<Appearance>(readAppearance())

	function applyAppearance() {
		document.documentElement.dataset.appearance =
			appearance.value === 'system'
				? systemAppearance.matches
					? 'dark'
					: 'light'
				: appearance.value
	}

	watch(
		appearance,
		(value) => {
			applyAppearance()
			if (isTauri()) {
				void getCurrentWindow()
					.setTheme(value === 'system' ? null : value)
					.catch((error) => {
						console.warn('Не удалось применить тему окна:', error)
					})
			}
			saveAppearance(value)
		},
		{ immediate: true },
	)

	onMounted(() => {
		systemAppearance.addEventListener('change', applyAppearance)
	})

	onBeforeUnmount(() => {
		systemAppearance.removeEventListener('change', applyAppearance)
	})

	return {
		appearance,
		applyAppearance,
	}
}
