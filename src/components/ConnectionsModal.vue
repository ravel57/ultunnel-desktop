<template>
	<div v-if="open" class="modalOverlay" @click.self="emit('close')">
		<div class="modal" role="dialog" :aria-label="t('activeConnections')">
			<div class="modalHead">
				<div class="modalTitle">{{ t('activeConnections') }} · {{ connections.length }}</div>
				<button type="button" class="btn btn-ghost" @click="emit('close')">✕</button>
			</div>

			<div class="row appsSearchRow">
				<input class="input" v-model="search" :placeholder="t('connectionsSearchPlaceholder')" />
				<button
					type="button"
					class="btn btn-ghost"
					@click="emit('closeAll')"
					:disabled="!connections.length"
				>
					{{ t('closeAll') }}
				</button>
			</div>

			<div v-if="error" class="error connError">{{ error }}</div>

			<div class="appsList">
				<div v-for="c in filteredConnections" :key="c.id" class="connRow">
					<div class="connMain">
						<div class="connHost">
							{{ c.host }}<span class="metaDim">:{{ c.port }}</span>
						</div>
						<div class="connMeta">
							<span class="connBadge" :class="isProxyOutbound(c) ? 'viaProxy' : 'viaDirect'">
								{{ c.outbound || '—' }}
							</span>
							<span>{{ c.network }}</span>
							<span v-if="c.process">{{ c.process }}</span>
							<span>↓{{ formatBytes(c.download) }} ↑{{ formatBytes(c.upload) }}</span>
						</div>
					</div>
					<div class="connActions">
						<button
							v-if="canAddToProxy(c)"
							type="button"
							class="linkBtn"
							@click="emit('addDomain', c.host.toLowerCase())"
							:title="t('addToProxyTitle')"
						>
							{{ t('addToProxyBtn') }}
						</button>
						<button
							type="button"
							class="chipX"
							@click="emit('closeConnection', c.id)"
							:title="t('closeConnectionTitle')"
						>
							×
						</button>
					</div>
				</div>

				<div v-if="!filteredConnections.length" class="muted">
					{{ loaded ? t('noConnections') : t('loading') }}
				</div>
			</div>

			<div class="modalHint muted">
				{{ t('connectionsHintPrefix') }}<b>proxy</b>{{ t('connectionsHintProxy') }}<b>direct</b>{{
					t('connectionsHintDirect')
				}}
			</div>
		</div>
	</div>
</template>

<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import type { ConnectionView, SplitRoutingSettings, TranslateFn } from '../types'
import { formatBytes, isIpAddress } from '../utils/format'

const props = defineProps<{
	open: boolean
	connections: ConnectionView[]
	loaded: boolean
	error: string
	split: SplitRoutingSettings
	t: TranslateFn
}>()

const emit = defineEmits<{
	close: []
	closeConnection: [id: string]
	closeAll: []
	addDomain: [domain: string]
}>()

const search = ref('')

watch(
	() => props.open,
	(isOpen) => {
		if (isOpen) {
			search.value = ''
		}
	},
)

const filteredConnections = computed(() => {
	const q = search.value.trim().toLowerCase()
	if (!q) return props.connections
	return props.connections.filter((c) =>
		[c.host, c.destinationIp, c.process, c.outbound, c.network, c.rule].some((v) =>
			(v || '').toLowerCase().includes(q),
		),
	)
})

function isProxyOutbound(c: ConnectionView): boolean {
	return c.outbound === props.split.proxyOutbound || c.outbound === 'proxy'
}

function canAddToProxy(c: ConnectionView): boolean {
	if (!props.split.enabled || !c.host || isIpAddress(c.host)) return false
	if (isProxyOutbound(c)) return false
	const host = c.host.toLowerCase()
	return !props.split.proxyDomains.some(
		(d) => host === d.toLowerCase() || host.endsWith('.' + d.toLowerCase()),
	)
}
</script>

<style scoped>
.connError {
	margin: 12px 20px 0;
}

.connRow {
	display: flex;
	align-items: center;
	gap: 10px;
	padding: 10px 12px;
	border-radius: 12px;
	background: var(--surface-2);
}

.connMain {
	flex: 1;
	min-width: 0;
}

.connHost {
	font-weight: 600;
	overflow: hidden;
	text-overflow: ellipsis;
	white-space: nowrap;
}

.connMeta {
	display: flex;
	flex-wrap: wrap;
	gap: 4px 10px;
	margin-top: 4px;
	font-size: 12px;
	color: var(--text-dim);
}

.connBadge {
	padding: 0 6px;
	border-radius: 6px;
	font-weight: 600;
}

.connBadge.viaProxy {
	background: var(--accent-soft);
	color: var(--accent);
}

.connBadge.viaDirect {
	background: var(--hover);
	color: var(--good);
}

.connActions {
	display: flex;
	align-items: center;
	gap: 6px;
	flex-shrink: 0;
}
</style>
