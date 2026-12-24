import { defineStore } from 'pinia'
import { Dark } from 'quasar'
import { ref, computed } from 'vue'
import {
  DEFAULT_BRAND,
  applyBrandCssVariables,
  type BrandConfig,
  type ThemeMode,
} from '../branding/brand.config'
import {
  accountDeleteDevice,
  accountListDevices,
  accountLogin,
  accountRegister,
  accountUpsertDevice,
  appendSessionHistory,
  checkDevicesPresence,
  checkForUpdate,
  clearSessionHistory,
  connectSignaling,
  deleteSavedHostPassword,
  fetchBrandConfig,
  fetchDeviceInfo,
  fetchServiceEndpoints,
  fetchSystemInfo,
  getInstallStatus,
  getSavedHostPassword,
  getUnattendedSecurityStatus,
  installFromServer,
  installUpdate,
  isTauriRuntime,
  listSavedPasswordHosts,
  loadDeviceThumbnails as loadDeviceThumbnailsFromDisk,
  loadRecentHosts as loadRecentHostsFromDisk,
  loadSessionHistory,
  registerDeviceOnline,
  saveDeviceThumbnails,
  saveHostPassword,
  saveRecentHosts,
  setDeviceAlias,
  setFocusedSession,
  setMinimizeToTray,
  setStartWithWindows,
  type AccountPublic,
  type AppConfig,
  type DeviceIdentity,
  type SavedDeviceRecord,
  type SessionHistoryEntry,
  type SystemInfo,
  type UnattendedSecurityStatus,
  type UpdateCheckResult,
} from '../services/ipc'

const LS_SERVER_HOST = 'xisdesk_server_host'
const LS_ACCOUNT_TOKEN = 'xisdesk_account_token'
const LS_ACCOUNT_USER = 'xisdesk_account_user'
const LS_RECENT_HOSTS = 'xisdesk_recent_hosts'
const LS_DEVICE_THUMBNAILS = 'xisdesk_device_thumbnails'
const MAX_RECENT_HOSTS = 12

export interface RemoteSessionTab {
  sessionId: string
  deviceId: string
  label: string
}

export interface RecentHostRecord {
  device_id: string
  custom_name?: string
  last_connected_at: string
  thumbnail?: string
}

function loadRecentHosts(): RecentHostRecord[] {
  try {
    const raw = localStorage.getItem(LS_RECENT_HOSTS)
    if (!raw) return []
    const parsed = JSON.parse(raw)
    return Array.isArray(parsed) ? (parsed as RecentHostRecord[]) : []
  } catch {
    return []
  }
}

function loadDeviceThumbnailsLocal(): Record<string, string> {
  try {
    const raw = localStorage.getItem(LS_DEVICE_THUMBNAILS)
    if (!raw) return {}
    const parsed = JSON.parse(raw)
    return parsed && typeof parsed === 'object' && !Array.isArray(parsed)
      ? (parsed as Record<string, string>)
      : {}
  } catch {
    return {}
  }
}

export const useAppStore = defineStore('app', () => {
  const brand = ref<BrandConfig>(DEFAULT_BRAND)
  const device = ref<DeviceIdentity | null>(null)
  const system = ref<SystemInfo | null>(null)
  const config = ref<AppConfig | null>(null)
  const runtimeAvailable = ref(isTauriRuntime())
  const initError = ref<string | null>(null)
  const savedTheme = localStorage.getItem('xisdesk_theme_mode') as ThemeMode | null
  const themeMode = ref<ThemeMode>(
    savedTheme === 'light' || savedTheme === 'dark' || savedTheme === 'system'
      ? savedTheme
      : DEFAULT_BRAND.default_theme,
  )

  const serverHost = ref<string>(localStorage.getItem(LS_SERVER_HOST) ?? 'xis.myftp.biz')
  const onlineConnected = ref(false)
  const serverConnecting = ref(false)
  const serverError = ref<string | null>(null)

  const accountToken = ref<string | null>(localStorage.getItem(LS_ACCOUNT_TOKEN))
  const accountUser = ref<AccountPublic | null>(
    (() => {
      try {
        const raw = localStorage.getItem(LS_ACCOUNT_USER)
        return raw ? (JSON.parse(raw) as AccountPublic) : null
      } catch {
        return null
      }
    })(),
  )
  const savedDevices = ref<SavedDeviceRecord[]>([])
  const recentHosts = ref<RecentHostRecord[]>(loadRecentHosts())
  const deviceThumbnails = ref<Record<string, string>>(loadDeviceThumbnailsLocal())
  const activeRemoteDeviceId = ref<string | null>(null)
  const remoteTabs = ref<RemoteSessionTab[]>([])
  const activeTabSessionId = ref<string | null>(null)

  const unattendedStatus = ref<UnattendedSecurityStatus>({
    password_configured: false,
    allow_interactive: true,
  })

  const accountDialogOpen = ref(false)
  const serverDialogOpen = ref(false)
  const remoteFullscreen = ref(false)

  const updateInfo = ref<UpdateCheckResult | null>(null)
  const updateDialogOpen = ref(false)
  const updateInstalling = ref(false)
  const updateError = ref<string | null>(null)

  const formattedDeviceId = computed(() => {
    const id = device.value?.device_id
    if (!id || id.length !== 9) return '--- --- ---'
    return `${id.slice(0, 3)} ${id.slice(3, 6)} ${id.slice(6, 9)}`
  })

  const isLocalHost = computed(() => {
    const h = serverHost.value.trim().toLowerCase()
    return (
      h === 'localhost' ||
      h === '127.0.0.1' ||
      h.startsWith('192.168.') ||
      h.startsWith('10.') ||
      /^172\.(1[6-9]|2\d|3[0-1])\./.test(h)
    )
  })

  const identityUrl = computed(() => {
    const h = serverHost.value.trim().replace(/^https?:\/\//i, '').replace(/\/+$/, '')
    return isLocalHost.value ? `http://${h}:8443` : `https://${h}`
  })
  const signalingUrl = computed(() => {
    const h = serverHost.value.trim().replace(/^(https?|wss?):\/\//i, '').replace(/\/+$/, '')
    return isLocalHost.value ? `ws://${h}:8444/ws` : `wss://${h}/ws`
  })

  const availableGroups = computed(() => {
    const set = new Set<string>()
    for (const d of savedDevices.value) {
      set.add(d.group_name || 'General')
    }
    return Array.from(set).sort()
  })

  function setServerHost(host: string): void {
    serverHost.value = host.trim()
    localStorage.setItem(LS_SERVER_HOST, serverHost.value)
  }

  function setTheme(mode: ThemeMode): void {
    themeMode.value = mode
    try {
      localStorage.setItem('xisdesk_theme_mode', mode)
    } catch {
      // ignorar cuota
    }
    if (mode === 'system') {
      Dark.set('auto')
    } else {
      Dark.set(mode === 'dark')
    }
  }

  function toggleTheme(): void {
    setTheme(Dark.isActive ? 'light' : 'dark')
  }

  async function refreshUnattendedStatus(): Promise<void> {
    if (!isTauriRuntime()) return
    try {
      unattendedStatus.value = await getUnattendedSecurityStatus()
    } catch {
      // mantener estado previo
    }
  }

  const RECONNECT_DELAYS_MS = [3000, 5000, 10000, 15000, 20000, 30000]
  const autoReconnecting = ref(false)
  const reconnectAttempt = ref(0)
  let autoReconnectTimer: ReturnType<typeof setTimeout> | null = null
  let reconnectInFlight = false
  let onlineListenerRegistered = false

  function cancelAutoReconnect(): void {
    if (autoReconnectTimer) {
      clearTimeout(autoReconnectTimer)
      autoReconnectTimer = null
    }
    autoReconnecting.value = false
    reconnectAttempt.value = 0
  }

  function scheduleAutoReconnect(immediate = false): void {
    if (!isTauriRuntime() || !serverHost.value.trim()) return
    if (onlineConnected.value) {
      cancelAutoReconnect()
      return
    }
    if (autoReconnectTimer) {
      if (!immediate) return
      clearTimeout(autoReconnectTimer)
      autoReconnectTimer = null
    }
    const idx = Math.min(reconnectAttempt.value, RECONNECT_DELAYS_MS.length - 1)
    const delayMs = immediate ? 300 : (RECONNECT_DELAYS_MS[idx] ?? 30000)
    autoReconnecting.value = true
    autoReconnectTimer = setTimeout(() => {
      autoReconnectTimer = null
      void attemptBackgroundReconnect()
    }, delayMs)
  }

  async function attemptBackgroundReconnect(): Promise<void> {
    if (!isTauriRuntime() || onlineConnected.value || reconnectInFlight) return
    if (!serverHost.value.trim()) return
    reconnectInFlight = true
    reconnectAttempt.value += 1
    try {
      await connectToServer({ silent: true })
      if (accountToken.value && savedDevices.value.length === 0) {
        await refreshSavedDevices().catch(() => {})
      }
      void refreshPresence()
      startPresencePolling()
    } catch {
      scheduleAutoReconnect()
    } finally {
      reconnectInFlight = false
    }
  }

  function handleSignalingDisconnected(): void {
    onlineConnected.value = false
    scheduleAutoReconnect()
  }

  function ensureOnlineListener(): void {
    if (onlineListenerRegistered || typeof window === 'undefined') return
    onlineListenerRegistered = true
    window.addEventListener('online', () => {
      if (!onlineConnected.value) {
        scheduleAutoReconnect(true)
      }
    })
  }

  async function connectToServer(options?: { silent?: boolean }): Promise<void> {
    if (!isTauriRuntime()) {
      throw new Error('El runtime nativo Tauri no está activo en esta vista previa.')
    }
    const host = serverHost.value.trim()
    if (!host) {
      throw new Error('Introduce la IP o host del servidor.')
    }
    if (!options?.silent) {
      cancelAutoReconnect()
    }
    serverConnecting.value = true
    serverError.value = null
    try {
      localStorage.setItem(LS_SERVER_HOST, host)
      await registerDeviceOnline(identityUrl.value)
      await connectSignaling(signalingUrl.value)
      onlineConnected.value = true
      cancelAutoReconnect()
    } catch (err) {
      onlineConnected.value = false
      const msg = err instanceof Error ? err.message : String(err)
      serverError.value = msg
      throw new Error(msg)
    } finally {
      serverConnecting.value = false
    }
  }

  async function login(email: string, password: string): Promise<void> {
    const auth = await accountLogin(email, password, identityUrl.value)
    accountToken.value = auth.token
    accountUser.value = auth.user
    localStorage.setItem(LS_ACCOUNT_TOKEN, auth.token)
    localStorage.setItem(LS_ACCOUNT_USER, JSON.stringify(auth.user))
    await refreshSavedDevices()
  }

  async function registerAccount(
    email: string,
    displayName: string,
    password: string,
  ): Promise<void> {
    const auth = await accountRegister(email, displayName, password, identityUrl.value)
    accountToken.value = auth.token
    accountUser.value = auth.user
    localStorage.setItem(LS_ACCOUNT_TOKEN, auth.token)
    localStorage.setItem(LS_ACCOUNT_USER, JSON.stringify(auth.user))
    await refreshSavedDevices()
  }

  function logout(): void {
    accountToken.value = null
    accountUser.value = null
    savedDevices.value = []
    localStorage.removeItem(LS_ACCOUNT_TOKEN)
    localStorage.removeItem(LS_ACCOUNT_USER)
  }

  async function refreshSavedDevices(): Promise<void> {
    if (!accountToken.value || !isTauriRuntime()) return
    savedDevices.value = await accountListDevices(accountToken.value, identityUrl.value)
  }

  async function saveDevice(
    deviceId: string,
    customName: string,
    groupName: string,
    favorite: boolean,
    notes: string,
  ): Promise<SavedDeviceRecord> {
    if (!accountToken.value) {
      throw new Error('Inicia sesión en tu cuenta para guardar y renombrar dispositivos.')
    }
    const saved = await accountUpsertDevice(
      accountToken.value,
      deviceId,
      customName,
      groupName,
      favorite,
      notes,
      identityUrl.value,
    )
    await refreshSavedDevices()
    return saved
  }

  async function removeSavedDevice(deviceId: string): Promise<void> {
    if (!accountToken.value) return
    await accountDeleteDevice(accountToken.value, deviceId, identityUrl.value)
    await refreshSavedDevices()
  }

  async function checkUpdates(silent = false): Promise<UpdateCheckResult | null> {
    if (!isTauriRuntime()) return null
    updateError.value = null
    try {
      const result = await checkForUpdate(identityUrl.value)
      updateInfo.value = result
      if (result.available) {
        updateDialogOpen.value = true
      }
      return result
    } catch (err) {
      if (!silent) {
        updateError.value = err instanceof Error ? err.message : String(err)
      }
      return null
    }
  }

  async function applyUpdate(): Promise<void> {
    const info = updateInfo.value
    if (!info || !info.download_url) return
    updateInstalling.value = true
    updateError.value = null
    try {
      await installUpdate(
        info.download_url,
        info.expected_sha256,
        info.latest_version,
        info.is_portable,
        identityUrl.value,
      )
    } catch (err) {
      updateError.value = err instanceof Error ? err.message : String(err)
    } finally {
      updateInstalling.value = false
    }
  }

  async function initialize(): Promise<void> {
    applyBrandCssVariables(brand.value)
    setTheme(themeMode.value)

    if (!isTauriRuntime()) {
      runtimeAvailable.value = false
      return
    }

    try {
      const [loadedBrand, loadedDevice, loadedSystem, loadedConfig, installSt] = await Promise.all([
        fetchBrandConfig(),
        fetchDeviceInfo(),
        fetchSystemInfo(),
        fetchServiceEndpoints(),
        getInstallStatus().catch(() => ({
          is_portable: false,
          minimize_to_tray: true,
          device_alias: null,
          start_with_windows: false,
        })),
      ])
      brand.value = loadedBrand
      device.value = loadedDevice
      system.value = loadedSystem
      config.value = loadedConfig
      isPortable.value = installSt.is_portable
      minimizeToTray.value = installSt.minimize_to_tray
      deviceAlias.value = installSt.device_alias ?? null
      startWithWindows.value = Boolean(installSt.start_with_windows)
      void hydrateRecentHostsFromDisk()
      void hydrateDeviceThumbnailsFromDisk()
      void refreshSessionHistory()
      void refreshSavedPasswordHosts()
      applyBrandCssVariables(loadedBrand)
      if (!localStorage.getItem('xisdesk_theme_mode')) {
        setTheme(loadedBrand.default_theme)
      }
      await refreshUnattendedStatus()

      // Conectar automáticamente al servidor al iniciar; si falla, reintentar en segundo plano.
      ensureOnlineListener()
      try {
        await connectToServer()
        if (accountToken.value) {
          await refreshSavedDevices().catch(() => {
            logout()
          })
        }
        void refreshPresence()
        startPresencePolling()
        // Comprobar actualizaciones silenciosamente tras conectar.
        void checkUpdates(true)
      } catch {
        serverDialogOpen.value = true
        scheduleAutoReconnect()
      }
    } catch (err) {
      initError.value = err instanceof Error ? err.message : String(err)
    }
  }

  const devicePresence = ref<Record<string, boolean>>({})
  const isPortable = ref(false)
  const minimizeToTray = ref(true)
  const deviceAlias = ref<string | null>(null)
  const startWithWindows = ref(false)
  const sessionHistory = ref<SessionHistoryEntry[]>([])
  const activeHistoryStarts = new Map<
    string,
    { deviceId: string; label: string; direction: 'incoming' | 'outgoing'; startedAtMs: number; startedAtIso: string }
  >()
  const installingApp = ref(false)
  let presenceTimer: ReturnType<typeof setInterval> | null = null

  async function refreshPresence(extraIds: string[] = []): Promise<void> {
    if (!isTauriRuntime() || !onlineConnected.value) return
    const idSet = new Set<string>()
    for (const d of savedDevices.value) idSet.add(d.device_id)
    for (const r of recentHosts.value) idSet.add(r.device_id)
    for (const raw of extraIds) {
      const clean = raw.replace(/\D/g, '')
      if (clean.length === 9) idSet.add(clean)
    }
    const ids = Array.from(idSet)
    if (ids.length === 0) return
    try {
      const map = await checkDevicesPresence(ids, signalingUrl.value)
      devicePresence.value = { ...devicePresence.value, ...map }
    } catch {
      // Si el servidor signaling aún no tiene /v1/presence/check, ignorar silenciosamente.
    }
  }

  function startPresencePolling(): void {
    if (presenceTimer) return
    presenceTimer = setInterval(() => {
      void refreshPresence()
    }, 12000)
  }

  function isDeviceOnline(deviceId: string): boolean | undefined {
    const clean = deviceId.replace(/\D/g, '')
    if (clean in devicePresence.value) return devicePresence.value[clean]
    if (deviceId in devicePresence.value) return devicePresence.value[deviceId]
    return undefined
  }

  async function toggleMinimizeToTray(enabled: boolean): Promise<void> {
    minimizeToTray.value = enabled
    if (isTauriRuntime()) {
      await setMinimizeToTray(enabled).catch(() => {})
    }
  }

  async function updateDeviceAlias(alias: string | null): Promise<string | null> {
    if (!isTauriRuntime()) {
      const cleaned = alias?.trim().toLowerCase() || null
      deviceAlias.value = cleaned
      return cleaned
    }
    const saved = await setDeviceAlias(alias)
    deviceAlias.value = saved
    return saved
  }

  async function toggleStartWithWindows(enabled: boolean): Promise<void> {
    if (isTauriRuntime()) {
      await setStartWithWindows(enabled)
    }
    startWithWindows.value = enabled
  }

  async function refreshSessionHistory(): Promise<void> {
    if (!isTauriRuntime()) return
    try {
      sessionHistory.value = await loadSessionHistory()
    } catch {
      // ignorar si aún no existe historial
    }
  }

  function recordSessionStart(
    sessionId: string,
    deviceId: string,
    direction: 'incoming' | 'outgoing',
  ): void {
    const cleanId = deviceId.replace(/\D/g, '') || deviceId
    const label = cleanId ? resolveDeviceLabel(cleanId) : direction === 'incoming' ? 'Cliente remoto' : 'Equipo remoto'
    activeHistoryStarts.set(sessionId, {
      deviceId: cleanId,
      label,
      direction,
      startedAtMs: Date.now(),
      startedAtIso: new Date().toISOString(),
    })
  }

  async function recordSessionEnd(sessionId: string, endReason: string): Promise<void> {
    const started = activeHistoryStarts.get(sessionId)
    if (!started) return
    activeHistoryStarts.delete(sessionId)
    const endedAtMs = Date.now()
    const entry: SessionHistoryEntry = {
      id: `${sessionId}-${endedAtMs}`,
      session_id: sessionId,
      device_id: started.deviceId,
      label: started.label,
      direction: started.direction,
      started_at: started.startedAtIso,
      ended_at: new Date(endedAtMs).toISOString(),
      duration_secs: Math.max(1, Math.round((endedAtMs - started.startedAtMs) / 1000)),
      end_reason: endReason,
    }
    sessionHistory.value = [entry, ...sessionHistory.value.filter((e) => e.id !== entry.id)].slice(0, 200)
    if (isTauriRuntime()) {
      await appendSessionHistory(entry).catch(() => {})
    }
  }

  async function clearHistory(): Promise<void> {
    sessionHistory.value = []
    if (isTauriRuntime()) {
      await clearSessionHistory().catch(() => {})
    }
  }

  const savedPasswordHosts = ref<string[]>([])

  async function refreshSavedPasswordHosts(): Promise<void> {
    if (!isTauriRuntime()) return
    try {
      savedPasswordHosts.value = await listSavedPasswordHosts()
    } catch {
      // ignorar
    }
  }

  function hasSavedPassword(deviceId: string): boolean {
    const clean = deviceId.replace(/\D/g, '')
    return Boolean(clean && savedPasswordHosts.value.includes(clean))
  }

  async function getRememberedPassword(deviceId: string): Promise<string | null> {
    if (!isTauriRuntime()) return null
    const clean = deviceId.replace(/\D/g, '')
    if (!clean) return null
    try {
      return await getSavedHostPassword(clean)
    } catch {
      return null
    }
  }

  async function rememberHostPassword(deviceId: string, password: string): Promise<void> {
    if (!isTauriRuntime()) return
    const clean = deviceId.replace(/\D/g, '')
    if (!clean || !password) return
    await saveHostPassword(clean, password)
    if (!savedPasswordHosts.value.includes(clean)) {
      savedPasswordHosts.value = [...savedPasswordHosts.value, clean]
    }
  }

  async function forgetHostPassword(deviceId: string): Promise<void> {
    const clean = deviceId.replace(/\D/g, '')
    if (!clean) return
    savedPasswordHosts.value = savedPasswordHosts.value.filter((id) => id !== clean)
    if (isTauriRuntime()) {
      await deleteSavedHostPassword(clean).catch(() => {})
    }
  }

  async function installPortableApp(): Promise<void> {
    if (!isTauriRuntime()) return
    installingApp.value = true
    try {
      await installFromServer(identityUrl.value)
    } finally {
      installingApp.value = false
    }
  }

  async function hydrateRecentHostsFromDisk(): Promise<void> {
    if (!isTauriRuntime()) return
    try {
      const raw = await loadRecentHostsFromDisk()
      if (!raw) {
        if (recentHosts.value.length > 0) {
          void saveRecentHosts(JSON.stringify(recentHosts.value)).catch(() => {})
        }
        return
      }
      const parsed = JSON.parse(raw) as RecentHostRecord[]
      if (Array.isArray(parsed)) {
        recentHosts.value = parsed.slice(0, MAX_RECENT_HOSTS)
        // Sembrar miniaturas existentes de recientes en el mapa persistente de Dispositivos.
        let seeded = false
        for (const r of recentHosts.value) {
          if (r.thumbnail && !deviceThumbnails.value[r.device_id]) {
            deviceThumbnails.value[r.device_id] = r.thumbnail
            seeded = true
          }
        }
        if (seeded) persistDeviceThumbnails()
        try {
          localStorage.setItem(LS_RECENT_HOSTS, JSON.stringify(recentHosts.value))
        } catch {
          // ignorar cuota
        }
      }
    } catch {
      // mantener valor en memoria
    }
  }

  async function hydrateDeviceThumbnailsFromDisk(): Promise<void> {
    if (!isTauriRuntime()) return
    try {
      const raw = await loadDeviceThumbnailsFromDisk()
      if (!raw) {
        // Migrar miniaturas que ya existan en recientes o localStorage hacia disco.
        let seeded = false
        for (const r of recentHosts.value) {
          if (r.thumbnail && !deviceThumbnails.value[r.device_id]) {
            deviceThumbnails.value[r.device_id] = r.thumbnail
            seeded = true
          }
        }
        if (seeded || Object.keys(deviceThumbnails.value).length > 0) {
          void saveDeviceThumbnails(JSON.stringify(deviceThumbnails.value)).catch(() => {})
        }
        return
      }
      const parsed = JSON.parse(raw) as Record<string, string>
      if (parsed && typeof parsed === 'object' && !Array.isArray(parsed)) {
        deviceThumbnails.value = { ...deviceThumbnails.value, ...parsed }
        try {
          localStorage.setItem(LS_DEVICE_THUMBNAILS, JSON.stringify(deviceThumbnails.value))
        } catch {
          // ignorar cuota si hay muchos equipos
        }
      }
    } catch {
      // mantener valor en memoria
    }
  }

  function persistDeviceThumbnails(): void {
    const serialized = JSON.stringify(deviceThumbnails.value)
    try {
      localStorage.setItem(LS_DEVICE_THUMBNAILS, serialized)
    } catch {
      // ignorar cuota de localStorage: en disco (app_config_dir) sí se guarda completo
    }
    if (isTauriRuntime()) {
      void saveDeviceThumbnails(serialized).catch(() => {})
    }
  }

  function getDeviceThumbnail(deviceId: string): string | undefined {
    const clean = deviceId.replace(/\D/g, '')
    if (!clean) return undefined
    return (
      deviceThumbnails.value[clean] ??
      recentHosts.value.find((h) => h.device_id === clean)?.thumbnail
    )
  }

  function persistRecentHosts(): void {
    const serialized = JSON.stringify(recentHosts.value)
    try {
      localStorage.setItem(LS_RECENT_HOSTS, serialized)
    } catch {
      // Si se llena localStorage, conservar solo los 6 más recientes sin miniatura extra.
      try {
        const trimmed = recentHosts.value.slice(0, 6).map((h) => ({ ...h, thumbnail: undefined }))
        localStorage.setItem(LS_RECENT_HOSTS, JSON.stringify(trimmed))
      } catch {
        // ignorar
      }
    }
    if (isTauriRuntime()) {
      void saveRecentHosts(serialized).catch(() => {})
    }
  }

  function recordRecentHost(rawDeviceId: string, customName?: string): void {
    const clean = rawDeviceId.replace(/\D/g, '')
    if (clean.length !== 9) return
    activeRemoteDeviceId.value = clean
    const existing = recentHosts.value.find((h) => h.device_id === clean)
    const saved = savedDevices.value.find((d) => d.device_id === clean)
    const record: RecentHostRecord = {
      device_id: clean,
      custom_name: customName || saved?.custom_name || existing?.custom_name,
      last_connected_at: new Date().toISOString(),
      thumbnail: existing?.thumbnail ?? deviceThumbnails.value[clean],
    }
    recentHosts.value = [
      record,
      ...recentHosts.value.filter((h) => h.device_id !== clean),
    ].slice(0, MAX_RECENT_HOSTS)
    persistRecentHosts()
  }

  function updateRecentThumbnail(deviceId: string, thumbnailDataUrl: string): void {
    const clean = deviceId.replace(/\D/g, '')
    if (!clean) return
    deviceThumbnails.value = {
      ...deviceThumbnails.value,
      [clean]: thumbnailDataUrl,
    }
    persistDeviceThumbnails()

    const idx = recentHosts.value.findIndex((h) => h.device_id === clean)
    if (idx === -1) return
    const current = recentHosts.value[idx]
    if (!current) return
    recentHosts.value[idx] = {
      ...current,
      thumbnail: thumbnailDataUrl,
    }
    persistRecentHosts()
  }

  function removeRecentHost(deviceId: string): void {
    const clean = deviceId.replace(/\D/g, '')
    recentHosts.value = recentHosts.value.filter((h) => h.device_id !== clean)
    persistRecentHosts()
  }

  function resolveDeviceLabel(deviceId: string): string {
    const clean = deviceId.replace(/\D/g, '')
    const saved = savedDevices.value.find((d) => d.device_id === clean)
    if (saved?.custom_name) return saved.custom_name
    const recent = recentHosts.value.find((h) => h.device_id === clean)
    if (recent?.custom_name) return recent.custom_name
    if (clean.length === 9) {
      return `${clean.slice(0, 3)} ${clean.slice(3, 6)} ${clean.slice(6, 9)}`
    }
    return deviceId || 'Sesión remota'
  }

  function openRemoteTab(sessionId: string, deviceId: string): RemoteSessionTab {
    const cleanId = deviceId.replace(/\D/g, '') || deviceId
    const existing = remoteTabs.value.find((t) => t.sessionId === sessionId)
    if (existing) {
      activeTabSessionId.value = existing.sessionId
      activeRemoteDeviceId.value = existing.deviceId
      return existing
    }
    const tab: RemoteSessionTab = {
      sessionId,
      deviceId: cleanId,
      label: resolveDeviceLabel(cleanId),
    }
    remoteTabs.value = [...remoteTabs.value, tab]
    activeTabSessionId.value = sessionId
    activeRemoteDeviceId.value = cleanId
    return tab
  }

  async function focusRemoteTab(sessionId: string): Promise<void> {
    const tab = remoteTabs.value.find((t) => t.sessionId === sessionId)
    if (!tab) return
    activeTabSessionId.value = tab.sessionId
    activeRemoteDeviceId.value = tab.deviceId
    if (isTauriRuntime()) {
      try {
        await setFocusedSession(tab.sessionId)
      } catch {
        // ignorar si la sesión ya se está cerrando
      }
    }
  }

  /** Elimina la pestaña indicada y devuelve la siguiente pestaña a enfocar (o null si ya no quedan). */
  function closeRemoteTab(sessionId: string): RemoteSessionTab | null {
    const idx = remoteTabs.value.findIndex((t) => t.sessionId === sessionId)
    if (idx === -1) {
      return remoteTabs.value.find((t) => t.sessionId === activeTabSessionId.value) ?? null
    }
    const remaining = remoteTabs.value.filter((t) => t.sessionId !== sessionId)
    remoteTabs.value = remaining
    if (activeTabSessionId.value === sessionId) {
      const next = remaining[Math.min(idx, remaining.length - 1)] ?? null
      activeTabSessionId.value = next?.sessionId ?? null
      activeRemoteDeviceId.value = next?.deviceId ?? null
      if (next && isTauriRuntime()) {
        void setFocusedSession(next.sessionId).catch(() => {})
      }
      return next
    }
    return remoteTabs.value.find((t) => t.sessionId === activeTabSessionId.value) ?? null
  }

  return {
    brand,
    device,
    system,
    config,
    runtimeAvailable,
    initError,
    themeMode,
    serverHost,
    onlineConnected,
    autoReconnecting,
    reconnectAttempt,
    serverConnecting,
    serverError,
    accountToken,
    accountUser,
    savedDevices,
    recentHosts,
    deviceThumbnails,
    getDeviceThumbnail,
    activeRemoteDeviceId,
    remoteTabs,
    activeTabSessionId,
    unattendedStatus,
    availableGroups,
    accountDialogOpen,
    serverDialogOpen,
    remoteFullscreen,
    updateInfo,
    updateDialogOpen,
    updateInstalling,
    updateError,
    devicePresence,
    isPortable,
    minimizeToTray,
    deviceAlias,
    startWithWindows,
    sessionHistory,
    installingApp,
    formattedDeviceId,
    identityUrl,
    signalingUrl,
    setServerHost,
    setTheme,
    toggleTheme,
    refreshUnattendedStatus,
    connectToServer,
    handleSignalingDisconnected,
    login,
    registerAccount,
    logout,
    refreshSavedDevices,
    saveDevice,
    removeSavedDevice,
    refreshPresence,
    isDeviceOnline,
    toggleMinimizeToTray,
    updateDeviceAlias,
    toggleStartWithWindows,
    refreshSessionHistory,
    recordSessionStart,
    recordSessionEnd,
    clearHistory,
    savedPasswordHosts,
    refreshSavedPasswordHosts,
    hasSavedPassword,
    getRememberedPassword,
    rememberHostPassword,
    forgetHostPassword,
    installPortableApp,
    recordRecentHost,
    updateRecentThumbnail,
    removeRecentHost,
    openRemoteTab,
    focusRemoteTab,
    closeRemoteTab,
    checkUpdates,
    applyUpdate,
    initialize,
  }
})
