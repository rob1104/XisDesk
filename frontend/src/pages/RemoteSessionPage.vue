<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from 'vue'
import { useQuasar } from 'quasar'
import { useRouter } from 'vue-router'
import type { UnlistenFn } from '@tauri-apps/api/event'
import { getCurrentWindow } from '@tauri-apps/api/window'
import { useAppStore } from '../stores/appStore'
import {
  disconnectSession,
  listenRemoteClipboard,
  listenRemoteFrame,
  listenRemoteMonitors,
  selectRemoteMonitor,
  sendClipboardText,
  sendInputEvent,
  setStreamQuality,
  type MonitorInfo,
  type MouseButton,
  type SpecialCombo,
} from '../services/ipc'

const $q = useQuasar()
const router = useRouter()
const store = useAppStore()

const viewportEl = ref<HTMLElement | null>(null)
const imgEl = ref<HTMLImageElement | null>(null)
const aspectMode = ref<'fit' | 'actual' | 'stretch' | 'ratio169'>('fit')
const isFullscreen = ref(false)
const toolbarExpanded = ref(true)

// Múltiples monitores
const monitors = ref<MonitorInfo[]>([])
const selectedMonitorId = ref(0)

// Calidad de conexión
const qualityPreset = ref<'low' | 'balanced' | 'high' | 'native'>('high')
const targetFps = ref(24)

// Portapapeles por sesión (opt-in)
const clipboardEnabled = ref(true)

const frameDataUrl = ref<string | null>(null)
const remoteWidth = ref(0)
const remoteHeight = ref(0)
const frameCount = ref(0)

const unlisteners: UnlistenFn[] = []
let lastMoveSent = 0
let moveInFlight = false
let pendingMove: { x: number; y: number } | null = null
let lastThumbnailCaptured = 0

const monitorOptions = computed(() => {
  if (monitors.value.length === 0) {
    return [{ label: 'Monitor 1', value: 0 }]
  }
  return monitors.value.map((m, idx) => ({
    label: `Mon ${idx + 1} (${m.width}×${m.height})${m.is_primary ? ' ★' : ''}`,
    value: m.id,
  }))
})

const qualityOptions = [
  { label: 'Baja (960p)', value: 'low' },
  { label: 'Balanceada (720p+)', value: 'balanced' },
  { label: 'Alta (1600p)', value: 'high' },
  { label: 'Nativa (máxima)', value: 'native' },
]

const aspectOptions = [
  { label: 'Ajustar', value: 'fit' },
  { label: '1:1', value: 'actual' },
  { label: 'Estirar', value: 'stretch' },
  { label: '16:9', value: 'ratio169' },
]

const fpsOptions = [15, 24, 30]

const imageClass = computed(() => {
  switch (aspectMode.value) {
    case 'actual':
      return 'actual-img'
    case 'stretch':
      return 'stretch-img'
    case 'ratio169':
      return 'ratio-169-img'
    default:
      return 'fit-img'
  }
})

function captureThumbnail(dataUrl: string): void {
  const targetId = store.activeRemoteDeviceId
  if (!targetId) return
  const now = performance.now()
  if (lastThumbnailCaptured > 0 && now - lastThumbnailCaptured < 8000) return
  lastThumbnailCaptured = now

  const img = new Image()
  img.onload = () => {
    const thumbW = 320
    const thumbH = Math.max(1, Math.round((img.naturalHeight / Math.max(1, img.naturalWidth)) * thumbW))
    const canvas = document.createElement('canvas')
    canvas.width = thumbW
    canvas.height = thumbH
    const ctx = canvas.getContext('2d')
    if (!ctx) return
    ctx.drawImage(img, 0, 0, thumbW, thumbH)
    try {
      const thumbUrl = canvas.toDataURL('image/jpeg', 0.65)
      store.updateRecentThumbnail(targetId, thumbUrl)
    } catch {
      // ignorar si el canvas falla
    }
  }
  img.src = dataUrl
}

function onKeyDown(e: KeyboardEvent): void {
  if (e.key === 'Escape' && isFullscreen.value) {
    void setFullscreenState(false)
  }
}

function onBrowserFullscreenChange(): void {
  if (!store.runtimeAvailable) {
    const active = Boolean(document.fullscreenElement)
    isFullscreen.value = active
    store.remoteFullscreen = active
    toolbarExpanded.value = true
  }
}

onMounted(async () => {
  window.addEventListener('keydown', onKeyDown)
  document.addEventListener('fullscreenchange', onBrowserFullscreenChange)

  if (!store.runtimeAvailable) return

  unlisteners.push(
    await listenRemoteFrame((payload) => {
      const url = `data:image/jpeg;base64,${payload.jpeg_base64}`
      remoteWidth.value = payload.width
      remoteHeight.value = payload.height
      frameDataUrl.value = url
      frameCount.value += 1
      captureThumbnail(url)
    }),
  )
  unlisteners.push(
    await listenRemoteMonitors((list) => {
      monitors.value = list
      const primary = list.find((m) => m.is_primary)
      if (primary) {
        selectedMonitorId.value = primary.id
      }
    }),
  )
  unlisteners.push(
    await listenRemoteClipboard(async (payload) => {
      if (!clipboardEnabled.value) return
      try {
        await navigator.clipboard.writeText(payload.text)
        $q.notify({
          type: 'info',
          message: 'Portapapeles actualizado desde el equipo remoto.',
        })
      } catch {
        // Algunos contextos bloquean escritura sin interacción de usuario.
      }
    }),
  )
})

onBeforeUnmount(() => {
  window.removeEventListener('keydown', onKeyDown)
  document.removeEventListener('fullscreenchange', onBrowserFullscreenChange)
  for (const unlisten of unlisteners) {
    unlisten()
  }
  if (isFullscreen.value || store.remoteFullscreen) {
    void setFullscreenState(false)
  }
})

async function handleSelectMonitor(id: number): Promise<void> {
  selectedMonitorId.value = id
  try {
    await selectRemoteMonitor(id)
  } catch (err) {
    $q.notify({ type: 'warning', message: err instanceof Error ? err.message : String(err) })
  }
}

async function applyQuality(): Promise<void> {
  const settings =
    qualityPreset.value === 'low'
      ? { maxWidth: 960, jpegQuality: 55 }
      : qualityPreset.value === 'balanced'
        ? { maxWidth: 1280, jpegQuality: 68 }
        : qualityPreset.value === 'native'
          ? { maxWidth: 0, jpegQuality: 88 }
          : { maxWidth: 1600, jpegQuality: 72 }
  try {
    await setStreamQuality(settings.maxWidth, settings.jpegQuality, targetFps.value)
  } catch (err) {
    $q.notify({ type: 'warning', message: err instanceof Error ? err.message : String(err) })
  }
}

async function handleSendClipboard(): Promise<void> {
  if (!clipboardEnabled.value) {
    $q.notify({ type: 'info', message: 'Activa el portapapeles de la sesión primero.' })
    return
  }
  try {
    const text = await navigator.clipboard.readText()
    if (!text) {
      $q.notify({ type: 'info', message: 'El portapapeles local no contiene texto.' })
      return
    }
    await sendClipboardText(text)
    $q.notify({ type: 'positive', message: 'Portapapeles enviado al equipo remoto.' })
  } catch (err) {
    $q.notify({ type: 'warning', message: err instanceof Error ? err.message : String(err) })
  }
}

function mapMouseButton(btn: number): MouseButton | null {
  switch (btn) {
    case 0:
      return 'left'
    case 1:
      return 'middle'
    case 2:
      return 'right'
    case 3:
      return 'back'
    case 4:
      return 'forward'
    default:
      return null
  }
}

function mapCoords(e: MouseEvent): { x: number; y: number } | null {
  if (!imgEl.value || remoteWidth.value === 0 || remoteHeight.value === 0) return null
  const rect = imgEl.value.getBoundingClientRect()
  if (rect.width === 0 || rect.height === 0) return null
  const nx = Math.max(0, Math.min(1, (e.clientX - rect.left) / rect.width))
  const ny = Math.max(0, Math.min(1, (e.clientY - rect.top) / rect.height))
  return {
    x: Math.round(nx * remoteWidth.value),
    y: Math.round(ny * remoteHeight.value),
  }
}

function flushMouseMove(): void {
  if (moveInFlight || !pendingMove) return
  const next = pendingMove
  pendingMove = null
  moveInFlight = true
  lastMoveSent = performance.now()
  void sendInputEvent({
    type: 'mouse_move',
    x: next.x,
    y: next.y,
    monitor_id: selectedMonitorId.value,
  })
    .catch(() => {})
    .finally(() => {
      moveInFlight = false
      if (pendingMove) {
        flushMouseMove()
      }
    })
}

function handleMouseMove(e: MouseEvent): void {
  const coords = mapCoords(e)
  if (!coords) return
  pendingMove = coords
  if (!moveInFlight && performance.now() - lastMoveSent >= 16) {
    flushMouseMove()
  }
}

function handleMouseButton(e: MouseEvent, pressed: boolean): void {
  const button = mapMouseButton(e.button)
  if (!button) return
  pendingMove = null
  const coords = mapCoords(e)
  // Enviar posición y clic de inmediato sin esperar a movimientos previos.
  if (coords) {
    void sendInputEvent({
      type: 'mouse_move',
      x: coords.x,
      y: coords.y,
      monitor_id: selectedMonitorId.value,
    }).catch(() => {})
  }
  void sendInputEvent({ type: 'mouse_button', button, pressed }).catch(() => {})
}

async function handleWheel(e: WheelEvent): Promise<void> {
  const deltaY = e.deltaY < 0 ? 120 : e.deltaY > 0 ? -120 : 0
  const deltaX = e.deltaX < 0 ? -120 : e.deltaX > 0 ? 120 : 0
  await sendInputEvent({ type: 'mouse_wheel', delta_x: deltaX, delta_y: deltaY }).catch(() => {})
}

async function sendSpecialCombo(combo: SpecialCombo, label: string): Promise<void> {
  if (!frameDataUrl.value) {
    $q.notify({ type: 'info', message: `No hay sesión remota activa para enviar ${label}.` })
    return
  }
  try {
    await sendInputEvent({ type: 'special_combo', combo })
  } catch (err) {
    $q.notify({ type: 'warning', message: err instanceof Error ? err.message : String(err) })
  }
}

async function handleDisconnect(): Promise<void> {
  try {
    await setFullscreenState(false)
    await disconnectSession()
  } finally {
    frameDataUrl.value = null
    frameCount.value = 0
    void router.push('/')
  }
}

async function setFullscreenState(next: boolean): Promise<void> {
  try {
    if (store.runtimeAvailable) {
      await getCurrentWindow().setFullscreen(next)
    } else if (next && viewportEl.value && !document.fullscreenElement) {
      await viewportEl.value.requestFullscreen()
    } else if (!next && document.fullscreenElement) {
      await document.exitFullscreen()
    }
    isFullscreen.value = next
    store.remoteFullscreen = next
    toolbarExpanded.value = !next
  } catch {
    // fallback visual para que al menos se maximice el lienzo en WebView2
    isFullscreen.value = next
    store.remoteFullscreen = next
    toolbarExpanded.value = !next
  }
}

async function toggleFullscreen(): Promise<void> {
  await setFullscreenState(!isFullscreen.value)
}
</script>

<template>
  <div
    ref="viewportEl"
    class="remote-shell"
    :class="isFullscreen ? 'remote-shell--fullscreen' : ''"
  >
    <!-- Barra de herramientas delgada estilo AnyDesk/RustDesk -->
    <div
      v-if="!isFullscreen || toolbarExpanded"
      class="remote-toolbar row items-center no-wrap q-px-sm"
      :class="isFullscreen ? 'remote-toolbar--floating' : ''"
    >
      <q-select
        :model-value="selectedMonitorId"
        :options="monitorOptions"
        emit-value
        map-options
        dense
        borderless
        options-dense
        dark
        class="toolbar-select q-mr-xs"
        style="min-width: 112px"
        @update:model-value="handleSelectMonitor"
      >
        <template #prepend>
          <q-icon name="monitor" size="15px" color="grey-4" />
        </template>
      </q-select>

      <q-separator vertical dark inset class="q-mx-xs" />

      <q-select
        v-model="qualityPreset"
        :options="qualityOptions"
        emit-value
        map-options
        dense
        borderless
        options-dense
        dark
        class="toolbar-select q-mr-xs"
        style="min-width: 128px"
        @update:model-value="applyQuality"
      >
        <template #prepend>
          <q-icon name="hd" size="15px" color="primary" />
        </template>
      </q-select>

      <q-select
        v-model="targetFps"
        :options="fpsOptions"
        dense
        borderless
        options-dense
        dark
        suffix="fps"
        class="toolbar-select q-mr-xs"
        style="min-width: 66px"
        @update:model-value="applyQuality"
      />

      <q-select
        v-model="aspectMode"
        :options="aspectOptions"
        emit-value
        map-options
        dense
        borderless
        options-dense
        dark
        class="toolbar-select"
        style="min-width: 82px"
      >
        <template #prepend>
          <q-icon name="aspect_ratio" size="15px" color="grey-4" />
        </template>
      </q-select>

      <q-space />

      <span v-if="remoteWidth > 0" class="text-caption text-grey-5 q-mr-sm gt-xs">
        {{ remoteWidth }}×{{ remoteHeight }} · #{{ frameCount }}
      </span>

      <q-btn
        flat
        dense
        round
        size="sm"
        :color="clipboardEnabled ? 'primary' : 'grey-5'"
        icon="content_paste"
        @click="clipboardEnabled = !clipboardEnabled"
      >
        <q-tooltip>
          Portapapeles {{ clipboardEnabled ? 'activado' : 'desactivado' }} (clic para alternar)
        </q-tooltip>
      </q-btn>

      <q-btn
        flat
        dense
        round
        size="sm"
        color="grey-3"
        icon="content_paste_go"
        aria-label="Enviar portapapeles"
        @click="handleSendClipboard"
      >
        <q-tooltip>Enviar portapapeles local al equipo remoto</q-tooltip>
      </q-btn>

      <q-btn
        flat
        dense
        round
        size="sm"
        color="grey-3"
        icon="folder_copy"
        aria-label="Transferir archivos"
        @click="router.push('/files')"
      >
        <q-tooltip>Transferencia de archivos (SHA-256)</q-tooltip>
      </q-btn>

      <q-btn-dropdown flat dense round size="sm" color="grey-3" icon="keyboard" dropdown-icon="none">
        <q-list dense style="min-width: 210px">
          <q-item
            clickable
            v-close-popup
            @click="sendSpecialCombo('ctrl_shift_esc', 'Ctrl+Shift+Esc')"
          >
            <q-item-section>Administrador de tareas</q-item-section>
          </q-item>
          <q-item clickable v-close-popup @click="sendSpecialCombo('alt_tab', 'Alt+Tab')">
            <q-item-section>Cambiar ventana (Alt + Tab)</q-item-section>
          </q-item>
          <q-item clickable v-close-popup @click="sendSpecialCombo('win_lock', 'Win+L')">
            <q-item-section>Bloquear (Win + L)</q-item-section>
          </q-item>
          <q-item
            clickable
            v-close-popup
            @click="sendSpecialCombo('ctrl_alt_del', 'Ctrl+Alt+Supr')"
          >
            <q-item-section>Ctrl + Alt + Supr</q-item-section>
          </q-item>
        </q-list>
      </q-btn-dropdown>

      <q-btn
        v-if="isFullscreen"
        flat
        dense
        round
        size="sm"
        color="grey-3"
        icon="expand_less"
        @click="toolbarExpanded = false"
      >
        <q-tooltip>Ocultar barra</q-tooltip>
      </q-btn>

      <q-btn
        flat
        dense
        round
        size="sm"
        color="grey-3"
        :icon="isFullscreen ? 'fullscreen_exit' : 'fullscreen'"
        aria-label="Pantalla completa"
        @click="toggleFullscreen"
      >
        <q-tooltip>{{ isFullscreen ? 'Salir de pantalla completa (Esc)' : 'Pantalla completa' }}</q-tooltip>
      </q-btn>

      <q-btn
        unelevated
        dense
        no-caps
        size="sm"
        color="negative"
        icon="call_end"
        label="Desconectar"
        class="q-ml-xs q-px-sm"
        @click="handleDisconnect"
      />
    </div>

    <!-- Pestaña flotante mínima para mostrar la barra en pantalla completa -->
    <div v-else class="toolbar-handle" @click="toolbarExpanded = true">
      <q-icon name="expand_more" size="16px" />
      <span class="text-caption q-ml-xs">XisDesk</span>
    </div>

    <!-- Lienzo de escritorio remoto a pantalla completa sin bordes ni desperdicio -->
    <div
      class="remote-canvas"
      :class="{ 'remote-canvas--scroll': aspectMode === 'actual' }"
      @contextmenu.prevent
    >
      <img
        v-if="frameDataUrl"
        ref="imgEl"
        :src="frameDataUrl"
        alt="Escritorio remoto"
        draggable="false"
        :class="imageClass"
        @mousemove="handleMouseMove"
        @mousedown="handleMouseButton($event, true)"
        @mouseup="handleMouseButton($event, false)"
        @wheel.prevent="handleWheel"
      />

      <div v-else class="column items-center justify-center full-height q-pa-xl text-center">
        <q-icon name="desktop_windows" size="56px" color="grey-7" class="q-mb-sm" />
        <div class="text-h6 text-grey-3">Esperando transmisión de pantalla</div>
        <div class="text-body2 text-grey-5 q-mt-xs" style="max-width: 520px">
          Conéctate desde <strong>Nueva conexión</strong>, solicita acceso al ID remoto y espera a
          que el equipo anfitrión acepte la conexión.
        </div>
      </div>
    </div>
  </div>
</template>

<style scoped>
.remote-shell {
  position: relative;
  display: flex;
  flex-direction: column;
  width: 100%;
  height: calc(100vh - 45px);
  background: #000;
  overflow: hidden;
}

.remote-shell--fullscreen {
  position: fixed;
  inset: 0;
  width: 100vw;
  height: 100vh;
  z-index: 3000;
}

.remote-toolbar {
  height: 36px;
  min-height: 36px;
  background: #11161d;
  border-bottom: 1px solid rgba(255, 255, 255, 0.08);
  color: #e5e7eb;
  overflow-x: auto;
}

.remote-toolbar--floating {
  position: absolute;
  top: 0;
  left: 50%;
  transform: translateX(-50%);
  width: auto;
  max-width: 98vw;
  border-radius: 0 0 10px 10px;
  border: 1px solid rgba(255, 255, 255, 0.14);
  border-top: none;
  background: rgba(17, 22, 29, 0.92);
  backdrop-filter: blur(8px);
  z-index: 10;
  box-shadow: 0 8px 24px rgba(0, 0, 0, 0.5);
}

.toolbar-handle {
  position: absolute;
  top: 0;
  left: 50%;
  transform: translateX(-50%);
  display: flex;
  align-items: center;
  padding: 2px 12px;
  border-radius: 0 0 8px 8px;
  background: rgba(17, 22, 29, 0.72);
  color: #e5e7eb;
  cursor: pointer;
  z-index: 10;
  opacity: 0.45;
  transition: opacity 0.15s ease;
}

.toolbar-handle:hover {
  opacity: 1;
}

.toolbar-select :deep(.q-field__control) {
  min-height: 28px;
  height: 28px;
  font-size: 12px;
}

.toolbar-select :deep(.q-field__native) {
  min-height: 28px;
  padding-top: 0;
  padding-bottom: 0;
}

.remote-canvas {
  flex: 1;
  width: 100%;
  height: 100%;
  display: flex;
  align-items: center;
  justify-content: center;
  background: #000;
  overflow: hidden;
}

.remote-canvas--scroll {
  overflow: auto;
  align-items: flex-start;
  justify-content: flex-start;
}

.fit-img {
  width: 100%;
  height: 100%;
  object-fit: contain;
  cursor: default;
  user-select: none;
}

.actual-img {
  width: auto;
  height: auto;
  max-width: none;
  max-height: none;
  cursor: default;
  user-select: none;
}

.stretch-img {
  width: 100%;
  height: 100%;
  object-fit: fill;
  cursor: default;
  user-select: none;
}

.ratio-169-img {
  width: 100%;
  height: 100%;
  max-width: 100%;
  max-height: 100%;
  aspect-ratio: 16 / 9;
  object-fit: contain;
  cursor: default;
  user-select: none;
}
</style>
