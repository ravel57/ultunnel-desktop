<template>
	<div class="card">
		<div class="card-title">{{ t('sectionLicense') }}</div>
		<p v-if="status">{{ t('licenseCount', { used: status.used, limit: status.limit }) }}</p>
		<div v-for="device in status?.devices" :key="device.id" class="actions">
			<span>{{ device.platform }} · {{ device.current ? t('licenseCurrent') : device.activatedAt.slice(0, 10) }}</span>
			<button v-if="status?.devices.some((entry) => entry.current)" type="button" class="btn"
				:disabled="busy" @click="pending = device.id">
				{{ t(device.revocationPending ? 'licensePending' : 'licenseRevoke') }}
			</button>
		</div>
		<div v-if="pending" class="actions">
			<span>{{ t('licenseConfirm') }}</span>
			<button type="button" class="btn" :disabled="busy" @click="revoke">{{ t('licenseRevoke') }}</button>
			<button type="button" class="btn" @click="pending = null">{{ t('licenseCancel') }}</button>
		</div>
		<p v-if="!accessKey.trim()" class="muted">{{ t('accessKeyPlaceholder') }}</p>
		<p v-if="error" class="error" role="alert">{{ error }}</p>
		<button v-if="accessKey.trim()" type="button" class="btn" :disabled="busy" @click="load()">
			{{ t(busy ? 'refreshing' : 'licenseRefresh') }}
		</button>
	</div>
</template>

<script setup lang="ts">
import { invoke } from '@tauri-apps/api/core'
import { onMounted, ref } from 'vue'
import type { TranslationKey } from '../i18n'

type Device = { id: string; platform: string; activatedAt: string; current: boolean; revocationPending: boolean }
type Status = { used: number; limit: number; devices: Device[] }
const props = defineProps<{
	accessKey: string
	t: (key: TranslationKey, params?: Record<string, string | number>) => string
}>()
const status = ref<Status>()
const busy = ref(false)
const error = ref('')
const pending = ref<string | null>(null)

async function load(id?: string) {
	if (busy.value || !props.accessKey.trim()) return
	busy.value = true
	error.value = ''
	try {
		status.value = await invoke<Status>('get_license', { revoke: id ?? null })
	} catch (failure) {
		const message = String(failure)
		error.value = props.t(message === 'HTTP 409' ? 'licenseLimit' : message === 'HTTP 410' ? 'licenseRevoked' : 'licenseLoadError')
	} finally {
		busy.value = false
	}
}

async function revoke() {
	const id = pending.value
	pending.value = null
	if (id) await load(id)
}

onMounted(() => load())
</script>
