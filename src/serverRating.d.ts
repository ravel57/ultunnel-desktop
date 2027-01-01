import type { ProfileCheckResult } from './types'

export function serverScore(result?: ProfileCheckResult | null): number | null
export function rankProfiles(names: string[], results: ProfileCheckResult[]): string[]
export function loadMeasurements(): ProfileCheckResult[]
export function mergeMeasurement(
	result: ProfileCheckResult,
	previous: ProfileCheckResult | undefined,
	preserveSpeed: boolean,
): ProfileCheckResult

export function bestProfile(names: string[], results: ProfileCheckResult[]): string | null
