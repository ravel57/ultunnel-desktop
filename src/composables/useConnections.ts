import { onBeforeUnmount, ref, type Ref } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import type { ConnectionsSnapshot, ConnectionView } from '../types'

export function useConnections(isRunning: Ref<boolean>) {
	const open = ref(false)
	const loaded = ref(false)
	const loading = ref(false)
	const connections = ref<ConnectionView[]>([])
	const error = ref('')

	let timer: number | null = null

	function stopPolling() {
		if (timer !== null) {
			clearInterval(timer)
			timer = null
		}
	}

	async function loadConnections() {
		if (!isRunning.value) {
			connections.value = []
			loaded.value = true
			return
		}
		if (loading.value) return
		loading.value = true
		try {
			const snap = await invoke<ConnectionsSnapshot>('get_connections')
			connections.value = Array.isArray(snap?.connections) ? snap.connections : []
			error.value = ''
		} catch (e) {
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
			connections.value = connections.value.filter((c) => c.id !== id)
		} catch (e) {
			error.value = String(e)
		}
	}

	async function closeAllConnections() {
		try {
			await invoke('close_connection', { id: null })
			await loadConnections()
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
