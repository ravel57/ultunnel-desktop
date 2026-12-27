<template>
	<div v-if="open" class="modalOverlay" @click.self="emit('close')">
		<div class="modal" role="dialog" :aria-label="t('runningApps')">
			<div class="modalHead">
				<div class="modalTitle">{{ t('runningApps') }}</div>
				<button type="button" class="btn btn-ghost" @click="emit('close')">✕</button>
			</div>

			<div class="appsMatchMode">
				<label class="setting-label" for="apps-match-mode">{{ t('matchAppBy') }}</label>
				<select id="apps-match-mode" class="select" v-model="matchMode">
					<option value="path">{{ t('matchByPath') }}</option>
					<option value="name">{{ t('matchByName') }}</option>
				</select>
			</div>

			<div class="row appsSearchRow">
				<input class="input" v-model="search" :placeholder="t('appsSearchPlaceholder')" />
				<button type="button" class="btn" @click="emit('refresh')" :disabled="loading">
					{{ loading ? t('refreshing') : t('refresh') }}
				</button>
			</div>

			<div v-if="error" class="error appsError">{{ error }}</div>

			<div class="appsList">
				<div v-if="loading" class="muted">{{ t('loading') }}</div>
				<button
					v-for="a in loading ? [] : filteredApps"
					:key="a.pid + ':' + (a.path || a.name)"
					type="button"
					class="appRow"
					:disabled="!appValue(a) || configuredApps.includes(appValue(a))"
					@click="selectApp(a)"
				>
					<div class="appMain">
						<div class="appNameRow">
							<span class="appName">{{ a.name }}</span>
							<span v-if="a.processCount && a.processCount > 1" class="appCountBadge">
								{{ t('groupedProcessesCount', { count: a.processCount }) }}
							</span>
						</div>
						<div v-if="a.title" class="appTitle">{{ a.title }}</div>
						<div v-if="configuredApps.includes(appValue(a))" class="appTitle">
							{{ t('alreadyAdded') }}
						</div>
					</div>
					<div class="appPath">{{ a.path || '—' }}</div>
				</button>

				<div v-if="!loading && !filteredApps.length" class="muted">{{ t('nothingFound') }}</div>
			</div>

			<div class="modalHint muted">
				<template v-if="matchMode === 'path'">
					{{ t('rulePathHintBefore') }}<b>process_path</b>{{ t('rulePathHintAfter') }}
				</template>
				<template v-else>
					{{ t('ruleNameHintBefore') }}<b>process_name</b>{{ t('ruleNameHintAfter') }}
				</template>
			</div>
		</div>
	</div>
</template>

<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import type { AppMatchMode, RunningApp, TranslateFn } from '../types'

const props = defineProps<{
	open: boolean
	apps: RunningApp[]
	configuredApps: string[]
	loading: boolean
	error: string
	t: TranslateFn
}>()

const emit = defineEmits<{
	close: []
	refresh: []
	add: [value: string]
}>()

const search = ref('')
const matchMode = ref<AppMatchMode>('path')

watch(
	() => props.open,
	(isOpen) => {
		if (isOpen) {
			search.value = ''
		}
	},
)

function appValue(app: RunningApp): string {
	return (matchMode.value === 'path' ? app.path : app.name)?.trim() ?? ''
}

const filteredApps = computed(() => {
	const q = search.value.trim().toLowerCase()
	if (!q) return props.apps
	return props.apps.filter((a) => {
		const n = (a.name || '').toLowerCase()
		const p = (a.path || '').toLowerCase()
		const title = (a.title || '').toLowerCase()
		return n.includes(q) || p.includes(q) || title.includes(q)
	})
})

function selectApp(app: RunningApp) {
	const value = appValue(app)
	if (!value || props.configuredApps.includes(value)) return
	emit('add', value)
}
</script>

<style scoped>
.appsMatchMode {
	display: flex;
	align-items: center;
	justify-content: space-between;
	gap: 16px;
	padding: 16px 20px 0;
}

.appsMatchMode .select {
	min-width: 250px;
}

.appsError {
	margin: 12px 20px 0;
}

.appRow {
	text-align: left;
	border: 1px solid var(--border);
	background: var(--surface-2);
	border-radius: 16px;
	padding: 14px 16px;
	cursor: pointer;
	display: flex;
	flex-direction: column;
	gap: 8px;
	transition: background 0.16s ease, border-color 0.16s ease;
}

.appRow:hover {
	background: var(--surface-3);
	border-color: rgba(var(--accent-rgb), 0.28);
}

.appRow:disabled {
	opacity: 0.45;
	cursor: not-allowed;
}

.appRow:disabled:hover {
	background: var(--surface-2);
	border-color: var(--border);
}

.appMain {
	display: flex;
	flex-direction: column;
	gap: 4px;
}

.appNameRow {
	display: flex;
	align-items: center;
	flex-wrap: wrap;
	gap: 8px;
}

.appName {
	font-weight: 800;
	font-size: 17px;
	line-height: 1.3;
	color: var(--text);
	word-break: break-word;
}

.appCountBadge {
	font-size: 12px;
	font-weight: 600;
	padding: 2px 8px;
	border-radius: 999px;
	background: var(--accent-soft);
	color: var(--accent);
}

.appTitle {
	color: var(--text-dim);
	font-size: 14px;
	line-height: 1.4;
	word-break: break-word;
}

.appPath {
	color: var(--text-dim);
	font-size: 13px;
	line-height: 1.45;
	word-break: break-all;
}

@media (max-width: 760px) {
	.appsMatchMode {
		align-items: stretch;
		flex-direction: column;
		gap: 8px;
	}

	.appsMatchMode .select {
		width: 100%;
		min-width: 0;
	}
}
</style>
