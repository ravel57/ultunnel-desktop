import { onBeforeUnmount, ref, type Ref } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import type { ConnectionsSnapshot, ConnectionView } from '../types'

export function useConnections(isRunning: Ref<boolean>) {
	const open = ref(false)
	const loaded = ref(false)
	const loading = ref(false)
	const connections = ref<ConnectionView[]>([])
	const error = ref('')

	const closedLifetime = 60_000
	let timer: number | null = null
	let lastSampleAt = 0

	function updateConnections(active: ConnectionView[], now = Date.now()) {
		const previous = new Map(connections.value.map((row) => [row.id, row]))
		const elapsed = Math.max(1, now - lastSampleAt)
		const rows = active.map((row) => {
			const prior = previous.get(row.id)
			previous.delete(row.id)
			const delta = prior && !prior.closedAt
				? Math.max(0, row.upload + row.download - prior.upload - prior.download)
				: 0
			return { ...row, recentTraffic: delta * 1000 / elapsed }
		})
		for (const row of previous.values()) {
			const closedAt = row.closedAt ?? now
			if (now - closedAt < closedLifetime) rows.push({ ...row, closedAt, recentTraffic: 0 })
		}
		lastSampleAt = now
		connections.value = rows
	}

	function stopPolling() {
		if (timer !== null) {
			clearInterval(timer)
			timer = null
		}
	}

	async function loadConnections() {
		if (!isRunning.value) {
			updateConnections([])
			loaded.value = true
			return
		}
		if (loading.value) return
		loading.value = true
		try {
			const snap = await invoke<ConnectionsSnapshot>('get_connections')
			updateConnections(isRunning.value && Array.isArray(snap?.connections) ? snap.connections : [])
			error.value = ''
		} catch (e) {
			connections.value = connections.value.filter((row) =>
				!row.closedAt || Date.now() - row.closedAt < closedLifetime,
			)
			error.value = String(e)
		} finally {
			loading.value = false
			loaded.value = true
		}
	}

	function openModal() {
		open.value = true
		loaded.value = false
		stopPolling()
		void loadConnections()
		timer = window.setInterval(() => void loadConnections(), 2000)
	}

	function closeModal() {
		open.value = false
		stopPolling()
	}

	async function closeConnection(id: string) {
		try {
			await invoke('close_connection', { id })
			connections.value = connections.value.map((row) =>
				row.id === id ? { ...row, closedAt: Date.now(), recentTraffic: 0 } : row,
			)
		} catch (e) {
			error.value = String(e)
		}
	}

	async function closeAllConnections() {
		try {
			await invoke('close_connection', { id: null })
			updateConnections([])
		} catch (e) {
			error.value = String(e)
		}
	}

	onBeforeUnmount(() => {
		stopPolling()
	})

	return {
		open,
		loaded,
		connections,
		error,
		openModal,
		closeModal,
		closeConnection,
		closeAllConnections,
	}
}
