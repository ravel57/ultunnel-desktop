<template>
	<Transition name="sheet">
		<div v-if="open" class="sheetOverlay" @click.self="closeSheet">
			<div class="sheet" role="dialog" :aria-label="t('profiles')">
				<div class="sheetGrabber" @click="closeSheet"></div>

				<div class="sheetHead">
					<div class="sheetTitle">{{ t('profiles') }}</div>
					<div class="sheetActions">
						<button
							v-if="profiles.length"
							type="button"
							class="sheetSearchToggle"
							:class="{ active: searchOpen }"
							@click="toggleSearch"
							:title="t('searchProfilesPlaceholder')"
							:aria-label="t('searchProfilesPlaceholder')"
							:aria-expanded="searchOpen"
						>
							<svg viewBox="0 0 24 24" aria-hidden="true">
								<circle cx="11" cy="11" r="7" />
								<path d="M20 20l-4.2-4.2" />
							</svg>
						</button>

						<template v-if="checkingProfiles">
							<span class="sheetProgress">
								{{
									t('checkProgress', {
										done: profileCheckProgress,
										total: profileCheckTotal || profiles.length,
									})
								}}
							</span>
							<button type="button" class="linkBtn" :disabled="measurementCancelling" @click="emit('cancelMeasurement')">
								{{ t(measurementCancelling ? 'stoppingMeasurement' : 'stop') }}
							</button>
						</template>

						<template v-else>
							<button
								type="button"
								class="linkBtn"
								@click="emit('checkProfiles', false)"
								:disabled="checkDisabled"
							>
								<svg class="linkBtnIco" viewBox="0 0 24 24" aria-hidden="true">
									<path d="M2.5 9a14 14 0 0 1 19 0M5.5 12.5a9.5 9.5 0 0 1 13 0M8.8 16a5 5 0 0 1 6.4 0" />
									<circle cx="12" cy="19.3" r="1.2" />
								</svg>
								{{ t('check') }}
							</button>

							<div class="speedMenuWrap">
								<button
									type="button"
									class="linkBtn"
									@click.stop="toggleSpeedMenu"
									:disabled="checkDisabled"
									:aria-expanded="speedMenuOpen"
								>
									<svg class="linkBtnIco" viewBox="0 0 24 24" aria-hidden="true">
										<path d="M4 16a8 8 0 1 1 16 0M12 16l4-5" />
									</svg>
									{{ t('speed') }}
								</button>

								<div v-if="speedMenuOpen" class="speedMenuBackdrop" @click="closeSpeedMenu"></div>
								<div
									v-if="speedMenuOpen"
									class="speedMenu"
									@click.stop
									@keydown.escape.stop="closeSpeedMenu"
								>
									<div class="speedMenuHeader">
										<span class="speedMenuTitle">{{ t('selectServersForSpeedTest') }}</span>
									</div>
									<div class="speedMenuList">
										<label
											v-for="server in speedServerGroups"
											:key="server.name"
											class="speedMenuItem"
										>
											<input
												type="checkbox"
												:checked="speedSelectedServers.includes(server.name)"
												@change="toggleSpeedServer(server.name)"
											/>
											<span class="speedMenuItemName">{{ server.name }}</span>
										</label>
									</div>
									<div class="speedMenuFooter">
										<button
											type="button"
											class="btn speedMenuStart"
											:disabled="speedSelectedServers.length === 0 || checkDisabled"
											@click="startSelectedSpeedTest"
										>
											{{ t('startSpeedTest') }}
										</button>
									</div>
								</div>
							</div>
						</template>
					</div>
				</div>

				<div v-if="profiles.length && searchOpen" class="sheetSearchRow">
					<input
						ref="searchInputRef"
						class="input"
						v-model="searchQuery"
						:placeholder="t('searchProfilesPlaceholder')"
						@keydown.escape.stop="closeSearch"
					/>
					<button
						type="button"
						class="btn btn-ghost"
						@click="searchQuery ? ((searchQuery = ''), focusSearch()) : closeSearch()"
						:title="t('clearSearch')"
						:aria-label="t('clearSearch')"
					>
						✕
					</button>
				</div>

				<div v-if="errorText" class="error sheetError">{{ errorText }}</div>

				<div class="sheetList">
					<button
						type="button"
						class="profileItem"
						:class="{ selected: autoBestServer }"
						:aria-pressed="autoBestServer"
						:disabled="checkingProfiles || checkDisabled"
						@click="emit('chooseBestProfile')"
					>
						<span class="profileItemBody">
							<span class="profileItemName">{{ t('bestProfile') }}</span>
							<span class="muted">{{ t('bestProfileDescription') }}</span>
						</span>
						<svg v-if="autoBestServer" class="profileCheckMark" viewBox="0 0 24 24" aria-hidden="true">
							<path d="M5 12.5l4.5 4.5L19 7.5" />
						</svg>
					</button>
					<button
						v-for="p in filteredItems"
						:key="p.name"
						type="button"
						class="profileItem"
						:class="['state-' + p.state, { selected: !autoBestServer && p.name === selectedProfile }]"
						:disabled="checkingProfiles"
						@click="emit('chooseProfile', p.name)"
					>
						<span class="profileItemBody">
							<span class="profileItemName">{{ p.name }}</span>

							<span v-if="p.state === 'ok'" class="profileMeta">
								<span v-if="p.flag" class="metaFlag">{{ p.flag }}</span>
								<span v-if="p.pingMs !== null" class="metaPing">
									<span class="pingDot" :class="pingClass(p.pingMs)"></span>
									{{ p.pingMs }} {{ t('ms') }}
								</span>
								<span v-if="p.down !== null">↓{{ p.down }}</span>
								<span v-if="p.up !== null">↑{{ p.up }}</span>
								<span v-if="p.note" class="metaDim">{{ p.note }}</span>
							</span>

							<span v-else-if="p.state === 'fail'" class="profileMeta">
								<span class="metaPing"><span class="pingDot bad"></span>{{ p.note }}</span>
							</span>

							<span v-else-if="p.state === 'checking'" class="profileMeta">
								<span class="metaPing"><span class="pingDot busy"></span>{{ p.note }}</span>
							</span>

							<span v-else-if="p.state === 'pending'" class="profileMeta">
								<span class="metaDim">{{ t('waitingQueue') }}</span>
							</span>
						</span>

						<svg
							v-if="!autoBestServer && p.name === selectedProfile"
							class="profileCheckMark"
							viewBox="0 0 24 24"
							aria-hidden="true"
						>
							<path d="M5 12.5l4.5 4.5L19 7.5" />
						</svg>
					</button>

					<div v-if="!profiles.length" class="muted sheetEmpty">{{ t('sheetEmpty') }}</div>
					<div v-else-if="!filteredItems.length" class="muted sheetEmpty">
						{{ t('nothingFound') }}
					</div>
				</div>
			</div>
		</div>
	</Transition>
</template>

<script setup lang="ts">
import { computed, nextTick, ref, watch } from 'vue'
import type { ProfileCheckResult, ProfileItemView, TranslateFn } from '../types'
import { groupProfilesByServer, pingClass } from '../utils/format'

const props = defineProps<{
	open: boolean
	profiles: string[]
	selectedProfile: string
	autoBestServer: boolean
	profileItems: ProfileItemView[]
	profileCheckResults: ProfileCheckResult[]
	checkingProfiles: boolean
	measurementCancelling: boolean
	checkDisabled: boolean
	profileCheckProgress: number
	profileCheckTotal: number
	errorText: string
	t: TranslateFn
}>()

const emit = defineEmits<{
	close: []
	chooseProfile: [name: string]
	chooseBestProfile: []
	checkProfiles: [full: boolean, selectedProfiles?: string[]]
	cancelMeasurement: []
}>()

const searchOpen = ref(false)
const searchQuery = ref('')
const searchInputRef = ref<HTMLInputElement | null>(null)
const speedMenuOpen = ref(false)
const speedSelectedServers = ref<string[]>([])

watch(
	() => props.open,
	(isOpen) => {
		if (isOpen) {
			searchOpen.value = false
			searchQuery.value = ''
			speedMenuOpen.value = false
			speedSelectedServers.value = []
		} else {
			speedMenuOpen.value = false
		}
	},
)

const speedServerGroups = computed(() => groupProfilesByServer(props.profiles))

const resultsByName = computed(() => {
	const map = new Map<string, ProfileCheckResult>()
	for (const r of props.profileCheckResults) {
		map.set(r.name, r)
	}
	return map
})

const filteredItems = computed(() => {
	const q = searchQuery.value.trim().toLowerCase()
	if (!q) return props.profileItems
	return props.profileItems.filter((p) => {
		if (p.name.toLowerCase().includes(q)) return true
		const r = resultsByName.value.get(p.name)
		return [r?.country, r?.city, r?.ip].some((v) => (v || '').toLowerCase().includes(q))
	})
})

function focusSearch() {
	void nextTick(() => searchInputRef.value?.focus())
}

function toggleSearch() {
	if (searchOpen.value) {
		closeSearch()
	} else {
		searchOpen.value = true
		focusSearch()
	}
}

function closeSearch() {
	searchOpen.value = false
	searchQuery.value = ''
}

function closeSheet() {
	speedMenuOpen.value = false
	emit('close')
}

function toggleSpeedMenu() {
	if (speedMenuOpen.value) {
		closeSpeedMenu()
	} else {
		speedSelectedServers.value = []
		speedMenuOpen.value = true
	}
}

function closeSpeedMenu() {
	speedMenuOpen.value = false
}

function toggleSpeedServer(name: string) {
	const idx = speedSelectedServers.value.indexOf(name)
	if (idx >= 0) {
		speedSelectedServers.value.splice(idx, 1)
	} else {
		speedSelectedServers.value.push(name)
	}
}

function startSelectedSpeedTest() {
	if (speedSelectedServers.value.length === 0) return
	const chosen = new Set(speedSelectedServers.value)
	const selectedProfiles = speedServerGroups.value
		.filter((group) => chosen.has(group.name))
		.flatMap((group) => group.profiles)
	if (selectedProfiles.length === 0) return
	speedMenuOpen.value = false
	emit('checkProfiles', true, selectedProfiles)
}
</script>

<style scoped>
.sheetOverlay {
	position: fixed;
	inset: 0;
	z-index: 40;
	display: flex;
	align-items: flex-end;
	justify-content: center;
	background: var(--overlay);
}

.sheet {
	width: min(760px, 100%);
	max-height: 86vh;
	display: flex;
	flex-direction: column;
	background: var(--surface-sheet);
	border-radius: 28px 28px 0 0;
	box-shadow: 0 -12px 40px var(--shadow);
	padding: 0 16px calc(16px + env(safe-area-inset-bottom));
}

.sheetGrabber {
	width: 36px;
	height: 4px;
	margin: 14px auto 18px;
	border-radius: 999px;
	background: var(--text-faint);
	cursor: pointer;
}

.sheetHead {
	display: flex;
	align-items: center;
	justify-content: space-between;
	gap: 12px;
	padding: 4px 10px 16px;
}

.sheetTitle {
	font-size: 26px;
	font-weight: 700;
	color: var(--text);
}

.sheetActions {
	display: flex;
	align-items: center;
	gap: 6px;
	flex-wrap: wrap;
	justify-content: flex-end;
}

.sheetProgress {
	font-size: 14px;
	color: var(--text-dim);
	margin-right: 4px;
}

.speedMenuWrap {
	position: relative;
}

.speedMenuBackdrop {
	position: fixed;
	inset: 0;
	z-index: 40;
}

.speedMenu {
	position: absolute;
	top: calc(100% + 6px);
	right: 0;
	z-index: 50;
	width: 260px;
	max-width: calc(100vw - 48px);
	background: var(--surface-2);
	border: 1px solid var(--border);
	border-radius: 14px;
	box-shadow: 0 12px 32px var(--shadow);
	padding: 10px;
	display: flex;
	flex-direction: column;
	gap: 8px;
}

.speedMenuHeader {
	display: flex;
	align-items: center;
	justify-content: space-between;
	gap: 8px;
	padding: 2px 4px;
}

.speedMenuTitle {
	font-size: 12px;
	font-weight: 600;
	color: var(--text-dim);
}

.speedMenuList {
	display: flex;
	flex-direction: column;
	gap: 2px;
	max-height: 220px;
	overflow-y: auto;
}

.speedMenuItem {
	display: flex;
	align-items: center;
	gap: 8px;
	padding: 6px 8px;
	border-radius: 8px;
	cursor: pointer;
	font-size: 13px;
	color: var(--text);
}

.speedMenuItem:hover {
	background: var(--hover);
}

.speedMenuItem input[type="checkbox"] {
	width: 15px;
	height: 15px;
	margin: 0;
	cursor: pointer;
}

.speedMenuItemName {
	overflow: hidden;
	text-overflow: ellipsis;
	white-space: nowrap;
}

.speedMenuFooter {
	display: flex;
	justify-content: flex-end;
	padding-top: 4px;
	border-top: 1px solid var(--border);
}

.speedMenuStart {
	width: 100%;
	min-height: 36px;
	padding: 7px 12px;
	font-size: 13px;
}

.sheetSearchToggle {
	display: inline-flex;
	align-items: center;
	justify-content: center;
	width: 30px;
	height: 30px;
	padding: 0;
	border: 0;
	border-radius: 50%;
	background: transparent;
	color: var(--text-dim);
	cursor: pointer;
	transition: background-color 0.15s ease, color 0.15s ease;
}

.sheetSearchToggle:hover {
	background: var(--hover);
	color: var(--text);
}

.sheetSearchToggle.active {
	background: var(--accent-soft);
	color: var(--accent);
}

.sheetSearchToggle svg {
	width: 16px;
	height: 16px;
	fill: none;
	stroke: currentColor;
	stroke-width: 2;
	stroke-linecap: round;
	stroke-linejoin: round;
}

.sheetSearchRow {
	display: flex;
	align-items: center;
	gap: 8px;
	margin: 0 0 12px;
}

.sheetSearchRow .input {
	flex: 1;
	min-width: 0;
}

.sheetError {
	margin: 0 0 12px;
}

.sheetList {
	display: flex;
	flex-direction: column;
	gap: 6px;
	overflow-y: auto;
	overscroll-behavior-y: none;
	min-height: 0;
	padding-bottom: 4px;
}

.sheetEmpty {
	padding: 12px 10px;
}

.profileItem {
	display: flex;
	flex-shrink: 0;
	align-items: center;
	gap: 12px;
	width: 100%;
	padding: 14px 18px;
	border: none;
	border-radius: 16px;
	background: var(--surface-1);
	color: var(--text);
	font: inherit;
	text-align: left;
	cursor: pointer;
	transition: background 0.16s ease;
}

.profileItem:hover:not(:disabled) {
	background: var(--surface-2);
}

.profileItem.selected {
	background: var(--surface-2);
}

.profileItem:disabled {
	cursor: default;
}

.profileItemBody {
	flex: 1 1 auto;
	min-width: 0;
	display: flex;
	flex-direction: column;
	gap: 6px;
}

.profileItemName {
	font-size: 17px;
	font-weight: 500;
	color: var(--text);
	word-break: break-word;
}

.state-fail .metaPing {
	color: var(--error-text);
	word-break: break-word;
}

.profileCheckMark {
	flex: 0 0 auto;
	width: 26px;
	height: 26px;
	fill: none;
	stroke: var(--accent);
	stroke-width: 2.2;
	stroke-linecap: round;
	stroke-linejoin: round;
}

.sheet-enter-active,
.sheet-leave-active {
	transition: background 0.22s ease;
}

.sheet-enter-active .sheet,
.sheet-leave-active .sheet {
	transition: transform 0.26s cubic-bezier(0.2, 0.8, 0.2, 1);
}

.sheet-enter-from,
.sheet-leave-to {
	background: rgba(0, 0, 0, 0);
}

.sheet-enter-from .sheet,
.sheet-leave-to .sheet {
	transform: translateY(100%);
}
</style>
