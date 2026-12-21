import { defineStore } from 'pinia'
import { ref, watch } from 'vue'
import { getDefaultPaths, isTauriRuntime, type DefaultPaths } from '../services/ipc'

export type QualityPreset = 'quality' | 'balanced' | 'speed'
export type RemoteCursorMode = 'disabled' | 'show' | 'auto'
export type DisplayViewMode = 'original' | 'best_fit' | 'stretch'
export type FullscreenBehavior = 'auto' | 'exclusive' | 'windowed'
export type GraphicsAccelMode = 'direct3d' | 'opengl' | 'directdraw' | 'software'
export type PerHostConfigMode = 'standard' | 'remember_per_host'
export type PathMode = 'auto' | 'custom'
export type ChatHistoryMode = 'disabled' | 'auto' | 'custom'

export interface PerHostDisplayPrefs {
  qualityPreset: QualityPreset
  viewMode: DisplayViewMode
  cursorMode: RemoteCursorMode
}

export interface UserPreferences {
  // Calidad y visualización
  qualityPreset: QualityPreset
  cursorMode: RemoteCursorMode
  followRemoteCursor: boolean
  followRemoteFocus: boolean
  showResizeAssistant: boolean
  viewMode: DisplayViewMode
  autoScrollOriginalMode: boolean
  startInFullscreen: boolean
  fullscreenBehavior: FullscreenBehavior
  // Aceleración gráfica y por puesto
  graphicsAccel: GraphicsAccelMode
  color16Bit: boolean
  perHostConfigMode: PerHostConfigMode
  // Grabación
  recordIncoming: boolean
  recordOutgoing: boolean
  recordingPathMode: PathMode
  recordingCustomPath: string
  // Diversos
  overlapTaskbarWhenMaximized: boolean
  commentOnSessionClose: boolean
  openAddressBookOnStart: boolean
  showIncomingWindowOnChat: boolean
  showIncomingNotifications: boolean
  soundOnIncomingRequest: boolean
  transferHotkeys: boolean
  // Capturas de pantalla
  screenshotPathMode: PathMode
  screenshotCustomPath: string
  // Historial de chat
  chatHistoryMode: ChatHistoryMode
  chatCustomPath: string
  // Visibilidad del estado en línea
  showOnlineStatus: boolean
}

const LS_PREFS_KEY = 'xisdesk_user_preferences_v1'
const LS_PER_HOST_KEY = 'xisdesk_per_host_prefs_v1'

export const DEFAULT_PREFERENCES: UserPreferences = {
  qualityPreset: 'quality',
  cursorMode: 'auto',
  followRemoteCursor: false,
  followRemoteFocus: false,
  showResizeAssistant: false,
  viewMode: 'best_fit',
  autoScrollOriginalMode: false,
  startInFullscreen: false,
  fullscreenBehavior: 'auto',
  graphicsAccel: 'direct3d',
  color16Bit: false,
  perHostConfigMode: 'remember_per_host',
  recordIncoming: false,
  recordOutgoing: false,
  recordingPathMode: 'auto',
  recordingCustomPath: '',
  overlapTaskbarWhenMaximized: false,
  commentOnSessionClose: false,
  openAddressBookOnStart: false,
  showIncomingWindowOnChat: false,
  showIncomingNotifications: true,
  soundOnIncomingRequest: true,
  transferHotkeys: true,
  screenshotPathMode: 'auto',
  screenshotCustomPath: '',
  chatHistoryMode: 'auto',
  chatCustomPath: '',
  showOnlineStatus: true,
}

function loadPreferences(): UserPreferences {
  try {
    const raw = localStorage.getItem(LS_PREFS_KEY)
    if (!raw) return { ...DEFAULT_PREFERENCES }
    const parsed = JSON.parse(raw) as Partial<UserPreferences>
    return { ...DEFAULT_PREFERENCES, ...parsed }
  } catch {
    return { ...DEFAULT_PREFERENCES }
  }
}

function loadPerHostPrefs(): Record<string, PerHostDisplayPrefs> {
  try {
    const raw = localStorage.getItem(LS_PER_HOST_KEY)
    if (!raw) return {}
    return JSON.parse(raw) as Record<string, PerHostDisplayPrefs>
  } catch {
    return {}
  }
}

export const usePreferencesStore = defineStore('preferences', () => {
  const prefs = ref<UserPreferences>(loadPreferences())
  const perHost = ref<Record<string, PerHostDisplayPrefs>>(loadPerHostPrefs())
  const defaultPaths = ref<DefaultPaths>({
    videos_dir: 'Videos\\XisDesk',
    pictures_dir: 'Imágenes\\XisDesk',
    chat_dir: 'AppData\\XisDesk\\chat',
  })

  watch(
    prefs,
    (val) => {
      try {
        localStorage.setItem(LS_PREFS_KEY, JSON.stringify(val))
      } catch {
        // ignorar cuota
      }
    },
    { deep: true },
  )

  watch(
    perHost,
    (val) => {
      try {
        localStorage.setItem(LS_PER_HOST_KEY, JSON.stringify(val))
      } catch {
        // ignorar cuota
      }
    },
    { deep: true },
  )

  async function loadDefaultPaths(): Promise<void> {
    if (!isTauriRuntime()) return
    try {
      defaultPaths.value = await getDefaultPaths()
    } catch {
      // mantener rutas por defecto
    }
  }

  function resetDefaults(): void {
    prefs.value = { ...DEFAULT_PREFERENCES }
  }

  function getHostPrefs(deviceId: string | null | undefined): PerHostDisplayPrefs {
    const clean = (deviceId ?? '').replace(/\D/g, '')
    if (prefs.value.perHostConfigMode === 'remember_per_host' && clean && perHost.value[clean]) {
      return perHost.value[clean]
    }
    return {
      qualityPreset: prefs.value.qualityPreset,
      viewMode: prefs.value.viewMode,
      cursorMode: prefs.value.cursorMode,
    }
  }

  function saveHostPrefs(deviceId: string | null | undefined, patch: Partial<PerHostDisplayPrefs>): void {
    if (prefs.value.perHostConfigMode !== 'remember_per_host') return
    const clean = (deviceId ?? '').replace(/\D/g, '')
    if (!clean) return
    const prev = getHostPrefs(clean)
    perHost.value = {
      ...perHost.value,
      [clean]: { ...prev, ...patch },
    }
  }

  function effectiveRecordingDir(): string | undefined {
    return prefs.value.recordingPathMode === 'custom' && prefs.value.recordingCustomPath.trim()
      ? prefs.value.recordingCustomPath.trim()
      : undefined
  }

  function effectiveScreenshotDir(): string | undefined {
    return prefs.value.screenshotPathMode === 'custom' && prefs.value.screenshotCustomPath.trim()
      ? prefs.value.screenshotCustomPath.trim()
      : undefined
  }

  function effectiveChatDir(): string | undefined {
    return prefs.value.chatHistoryMode === 'custom' && prefs.value.chatCustomPath.trim()
      ? prefs.value.chatCustomPath.trim()
      : undefined
  }

  return {
    prefs,
    perHost,
    defaultPaths,
    loadDefaultPaths,
    resetDefaults,
    getHostPrefs,
    saveHostPrefs,
    effectiveRecordingDir,
    effectiveScreenshotDir,
    effectiveChatDir,
  }
})
