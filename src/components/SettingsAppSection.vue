<template>
	<div class="card">
		<div class="card-title">{{ t('appearance') }}</div>
		<label class="setting-row">
			<span class="setting-label">{{ t('theme') }}</span>
			<select
				class="select"
				:value="appearance"
				@change="emit('update:appearance', ($event.target as HTMLSelectElement).value as Appearance)"
			>
				<option value="system">{{ t('themeSystem') }}</option>
				<option value="light">{{ t('themeLight') }}</option>
				<option value="dark">{{ t('themeDark') }}</option>
			</select>
		</label>
		<label class="setting-row">
			<span class="setting-label">{{ t('language') }}</span>
			<select
				class="select"
				:value="appOptions.language"
				@change="emit('changeLanguage', ($event.target as HTMLSelectElement).value as LanguagePref)"
			>
				<option value="system">{{ t('languageSystem') }}</option>
				<option value="en">English</option>
				<option value="ru">Русский</option>
			</select>
		</label>
	</div>

	<div class="card">
		<div class="card-title">{{ t('launch') }}</div>

		<label class="row">
			<input
				type="checkbox"
				:checked="autostartEnabled"
				:disabled="autostartLoading"
				@change="emit('toggleAutostart', ($event.target as HTMLInputElement).checked)"
			/>
			<span>{{ t('autostartLabel') }}</span>
		</label>

		<div v-if="autostartNote" class="muted autostartNote">{{ autostartNote }}</div>

		<label class="row">
			<input
				type="checkbox"
				:checked="appOptions.connectOnLaunch"
				@change="updateOption('connectOnLaunch', ($event.target as HTMLInputElement).checked)"
			/>
			<span>{{ t('connectOnLaunch') }}</span>
		</label>
	</div>

	<div class="card">
		<div class="card-title">{{ t('connection') }}</div>

		<label class="setting-row">
			<span class="setting-label">{{ t('connectionMode') }}</span>
			<select
				class="select"
				:value="appOptions.connectionMode"
				@change="
					updateOption(
						'connectionMode',
						($event.target as HTMLSelectElement).value as ConnectionMode,
						true,
					)
				"
			>
				<option value="tun">{{ t('connectionModeTun') }}</option>
				<option value="proxy">{{ t('connectionModeProxy') }}</option>
			</select>
		</label>
		<div class="muted modeHint">
			{{
				appOptions.connectionMode === 'proxy'
					? t('connectionModeProxyHint')
					: platform === 'linux'
						? t('connectionModeTunHintLinux')
						: t('connectionModeTunHint')
			}}
		</div>

		<template v-if="appOptions.connectionMode === 'proxy'">
			<label class="setting-row">
				<span class="setting-label">{{ t('proxyPort') }}</span>
				<input
					class="input portInput"
					type="number"
					min="1024"
					max="65535"
					:value="appOptions.proxyPort"
					@change="onProxyPortInput"
				/>
			</label>

			<div class="setting-row">
				<span class="setting-label">{{ t('proxyAddress') }}</span>
				<div class="proxyInlineCopy">
					<span class="proxyAddressCode">{{ proxyAddress }}</span>
					<button type="button" class="btn btn-ghost proxyCopyBtn" @click="emit('copyProxyAddress')">
						{{ proxyCopied ? t('copied') : t('copy') }}
					</button>
				</div>
			</div>

			<label class="row">
				<input
					type="checkbox"
					:checked="appOptions.systemProxy"
					@change="updateOption('systemProxy', ($event.target as HTMLInputElement).checked, true)"
				/>
				<span>{{ t('systemProxyLabel') }}</span>
			</label>
			<div class="muted optionHint">
				{{
					platform === 'macos'
						? t('systemProxyHintMac', { port: normalizedProxyPort })
						: t('systemProxyHintDefault', { port: normalizedProxyPort })
				}}
			</div>
		</template>

		<label class="row">
			<input
				type="checkbox"
				:checked="appOptions.autoReconnect"
				@change="updateOption('autoReconnect', ($event.target as HTMLInputElement).checked)"
			/>
			<span>{{ t('autoReconnect') }}</span>
		</label>
		<div class="muted optionHint">{{ t('autoReconnectHint') }}</div>

		<label class="row">
			<input
				type="checkbox"
				:checked="appOptions.autoBestServer"
				@change="updateOption('autoBestServer', ($event.target as HTMLInputElement).checked)"
			/>
			<span>{{ t('autoBestServer') }}</span>
		</label>
		<div class="muted optionHint">{{ t('autoBestServerHint') }}</div>

		<label class="row">
			<input
				type="checkbox"
				:checked="appOptions.notificationsEnabled"
				@change="updateOption('notificationsEnabled', ($event.target as HTMLInputElement).checked)"
			/>
			<span>{{ t('systemNotifications') }}</span>
		</label>
		<div class="muted optionHint">{{ t('systemNotificationsHint') }}</div>
	</div>

	<div class="card">
		<div class="card-title">{{ t('subscription') }}</div>
		<label class="row">
			<input
				type="checkbox"
				:checked="appOptions.subscriptionAutoUpdate"
				@change="updateOption('subscriptionAutoUpdate', ($event.target as HTMLInputElement).checked)"
			/>
			<span>{{ t('subscriptionAutoUpdate') }}</span>
		</label>
		<div v-if="appOptions.subscriptionAutoUpdate" class="setting-row">
			<span class="setting-label">{{ t('interval') }}</span>
			<select
				class="select"
				:value="appOptions.subscriptionUpdateHours"
				@change="
					updateOption(
						'subscriptionUpdateHours',
						Number(($event.target as HTMLSelectElement).value),
					)
				"
			>
				<option v-for="h in SUBSCRIPTION_INTERVALS" :key="h" :value="h">
					{{ formatHours(h) }}
				</option>
			</select>
		</div>
		<div class="muted optionHint">{{ t('subscriptionHint') }}</div>
	</div>

	<div class="card">
		<div class="card-title">{{ t('aboutApp') }}</div>
		<div class="kv">
			<span class="k">{{ t('appVersion') }}</span>
			<span class="v">{{ update.currentVersion || '—' }}</span>
		</div>
		<div class="kv">
			<span class="k">{{ t('coreVersion') }}</span>
			<span class="v">{{ coreVersion }}</span>
		</div>

		<template v-if="update.supported">
			<label class="row">
				<input
					type="checkbox"
					:checked="appOptions.autoUpdate"
					@change="updateOption('autoUpdate', ($event.target as HTMLInputElement).checked)"
				/>
				<span>{{ t('autoUpdateLabel') }}</span>
			</label>
			<div class="muted optionHint">{{ t('autoUpdateHint') }}</div>

			<div class="actions">
				<button
					type="button"
					class="btn btn-ghost"
					@click="emit('checkUpdates')"
					:disabled="update.checking || update.downloading || update.installing"
				>
					{{ update.checking ? t('checking') : t('checkUpdates') }}
				</button>
				<button
					v-if="update.available"
					type="button"
					class="btn"
					@click="emit('installUpdate')"
					:disabled="update.downloading || update.installing || updateBusy"
				>
					{{ t('updateToVersion', { version: update.available.version }) }}
				</button>
			</div>
			<div class="muted updateStatus">{{ updateStatusText }}</div>
			<div v-if="update.error" class="error">{{ update.error }}</div>
		</template>
	</div>
</template>

<script setup lang="ts">
import type { LanguagePref } from '../i18n'
import {
	SUBSCRIPTION_INTERVALS,
	type AppOptions,
	type Appearance,
	type ConnectionMode,
	type TranslateFn,
	type UpdateState,
} from '../types'
import { normalizeProxyPort } from '../utils/format'

const props = defineProps<{
	appearance: Appearance
	appOptions: AppOptions
	platform: string
	normalizedProxyPort: number
	proxyAddress: string
	proxyCopied: boolean
	autostartEnabled: boolean
	autostartLoading: boolean
	autostartNote: string
	coreVersion: string
	update: UpdateState
	updateBusy: boolean
	updateStatusText: string
	t: TranslateFn
}>()

const emit = defineEmits<{
	'update:appearance': [value: Appearance]
	changeLanguage: [value: LanguagePref]
	updateOption: [patch: Partial<AppOptions>, applyVpn: boolean]
	toggleAutostart: [enabled: boolean]
	copyProxyAddress: []
	checkUpdates: []
	installUpdate: []
}>()

function updateOption<K extends keyof AppOptions>(
	key: K,
	value: AppOptions[K],
	applyVpn = false,
) {
	emit('updateOption', { [key]: value }, applyVpn)
}

function onProxyPortInput(event: Event) {
	const input = event.target as HTMLInputElement
	const port = normalizeProxyPort(input.value)
	input.value = String(port)
	emit('updateOption', { proxyPort: port }, true)
}

function formatHours(h: number): string {
	if (h === 1) return props.t('everyHour')
	if (h === 24) return props.t('oncePerDay')
	return props.t('everyNHours', { hours: h })
}
</script>

<style scoped>
.autostartNote {
	margin-top: 6px;
}

.portInput {
	width: 112px;
	flex: 0 0 auto;
	text-align: right;
}

.proxyInlineCopy {
	display: flex;
	align-items: center;
	gap: 8px;
}

.updateStatus {
	margin-top: 8px;
}
</style>
