<template>
	<div class="app" ref="appRoot">
		<!-- Header -->
		<div class="topbar">
			<button
				v-if="activeTab === 'settings' && settingsSection"
				class="backBtn"
				@click="openSettingsSection(null)"
				title="Назад"
			>
				<span class="backIco">‹</span>
				<span>Настройки</span>
			</button>
			<div class="titleRow">
				<h1 class="title">{{ pageTitle }}</h1>
				<details v-if="activeTab === 'control'" ref="dashboardMenu" class="dashboardMenu" @focusout="onDashboardMenuFocusOut">
					<summary aria-label="Действия" title="Действия">
						<svg viewBox="0 0 24 24" aria-hidden="true">
							<circle cx="12" cy="5" r="2"/><circle cx="12" cy="12" r="2"/><circle cx="12" cy="19" r="2"/>
						</svg>
					</summary>
					<div class="dashboardMenuItems">
						<button type="button" :disabled="loadingConfigs || checkingProfiles" @click="closeDashboardMenu(); refreshConfigs()">Обновить конфиги</button>
						<button type="button" @click="closeDashboardMenu(); openLogs()">Открыть логи</button>
					</div>
				</details>
			</div>
		</div>

		<!-- CONTROL TAB -->
		<div v-if="activeTab === 'control'" class="page">
			<div v-if="showUpdateBanner" class="card updateCard">
				<div class="updateHead">
					<span class="updateTitle">Доступна версия {{ update.available?.version }}</span>
					<span v-if="update.available?.mandatory" class="updateBadge">обязательное</span>
				</div>
				<div class="muted updateNotes" v-if="update.available?.releaseNotes">{{ update.available?.releaseNotes }}</div>

				<template v-if="update.downloading">
					<div class="progressBar"><div class="progressFill" :style="{width: updatePercent + '%'}"></div></div>
					<div class="muted updateProgressText">
						Загрузка {{ formatBytes(update.downloadedBytes) }}<template v-if="update.totalBytes"> из {{ formatBytes(update.totalBytes) }}</template>
					</div>
				</template>
				<div v-else-if="update.installing" class="muted">Установка… приложение перезапустится.</div>

				<div class="actions" v-if="!update.installing">
					<button class="btn" @click="installUpdate" :disabled="update.downloading || updateBusy">
						{{ update.ready ? 'Установить и перезапустить' : 'Обновить' }}
					</button>
					<button v-if="!update.available?.mandatory" class="btn btn-ghost" @click="dismissUpdate">Позже</button>
				</div>
				<div class="muted updateHint" v-if="appOptions.autoUpdate && !update.installing">
					Обновление скачается и установится автоматически, когда VPN будет выключен.
				</div>
				<div v-if="update.error" class="error">{{ update.error }}</div>
			</div>

			<div v-if="vpnReconnecting" class="card reconnectCard">
				<span class="pingDot busy"></span>
				<span>{{ vpnMessage || 'Переподключение…' }}</span>
			</div>

			<div v-if="isRunning" class="statsGrid">
				<section v-for="traffic in trafficCards" :key="traffic.direction" class="card trafficCard">
					<h2 class="cardHeadTitle">
						<svg class="cardHeadIco" viewBox="0 0 24 24" aria-hidden="true">
							<path v-if="traffic.direction === 'up'" d="M12 17V3m-6 6 6-6 6 6M4 21h16"/>
							<path v-else d="M12 3v14m-6-6 6 6 6-6M4 21h16"/>
						</svg>
						{{ traffic.label }}
					</h2>
					<div class="statValue">{{ formatSpeed(traffic.speed) }}</div>
					<div class="statTotal">{{ formatBytes(traffic.total) }}</div>
					<svg class="trafficSparkline" viewBox="0 0 300 48" preserveAspectRatio="none" aria-hidden="true">
						<path :d="traffic.path" vector-effect="non-scaling-stroke"/>
					</svg>
				</section>
			</div>
			<p v-if="isRunning && statsError" class="muted trafficError" role="status">{{ statsError }}</p>

			<div class="card profileCard">
				<h2 class="cardHeadTitle">
					<svg class="cardHeadIco" viewBox="0 0 24 24" aria-hidden="true">
						<path d="M7 3h7l5 5v12a1 1 0 0 1-1 1H7a1 1 0 0 1-1-1V4a1 1 0 0 1 1-1z"/>
						<path d="M14 3v5h5M9.5 13h6M9.5 17h6"/>
					</svg>
					Профили
				</h2>

				<button class="profileSelect" @click="openProfileSheet" :disabled="loadingProfiles">
					<span class="profileSelectText" :class="{ placeholder: !selectedProfile }">
						{{ loadingProfiles ? 'Загрузка…' : (selectedProfile || (profiles.length ? 'Выберите профиль' : 'Профили не загружены')) }}
					</span>
					<svg class="profileSelectChevron" viewBox="0 0 24 24" aria-hidden="true">
						<path d="M8 9.5l4-4 4 4M8 14.5l4 4 4-4"/>
					</svg>
				</button>

				<div v-if="selectedProfileDetails" class="profileMeta selectedProfileMeta">
					<span v-if="selectedProfileDetails.flag" class="metaFlag">{{ selectedProfileDetails.flag }}</span>
					<span v-if="selectedProfileDetails.pingMs != null" class="metaPing">
						<span class="pingDot" :class="pingClass(selectedProfileDetails.pingMs)"></span>
						{{ selectedProfileDetails.pingMs }} мс
					</span>
					<span v-if="selectedProfileDetails.ip">{{ selectedProfileDetails.ip }}</span>
				</div>

				<div v-if="appOptions.autoBestServer && profiles.length" class="muted" style="margin-top:10px">
					Автовыбор: при подключении выбирается лучший сервер по последней проверке,
					а если он перестанет отвечать — следующий.
				</div>
				<div v-if="!profiles.length && !loadingProfiles" class="muted" style="margin-top:12px">
					Добавьте ключ доступа в настройках и нажмите «Обновить конфиги».
				</div>
				<div v-if="errorText && !profileSheetOpen" class="error">{{ errorText }}</div>
			</div>
		</div>

		<!-- SETTINGS TAB -->
		<div v-else class="page">
			<!-- Settings root: access key + list of sections -->
			<template v-if="!settingsSection">
				<div class="card">
					<div class="card-title">Ключ доступа</div>

					<input
						class="input"
						type="text"
						placeholder="Введите ключ доступа…"
						v-model="accessKey"
						@blur="saveAccessKey"
						@keyup.enter="saveAccessKey"
					/>

					<div class="actions">
						<button class="btn" @click="refreshConfigs" :disabled="loadingConfigs || checkingProfiles">
							{{ loadingConfigs ? 'Обновление…' : 'Обновить конфиги' }}
						</button>
					</div>

					<div v-if="errorText" class="error">{{ errorText }}</div>
				</div>

				<div class="card menuCard">
					<button
						v-for="s in settingsSections"
						:key="s.id"
						class="menuRow"
						@click="openSettingsSection(s.id)"
					>
						<span class="menuIco">{{ s.icon }}</span>
						<span class="menuText">
							<span class="menuTitle">{{ s.title }}</span>
							<span class="menuSub">{{ settingsSummary(s.id) }}</span>
						</span>
						<span class="menuChevron">›</span>
					</button>
				</div>
				<div class="muted versionFooter">ULtunnel {{ update.currentVersion || '—' }}</div>
			</template>

			<!-- Application -->
			<template v-else-if="settingsSection === 'app'">
				<div class="card">
					<div class="card-title">Оформление</div>
					<label class="setting-row">
						<span class="setting-label">Тема</span>
						<select class="select" v-model="appearance">
							<option value="system">Системная</option>
							<option value="light">Светлая</option>
							<option value="dark">Тёмная</option>
						</select>
					</label>
				</div>

				<div class="card">
					<div class="card-title">Запуск</div>

					<label class="row">
						<input
							type="checkbox"
							v-model="autostartEnabled"
							:disabled="autostartLoading"
							@change="saveAutostart"
						/>
						<span>Автозапуск при старте системы</span>
					</label>

					<div class="muted" style="margin-top:6px" v-if="autostartNote">
						{{ autostartNote }}
					</div>

					<label class="row">
						<input type="checkbox" v-model="appOptions.connectOnLaunch" @change="saveAppOptions()"/>
						<span>Подключаться к VPN при запуске приложения</span>
					</label>
				</div>

				<div class="card">
					<div class="card-title">Подключение</div>

					<label class="row">
						<input type="checkbox" v-model="appOptions.autoReconnect" @change="saveAppOptions()"/>
						<span>Автоматически переподключаться при обрыве</span>
					</label>
					<div class="muted optionHint">
						Если ядро VPN упало или сервер перестал отвечать, приложение переподключится само.
					</div>

					<label class="row">
						<input type="checkbox" v-model="appOptions.autoBestServer" @change="saveAppOptions()"/>
						<span>Автовыбор лучшего сервера</span>
					</label>
					<div class="muted optionHint">
						Подключаться к серверу с лучшей оценкой по последней проверке (пинг и скорость)
						и переключаться на следующий, если текущий не отвечает. Ручной выбор сервера выключает автовыбор.
					</div>

					<label class="row">
						<input type="checkbox" v-model="appOptions.notificationsEnabled" @change="saveAppOptions()"/>
						<span>Системные уведомления</span>
					</label>
					<div class="muted optionHint">
						Обрыв и восстановление соединения, смена сервера, подключение из трея.
					</div>
				</div>

				<div class="card">
					<div class="card-title">Подписка</div>
					<label class="row">
						<input type="checkbox" v-model="appOptions.subscriptionAutoUpdate" @change="saveAppOptions()"/>
						<span>Обновлять список серверов в фоне</span>
					</label>
					<div class="setting-row" v-if="appOptions.subscriptionAutoUpdate">
						<span class="setting-label">Интервал</span>
						<select class="select" v-model.number="appOptions.subscriptionUpdateHours" @change="saveAppOptions()">
							<option v-for="h in subscriptionIntervals" :key="h" :value="h">{{ formatHours(h) }}</option>
						</select>
					</div>
					<div class="muted optionHint">
						Если сервер подписки недоступен, используется сохранённый список.
					</div>
				</div>

				<div class="card">
					<div class="card-title">О приложении</div>
					<div class="kv">
						<span class="k">Версия приложения</span>
						<span class="v">{{ update.currentVersion || '—' }}</span>
					</div>
					<div class="kv">
						<span class="k">Версия ядра</span>
						<span class="v">{{ dashboard.coreVersion }}</span>
					</div>

					<template v-if="update.supported">
						<label class="row">
							<input type="checkbox" v-model="appOptions.autoUpdate" @change="saveAppOptions()"/>
							<span>Устанавливать обновления автоматически</span>
						</label>
						<div class="muted optionHint">
							Новая версия скачивается в фоне и ставится, когда VPN выключен и окно не используется.
							Обязательные обновления ставятся сразу, VPN после перезапуска подключится снова.
						</div>

						<div class="actions">
							<button class="btn btn-ghost" @click="checkUpdates" :disabled="update.checking || update.downloading || update.installing">
								{{ update.checking ? 'Проверка…' : 'Проверить обновления' }}
							</button>
							<button
								v-if="update.available"
								class="btn"
								@click="installUpdate"
								:disabled="update.downloading || update.installing || updateBusy"
							>Обновить до {{ update.available.version }}</button>
						</div>
						<div class="muted" style="margin-top:8px">{{ updateStatusText }}</div>
						<div v-if="update.error" class="error">{{ update.error }}</div>
					</template>
				</div>
			</template>

			<!-- Routing -->
			<template v-else-if="settingsSection === 'routing'">
				<div class="card">
					<label class="row">
						<input type="checkbox" v-model="appOptions.bypassLan" @change="saveAppOptions(true)"/>
						<span>Локальная сеть напрямую</span>
					</label>
					<div class="muted optionHint">
						Адреса 192.168.x.x, 10.x.x.x, 172.16–31.x.x и другие частные диапазоны идут мимо VPN,
						чтобы работали принтеры, NAS и роутер.
					</div>
				</div>

				<div class="card">
					<label class="row">
						<input type="checkbox" v-model="split.enabled" @change="saveSplit"/>
						<span>Раздельная маршрутизация</span>
					</label>
				</div>

				<div class="card">
					<div class="card-title">Приложения через прокси</div>
					<div class="splitBlock">
						<div class="row">
							<button class="btn btn-ghost" @click="openAppsPicker('proxyApps')">Выбрать из запущенных
							</button>
						</div>
						<div class="chips">
							<span class="chip" v-for="a in split.proxyApps" :key="a">
								{{ a }} <button class="chipX" @click="removeFrom('proxyApps', a)">×</button>
							</span>
						</div>
						<div class="muted" v-if="!split.proxyApps.length">Список пуст</div>
					</div>
				</div>

				<div class="card">
					<div class="card-title">Домены через прокси</div>
					<div class="splitBlock">
						<div class="row">
							<input
								class="input"
								v-model="newProxyDomain"
								placeholder="например: google.com"
								@keyup.enter="addTo('proxyDomains','newProxyDomain')"
							/>
							<button class="btn" @click="addTo('proxyDomains','newProxyDomain')">Добавить</button>
						</div>
						<div class="chips">
							<span class="chip" v-for="d in split.proxyDomains" :key="d">
								{{ d }} <button class="chipX" @click="removeFrom('proxyDomains', d)">×</button>
							</span>
						</div>
						<div class="muted" v-if="!split.proxyDomains.length">Список пуст</div>
					</div>
				</div>

				<div class="card">
					<div class="card-title">Браузерный прокси</div>
					<label class="row">
						<input
							type="checkbox"
							v-model="socks5Inbound"
							:disabled="!split.enabled"
							@change="saveSocks5Inbound"
						/>
						<span>Включить браузерный прокси</span>
					</label>
					<div class="muted" v-if="!split.enabled" style="margin-top:6px">
						Доступно только при включенной «Раздельной маршрутизации».
					</div>
				</div>

				<div class="card">
					<div class="card-title">Импорт и экспорт</div>
					<div class="muted" style="margin-bottom:12px">
						Раздельная маршрутизация, локальная сеть, браузерный прокси и DNS-серверы в JSON-файле.
					</div>
					<div class="actions">
						<button class="btn btn-ghost" @click="exportRouting" :disabled="routingIoBusy">Экспорт…</button>
						<button class="btn btn-ghost" @click="importRouting" :disabled="routingIoBusy">Импорт…</button>
					</div>
					<div v-if="routingIoNote" :class="routingIoError ? 'error' : 'muted'" style="margin-top:8px">
						{{ routingIoNote }}
					</div>
				</div>
			</template>

			<!-- DNS -->
			<template v-else-if="settingsSection === 'dns'">
				<div class="card">
					<div class="muted" style="margin-bottom:8px">
						Если список пуст, используется DNS из профиля. Первый сервер — основной.
						Форматы: <b>1.1.1.1</b>, <b>tls://dns.google</b>, <b>https://cloudflare-dns.com/dns-query</b>,
						<b>tcp://8.8.8.8</b>.
					</div>
					<div class="row">
						<input
							class="input"
							v-model="newDnsServer"
							placeholder="например: 1.1.1.1 или tls://dns.google"
							@keyup.enter="addDnsServer"
						/>
						<button class="btn" @click="addDnsServer">Добавить</button>
					</div>
					<div class="chips">
						<span class="chip" v-for="d in dnsServers" :key="d">
							{{ d }} <button class="chipX" @click="removeDnsServer(d)">×</button>
						</span>
					</div>
					<div v-if="dnsError" class="error">{{ dnsError }}</div>
				</div>
			</template>

			<!-- Logs -->
			<template v-else-if="settingsSection === 'logs'">
				<div class="card">
					<div class="muted" style="margin-bottom:14px">
						Файл логов приложения откроется в системном просмотрщике.
					</div>
					<button class="btn btn-ghost" @click="openLogs">Открыть логи</button>
					<div v-if="errorText" class="error">{{ errorText }}</div>
				</div>
			</template>
		</div>
	</div>

	<footer class="appFooter">
		<div v-if="activeTab === 'control'" class="dashboardControls">
			<time v-if="isRunning && connectedSinceMs != null" class="vpnDuration" :datetime="'PT' + elapsedSeconds + 'S'" aria-label="Время подключения">
				{{ connectionDuration }}
			</time>

			<button
				class="fab"
				type="button"
				:disabled="vpnBusy || checkingProfiles"
				@click="toggleRun"
				:aria-busy="!!vpnAction"
				:aria-label="vpnButtonLabel"
				:title="vpnButtonLabel"
			>
				<span v-if="vpnAction" class="vpnSpinner" aria-hidden="true"></span>
				<svg v-else class="fabIcon" viewBox="0 0 24 24" aria-hidden="true">
					<rect v-if="vpnActive" x="5" y="5" width="14" height="14" rx="0.5"/>
					<path v-else d="M6 4v16l14-8z"/>
				</svg>
			</button>

			<button
				v-if="isRunning"
				type="button"
				class="connectionsButton"
				:aria-label="'Активные соединения: ' + dashboard.activeConnections"
				title="Активные соединения"
				@click="openConnections"
			>
				{{ dashboard.activeConnections }}
				<svg viewBox="0 0 24 24" aria-hidden="true">
					<path d="M6 16v-5a3 3 0 0 1 6 0v5a3 3 0 0 0 6 0V8M4 16h4v4H4zM16 4h4v4h-4zM17 4V2m2 2V2M5 20v2m2-2v2"/>
				</svg>
			</button>
		</div>

		<nav class="bottom-nav" aria-label="Основная навигация">
			<button
				class="nav-btn"
				type="button"
				:class="{ active: activeTab === 'control' }"
				:aria-current="activeTab === 'control' ? 'page' : undefined"
				@click="activeTab = 'control'"
			>
				<span class="nav-ico">
					<svg viewBox="0 0 24 24" aria-hidden="true">
						<path d="M3 3h8v8H3zm10 0h8v5h-8zM3 13h8v8H3zm10-3h8v11h-8z"/>
					</svg>
				</span>
				<span class="nav-txt">Панель управления</span>
			</button>

			<button
				class="nav-btn"
				type="button"
				:class="{ active: activeTab === 'settings' }"
				:aria-current="activeTab === 'settings' ? 'page' : undefined"
				@click="openSettingsTab"
			>
				<span class="nav-ico">
					<svg viewBox="0 0 24 24" aria-hidden="true">
						<path d="M19.43 12.98a8 8 0 0 0 0-1.96l2.11-1.65-2-3.46-2.49 1a7.7 7.7 0 0 0-1.69-.98L15 3h-6l-.36 2.93c-.6.24-1.17.57-1.69.98l-2.49-1-2 3.46 2.11 1.65a8 8 0 0 0 0 1.96l-2.11 1.65 2 3.46 2.49-1c.52.41 1.09.74 1.69.98L9 21h6l.36-2.93c.6-.24 1.17-.57 1.69-.98l2.49 1 2-3.46zM12 15.5a3.5 3.5 0 1 1 0-7 3.5 3.5 0 0 1 0 7z" fill-rule="evenodd"/>
					</svg>
				</span>
				<span class="nav-txt">Настройки</span>
			</button>
		</nav>
	</footer>

	<!-- Apps Picker Modal -->
	<div v-if="appsModalOpen" class="modalOverlay" @click.self="closeAppsPicker">
		<div class="modal">
			<div class="modalHead">
				<div class="modalTitle">Запущенные приложения</div>
				<button class="btn btn-ghost" @click="closeAppsPicker">✕</button>
			</div>

			<div class="appsMatchMode">
				<label class="setting-label" for="apps-match-mode">Сопоставлять приложение по</label>
				<select id="apps-match-mode" class="select" v-model="appsMatchMode">
					<option value="path">Абсолютному пути</option>
					<option value="name">Имени исполняемого файла</option>
				</select>
			</div>

			<div class="row appsSearchRow">
				<input class="input" v-model="appsSearch" placeholder="Поиск: имя / путь / заголовок окна…"/>
				<button class="btn" @click="refreshRunningApps" :disabled="appsLoading">
					{{ appsLoading ? 'Обновление…' : 'Обновить' }}
				</button>
			</div>

			<div class="appsList">
				<div v-if="appsLoading" class="muted">Загрузка…</div>
				<button
					v-for="a in appsLoading ? [] : filteredRunningApps"
					:key="a.pid + ':' + (a.path || a.name)"
					class="appRow"
					:disabled="!runningAppValue(a) || configuredApps.includes(runningAppValue(a))"
					@click="addRunningApp(a)"
				>
					<div class="appMain">
						<div class="appName">{{ a.name }}</div>
						<div class="appTitle" v-if="a.title">{{ a.title }}</div>
						<div class="appTitle" v-if="configuredApps.includes(runningAppValue(a))">Уже добавлено</div>
					</div>
					<div class="appPath">{{ a.path || '—' }}</div>
				</button>

				<div class="muted" v-if="!appsLoading && !filteredRunningApps.length">
					Ничего не найдено
				</div>
			</div>

			<div class="modalHint muted">
				<template v-if="appsMatchMode === 'path'">
					Будет создано правило <b>process_path</b> с абсолютным путём к исполняемому файлу.
				</template>
				<template v-else>
					Будет создано правило <b>process_name</b> с именем исполняемого файла.
				</template>
			</div>
		</div>
	</div>


	<!-- Active connections modal -->
	<div v-if="connectionsOpen" class="modalOverlay" @click.self="closeConnections">
		<div class="modal">
			<div class="modalHead">
				<div class="modalTitle">Активные соединения · {{ connections.length }}</div>
				<button class="btn btn-ghost" @click="closeConnections">✕</button>
			</div>

			<div class="row appsSearchRow">
				<input class="input" v-model="connectionsSearch" placeholder="Поиск: домен / IP / процесс / маршрут…"/>
				<button class="btn btn-ghost" @click="closeAllConnections" :disabled="!connections.length">Закрыть все</button>
			</div>

			<div v-if="connectionsError" class="error">{{ connectionsError }}</div>

			<div class="appsList">
				<div v-for="c in filteredConnections" :key="c.id" class="connRow">
					<div class="connMain">
						<div class="connHost">{{ c.host }}<span class="metaDim">:{{ c.port }}</span></div>
						<div class="connMeta">
							<span class="connBadge" :class="c.outbound === split.proxyOutbound || c.outbound === 'proxy' ? 'viaProxy' : 'viaDirect'">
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
							class="linkBtn"
							@click="addConnectionDomain(c)"
							title="Добавить домен в «Домены через прокси»"
						>+ в прокси</button>
						<button class="chipX" @click="closeConnection(c.id)" title="Закрыть соединение">×</button>
					</div>
				</div>

				<div class="muted" v-if="!filteredConnections.length">
					{{ connectionsLoaded ? 'Нет соединений' : 'Загрузка…' }}
				</div>
			</div>

			<div class="modalHint muted">
				Метка показывает, куда идёт соединение: <b>proxy</b> — через VPN, <b>direct</b> — напрямую.
			</div>
		</div>
	</div>

	<!-- Profiles bottom sheet -->
	<Transition name="sheet">
		<div v-if="profileSheetOpen" class="sheetOverlay" @click.self="closeProfileSheet">
			<div class="sheet" role="dialog" aria-label="Профили">
				<div class="sheetGrabber" @click="closeProfileSheet"></div>

				<div class="sheetHead">
					<div class="sheetTitle">Профили</div>
					<div class="sheetActions">
						<template v-if="checkingProfiles">
							<span class="sheetProgress">Проверка {{ profileCheckProgress }} / {{ profileCheckTotal || profiles.length }}</span>
							<button class="linkBtn" @click="cancelMeasurement">Остановить</button>
						</template>
						<template v-else>
							<button class="linkBtn" @click="checkProfiles(false)" :disabled="checkDisabled">
								<svg class="linkBtnIco" viewBox="0 0 24 24" aria-hidden="true">
									<path d="M2.5 9a14 14 0 0 1 19 0M5.5 12.5a9.5 9.5 0 0 1 13 0M8.8 16a5 5 0 0 1 6.4 0"/>
									<circle cx="12" cy="19.3" r="1.2"/>
								</svg>
								Проверить
							</button>
							<button class="linkBtn" @click="checkProfiles(true)" :disabled="checkDisabled">
								<svg class="linkBtnIco" viewBox="0 0 24 24" aria-hidden="true">
									<path d="M4 16a8 8 0 1 1 16 0M12 16l4-5"/>
								</svg>
								Скорость
							</button>
						</template>
					</div>
				</div>

				<div v-if="errorText" class="error sheetError">{{ errorText }}</div>

				<div class="sheetList">
					<button
						v-for="p in profileItems"
						:key="p.name"
						class="profileItem"
						:class="['state-' + p.state, { selected: p.name === selectedProfile }]"
						:disabled="checkingProfiles"
						@click="chooseProfile(p.name)"
					>
						<span class="profileItemBody">
							<span class="profileItemName">{{ p.name }}</span>

							<span v-if="p.state === 'ok'" class="profileMeta">
								<span v-if="p.flag" class="metaFlag">{{ p.flag }}</span>
								<span v-if="p.pingMs !== null" class="metaPing">
									<span class="pingDot" :class="pingClass(p.pingMs)"></span>{{ p.pingMs }} мс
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
								<span class="metaDim">Ожидает очереди</span>
							</span>
						</span>

						<svg v-if="p.name === selectedProfile" class="profileCheckMark" viewBox="0 0 24 24" aria-hidden="true">
							<path d="M5 12.5l4.5 4.5L19 7.5"/>
						</svg>
					</button>

					<div v-if="!profiles.length" class="muted sheetEmpty">
						Профили не загружены. Нажмите «Обновить конфиги» в настройках.
					</div>
				</div>
			</div>
		</div>
	</Transition>

</template>

<script lang="ts">
import { rankProfiles, serverScore, loadMeasurements, mergeMeasurement as mergeStoredMeasurement } from './serverRating.js'
import {defineComponent} from 'vue'
import {invoke, isTauri} from '@tauri-apps/api/core'
import {getCurrentWindow} from '@tauri-apps/api/window'
import {listen, type UnlistenFn} from '@tauri-apps/api/event'

type Appearance = 'system' | 'light' | 'dark'
const appearanceKey = 'appearance'
const systemAppearance = window.matchMedia('(prefers-color-scheme: dark)')

function readAppearance(): Appearance {
	try {
		const saved = localStorage.getItem(appearanceKey)
		if (saved === 'light' || saved === 'dark' || saved === 'system') return saved
	} catch { /* Storage may be unavailable. */ }
	return 'dark'
}

const vpnActionLabels = {
	starting: 'Запуск VPN…',
	stopping: 'Остановка VPN…',
	restarting: 'Перезапуск VPN…',
}

type SplitListKey = "bypassApps" | "proxyApps" | "bypassDomains" | "proxyDomains";
type InputKey = "newBypassApp" | "newProxyApp" | "newBypassDomain" | "newProxyDomain";

type TrafficPoint = {
	up: number
	down: number
}

type DashboardStats = {
	upBps: number
	downBps: number
	uploadTotal?: number
	downloadTotal?: number
	activeConnections?: number
	coreVersion?: string | null
}

type AppOptions = {
	autoReconnect: boolean
	autoBestServer: boolean
	connectOnLaunch: boolean
	notificationsEnabled: boolean
	subscriptionAutoUpdate: boolean
	subscriptionUpdateHours: number
	bypassLan: boolean
	autoUpdate: boolean
}

type VpnStatus = {
	running: boolean
	connectedSinceMs?: number | null
	reconnecting: boolean
	profile?: string | null
	message?: string | null
}

type ConnectionView = {
	id: string
	host: string
	port: string
	destinationIp: string
	network: string
	process: string
	outbound: string
	rule: string
	upload: number
	download: number
	start: string
}

type ReleaseInfo = {
	version: string
	fileName?: string | null
	sizeBytes?: number | null
	sha256?: string | null
	releaseNotes?: string | null
	mandatory: boolean
	publishedAt?: string | null
}

type UpdateState = {
	currentVersion: string
	supported: boolean
	checking: boolean
	lastCheckedAt?: number | null
	available?: ReleaseInfo | null
	downloading: boolean
	downloadedBytes: number
	totalBytes?: number | null
	ready: boolean
	installing: boolean
	error?: string | null
}

function defaultUpdateState(): UpdateState {
	return {
		currentVersion: '',
		supported: false,
		checking: false,
		lastCheckedAt: null,
		available: null,
		downloading: false,
		downloadedBytes: 0,
		totalBytes: null,
		ready: false,
		installing: false,
		error: null,
	}
}

function readDismissedUpdate(): string {
	try { return localStorage.getItem('updateDismissedVersion') || '' } catch { return '' }
}

type ConnectionsSnapshot = {
	uploadTotal: number
	downloadTotal: number
	connections: ConnectionView[]
}

function defaultAppOptions(): AppOptions {
	return {
		autoReconnect: true,
		autoBestServer: false,
		connectOnLaunch: false,
		notificationsEnabled: true,
		subscriptionAutoUpdate: true,
		subscriptionUpdateHours: 6,
		bypassLan: true,
		autoUpdate: true,
	}
}

function isIpAddress(host: string): boolean {
	return /^\d{1,3}(\.\d{1,3}){3}$/.test(host) || host.includes(':')
}

type SplitRoutingSettings = {
	enabled: boolean
	bypassApps: string[]
	proxyApps: string[]
	bypassDomains: string[]
	proxyDomains: string[]
	proxyOutbound: string
	directOutbound: string
}

type RunningApp = {
	pid: number
	name: string
	path?: string | null
	title?: string | null
}

type AppMatchMode = 'path' | 'name'

type SettingsSectionId = 'app' | 'routing' | 'dns' | 'logs'

const SETTINGS_SECTIONS: { id: SettingsSectionId; title: string; icon: string }[] = [
	{id: 'app', title: 'Приложение', icon: '⚙'},
	{id: 'routing', title: 'Маршрутизация', icon: '⇄'},
	{id: 'dns', title: 'DNS серверы', icon: '◎'},
	{id: 'logs', title: 'Логи', icon: '☰'},
]

type ProfileCheckStatus = 'pending' | 'checking' | 'success' | 'fail'

type ProfileCheckResult = {
	name: string
	ok: boolean
	ip?: string | null
	error?: string | null
    pingMs?: number | null
    jitterMs?: number | null
    connectMs?: number | null
    downloadMbps?: number | null
    uploadMbps?: number | null
    speedError?: string | null
    speedMeasuredAt?: number | null
    measuredAt?: number | null
    country?: string | null
    city?: string | null
	status?: ProfileCheckStatus
}

type ProfileItemView = {
	name: string
	state: 'none' | 'pending' | 'checking' | 'ok' | 'fail'
	flag: string
	pingMs: number | null
	down: number | null
	up: number | null
	note: string
}

function countryFlag(code?: string | null): string {
	if (!code || !/^[A-Za-z]{2}$/.test(code)) return ''
	return String.fromCodePoint(...code.toUpperCase().split('').map(c => 0x1f1e6 + c.charCodeAt(0) - 65))
}

function formatMbps(v?: number | null): number | null {
	if (v == null || !Number.isFinite(v)) return null
	return v >= 10 ? Math.round(v) : Math.round(v * 10) / 10
}

type ProfileCheckProgressEvent = {
	name: string
	index: number
	total: number
	status: 'checking' | 'success' | 'fail' | 'finished'
	ip?: string | null
	error?: string | null
}

function defaultSplit(): SplitRoutingSettings {
	return {
		enabled: false,
		bypassApps: [],
		proxyApps: [],
		bypassDomains: [],
		proxyDomains: [],
		proxyOutbound: "proxy",
		directOutbound: "direct",
	}
}

const trafficHistoryLimit = 30

function trafficPath(values: number[]): string {
	const width = 300
	const baseline = 44
	if (!values.length) return `M0 ${baseline}H${width}`

	const scale = Math.max(1, ...values)
	const step = width / (trafficHistoryLimit - 1)
	const offset = trafficHistoryLimit - values.length
	const points = values.map((value, index) => {
		const x = step * (offset + index)
		const y = baseline - 40 * value / scale
		return `${x.toFixed(2)} ${y.toFixed(2)}`
	}).join('L')
	return offset ? `M0 ${baseline}H${(step * offset).toFixed(2)}L${points}` : `M${points}`
}

export default defineComponent({
	name: 'App',

	data: () => ({
		appearance: readAppearance(),
		activeTab: 'control' as 'control' | 'settings',
		settingsSection: null as SettingsSectionId | null,
		settingsSections: SETTINGS_SECTIONS,
		profileSheetOpen: false,
		// «сейчас» для подписей «N мин.»; обновляется таймером статистики

		isRunning: false,
		// идёт автопереподключение (сообщает бэкенд событием vpn-status)
		vpnReconnecting: false,
		vpnMessage: '' as string,
		appOptions: defaultAppOptions(),
		subscriptionIntervals: [1, 3, 6, 12, 24],
		lastRankingKey: null as string | null,
		appUnlisteners: [] as UnlistenFn[],

		connectionsOpen: false,
		connectionsLoaded: false,
		connectionsLoading: false,
		connections: [] as ConnectionView[],
		connectionsSearch: '' as string,
		connectionsError: '' as string,
		connectionsTimer: null as number | null,

		update: defaultUpdateState(),
		updateBusy: false,
		updateDismissedVersion: readDismissedUpdate(),

		routingIoBusy: false,
		routingIoNote: '' as string,
		routingIoError: false,
		// true, пока выполняется singbox_start_platform/singbox_stop_platform —
		// блокирует повторный клик, который иначе запускал бы второй процесс sing-box.
		vpnBusy: false,
		vpnAction: null as keyof typeof vpnActionLabels | null,

		dashboard: {
			upBps: 0,
			downBps: 0,
			uploadTotal: 0,
			downloadTotal: 0,
			activeConnections: 0,
			coreVersion: '—',
		} as Required<DashboardStats>,

		trafficHistory: [] as TrafficPoint[],
		statsTimer: null as number | null,
		statsLoading: false,
		statsError: '',
		connectedSinceMs: null as number | null,
		vpnClock: Date.now(),

		profiles: [] as string[],
		selectedProfile: '' as string,

		accessKey: '' as string,

		loadingProfiles: false,
		loadingConfigs: false,
		checkingProfiles: false,
        measuringFull: false,
        measurementCancelling: false,
        measurementsBeforeRun: [] as ProfileCheckResult[],
		profileCheckCurrent: '' as string,
		profileCheckProgress: 0,
		profileCheckTotal: 0,
		profileCheckResults: loadMeasurements() as ProfileCheckResult[],
        speedProgress: {} as Record<string, string>,
        measurementUnlisteners: [] as UnlistenFn[],
		profileCheckUnlisten: null as UnlistenFn | null,
		errorText: '' as string,

		// settings UI (пока просто UI, можно потом сохранять)
		showSpeed: 'on',
		autoUpdate: 'on',
		memLimit: 'on',

		coreVersion: '—',
		coreDataSize: '0 B',

		split: defaultSplit(),
		newBypassApp: "" as string,
		newProxyApp: "" as string,
		newBypassDomain: "" as string,
		newProxyDomain: "" as string,

		runningApps: [] as RunningApp[],
		appsLoading: false,
		appsModalOpen: false,
		appsModalTarget: null as null | SplitListKey, // куда добавляем: bypassApps или proxyApps
		appsSearch: "" as string,
		appsMatchMode: "path" as AppMatchMode,

		socks5Inbound: false,

		dnsServers: [] as string[],
		newDnsServer: "" as string,
		dnsError: "" as string,

		autostartEnabled: false,
		autostartOsEnabled: false,
		autostartLoading: false,
		autostartNote: '' as string,
	}),

	async created() {
		await this.registerProfileCheckEvents()
		await this.registerVpnEvents()
		await this.bootstrap()
		await this.loadAppOptions()
		await this.loadUpdateState()
		// не ждём: UI уже работает со списком из кеша, свежий подменит его по готовности
		void this.autoRefreshConfigs()
		await this.loadSplit()
		await this.loadSocks5Inbound()
		await this.loadDnsServers()
		await this.loadAutostart()
		this.startStatsPolling()
	},

	mounted() {
		// не в created(): там цепочка await, и упавшая загрузка не дала бы повесить обработчик
		window.addEventListener('keydown', this.onGlobalKeydown)
		systemAppearance.addEventListener('change', this.applyAppearance)
	},

	beforeUnmount() {
		this.stopStatsPolling()
		this.stopConnectionsPolling()
		this.appUnlisteners.forEach(unlisten => unlisten())
		window.removeEventListener('keydown', this.onGlobalKeydown)
		systemAppearance.removeEventListener('change', this.applyAppearance)
        this.measurementUnlisteners.forEach(unlisten => unlisten())
		if (this.profileCheckUnlisten) {
			this.profileCheckUnlisten()
			this.profileCheckUnlisten = null
		}
	},

	methods: {
		applyAppearance() {
			document.documentElement.dataset.appearance = this.appearance === 'system'
				? (systemAppearance.matches ? 'dark' : 'light')
				: this.appearance
		},

		openProfileSheet() {
			this.profileSheetOpen = true
		},

		closeProfileSheet() {
			this.profileSheetOpen = false
		},

		async chooseProfile(name: string) {
			if (this.checkingProfiles || this.vpnBusy) return
			this.vpnBusy = true
			this.errorText = ''
			try {
				if (await invoke<boolean>('vpn_select_profile', {profile: name})) {
					this.selectedProfile = name
					this.closeProfileSheet()
				}
			} catch (error) {
				this.errorText = String(error)
			} finally {
				this.vpnBusy = false
			}
		},

		closeDashboardMenu() {
			const menu = this.$refs.dashboardMenu as HTMLDetailsElement | undefined
			if (menu?.open) {
				menu.open = false
				menu.querySelector('summary')?.focus()
			}
		},

		onDashboardMenuFocusOut(event: FocusEvent) {
			const menu = event.currentTarget as HTMLDetailsElement
			if (!menu.contains(event.relatedTarget as Node | null)) menu.open = false
		},

		onGlobalKeydown(e: KeyboardEvent) {
			if (e.key !== 'Escape') return
			if (this.connectionsOpen) this.closeConnections()
			else if (this.appsModalOpen) this.closeAppsPicker()
			else if (this.profileSheetOpen) this.closeProfileSheet()
			else this.closeDashboardMenu()
		},

		pingClass(ms: number): string {
			if (ms < 120) return 'good'
			if (ms < 300) return 'mid'
			return 'bad'
		},

		openSettingsTab() {
			// Повторный клик по «Настройкам» (и переход с другой вкладки) возвращает к списку разделов.
			this.activeTab = 'settings'
			this.openSettingsSection(null)
		},

		openSettingsSection(id: SettingsSectionId | null) {
			this.settingsSection = id
			this.errorText = ''
			const root = this.$refs.appRoot as HTMLElement | undefined
			if (root) root.scrollTop = 0
		},

		settingsSummary(id: SettingsSectionId): string {
			switch (id) {
				case 'app': {
					const parts = [`Версия ${this.update.currentVersion || '—'}`, `автозапуск: ${this.autostartEnabled ? 'вкл' : 'выкл'}`]
					if (this.update.available) parts.push(`доступна ${this.update.available.version}`)
					if (this.appOptions.autoReconnect) parts.push('автопереподключение')
					if (this.appOptions.autoBestServer) parts.push('автовыбор сервера')
					return parts.join(' · ')
				}
				case 'routing': {
					const lan = this.appOptions.bypassLan ? ' · LAN напрямую' : ''
					if (!this.split.enabled) return 'Раздельная маршрутизация выключена' + lan
					const apps = this.split.proxyApps.length
					const domains = this.split.proxyDomains.length
					return `Включена · приложений: ${apps}, доменов: ${domains}` + lan
				}
				case 'dns':
					return this.dnsServers.length
						? `Серверов: ${this.dnsServers.length} · основной ${this.dnsServers[0]}`
						: 'Из профиля'
				case 'logs':
					return 'Файл логов приложения'
			}
		},

        mergeMeasurement(result: ProfileCheckResult, preserveSpeed: boolean): ProfileCheckResult {
            if (this.measurementCancelling && result.error?.includes('прерван')) {
                return this.measurementsBeforeRun.find(r => r.name === result.name) || {name: result.name, ok: false, status: 'pending'}
            }
            return mergeStoredMeasurement(result, this.getProfileCheckResult(result.name), preserveSpeed)
        },
        async cancelMeasurement() { this.measurementCancelling = true; await invoke('cancel_profile_measurement') },
        persistMeasurements() {
            try { localStorage.setItem('serverMeasurements', JSON.stringify(this.profileCheckResults.filter(r => r.status === 'success' || r.status === 'fail'))) } catch { /* Storage may be unavailable. */ }
        },
		async registerProfileCheckEvents() {
            this.measurementUnlisteners.push(await listen<ProfileCheckResult>('server-measurement', event => {
                this.upsertProfileCheckResult(this.mergeMeasurement(event.payload, !this.measuringFull || !event.payload.speedMeasuredAt))
                if (this.measuringFull && event.payload.ok && !event.payload.speedMeasuredAt) {
                    this.speedProgress[event.payload.name] = 'Ожидание замера скорости…'
                } else { delete this.speedProgress[event.payload.name] }
                this.persistMeasurements()
            }))
            this.measurementUnlisteners.push(await listen<{name: string, phase: string, liveMbps: number}>('server-speed-progress', event => {
                const p = event.payload
                this.speedProgress[p.name] = `${p.phase === 'download' ? '↓' : '↑'} ${p.liveMbps.toFixed(1)} Мбит/с…`
            }))
			if (this.profileCheckUnlisten) return

			this.profileCheckUnlisten = await listen<ProfileCheckProgressEvent>('profile-check-progress', (event) => {
				const payload = event.payload
				if (!payload) return

				this.profileCheckTotal = Number(payload.total || this.profileCheckTotal || this.profiles.length || 0)
				this.profileCheckProgress = Number(payload.index || this.profileCheckProgress || 0)

				if (payload.status === 'finished') {
					this.profileCheckCurrent = ''
					this.profileCheckProgress = this.profileCheckTotal
					return
				}

				this.profileCheckCurrent = payload.name
				if (payload.status !== 'checking' && this.getProfileCheckResult(payload.name).measuredAt) return
				this.upsertProfileCheckResult({
					name: payload.name,
					ok: payload.status === 'success',
					ip: payload.ip ?? null,
					error: payload.error ?? null,
					status: payload.status === 'checking' ? 'checking' : (payload.status === 'success' ? 'success' : 'fail'),
				})
			})
		},

		upsertProfileCheckResult(result: ProfileCheckResult) {
			const idx = this.profileCheckResults.findIndex(x => x.name === result.name)
			if (idx >= 0) {
				this.profileCheckResults.splice(idx, 1, {...this.profileCheckResults[idx], ...result})
			} else {
				this.profileCheckResults.push(result)
			}
		},

		getProfileCheckResult(name: string): ProfileCheckResult {
			return this.profileCheckResults.find(x => x.name === name) || {
				name,
				ok: false,
				ip: null,
				error: null,
				status: 'pending',
			}
		},

		shouldShowProfileCheckState(name: string): boolean {
			return this.checkingProfiles || this.profileCheckResults.some(x => x.name === name && x.status !== 'pending')
		},

		async bootstrap() {
			try {
				this.errorText = ''
				this.loadingProfiles = true

				// состояние
				this.isRunning = await invoke<boolean>('get_state')

				// ключ
				this.accessKey = await invoke<string>('get_access_key')

				// профили из локального кеша (если ты сделал сохранение configs.json)
				const list = await invoke<string[]>('get_profiles')
				this.profiles = Array.isArray(list) ? list : []

				// выбранный профиль
				const selected = await invoke<string | null>('get_selected_profile')
				if (selected) this.selectedProfile = selected

			} catch (e: any) {
				this.errorText = String(e)
			} finally {
				this.loadingProfiles = false
			}
		},

		async toggleRun() {
			if (this.vpnBusy || this.checkingProfiles) return
			this.vpnBusy = true
			try {
				this.errorText = ''
				if (this.vpnActive) {
					this.vpnAction = 'stopping'
					await invoke('vpn_disconnect')
					this.isRunning = false
					this.vpnReconnecting = false
					this.connectedSinceMs = null
					this.resetDashboardTraffic()
					return
				}
				if (!this.selectedProfile && !(this.appOptions.autoBestServer && this.profiles.length)) {
					this.errorText = 'Выберите профиль'
					return
				}
				this.vpnAction = 'starting'
				const profile = await invoke<string>('vpn_connect')
				if (profile) this.selectedProfile = profile
				this.isRunning = true
				void this.loadDashboardStats()
			} catch (e: any) {
				this.errorText = String(e)
				this.isRunning = await invoke<boolean>('get_state').catch(() => false)
			} finally {
				this.vpnAction = null
				this.vpnBusy = false
			}
		},

		async saveAccessKey() {
			try {
				this.errorText = ''
				const key = (this.accessKey || '').trim()
				await invoke('set_access_key', {key})
			} catch (e: any) {
				this.errorText = String(e)
			}
		},

		async applyLoadedProfiles(list: string[]) {
			this.profiles = Array.isArray(list) ? list : []

			// если раньше выбранный профиль отсутствует — сбросим
			if (this.selectedProfile && !this.profiles.includes(this.selectedProfile)) {
				this.selectedProfile = ''
				await invoke('set_selected_profile', {profile: ''}).catch(() => {
				})
			}
		},

		// Фоновое обновление конфигов при запуске: список из кеша уже показан,
		// при ошибке (нет сети, сервер недоступен) молча остаёмся на нём.
		async autoRefreshConfigs() {
			if (!(this.accessKey || '').trim() || this.loadingConfigs) return
			this.loadingConfigs = true
			try {
				const list = await invoke<string[]>('load_configs')
				await this.applyLoadedProfiles(list)
			} catch (e: any) {
				console.warn('Автообновление конфигов не удалось:', e)
			} finally {
				this.loadingConfigs = false
			}
		},

		async refreshConfigs() {
			try {
				this.errorText = ''
				this.loadingConfigs = true

				// Сохраним ключ перед загрузкой
				await this.saveAccessKey()

				const list = await invoke<string[]>('load_configs')
				await this.applyLoadedProfiles(list)

				// вернём на вкладку управления
				this.activeTab = 'control'
			} catch (e: any) {
				this.errorText = String(e)
			} finally {
				this.loadingConfigs = false
			}
		},

		async checkProfiles(full = false) {
			if (this.checkingProfiles || this.vpnBusy || this.vpnReconnecting) return
			try {
				this.errorText = ''
				this.checkingProfiles = true
                this.measuringFull = full
                this.measurementCancelling = false
                this.measurementsBeforeRun = [...this.profileCheckResults]
				this.profileCheckCurrent = ''
				this.profileCheckProgress = 0
				this.profileCheckTotal = this.profiles.length
				this.speedProgress = {}
				this.profileCheckResults = this.profiles.map(name => ({
                    ...this.getProfileCheckResult(name),
					name,
					ok: false,
					ip: null,
					error: null,
					status: 'pending' as ProfileCheckStatus,
				}))

				const wasRunning = this.isRunning
				this.isRunning = false
				this.resetDashboardTraffic()

				const results = await invoke<ProfileCheckResult[]>('check_profiles', {full})
				if (Array.isArray(results)) {
                    this.profileCheckResults = results.map(r => this.mergeMeasurement(r, !full || !r.speedMeasuredAt)).filter(r => r.status !== 'pending')
				}
                this.persistMeasurements()
				this.profileCheckCurrent = ''
				this.profileCheckProgress = this.profileCheckTotal || this.profileCheckResults.length
				this.isRunning = await invoke<boolean>('get_state').catch(() => wasRunning)
			} catch (e: any) {
				this.errorText = String(e)
				this.isRunning = await invoke<boolean>('get_state').catch(() => false)
			} finally {
				this.checkingProfiles = false
                this.speedProgress = {}
				this.pushProfileRanking()
			}
		},

		async openLogs() {
			this.errorText = ''
			try {
				await invoke('open_logs')
			} catch (e: any) {
				this.errorText = String(e)
			}
		},
		async loadSplit(): Promise<void> {
			this.split = (await invoke<SplitRoutingSettings>("get_split_routing")) ?? defaultSplit();
		},

		async saveSplit(): Promise<void> {
			await invoke("set_split_routing", {split: this.split})
			// применить сразу
			await this.restartVpnToApply()
		},

		// Перезапуск VPN, чтобы применить изменённые настройки. Ошибку запуска
		// (например, конфиг не прошёл sing-box check) показываем, а не теряем.
		async restartVpnToApply(): Promise<void> {
			if (!this.isRunning || this.vpnBusy) return
			this.vpnBusy = true
			try {
				this.vpnAction = 'restarting'
				await invoke("vpn_restart")
				this.isRunning = true
			} catch (e: any) {
				this.errorText = String(e)
				this.isRunning = await invoke<boolean>('get_state').catch(() => false)
			} finally {
				this.vpnAction = null
				this.vpnBusy = false
			}
		},

		addTo(listName: SplitListKey, valueField: InputKey): void {
			const v = (this[valueField] || "").trim();
			if (!v) {
				return;
			}
			if (!this.split[listName].includes(v)) {
				this.split[listName].push(v);
			}
			this[valueField] = "";
			void this.saveSplit();
		},

		removeFrom(listName: SplitListKey, item: string): void {
			this.split[listName] = this.split[listName].filter((x) => x !== item);
			void this.saveSplit();
		},

		async saveSettings() {
			await invoke("set_access_key", {key: this.accessKey})
			await invoke("set_split_routing", {split: this.split})
			alert("Настройки сохранены")
		},

		async loadUpdateState() {
			try {
				this.update = {...defaultUpdateState(), ...(await invoke<UpdateState>('get_update_state'))}
			} catch (e: any) {
				console.warn('Состояние обновлений недоступно:', e)
			}
		},

		async checkUpdates() {
			try {
				this.update = {...defaultUpdateState(), ...(await invoke<UpdateState>('check_for_updates'))}
			} catch (e: any) {
				// ошибка уже пришла событием update-state
				console.warn('Проверка обновлений не удалась:', e)
			}
		},

		async installUpdate() {
			if (this.updateBusy) return
			this.updateBusy = true
			try {
				// при успехе приложение закроется и перезапустится установщиком
				await invoke('install_update')
			} catch (e: any) {
				this.update.error = String(e)
			} finally {
				this.updateBusy = false
			}
		},

		dismissUpdate() {
			const v = this.update.available?.version || ''
			this.updateDismissedVersion = v
			try { localStorage.setItem('updateDismissedVersion', v) } catch { /* storage may be unavailable */ }
		},

		openPrivacy() {
			// UI-заглушка
			this.errorText = 'Политика конфиденциальности: пока не реализовано'
		},

		openAbout() {
			// UI-заглушка
			this.errorText = 'О приложении: пока не реализовано'
		},

		async openAppsPicker(target: SplitListKey) {
			this.appsModalTarget = target
			this.appsModalOpen = true
			this.appsSearch = ""

			// грузим при открытии
			if (!this.runningApps.length) {
				await this.refreshRunningApps()
			}
		},

		async refreshRunningApps() {
			try {
				this.appsLoading = true
				this.runningApps = await invoke<RunningApp[]>("list_running_apps")
			} finally {
				this.appsLoading = false
			}
		},

		closeAppsPicker() {
			this.appsModalOpen = false
			this.appsModalTarget = null
		},

		runningAppValue(app: RunningApp): string {
			return (this.appsMatchMode === 'path' ? app.path : app.name)?.trim() ?? ''
		},

		addRunningApp(app: RunningApp) {
			if (!this.appsModalTarget) return

			const value = this.runningAppValue(app)

			if (!value) return

			if (!this.split[this.appsModalTarget].includes(value)) {
				this.split[this.appsModalTarget].push(value)
				void this.saveSplit()
			}
		},

		async loadDnsServers(): Promise<void> {
			try {
				this.dnsServers = await invoke<string[]>("get_dns_servers")
			} catch (e: any) {
				this.dnsError = String(e)
			}
		},

		async saveDnsServers(next: string[]): Promise<boolean> {
			this.dnsError = ""
			try {
				await invoke("set_dns_servers", {servers: next})
			} catch (e: any) {
				this.dnsError = String(e)
				return false
			}
			this.dnsServers = next

			// применить сразу
			await this.restartVpnToApply()
			return true
		},

		async addDnsServer(): Promise<void> {
			const v = (this.newDnsServer || "").trim()
			if (!v || this.dnsServers.includes(v)) {
				this.newDnsServer = ""
				return
			}
			if (await this.saveDnsServers([...this.dnsServers, v])) {
				this.newDnsServer = ""
			}
		},

		async removeDnsServer(item: string): Promise<void> {
			await this.saveDnsServers(this.dnsServers.filter((x) => x !== item))
		},

		async loadSocks5Inbound(): Promise<void> {
			this.socks5Inbound = await invoke<boolean>("get_socks5_inbound")
		},

		async saveSocks5Inbound(): Promise<void> {
			await invoke("set_socks5_inbound", {enabled: this.socks5Inbound})

			// применить сразу
			await this.restartVpnToApply()
		},

		async loadAutostart() {
			this.autostartNote = ''
			this.autostartLoading = true
			try {
				const st = await invoke<{ desired: boolean; enabled: boolean }>('get_autostart_status')
				const desired = !!st?.desired
				const enabled = !!st?.enabled
				this.autostartEnabled = enabled
				this.autostartOsEnabled = enabled
				if (enabled !== desired) {
					this.autostartNote = desired
						? 'Автозапуск сохранён как включённый, но в системе сейчас выключен.'
						: 'Автозапуск сохранён как выключенный, но в системе сейчас включён.'
				} else {
					this.autostartNote = enabled ? 'В системе: включено.' : 'В системе: выключено.'
				}
			} catch (e: any) {
				this.autostartNote = String(e)
			} finally {
				this.autostartLoading = false
			}
		},

		async saveAutostart() {
			this.autostartNote = ''
			this.autostartLoading = true
			try {
				await invoke<void>('set_autostart_enabled', {enabled: this.autostartEnabled})
				await this.loadAutostart()
			} catch (e: any) {
				this.autostartNote = String(e)
			} finally {
				this.autostartLoading = false
			}
		},

		resetDashboardTraffic() {
			this.trafficHistory = []
			this.dashboard.upBps = 0
			this.dashboard.downBps = 0
			this.dashboard.uploadTotal = 0
			this.dashboard.downloadTotal = 0
			this.dashboard.activeConnections = 0
			this.statsError = ''
		},

		async loadDashboardStats() {
			if (!this.isRunning || this.statsLoading) return
			const history = this.trafficHistory
			this.statsLoading = true
			try {
				const stats = await invoke<DashboardStats>('get_dashboard_stats')
				if (!this.isRunning || history !== this.trafficHistory) return

				this.dashboard.upBps = Math.max(0, Number(stats?.upBps) || 0)
				this.dashboard.downBps = Math.max(0, Number(stats?.downBps) || 0)
				this.dashboard.uploadTotal = Number(stats?.uploadTotal) || 0
				this.dashboard.downloadTotal = Number(stats?.downloadTotal) || 0
				this.dashboard.activeConnections = Number(stats?.activeConnections) || 0
				this.dashboard.coreVersion = stats?.coreVersion || '—'
				this.statsError = ''

				history.push({up: this.dashboard.upBps, down: this.dashboard.downBps})
				if (history.length > trafficHistoryLimit) history.shift()
			} catch (error) {
				if (this.isRunning && history === this.trafficHistory) {
					this.dashboard.upBps = 0
					this.dashboard.downBps = 0
					this.statsError = 'Статистика недоступна: ' + String(error)
				}
			} finally {
				this.statsLoading = false
			}
		},

		startStatsPolling() {
			this.stopStatsPolling()
			void this.loadDashboardStats()

			this.statsTimer = window.setInterval(() => {
				if (this.isRunning) {
					this.vpnClock = Date.now()
					void this.loadDashboardStats()
				}
			}, 1000)
		},

		stopStatsPolling() {
			if (this.statsTimer !== null) {
				clearInterval(this.statsTimer)
				this.statsTimer = null
			}
		},

		applyVpnStatus(status: VpnStatus) {
			const now = Date.now()
			const started = status.running ? status.connectedSinceMs ?? this.connectedSinceMs ?? now : null
			if (this.isRunning !== status.running || this.connectedSinceMs !== started) this.resetDashboardTraffic()
			this.isRunning = status.running
			this.connectedSinceMs = started
			this.vpnClock = now
			this.vpnReconnecting = status.reconnecting
			this.vpnMessage = status.reconnecting ? status.message || '' : ''
			if (status.profile) this.selectedProfile = status.profile
			if (!status.running && !status.reconnecting && status.message && !this.vpnBusy) {
				this.errorText = status.message
			}
		},

		async registerVpnEvents() {
			this.appUnlisteners.push(await listen<VpnStatus>('vpn-status', event => {
				if (event.payload) this.applyVpnStatus(event.payload)
			}))
			this.appUnlisteners.push(await listen<string>('profile-selected', event => {
				if (event.payload) this.selectedProfile = event.payload
			}))
			this.appUnlisteners.push(await listen<string[]>('profiles-updated', event => {
				void this.applyLoadedProfiles(event.payload)
			}))
			this.appUnlisteners.push(await listen<UpdateState>('update-state', event => {
				if (event.payload) this.update = {...defaultUpdateState(), ...event.payload}
			}))
			this.appUnlisteners.push(await listen<AppOptions>('app-options-changed', event => {
				if (event.payload) this.appOptions = {...defaultAppOptions(), ...event.payload}
			}))
		},

		async loadAppOptions() {
			try {
				const opts = await invoke<AppOptions>('get_app_options')
				this.appOptions = {...defaultAppOptions(), ...opts}
				const st = await invoke<VpnStatus>('get_vpn_status')
				if (st) this.applyVpnStatus(st)
			} catch (e: any) {
				console.warn('Настройки приложения недоступны:', e)
			}
		},

		// applyVpn: перезапустить VPN, если изменённая настройка влияет на конфиг ядра
		async saveAppOptions(applyVpn = false) {
			try {
				await invoke('set_app_options', {options: this.appOptions})
				if (applyVpn) await this.restartVpnToApply()
			} catch (e: any) {
				this.errorText = String(e)
			}
		},

		formatHours(h: number): string {
			if (h === 1) return 'каждый час'
			if (h === 24) return 'раз в сутки'
			return `каждые ${h} ч`
		},

		// Бэкенду нужен рейтинг серверов для автовыбора: только серверы с оценкой, лучшие первыми.
		pushProfileRanking() {
			if (this.checkingProfiles) return
			const scored = this.rankedProfiles.filter(name => serverScore(this.getProfileCheckResult(name)) !== null)
			const key = scored.join('\n')
			if (key === this.lastRankingKey) return
			this.lastRankingKey = key
			invoke('set_profile_ranking', {names: scored}).catch(e => console.warn('Рейтинг серверов не сохранён:', e))
		},

		formatBytes(bytes: number): string {
			if (bytes >= 1024 * 1024 * 1024) return (bytes / 1024 / 1024 / 1024).toFixed(2) + ' GB'
			if (bytes >= 1024 * 1024) return (bytes / 1024 / 1024).toFixed(1) + ' MB'
			if (bytes >= 1024) return (bytes / 1024).toFixed(1) + ' KB'
			return bytes + ' B'
		},

		openConnections() {
			this.connectionsOpen = true
			this.connectionsLoaded = false
			this.connectionsSearch = ''
			this.stopConnectionsPolling()
			void this.loadConnections()
			this.connectionsTimer = window.setInterval(() => void this.loadConnections(), 2000)
		},

		closeConnections() {
			this.connectionsOpen = false
			this.stopConnectionsPolling()
		},

		stopConnectionsPolling() {
			if (this.connectionsTimer !== null) {
				clearInterval(this.connectionsTimer)
				this.connectionsTimer = null
			}
		},

		async loadConnections() {
			if (!this.isRunning) {
				this.connections = []
				this.connectionsLoaded = true
				return
			}
			if (this.connectionsLoading) return
			this.connectionsLoading = true
			try {
				const snap = await invoke<ConnectionsSnapshot>('get_connections')
				this.connections = Array.isArray(snap?.connections) ? snap.connections : []
				this.connectionsError = ''
			} catch (e: any) {
				this.connectionsError = String(e)
			} finally {
				this.connectionsLoading = false
				this.connectionsLoaded = true
			}
		},

		async closeConnection(id: string) {
			try {
				await invoke('close_connection', {id})
				this.connections = this.connections.filter(c => c.id !== id)
			} catch (e: any) {
				this.connectionsError = String(e)
			}
		},

		async closeAllConnections() {
			try {
				await invoke('close_connection', {id: null})
				await this.loadConnections()
			} catch (e: any) {
				this.connectionsError = String(e)
			}
		},

		canAddToProxy(c: ConnectionView): boolean {
			if (!this.split.enabled || !c.host || isIpAddress(c.host)) return false
			if (c.outbound === this.split.proxyOutbound) return false
			const host = c.host.toLowerCase()
			return !this.split.proxyDomains.some(d => host === d.toLowerCase() || host.endsWith('.' + d.toLowerCase()))
		},

		addConnectionDomain(c: ConnectionView) {
			if (!this.canAddToProxy(c)) return
			this.split.proxyDomains.push(c.host.toLowerCase())
			void this.saveSplit()
		},

		async exportRouting() {
			this.routingIoBusy = true
			this.routingIoNote = ''
			this.routingIoError = false
			try {
				if (await invoke<boolean>('export_routing_settings')) this.routingIoNote = 'Настройки сохранены в файл'
			} catch (e: any) {
				this.routingIoNote = String(e)
				this.routingIoError = true
			} finally {
				this.routingIoBusy = false
			}
		},

		async importRouting() {
			this.routingIoBusy = true
			this.routingIoNote = ''
			this.routingIoError = false
			try {
				if (!(await invoke<boolean>('import_routing_settings'))) return
				await this.loadSplit()
				await this.loadSocks5Inbound()
				await this.loadDnsServers()
				await this.loadAppOptions()
				this.routingIoNote = 'Настройки импортированы'
				await this.restartVpnToApply()
			} catch (e: any) {
				this.routingIoNote = String(e)
				this.routingIoError = true
			} finally {
				this.routingIoBusy = false
			}
		},

		formatSpeed(bytes: number): string {
			if (bytes >= 1024 * 1024) {
				return (bytes / 1024 / 1024).toFixed(2) + ' MB/s'
			}
			if (bytes >= 1024) {
				return (bytes / 1024).toFixed(1) + ' KB/s'
			}
			return bytes === 0 ? '0 kB/s' : bytes + ' B/s'
		},

	},

	watch: {
		appearance: {
			immediate: true,
			handler(value: Appearance) {
				this.applyAppearance()
				if (isTauri()) {
					void getCurrentWindow().setTheme(value === 'system' ? null : value).catch(error => {
						console.warn('Не удалось применить тему окна:', error)
					})
				}
				try { localStorage.setItem(appearanceKey, value) } catch { /* Storage may be unavailable. */ }
			},
		},
		rankedProfiles() {
			this.pushProfileRanking()
		},
	},

	computed: {
		showUpdateBanner(): boolean {
			const a = this.update.available
			if (!a) return false
			return a.mandatory || this.update.downloading || this.update.installing || a.version !== this.updateDismissedVersion
		},

		updatePercent(): number {
			const total = this.update.totalBytes || 0
			if (!total) return 0
			return Math.min(100, Math.round(this.update.downloadedBytes / total * 100))
		},

		updateStatusText(): string {
			const u = this.update
			if (u.checking) return 'Проверка обновлений…'
			if (u.installing) return 'Установка обновления…'
			if (u.downloading) return `Загрузка обновления: ${this.updatePercent}%`
			if (u.available) {
				return u.ready
					? `Версия ${u.available.version} скачана и готова к установке`
					: `Доступна версия ${u.available.version}`
			}
			if (u.lastCheckedAt) {
				return `Установлена последняя версия · проверено ${new Date(u.lastCheckedAt * 1000).toLocaleString()}`
			}
			return 'Обновления проверяются автоматически раз в 6 часов'
		},

		trafficCards() {
			return [
				{
					direction: 'up',
					label: 'Отправка',
					speed: this.dashboard.upBps,
					total: this.dashboard.uploadTotal,
					path: trafficPath(this.trafficHistory.map(point => point.up)),
				},
				{
					direction: 'down',
					label: 'Получение',
					speed: this.dashboard.downBps,
					total: this.dashboard.downloadTotal,
					path: trafficPath(this.trafficHistory.map(point => point.down)),
				},
			]
		},

		selectedProfileDetails() {
			const result = this.getProfileCheckResult(this.selectedProfile)
			if (!result.ok) return null
			const flag = countryFlag(result.country)
			if (!flag && result.pingMs == null && !result.ip) return null
			return {flag, pingMs: result.pingMs, ip: result.ip}
		},

		elapsedSeconds(): number {
			return this.connectedSinceMs == null ? 0 : Math.max(0, Math.floor((this.vpnClock - this.connectedSinceMs) / 1000))
		},

		connectionDuration(): string {
			const hours = Math.floor(this.elapsedSeconds / 3600)
			const minutes = Math.floor(this.elapsedSeconds / 60) % 60
			const seconds = String(this.elapsedSeconds % 60).padStart(2, '0')
			return hours ? `${hours}:${String(minutes).padStart(2, '0')}:${seconds}` : `${minutes}:${seconds}`
		},

		vpnButtonLabel(): string {
			if (this.vpnAction) return vpnActionLabels[this.vpnAction]
			return this.vpnActive ? 'Остановить VPN' : 'Запустить VPN'
		},

		vpnActive(): boolean {
			return this.isRunning || this.vpnReconnecting
		},

		filteredConnections(): ConnectionView[] {
			const q = (this.connectionsSearch || '').trim().toLowerCase()
			if (!q) return this.connections
			return this.connections.filter(c =>
				[c.host, c.destinationIp, c.process, c.outbound, c.network, c.rule].some(v => (v || '').toLowerCase().includes(q)))
		},

		checkDisabled(): boolean {
			return this.checkingProfiles || this.vpnBusy || this.vpnReconnecting || this.loadingProfiles || this.loadingConfigs || !this.profiles.length
		},

		profileItems(): ProfileItemView[] {
			return this.rankedProfiles.map(name => {
				const r = this.getProfileCheckResult(name)
				const shown = this.shouldShowProfileCheckState(name)
				const ok = r.status === 'success' || (!r.status && r.ok)
				const state: ProfileItemView['state'] = !shown ? 'none'
					: r.status === 'pending' ? 'pending'
					: r.status === 'checking' ? 'checking'
					: ok ? 'ok' : 'fail'
				const live = this.speedProgress[name] || ''
				const note = state === 'ok' ? (live || r.speedError || '')
					: state === 'checking' ? (live || 'Проверка…')
					: state === 'fail' ? (r.error || 'Ошибка проверки')
					: ''
				return {
					name,
					state,
					flag: countryFlag(r.country),
					pingMs: r.pingMs ?? null,
					down: formatMbps(r.downloadMbps),
					up: formatMbps(r.uploadMbps),
					note,
				}
			})
		},

        rankedProfiles(): string[] { return rankProfiles(this.profiles, this.profileCheckResults) },
		pageTitle(): string {
			if (this.activeTab === 'control') return 'Панель управления'
			const section = this.settingsSections.find(s => s.id === this.settingsSection)
			return section ? section.title : 'Настройки'
		},

		profileCheckPercent(): number {
			const total = this.profileCheckTotal || this.profiles.length || 0
			if (!total) return 0
			return Math.min(100, Math.round((this.profileCheckProgress / total) * 100))
		},

		configuredApps(): string[] {
			return this.appsModalTarget ? this.split[this.appsModalTarget] : []
		},

		filteredRunningApps(): RunningApp[] {
			const q = (this.appsSearch || "").trim().toLowerCase()
			if (!q) return this.runningApps

			return this.runningApps.filter(a => {
				const n = (a.name || "").toLowerCase()
				const p = (a.path || "").toLowerCase()
				const t = (a.title || "").toLowerCase()
				return n.includes(q) || p.includes(q) || t.includes(q)
			})
		},
	}
})
</script>

<style scoped>

.app {
	flex: 1;
	min-height: 0;
	overflow-y: auto;
	background: var(--bg);
	color: var(--text);
}

.topbar,
.page,
.dashboardControls {
	width: min(calc(100% - var(--page-gutter) * 2), 1040px);
	margin-inline: auto;
}

.topbar {
	position: sticky;
	top: 0;
	z-index: 20;
	padding: 17px 0 13px;
	background: var(--bg);
}

.titleRow {
	display: flex;
	align-items: center;
	justify-content: space-between;
	gap: 12px;
}

.title {
	margin: 0;
	font-size: clamp(22px, 3.4vw, 29px);
	font-weight: 650;
	line-height: 1.15;
	letter-spacing: -0.02em;
}

.dashboardMenu {
	position: relative;
	flex-shrink: 0;
	color: var(--text-dim);
}

.dashboardMenu summary {
	display: grid;
	place-items: center;
	width: 34px;
	height: 34px;
	border-radius: 10px;
	cursor: pointer;
	list-style: none;
}

.dashboardMenu summary::-webkit-details-marker {
	display: none;
}

.dashboardMenu summary:hover {
	background: var(--hover);
}

.dashboardMenu summary svg {
	width: 23px;
	height: 23px;
	fill: currentColor;
}

.dashboardMenuItems {
	position: absolute;
	top: calc(100% + 6px);
	right: 0;
	width: max-content;
	max-width: calc(100vw - 32px);
	padding: 5px;
	border: 1px solid var(--border);
	border-radius: 12px;
	background: var(--surface-sheet);
	box-shadow: 0 8px 22px var(--shadow);
}

.dashboardMenuItems button {
	display: block;
	width: 100%;
	padding: 10px 12px;
	border: 0;
	border-radius: 8px;
	background: transparent;
	color: var(--text);
	font: inherit;
	text-align: left;
	cursor: pointer;
}

.dashboardMenuItems button:hover:enabled {
	background: var(--hover);
}

.dashboardMenuItems button:disabled {
	opacity: 0.55;
	cursor: default;
}

.backBtn {
	display: inline-flex;
	align-items: center;
	gap: 4px;
	margin: 0 0 6px -6px;
	padding: 4px 8px;
	border: none;
	border-radius: 10px;
	background: transparent;
	color: var(--accent);
	font-size: 15px;
	font-weight: 600;
	cursor: pointer;
	transition: background 0.16s ease;
}

.backBtn:hover {
	background: rgba(var(--accent-rgb), 0.10);
}

.backIco {
	font-size: 24px;
	line-height: 0.8;
}

/* Settings menu */
.menuCard {
	padding: 6px;
}

.menuRow {
	width: 100%;
	display: flex;
	align-items: center;
	gap: 14px;
	padding: 14px 12px;
	border: none;
	border-radius: 14px;
	background: transparent;
	color: inherit;
	text-align: left;
	cursor: pointer;
	transition: background 0.16s ease;
}

.menuRow + .menuRow {
	box-shadow: inset 0 1px 0 var(--divider);
}

.menuRow:hover {
	background: var(--hover);
}

.menuIco {
	flex: 0 0 auto;
	width: 40px;
	height: 40px;
	border-radius: 12px;
	display: flex;
	align-items: center;
	justify-content: center;
	background: var(--accent-soft);
	color: var(--accent);
	font-size: 19px;
}

.menuText {
	flex: 1 1 auto;
	min-width: 0;
	display: flex;
	flex-direction: column;
	gap: 3px;
}

.menuTitle {
	font-size: 16px;
	font-weight: 700;
	color: var(--text);
}

.menuSub {
	font-size: 13px;
	color: var(--text-dim);
	white-space: nowrap;
	overflow: hidden;
	text-overflow: ellipsis;
}

.menuChevron {
	flex: 0 0 auto;
	font-size: 24px;
	line-height: 1;
	color: var(--text-faint);
}

.page {
	display: flex;
	flex-direction: column;
	gap: 12px;
	padding-bottom: 12px;
}

.card {
	background: var(--surface-1);
	border-radius: 12px;
	padding: 18px;
}

.card-title {
	font-weight: 600;
	font-size: 19px;
	line-height: 1.2;
	margin-bottom: 14px;
	color: var(--text);
}

.list {
	display: flex;
	flex-direction: column;
	gap: 8px;
}

.row {
	display: flex;
	align-items: center;
	gap: 12px;
	padding: 12px 0;
}

.row-text {
	font-size: 16px;
	line-height: 1.4;
	color: var(--text);
}

.radio {
	width: 18px;
	height: 18px;
	accent-color: var(--accent);
	flex: 0 0 auto;
}

input[type="checkbox"] {
	width: 18px;
	height: 18px;
	accent-color: var(--accent);
	flex: 0 0 auto;
}

.input {
	width: 100%;
	min-height: 50px;
	outline: none;
	background: var(--surface-2);
	color: var(--text);
	padding: 13px 15px;
	border-radius: 14px;
	border: 1px solid var(--border);
	font-size: 16px;
	line-height: 1.4;
	transition: border-color 0.18s ease, box-shadow 0.18s ease, background 0.18s ease;
}

.input::placeholder {
	color: var(--text-faint);
}

.input:focus {
	border-color: rgba(var(--accent-rgb), 0.55);
	box-shadow: 0 0 0 4px rgba(var(--accent-rgb), 0.12);
	background: var(--surface-1);
}

.actions {
	margin-top: 14px;
	display: flex;
	gap: 12px;
	flex-wrap: wrap;
}

.btn {
	background: var(--accent);
	color: var(--on-accent);
	border: none;
	border-radius: 999px;
	padding: 12px 16px;
	cursor: pointer;
	font-size: 15px;
	font-weight: 700;
	line-height: 1.2;
	min-height: 48px;
	transition: transform 0.14s ease, opacity 0.14s ease, filter 0.14s ease;
}

.btn:hover {
	filter: brightness(1.06);
}

.btn:active {
	transform: translateY(1px);
}

.btn:disabled {
	opacity: 0.55;
	cursor: default;
	filter: none;
	transform: none;
}

.btn-ghost {
	background: var(--surface-2);
	color: var(--text);
	border: none;
}

.row-between {
	display: flex;
	justify-content: space-between;
	align-items: center;
	gap: 12px;
}

.setting-row {
	display: flex;
	align-items: center;
	justify-content: space-between;
	gap: 12px;
	padding: 12px 0;
}

.setting-label {
	font-size: 15px;
	line-height: 1.4;
	color: var(--text);
}

.select {
	background: var(--surface-2);
	color: var(--text);
	border: 1px solid var(--border);
	border-radius: 12px;
	padding: 10px 12px;
	min-width: 140px;
	font-size: 15px;
}

.kv {
	display: flex;
	justify-content: space-between;
	padding: 8px 0;
}

.k {
	color: var(--text-dim);
	font-size: 14px;
}

.v {
	color: var(--text);
	font-size: 14px;
}

.muted {
	color: var(--text-dim);
	font-size: 14px;
	line-height: 1.45;
}

.error {
	margin-top: 12px;
	padding: 12px 14px;
	border-radius: 14px;
	background: rgba(239, 68, 68, 0.14);
	border: 1px solid rgba(239, 68, 68, 0.34);
	color: var(--error-text);
	font-size: 14px;
	line-height: 1.45;
}

.splitBlock {
	display: flex;
	flex-direction: column;
	gap: 10px;
	padding: 14px 0 0;
}

.smallTitle {
	font-size: 15px;
	font-weight: 700;
	color: var(--text);
}

.chips {
	display: flex;
	flex-wrap: wrap;
	gap: 10px;
}

.chip {
	display: inline-flex;
	align-items: center;
	gap: 8px;
	padding: 9px 12px;
	border-radius: 999px;
	background: rgba(var(--accent-rgb), 0.12);
	border: 1px solid rgba(var(--accent-rgb), 0.25);
	color: var(--text);
	font-size: 14px;
	line-height: 1.3;
	max-width: 100%;
	word-break: break-word;
}

.chipX {
	border: none;
	background: transparent;
	color: var(--text);
	cursor: pointer;
	font-size: 16px;
	line-height: 1;
	padding: 0;
}

.sep {
	height: 1px;
	background: var(--divider);
	margin-top: 6px;
}


.profileCheckStatus {
	margin-top: 14px;
	padding: 14px;
	border-radius: 16px;
	background: var(--surface-2);
	border: 1px solid rgba(var(--accent-rgb), 0.24);
	display: flex;
	flex-direction: column;
	gap: 8px;
}

.currentProfile {
	font-size: 17px;
	font-weight: 800;
	color: var(--text);
	word-break: break-word;
}

.progressText {
	font-size: 13px;
	color: var(--text-dim);
}

.progressBar {
	height: 9px;
	border-radius: 999px;
	background: var(--divider);
	overflow: hidden;
}

.progressFill {
	height: 100%;
	border-radius: inherit;
	background: var(--accent);
	transition: width 0.2s ease;
}

.profileCheckResults {
	margin-top: 14px;
	display: flex;
	flex-direction: column;
	gap: 10px;
}

.checkRow {
	display: grid;
	grid-template-columns: minmax(0, 1fr) minmax(150px, auto);
	gap: 12px;
	align-items: center;
	padding: 12px 14px;
	border-radius: 14px;
	background: var(--surface-2);
	border: 1px solid var(--border);
}

.checkRow.ok {
	border-color: rgba(34, 197, 94, 0.32);
	background: rgba(34, 197, 94, 0.10);
}

.checkRow.fail {
	border-color: rgba(239, 68, 68, 0.34);
	background: rgba(239, 68, 68, 0.12);
}

.checkRow.checking {
	border-color: rgba(var(--accent-rgb), 0.36);
	background: rgba(var(--accent-rgb), 0.12);
}

.checkRow.pending {
	border-color: var(--border);
	background: var(--hover);
}

.checkName {
	font-weight: 800;
	color: var(--text);
	word-break: break-word;
	display: flex;
	align-items: center;
	gap: 8px;
	flex-wrap: wrap;
}

.checkBadge {
	display: inline-flex;
	align-items: center;
	justify-content: center;
	padding: 4px 8px;
	border-radius: 999px;
	background: var(--divider);
	color: var(--text-dim);
	font-size: 12px;
	font-weight: 800;
	line-height: 1;
}

.checkValue {
	color: var(--text-dim);
	font-size: 14px;
	line-height: 1.35;
	word-break: break-word;
	text-align: right;
}

.cardHeadTitle {
	display: flex;
	align-items: center;
	gap: 12px;
	margin: 0 0 10px;
	color: var(--text-dim);
	font-size: clamp(15px, 2.4vw, 19px);
	font-weight: 650;
	line-height: 1.2;
}

.cardHeadIco {
	width: 20px;
	height: 20px;
	flex-shrink: 0;
	fill: none;
	stroke: var(--accent);
	stroke-width: 1.8;
	stroke-linecap: round;
	stroke-linejoin: round;
}

.profileSelect {
	width: 100%;
	display: flex;
	align-items: center;
	justify-content: space-between;
	gap: 12px;
	min-height: 43px;
	padding: 9px 16px;
	border: none;
	border-radius: 10px;
	background: var(--surface-2);
	color: var(--text);
	font: inherit;
	text-align: left;
	cursor: pointer;
	transition: background 0.16s ease;
}

.profileSelect:hover:not(:disabled) {
	background: var(--surface-3);
}

.profileSelect:disabled {
	cursor: default;
	opacity: 0.7;
}

.profileSelectText {
	font-size: clamp(15px, 2.4vw, 18px);
	font-weight: 650;
	letter-spacing: 0.01em;
	white-space: nowrap;
	overflow: hidden;
	text-overflow: ellipsis;
}

.profileSelectText.placeholder {
	color: var(--text-faint);
}

.profileSelectChevron {
	flex: 0 0 auto;
	width: 22px;
	height: 22px;
	fill: none;
	stroke: var(--text-dim);
	stroke-width: 1.8;
	stroke-linecap: round;
	stroke-linejoin: round;
}

/* Profiles bottom sheet */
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

.linkBtn {
	display: inline-flex;
	align-items: center;
	gap: 8px;
	padding: 8px 12px;
	border: none;
	border-radius: 999px;
	background: transparent;
	color: var(--accent);
	font: inherit;
	font-size: 15px;
	font-weight: 600;
	cursor: pointer;
	transition: background 0.16s ease;
}

.linkBtn:hover:not(:disabled) {
	background: var(--accent-soft);
}

.linkBtn:disabled {
	opacity: 0.45;
	cursor: default;
}

.linkBtnIco {
	width: 20px;
	height: 20px;
	fill: none;
	stroke: currentColor;
	stroke-width: 2;
	stroke-linecap: round;
	stroke-linejoin: round;
}

.linkBtnIco circle {
	fill: currentColor;
	stroke: none;
}

.sheetError {
	margin: 0 0 12px;
}

.sheetList {
	display: flex;
	flex-direction: column;
	gap: 6px;
	overflow-y: auto;
	min-height: 0;
	padding-bottom: 4px;
}

.sheetEmpty {
	padding: 12px 10px;
}

.profileItem {
	display: flex;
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

.profileMeta {
	display: flex;
	align-items: center;
	flex-wrap: wrap;
	column-gap: 14px;
	row-gap: 4px;
	font-size: 14px;
	font-weight: 500;
	color: var(--text-dim);
	font-variant-numeric: tabular-nums;
}


.metaPlace,
.metaPing {
	display: inline-flex;
	align-items: center;
	gap: 6px;
	min-width: 0;
}

.metaFlag {
	font-size: 15px;
	line-height: 1;
}

.metaDim {
	color: var(--text-faint);
}

.state-fail .metaPing {
	color: var(--error-text);
	word-break: break-word;
}

.pingDot {
	width: 8px;
	height: 8px;
	flex: 0 0 auto;
	border-radius: 999px;
	background: var(--good);
}

.pingDot.mid {
	background: var(--warning);
}

.pingDot.bad {
	background: var(--error-text);
}

.pingDot.busy {
	background: var(--accent);
	animation: pulse 1s ease-in-out infinite;
}

@keyframes pulse {
	50% { opacity: 0.3; }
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

.selectedProfileMeta {
	margin-top: 10px;
	overflow-wrap: anywhere;
}

.statsGrid {
	display: grid;
	grid-template-columns: repeat(2, minmax(0, 1fr));
	gap: 12px;
}

.trafficCard {
	min-width: 0;
	padding: 14px 18px 12px;
}

.statValue,
.statTotal,
.vpnDuration,
.connectionsButton {
	font-variant-numeric: tabular-nums;
}

.statValue {
	font-size: clamp(22px, 3.8vw, 32px);
	font-weight: 600;
	line-height: 1.15;
	overflow-wrap: anywhere;
}

.statTotal {
	margin-top: 3px;
	color: var(--text-dim);
	font-size: clamp(14px, 2.1vw, 17px);
}

.trafficSparkline {
	display: block;
	width: 100%;
	height: clamp(36px, 6vw, 57px);
	margin-top: 5px;
	fill: none;
	stroke: var(--accent);
	stroke-width: 2;
	stroke-linecap: round;
	stroke-linejoin: round;
}

.trafficError {
	margin: 0;
}

.appFooter {
	flex-shrink: 0;
	background: var(--bg);
}

.dashboardControls {
	display: grid;
	grid-template-columns: minmax(0, 1fr) auto minmax(0, 1fr);
	align-items: end;
	gap: 8px;
	padding: 10px 0 14px;
	color: var(--text-dim);
}

.vpnDuration {
	grid-column: 1;
	grid-row: 1;
	line-height: 30px;
}

.fab {
	grid-column: 2;
	grid-row: 1;
	width: clamp(56px, 9.2vw, 82px);
	aspect-ratio: 1;
	display: grid;
	place-items: center;
	padding: 0;
	border: none;
	border-radius: 30%;
	background: var(--vpn-button);
	color: var(--vpn-button-text);
	box-shadow: 0 6px 12px var(--shadow);
	cursor: pointer;
}

.fab:hover:enabled {
	filter: brightness(1.05);
}

.fab:disabled {
	cursor: default;
}

.fab:disabled:not([aria-busy="true"]) {
	opacity: 0.55;
}

.fabIcon {
	width: 31px;
	height: 31px;
	fill: currentColor;
}

.vpnSpinner {
	box-sizing: border-box;
	width: 27px;
	height: 27px;
	border: 2.5px solid currentColor;
	border-right-color: transparent;
	border-radius: 50%;
	animation: vpn-spin 0.8s linear infinite;
}

@keyframes vpn-spin {
	to { transform: rotate(360deg); }
}

@media (prefers-reduced-motion: reduce) {
	.vpnSpinner,
	.pingDot.busy {
		animation: none;
	}
}

.connectionsButton {
	grid-column: 3;
	grid-row: 1;
	justify-self: end;
	display: flex;
	align-items: center;
	gap: 8px;
	padding: 4px 0 4px 8px;
	border: 0;
	border-radius: 8px;
	background: transparent;
	color: inherit;
	font: inherit;
	cursor: pointer;
}

.connectionsButton:hover {
	background: var(--hover);
}

.connectionsButton svg {
	width: 22px;
	height: 22px;
	fill: none;
	stroke: currentColor;
	stroke-width: 1.85;
	stroke-linecap: round;
	stroke-linejoin: round;
}

.bottom-nav {
	display: grid;
	grid-template-columns: 1fr 1fr;
	padding: 6px var(--page-gutter) calc(7px + env(safe-area-inset-bottom));
	background: var(--nav-bg);
}

.nav-btn {
	display: flex;
	flex-direction: column;
	align-items: center;
	gap: 3px;
	padding: 2px 6px;
	border: none;
	border-radius: 12px;
	background: transparent;
	color: var(--text-dim);
	cursor: pointer;
}

.nav-btn:hover {
	background: var(--hover);
}

.nav-ico {
	display: grid;
	place-items: center;
	width: 54px;
	height: 28px;
	border-radius: 999px;
}

.nav-ico svg {
	width: 20px;
	height: 20px;
	fill: currentColor;
}

.nav-btn.active .nav-ico {
	background: var(--nav-selected);
	color: var(--nav-selected-text);
}

.nav-txt {
	font-size: 13px;
	font-weight: 600;
	line-height: 1.2;
}

/* Modal */
.modalOverlay {
	position: fixed;
	inset: 0;
	z-index: 40;
	background: var(--overlay);
	backdrop-filter: blur(6px);
	padding: 24px;
	display: flex;
	align-items: center;
	justify-content: center;
}

.modal {
	width: min(980px, 100%);
	max-height: min(88vh, 920px);
	background: var(--surface-sheet);
	border: 1px solid var(--border);
	border-radius: 22px;
	box-shadow: 0 18px 42px var(--shadow);
	overflow: hidden;
	display: flex;
	flex-direction: column;
}

.modalHead {
	display: flex;
	align-items: center;
	justify-content: space-between;
	padding: 18px 20px;
	border-bottom: 1px solid var(--divider);
	background: var(--hover);
}

.modalTitle {
	font-weight: 800;
	font-size: 18px;
	color: var(--text);
}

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

.appsSearchRow {
	padding: 16px 20px 0;
}

.appsList {
	padding: 16px;
	display: flex;
	flex-direction: column;
	gap: 12px;
	overflow-y: auto;
	min-height: 0;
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

.appName {
	font-weight: 800;
	font-size: 17px;
	line-height: 1.3;
	color: var(--text);
	word-break: break-word;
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

.updateCard {
	border: 1px solid rgba(var(--accent-rgb), 0.35);
}

.updateHead {
	display: flex;
	align-items: center;
	gap: 10px;
	margin-bottom: 6px;
}

.updateTitle {
	font-weight: 700;
	font-size: 16px;
}

.updateBadge {
	padding: 1px 8px;
	border-radius: 999px;
	font-size: 12px;
	font-weight: 600;
	background: rgba(248, 113, 113, 0.15);
	color: var(--error-text);
}

.updateNotes {
	white-space: pre-line;
	margin-bottom: 10px;
}

.updateProgressText {
	margin-top: 6px;
}

.updateHint {
	margin-top: 8px;
	font-size: 12.5px;
}

.versionFooter {
	text-align: center;
	margin: 4px 0 12px;
	font-size: 12.5px;
}


.reconnectCard {
	display: flex;
	align-items: center;
	gap: 10px;
	color: var(--text-dim);
}

.optionHint {
	margin: -4px 0 12px 28px;
	font-size: 12.5px;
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

.modalHint {
	padding: 14px 18px;
	border-top: 1px solid var(--divider);
	background: var(--hover);
}

/* Mobile */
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

	.card {
		padding: 14px;
	}

	.card-title {
		font-size: 20px;
	}

	.row-between {
		flex-direction: column;
		align-items: stretch;
	}

	.checkRow {
		grid-template-columns: 1fr;
	}

	.checkValue {
		text-align: left;
	}

	.modalOverlay {
		padding: 12px;
		align-items: flex-end;
	}

	.modal {
		max-height: 88vh;
		border-radius: 20px 20px 0 0;
	}

}
</style>
