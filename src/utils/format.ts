import type { SpeedServerGroup } from '../types'

export function countryFlag(code?: string | null): string {
	if (!code || !/^[A-Za-z]{2}$/.test(code)) return ''
	return String.fromCodePoint(
		...code
			.toUpperCase()
			.split('')
			.map((c) => 0x1f1e6 + c.charCodeAt(0) - 65),
	)
}

export function formatMbps(v?: number | null): number | null {
	if (v == null || !Number.isFinite(v)) return null
	return v >= 10 ? Math.round(v) : Math.round(v * 10) / 10
}

export function formatBytes(bytes: number): string {
	if (bytes >= 1024 * 1024 * 1024) return (bytes / 1024 / 1024 / 1024).toFixed(2) + ' GB'
	if (bytes >= 1024 * 1024) return (bytes / 1024 / 1024).toFixed(1) + ' MB'
	if (bytes >= 1024) return (bytes / 1024).toFixed(1) + ' KB'
	return bytes + ' B'
}

export function formatSpeed(bytes: number): string {
	if (bytes >= 1024 * 1024) return (bytes / 1024 / 1024).toFixed(2) + ' MB/s'
	if (bytes >= 1024) return (bytes / 1024).toFixed(1) + ' KB/s'
	return bytes === 0 ? '0 KB/s' : bytes + ' B/s'
}

export function formatDuration(elapsedSeconds: number): string {
	const hours = Math.floor(elapsedSeconds / 3600)
	const minutes = Math.floor(elapsedSeconds / 60) % 60
	const seconds = String(elapsedSeconds % 60).padStart(2, '0')
	return hours
		? `${hours}:${String(minutes).padStart(2, '0')}:${seconds}`
		: `${minutes}:${seconds}`
}

export function pingClass(ms: number): 'good' | 'mid' | 'bad' {
	if (ms < 120) return 'good'
	if (ms < 300) return 'mid'
	return 'bad'
}

export function isIpAddress(host: string): boolean {
	return /^\d{1,3}(\.\d{1,3}){3}$/.test(host) || host.includes(':')
}

export function normalizeProxyPort(port: unknown): number {
	const raw = Math.trunc(Number(port))
	return Number.isFinite(raw) && raw >= 1024 && raw <= 65535 ? raw : 10808
}

export function trafficPath(values: number[], limit = 30): string {
	const width = 300
	const baseline = 44
	if (!values.length) return `M0 ${baseline}H${width}`

	const scale = Math.max(1, ...values)
	const step = width / (limit - 1)
	const offset = limit - values.length
	const points = values
		.map((value, index) => {
			const x = step * (offset + index)
			const y = baseline - (40 * value) / scale
			return `${x.toFixed(2)} ${y.toFixed(2)}`
		})
		.join('L')
	return offset ? `M0 ${baseline}H${(step * offset).toFixed(2)}L${points}` : `M${points}`
}

export function groupProfilesByServer(profiles: string[]): SpeedServerGroup[] {
	const groups = new Map<string, string[]>()
	for (const profileName of profiles) {
		const idx = profileName.lastIndexOf('-')
		const server = idx > 0 ? profileName.slice(0, idx) : profileName
		const list = groups.get(server)
		if (list) {
			list.push(profileName)
		} else {
			groups.set(server, [profileName])
		}
	}
	return Array.from(groups.entries()).map(([name, groupedProfiles]) => ({
		name,
		profiles: groupedProfiles,
	}))
}

export async function copyTextToClipboard(text: string): Promise<void> {
	try {
		await navigator.clipboard.writeText(text)
	} catch {
		const ta = document.createElement('textarea')
		ta.value = text
		ta.style.position = 'fixed'
		ta.style.opacity = '0'
		document.body.appendChild(ta)
		ta.select()
		document.execCommand('copy')
		document.body.removeChild(ta)
	}
}
