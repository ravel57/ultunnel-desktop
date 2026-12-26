<template>
	<div class="card">
		<div class="muted dnsHint">
			{{ t('dnsHintPrefix') }}<b>1.1.1.1</b>, <b>tls://dns.google</b>,
			<b>https://cloudflare-dns.com/dns-query</b>, <b>tcp://8.8.8.8</b>.
		</div>
		<div class="row">
			<input
				class="input"
				v-model="newDnsServer"
				:placeholder="t('dnsPlaceholder')"
				@keyup.enter="handleAdd"
			/>
			<button type="button" class="btn" @click="handleAdd">{{ t('add') }}</button>
		</div>
		<div class="chips">
			<span v-for="d in dnsServers" :key="d" class="chip">
				{{ d }}
				<button type="button" class="chipX" @click="emit('remove', d)">×</button>
			</span>
		</div>
		<div v-if="dnsError" class="error">{{ dnsError }}</div>
	</div>
</template>

<script setup lang="ts">
import { ref } from 'vue'
import type { TranslateFn } from '../types'

const props = defineProps<{
	dnsServers: string[]
	dnsError: string
	onAdd: (server: string) => Promise<boolean>
	t: TranslateFn
}>()

const emit = defineEmits<{
	remove: [server: string]
}>()

const newDnsServer = ref('')

async function handleAdd() {
	const value = newDnsServer.value.trim()
	if (!value || props.dnsServers.includes(value)) {
		newDnsServer.value = ''
		return
	}
	if (await props.onAdd(value)) {
		newDnsServer.value = ''
	}
}
</script>

<style scoped>
.dnsHint {
	margin-bottom: 8px;
}
</style>
