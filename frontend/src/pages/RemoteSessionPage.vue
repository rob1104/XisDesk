<script setup lang="ts">
import { onBeforeUnmount, onMounted, ref } from 'vue'
import { useQuasar } from 'quasar'
import { useRouter } from 'vue-router'
import type { UnlistenFn } from '@tauri-apps/api/event'
import { useAppStore } from '../stores/appStore'
import {
  disconnectSession,
  listenRemoteFrame,
  sendInputEvent,
  type MouseButton,
  type SpecialCombo,
} from '../services/ipc'

const $q = useQuasar()
const router = useRouter()
const store = useAppStore()

const viewportEl = ref<HTMLElement | null>(null)
const imgEl = ref<HTMLImageElement | null>(null)
const scaleMode = ref<'fit' | 'actual'>('fit')
const isFullscreen = ref(false)

const frameDataUrl = ref<string | null>(null)
const remoteWidth = ref(0)
const remoteHeight = ref(0)
const frameCount = ref(0)

let unlistenFrame: UnlistenFn | null = null
let lastMoveSent = 0

onMounted(async () => {
  if (!store.runtimeAvailable) return
  unlistenFrame = await listenRemoteFrame((payload) => {
    remoteWidth.value = payload.width
    remoteHeight.value = payload.height
    frameDataUrl.value = `data:image/jpeg;base64,${payload.jpeg_base64}`
    frameCount.value += 1
  })
})

onBeforeUnmount(() => {
  if (unlistenFrame) {
    unlistenFrame()
  }
})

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
    await sendInputEvent({ type: 'mouse_move', x: coords.x, y: coords.y, monitor_id: 0 })
  } catch {
    // Evita inundar notificaciones en movimiento continuo.
  }
}

async function handleMouseButton(e: MouseEvent, pressed: boolean): Promise<void> {
  const button = mapMouseButton(e.button)
  if (!button) return
  const coords = mapCoords(e)
  if (coords && pressed) {
    await sendInputEvent({ type: 'mouse_move', x: coords.x, y: coords.y, monitor_id: 0 }).catch(
      () => {},
    )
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
  <div ref="viewportEl" class="column q-gutter-md">
    <q-card flat bordered>
      <q-card-section class="q-py-sm row items-center q-col-gutter-sm">
        <div class="col-auto">
          <q-btn-toggle
            v-model="scaleMode"
            dense
            unelevated
            toggle-color="primary"
            :options="[
              { label: 'Ajustar', value: 'fit' },
              { label: '1:1', value: 'actual' },
            ]"
          />
        </div>

        <div v-if="remoteWidth > 0" class="col-auto text-caption text-grey">
          {{ remoteWidth }}×{{ remoteHeight }} · {{ frameCount }} frames
        </div>

        <q-space />

        <div class="col-auto row items-center q-gutter-xs">
          <q-btn-dropdown flat dense icon="keyboard" label="Atajos">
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
            color="negative"
            icon="call_end"
            label="Desconectar"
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
        :class="scaleMode === 'fit' ? 'fit-img' : 'actual-img'"
        @mousemove="handleMouseMove"
        @mousedown="handleMouseButton($event, true)"
        @mouseup="handleMouseButton($event, false)"
        @wheel.prevent="handleWheel"
      />

      <div v-else class="column items-center q-gutter-sm" style="max-width: 560px">
        <q-icon name="desktop_windows" size="56px" color="grey-6" />
        <div class="text-h6">Esperando transmisión de pantalla</div>
        <div class="text-body2 text-grey">
          Conéctate al servidor desde <strong>Inicio</strong>, solicita acceso al ID remoto y espera
          a que el equipo anfitrión acepte la conexión.
        </div>
      </div>
    </q-card>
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
</style>
