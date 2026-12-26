import type { Appearance, ProfileCheckResult } from '../types'

const APPEARANCE_KEY = 'appearance'
const DISMISSED_UPDATE_KEY = 'updateDismissedVersion'
const MEASUREMENTS_KEY = 'serverMeasurements'

export function readAppearance(): Appearance {
	try {
		const saved = localStorage.getItem(APPEARANCE_KEY)
		if (saved === 'light' || saved === 'dark' || saved === 'system') return saved
	} catch {
		/* Storage may be unavailable. */
	}
	return 'dark'
}

export function saveAppearance(value: Appearance): void {
	try {
		localStorage.setItem(APPEARANCE_KEY, value)
	} catch {
		/* Storage may be unavailable. */
	}
}

export function readDismissedUpdate(): string {
	try {
		return localStorage.getItem(DISMISSED_UPDATE_KEY) || ''
	} catch {
		return ''
	}
}

export function saveDismissedUpdate(version: string): void {
	try {
		localStorage.setItem(DISMISSED_UPDATE_KEY, version)
	} catch {
		/* Storage may be unavailable. */
	}
}

export function persistMeasurements(results: ProfileCheckResult[]): void {
	try {
		const completed = results.filter((r) => r.status === 'success' || r.status === 'fail')
		localStorage.setItem(MEASUREMENTS_KEY, JSON.stringify(completed))
	} catch {
		/* Storage may be unavailable. */
	}
}
