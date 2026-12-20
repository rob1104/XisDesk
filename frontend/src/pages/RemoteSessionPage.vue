<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from 'vue'
import { useQuasar } from 'quasar'
import { useRouter } from 'vue-router'
import type { UnlistenFn } from '@tauri-apps/api/event'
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

// Múltiples monitores
const monitors = ref<MonitorInfo[]>([])
const selectedMonitorId = ref(0)

// Calidad de conexión
const qualityPreset = ref<'low' | 'balanced' | 'high'>('balanced')
const targetFps = ref(10)

// Portapapeles por sesión (opt-in)
const clipboardEnabled = ref(true)

const frameDataUrl = ref<string | null>(null)
const remoteWidth = ref(0)
const remoteHeight = ref(0)
const frameCount = ref(0)

const unlisteners: UnlistenFn[] = []
let lastMoveSent = 0

const monitorOptions = computed(() => {
  if (monitors.value.length === 0) {
    return [{ label: 'Monitor 1 (principal)', value: 0 }]
  }
  return monitors.value.map((m, idx) => ({
    label: `Monitor ${idx + 1} (${m.width}×${m.height})${m.is_primary ? ' ★' : ''}`,
    value: m.id,
  }))
})

const qualityOptions = [
  { label: 'Baja (rápida)', value: 'low' },
  { label: 'Balanceada', value: 'balanced' },
  { label: 'Alta (nítida)', value: 'high' },
]

const aspectOptions = [
  { label: 'Ajustar', value: 'fit' },
  { label: '1:1', value: 'actual' },
  { label: 'Estirar', value: 'stretch' },
  { label: '16:9', value: 'ratio169' },
]

const fpsOptions = [5, 10, 15, 24]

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

onMounted(async () => {
  if (!store.runtimeAvailable) return
  unlisteners.push(
    await listenRemoteFrame((payload) => {
      remoteWidth.value = payload.width
      remoteHeight.value = payload.height
      frameDataUrl.value = `data:image/jpeg;base64,${payload.jpeg_base64}`
      frameCount.value += 1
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
  for (const unlisten of unlisteners) {
    unlisten()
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
      ? { maxWidth: 640, jpegQuality: 38 }
      : qualityPreset.value === 'high'
        ? { maxWidth: 1280, jpegQuality: 72 }
        : { maxWidth: 960, jpegQuality: 55 }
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

async function handleMouseMove(e: MouseEvent): Promise<void> {
  const now = performance.now()
  if (now - lastMoveSent < 30) return
  const coords = mapCoords(e)
  if (!coords) return
  lastMoveSent = now
  try {
    await sendInputEvent({
      type: 'mouse_move',
      x: coords.x,
      y: coords.y,
      monitor_id: selectedMonitorId.value,
    })
  } catch {
    // Evita saturar notificaciones en movimiento continuo.
  }
}

async function handleMouseButton(e: MouseEvent, pressed: boolean): Promise<void> {
  const button = mapMouseButton(e.button)
  if (!button) return
  const coords = mapCoords(e)
  if (coords && pressed) {
    await sendInputEvent({
      type: 'mouse_move',
      x: coords.x,
      y: coords.y,
      monitor_id: selectedMonitorId.value,
    }).catch(() => {})
  }
  await sendInputEvent({ type: 'mouse_button', button, pressed }).catch(() => {})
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
    await disconnectSession()
  } finally {
    frameDataUrl.value = null
    frameCount.value = 0
    void router.push('/')
  }
}

async function toggleFullscreen(): Promise<void> {
  if (!viewportEl.value) return
  try {
    if (!document.fullscreenElement) {
      await viewportEl.value.requestFullscreen()
      isFullscreen.value = true
    } else {
      await document.exitFullscreen()
      isFullscreen.value = false
    }
  } catch {
    $q.notify({ type: 'warning', message: 'El modo pantalla completa no está disponible.' })
  }
}
</script>

<template>
  <div ref="viewportEl" class="column q-gutter-sm q-pa-md">
    <q-card flat bordered>
      <q-card-section class="q-py-xs row items-center q-col-gutter-xs flex-wrap">
        <!-- Múltiples monitores -->
        <div class="col-auto">
          <q-select
            :model-value="selectedMonitorId"
            :options="monitorOptions"
            emit-value
            map-options
            dense
            outlined
            label="Monitor"
            style="min-width: 175px"
            @update:model-value="handleSelectMonitor"
          />
        </div>

        <!-- Calidad de conexión -->
        <div class="col-auto">
          <q-select
            v-model="qualityPreset"
            :options="qualityOptions"
            emit-value
            map-options
            dense
            outlined
            label="Calidad"
            style="min-width: 140px"
            @update:model-value="applyQuality"
          />
        </div>

        <!-- FPS -->
        <div class="col-auto">
          <q-select
            v-model="targetFps"
            :options="fpsOptions"
            dense
            outlined
            label="FPS"
            style="min-width: 78px"
            @update:model-value="applyQuality"
          />
        </div>

        <!-- Relación de aspecto / escala -->
        <div class="col-auto">
          <q-select
            v-model="aspectMode"
            :options="aspectOptions"
            emit-value
            map-options
            dense
            outlined
            label="Aspecto"
            style="min-width: 112px"
          />
        </div>

        <q-space />

        <!-- Portapapeles -->
        <div class="col-auto row items-center q-gutter-xs">
          <q-toggle
            v-model="clipboardEnabled"
            dense
            color="primary"
            label="Portapapeles"
            class="q-mr-xs"
          />
          <q-btn
            flat
            dense
            round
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
            icon="folder_copy"
            aria-label="Transferir archivos"
            @click="router.push('/files')"
          >
            <q-tooltip>Transferencia de archivos (SHA-256)</q-tooltip>
          </q-btn>

          <q-btn-dropdown flat dense icon="keyboard" label="Atajos" no-caps>
            <q-list dense>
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
                <q-item-section>Ctrl + Alt + Supr (requiere servicio)</q-item-section>
              </q-item>
            </q-list>
          </q-btn-dropdown>

          <q-btn
            flat
            dense
            round
            :icon="isFullscreen ? 'fullscreen_exit' : 'fullscreen'"
            aria-label="Pantalla completa"
            @click="toggleFullscreen"
          />

          <q-btn
            unelevated
            dense
            no-caps
            color="negative"
            icon="call_end"
            label="Desconectar"
            class="q-px-sm"
            @click="handleDisconnect"
          />
        </div>
      </q-card-section>
    </q-card>

    <q-card
      flat
      bordered
      class="remote-canvas flex flex-center text-center"
      :class="{ 'q-pa-xl': !frameDataUrl }"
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

      <div v-else class="column items-center q-gutter-sm" style="max-width: 560px">
        <q-icon name="desktop_windows" size="56px" color="grey-6" />
        <div class="text-h6">Esperando transmisión de pantalla</div>
        <div class="text-body2 text-grey">
          Conéctate al servidor desde <strong>Nueva conexión</strong>, solicita acceso al ID remoto
          y espera a que el equipo anfitrión acepte la conexión.
        </div>
      </div>
    </q-card>

    <div v-if="remoteWidth > 0" class="text-caption text-grey row justify-between q-px-xs">
      <span>Resolución remota: {{ remoteWidth }}×{{ remoteHeight }} · Monitor #{{ selectedMonitorId + 1 }}</span>
      <span>{{ frameCount }} frames recibidos</span>
    </div>
  </div>
</template>

<style scoped>
.remote-canvas {
  min-height: 460px;
  overflow: auto;
  background: #000;
}
.fit-img {
  width: 100%;
  max-height: 76vh;
  object-fit: contain;
  cursor: crosshair;
  user-select: none;
}
.actual-img {
  max-width: none;
  cursor: crosshair;
  user-select: none;
}
.stretch-img {
  width: 100%;
  height: 76vh;
  object-fit: fill;
  cursor: crosshair;
  user-select: none;
}
.ratio-169-img {
  width: 100%;
  max-height: 76vh;
  aspect-ratio: 16 / 9;
  object-fit: contain;
  cursor: crosshair;
  user-select: none;
}
</style>
