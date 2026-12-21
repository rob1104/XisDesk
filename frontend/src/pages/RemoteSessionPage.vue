<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref } from 'vue'
import { useQuasar } from 'quasar'
import { useRouter } from 'vue-router'
import type { UnlistenFn } from '@tauri-apps/api/event'
import { getCurrentWindow } from '@tauri-apps/api/window'
import { useAppStore } from '../stores/appStore'
import {
  disconnectSession,
  fileToBase64,
  getVideoStats,
  listenRemoteChat,
  listenRemoteClipboard,
  listenRemoteFrame,
  listenRemoteMonitors,
  pullLatestVideoFrame,
  requestRemoteKeyframe,
  requestRemoteMonitors,
  selectRemoteMonitor,
  sendChatMessage,
  sendClipboardText,
  sendFileBytesOverSession,
  sendFileOverSession,
  sendInputEvent,
  setClipboardSyncEnabled,
  setStreamQuality,
  type ChatMessage,
  type MonitorInfo,
  type MouseButton,
  type SpecialCombo,
  type VideoStats,
} from '../services/ipc'
import { playChatChime } from '../utils/notifySound'

const ALL_MONITORS_ID = 999

const $q = useQuasar()
const router = useRouter()
const store = useAppStore()

const viewportEl = ref<HTMLElement | null>(null)
const imgEl = ref<HTMLImageElement | null>(null)
const canvasEl = ref<HTMLCanvasElement | null>(null)
const hasH264Frame = ref(false)
const aspectMode = ref<'fit' | 'actual' | 'stretch' | 'ratio169'>('fit')
const isFullscreen = ref(false)
const toolbarExpanded = ref(true)

// Múltiples monitores
const monitors = ref<MonitorInfo[]>([])
const selectedMonitorId = ref(0)

// Calidad de conexión
const qualityPreset = ref<'low' | 'balanced' | 'high' | 'native'>('native')
const targetFps = ref(30)

// Portapapeles bidireccional automático
const clipboardEnabled = ref(true)

// Chat de sesión
const chatOpen = ref(false)
const chatMessages = ref<ChatMessage[]>([])
const chatInput = ref('')
const unreadChat = ref(0)
const chatScrollEl = ref<HTMLElement | null>(null)

// Drag & Drop directo sobre la pantalla remota
const isDraggingFile = ref(false)
const sendingDropped = ref(false)

const frameDataUrl = ref<string | null>(null)
const remoteWidth = ref(0)
const remoteHeight = ref(0)
const frameCount = ref(0)
const liveFps = ref(0)
const videoStats = ref<VideoStats | null>(null)

const unlisteners: UnlistenFn[] = []
let lastMoveSent = 0
let moveInFlight = false
let pendingMove: { x: number; y: number } | null = null
let lastThumbnailCaptured = 0
let renderLoopActive = false
let pullInFlight = false
let rafId: number | null = null
let fpsFramesSinceTick = 0
let fpsLastSample = performance.now()
let lastMonitorRetry = 0

const monitorOptions = computed(() => {
  if (monitors.value.length === 0) {
    return [{ label: 'Monitor 1', value: 0 }]
  }
  return monitors.value.map((m, idx) => {
    if (m.id === ALL_MONITORS_ID) {
      return { label: `Todas (${m.width}×${m.height})`, value: m.id }
    }
    return {
      label: `Mon ${idx + 1} (${m.width}×${m.height})${m.is_primary ? ' ★' : ''}`,
      value: m.id,
    }
  })
})

const qualityOptions = [
  { label: 'Baja (1024p)', value: 'low' },
  { label: 'Balanceada (1440p)', value: 'balanced' },
  { label: 'Alta (Full HD)', value: 'high' },
  { label: 'Nativa (máxima)', value: 'native' },
]

const aspectOptions = [
  { label: 'Ajustar', value: 'fit' },
  { label: '1:1', value: 'actual' },
  { label: 'Estirar', value: 'stretch' },
  { label: '16:9', value: 'ratio169' },
]

const fpsOptions = [15, 24, 30, 60]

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
    const thumbH = Math.max(
      1,
      Math.round((img.naturalHeight / Math.max(1, img.naturalWidth)) * thumbW),
    )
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

function scrollChatToBottom(): void {
  void nextTick(() => {
    if (chatScrollEl.value) {
      chatScrollEl.value.scrollTop = chatScrollEl.value.scrollHeight
    }
  })
}

function toggleChat(): void {
  chatOpen.value = !chatOpen.value
  if (chatOpen.value) {
    unreadChat.value = 0
    scrollChatToBottom()
  }
}

async function handleSendChat(): Promise<void> {
  const text = chatInput.value.trim()
  if (!text) return
  chatInput.value = ''
  try {
    const sent = await sendChatMessage(text)
    chatMessages.value.push(sent)
    scrollChatToBottom()
  } catch (err) {
    $q.notify({ type: 'warning', message: err instanceof Error ? err.message : String(err) })
  }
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

async function handlePasteEvent(e: ClipboardEvent): Promise<void> {
  const files = e.clipboardData?.files
  if (files && files.length > 0) {
    e.preventDefault()
    sendingDropped.value = true
    try {
      const list = Array.from(files)
      for (const file of list) {
        const b64 = await fileToBase64(file)
        await sendFileBytesOverSession(file.name, b64)
      }
      $q.notify({
        type: 'positive',
        message:
          list.length === 1
            ? `Archivo "${list[0]?.name}" pegado y enviado a Escritorio.`
            : `${list.length} archivos pegados y enviados a Escritorio.`,
      })
    } catch (err) {
      $q.notify({ type: 'negative', message: err instanceof Error ? err.message : String(err) })
    } finally {
      sendingDropped.value = false
    }
    return
  }

  const text = e.clipboardData?.getData('text/plain')
  if (text && clipboardEnabled.value) {
    void sendClipboardText(text).catch(() => {})
  }
}

function captureCanvasThumbnail(sourceCanvas: HTMLCanvasElement): void {
  const targetId = store.activeRemoteDeviceId
  if (!targetId) return
  const now = performance.now()
  if (lastThumbnailCaptured > 0 && now - lastThumbnailCaptured < 8000) return
  lastThumbnailCaptured = now
  const thumbW = 320
  const thumbH = Math.max(
    1,
    Math.round((sourceCanvas.height / Math.max(1, sourceCanvas.width)) * thumbW),
  )
  const thumb = document.createElement('canvas')
  thumb.width = thumbW
  thumb.height = thumbH
  const ctx = thumb.getContext('2d')
  if (!ctx) return
  ctx.drawImage(sourceCanvas, 0, 0, thumbW, thumbH)
  try {
    store.updateRecentThumbnail(targetId, thumb.toDataURL('image/jpeg', 0.65))
  } catch {
    // ignorar si el canvas falla
  }
}

function startVideoRenderLoop(): void {
  if (renderLoopActive) return
  renderLoopActive = true
  let lastKfRetry = performance.now()
  fpsLastSample = performance.now()
  fpsFramesSinceTick = 0
  lastMonitorRetry = 0
  const tick = () => {
    if (!renderLoopActive) return
    const now = performance.now()
    if (now - fpsLastSample >= 1000) {
      liveFps.value = Math.round((fpsFramesSinceTick * 1000) / (now - fpsLastSample))
      fpsFramesSinceTick = 0
      fpsLastSample = now
    }
    // Si aún no llegan los monitores (2 pantallas / Todas), reintentar cada 2 s hasta recibirlos.
    if (monitors.value.length === 0 && now - lastMonitorRetry >= 2000) {
      lastMonitorRetry = now
      void requestRemoteMonitors().catch(() => {})
    }
    if (!hasH264Frame.value && !frameDataUrl.value && now - lastKfRetry >= 1500) {
      lastKfRetry = now
      void requestRemoteKeyframe().catch(() => {})
      void getVideoStats()
        .then((st) => {
          videoStats.value = st
        })
        .catch(() => {})
    }
    if (!pullInFlight) {
      pullInFlight = true
      void pullLatestVideoFrame()
        .then(async (raw) => {
          if (!raw) return
          let buf: ArrayBuffer | null = null
          if (raw instanceof ArrayBuffer) {
            buf = raw
          } else if (ArrayBuffer.isView(raw)) {
            const viewBytes = raw as Uint8Array
            const copy = new Uint8Array(viewBytes.byteLength)
            copy.set(new Uint8Array(viewBytes.buffer, viewBytes.byteOffset, viewBytes.byteLength))
            buf = copy.buffer
          } else if (Array.isArray(raw)) {
            buf = new Uint8Array(raw as number[]).buffer
          }
          if (!buf || buf.byteLength < 7) return
          const bytes = new Uint8Array(buf)
          const view = new DataView(buf)

          // Lote de Dirty-Tiles JPEG (magic = 0x54 'T'): decodificación nativa paralela en WebView2.
          if (bytes[0] === 0x54) {
            const cw = view.getUint16(1, true)
            const ch = view.getUint16(3, true)
            const count = view.getUint16(5, true)
            if (cw === 0 || ch === 0 || count === 0) return

            const jobs: Array<{
              x: number
              y: number
              w: number
              h: number
              bmpPromise: Promise<ImageBitmap>
            }> = []
            let off = 7
            for (let i = 0; i < count; i++) {
              if (off + 12 > buf.byteLength) break
              const x = view.getUint16(off, true)
              const y = view.getUint16(off + 2, true)
              const tw = view.getUint16(off + 4, true)
              const th = view.getUint16(off + 6, true)
              const jlen = view.getUint32(off + 8, true)
              off += 12
              if (off + jlen > buf.byteLength) break
              const slice = bytes.subarray(off, off + jlen)
              off += jlen
              const blob = new Blob([slice], { type: 'image/jpeg' })
              jobs.push({ x, y, w: tw, h: th, bmpPromise: createImageBitmap(blob) })
            }
            if (jobs.length === 0) return

            const bitmaps = await Promise.all(jobs.map((j) => j.bmpPromise))
            hasH264Frame.value = true
            remoteWidth.value = cw
            remoteHeight.value = ch
            frameCount.value += 1
            fpsFramesSinceTick += 1

            const canvas = canvasEl.value
            if (!canvas) {
              for (const b of bitmaps) b.close()
              return
            }
            if (canvas.width !== cw || canvas.height !== ch) {
              canvas.width = cw
              canvas.height = ch
            }
            const ctx = canvas.getContext('2d')
            if (!ctx) {
              for (const b of bitmaps) b.close()
              return
            }
            for (let i = 0; i < bitmaps.length; i++) {
              const job = jobs[i]
              const bmp = bitmaps[i]
              if (job && bmp) {
                ctx.drawImage(bmp, job.x, job.y, job.w, job.h)
                bmp.close()
              }
            }
            captureCanvasThumbnail(canvas)
            return
          }
        })
        .catch((err) => {
          console.warn('Error obteniendo tiles JPEG:', err)
        })
        .finally(() => {
          pullInFlight = false
        })
    }
    rafId = window.requestAnimationFrame(tick)
  }
  rafId = window.requestAnimationFrame(tick)
}

onMounted(async () => {
  window.addEventListener('keydown', onKeyDown)
  window.addEventListener('paste', handlePasteEvent)
  document.addEventListener('fullscreenchange', onBrowserFullscreenChange)

  if (!store.runtimeAvailable) return

  // Arrancar el bucle de video de inmediato antes de cualquier await de listeners secundarios.
  startVideoRenderLoop()

  // Registrar primero los listeners de monitores y video antes de solicitar la lista al host.
  unlisteners.push(
    await listenRemoteMonitors((list) => {
      monitors.value = list
      const primary = list.find((m) => m.is_primary)
      if (primary && !list.some((m) => m.id === selectedMonitorId.value)) {
        selectedMonitorId.value = primary.id
      }
    }),
  )
  unlisteners.push(
    await listenRemoteFrame((payload) => {
      // Respaldo para hosts antiguos o fallback automático en JPEG HD.
      if (hasH264Frame.value) return
      const url = `data:image/jpeg;base64,${payload.jpeg_base64}`
      remoteWidth.value = payload.width
      remoteHeight.value = payload.height
      frameDataUrl.value = url
      frameCount.value += 1
      fpsFramesSinceTick += 1
      captureThumbnail(url)
    }),
  )

  void requestRemoteMonitors().catch(() => {})
  void requestRemoteKeyframe().catch(() => {})

  // Tauri 2 intercepta el drag-and-drop nativo en WebView2: escuchar onDragDropEvent sin bloquear si falla.
  try {
    unlisteners.push(
      await getCurrentWindow().onDragDropEvent(async (event) => {
        if (event.payload.type === 'enter' || event.payload.type === 'over') {
          isDraggingFile.value = true
        } else if (event.payload.type === 'leave') {
          isDraggingFile.value = false
        } else if (event.payload.type === 'drop') {
          isDraggingFile.value = false
          const paths = event.payload.paths
          if (!paths || paths.length === 0) return
          sendingDropped.value = true
          try {
            for (const p of paths) {
              await sendFileOverSession(p)
            }
            $q.notify({
              type: 'positive',
              message:
                paths.length === 1
                  ? 'Archivo enviado a Escritorio.'
                  : `${paths.length} archivos enviados a Escritorio.`,
            })
          } catch (err) {
            $q.notify({
              type: 'negative',
              message: err instanceof Error ? err.message : String(err),
            })
          } finally {
            sendingDropped.value = false
          }
        }
      }),
    )
  } catch (err) {
    console.warn('No se pudo registrar onDragDropEvent:', err)
  }

  unlisteners.push(
    await listenRemoteClipboard((payload) => {
      if (!clipboardEnabled.value) return
      void navigator.clipboard.writeText(payload.text).catch(() => {})
    }),
  )
  unlisteners.push(
    await listenRemoteChat((msg) => {
      chatMessages.value.push(msg)
      if (!chatOpen.value) {
        unreadChat.value += 1
        playChatChime()
        $q.notify({
          type: 'info',
          position: 'top-right',
          timeout: 6000,
          icon: 'chat',
          message: `${msg.sender_name}: ${msg.text}`,
          actions: [{ label: 'Abrir chat', color: 'white', handler: () => toggleChat() }],
        })
      } else {
        scrollChatToBottom()
      }
    }),
  )
})

onBeforeUnmount(() => {
  renderLoopActive = false
  if (rafId !== null) {
    window.cancelAnimationFrame(rafId)
    rafId = null
  }
  window.removeEventListener('keydown', onKeyDown)
  window.removeEventListener('paste', handlePasteEvent)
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
      ? { maxWidth: 1024, jpegQuality: 70 }
      : qualityPreset.value === 'balanced'
        ? { maxWidth: 1440, jpegQuality: 78 }
        : qualityPreset.value === 'native'
          ? { maxWidth: 0, jpegQuality: 88 }
          : { maxWidth: 1920, jpegQuality: 86 }
  try {
    await setStreamQuality(settings.maxWidth, settings.jpegQuality, targetFps.value)
  } catch (err) {
    $q.notify({ type: 'warning', message: err instanceof Error ? err.message : String(err) })
  }
}

async function toggleClipboard(): Promise<void> {
  clipboardEnabled.value = !clipboardEnabled.value
  try {
    await setClipboardSyncEnabled(clipboardEnabled.value)
  } catch {
    // ignorar si no hay sesión activa
  }
  $q.notify({
    type: 'info',
    message: clipboardEnabled.value
      ? 'Portapapeles automático activado.'
      : 'Portapapeles automático pausado.',
  })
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

async function handleDropFiles(e: DragEvent): Promise<void> {
  isDraggingFile.value = false
  const files = e.dataTransfer?.files
  if (!files || files.length === 0) return
  sendingDropped.value = true
  try {
    const list = Array.from(files)
    for (const file of list) {
      const b64 = await fileToBase64(file)
      await sendFileBytesOverSession(file.name, b64)
    }
    $q.notify({
      type: 'positive',
      message:
        list.length === 1
          ? `Archivo "${list[0]?.name}" enviado a Escritorio.`
          : `${list.length} archivos enviados a Escritorio.`,
    })
  } catch (err) {
    $q.notify({ type: 'negative', message: err instanceof Error ? err.message : String(err) })
  } finally {
    sendingDropped.value = false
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
  const target = hasH264Frame.value ? canvasEl.value : imgEl.value
  if (!target || remoteWidth.value === 0 || remoteHeight.value === 0) return null
  const rect = target.getBoundingClientRect()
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
    chatMessages.value = []
    chatOpen.value = false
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
    isFullscreen.value = next
    store.remoteFullscreen = next
    toolbarExpanded.value = !next
  }
}

async function toggleFullscreen(): Promise<void> {
  await setFullscreenState(!isFullscreen.value)
}

function isMyMessage(msg: ChatMessage): boolean {
  return msg.sender_device_id === store.device?.device_id
}
</script>

<template>
  <div
    ref="viewportEl"
    class="remote-shell"
    :class="isFullscreen ? 'remote-shell--fullscreen' : ''"
    @dragover.prevent="isDraggingFile = true"
    @dragleave.self="isDraggingFile = false"
    @drop.prevent="handleDropFiles"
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
        style="min-width: 132px"
        @update:model-value="handleSelectMonitor"
      >
        <template #prepend>
          <q-icon name="monitor" size="15px" color="grey-4" />
        </template>
      </q-select>

      <q-btn
        flat
        dense
        round
        size="xs"
        color="grey-4"
        icon="refresh"
        class="q-mr-xs"
        @click="requestRemoteMonitors()"
      >
        <q-tooltip>Detectar monitores remotos</q-tooltip>
      </q-btn>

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

      <span v-if="remoteWidth > 0" class="text-caption text-grey-4 q-mr-sm gt-xs">
        {{ remoteWidth }}×{{ remoteHeight }} · {{ liveFps }} fps ·
        <span :class="hasH264Frame ? 'text-positive' : 'text-warning'">
          {{ hasH264Frame ? 'Tiles HD' : 'JPEG' }}
        </span>
      </span>

      <q-btn
        flat
        dense
        round
        size="sm"
        :color="clipboardEnabled ? 'primary' : 'grey-5'"
        icon="content_paste"
        @click="toggleClipboard"
      >
        <q-tooltip>
          Portapapeles automático {{ clipboardEnabled ? 'activo' : 'pausado' }}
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
        <q-tooltip>Forzar envío de portapapeles local</q-tooltip>
      </q-btn>

      <q-btn
        flat
        dense
        round
        size="sm"
        :class="{ 'chat-blink': unreadChat > 0 && !chatOpen }"
        :color="unreadChat > 0 ? 'warning' : chatOpen ? 'primary' : 'grey-3'"
        icon="chat"
        aria-label="Chat"
        @click="toggleChat"
      >
        <q-badge v-if="unreadChat > 0" color="negative" floating>{{ unreadChat }}</q-badge>
        <q-tooltip>Chat de sesión</q-tooltip>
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
        <q-tooltip>
          {{ isFullscreen ? 'Salir de pantalla completa (Esc)' : 'Pantalla completa' }}
        </q-tooltip>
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

    <!-- Lienzo de escritorio remoto a pantalla completa sin bordes -->
    <div
      class="remote-canvas"
      :class="{ 'remote-canvas--scroll': aspectMode === 'actual' }"
      @contextmenu.prevent
    >
      <canvas
        v-show="hasH264Frame"
        ref="canvasEl"
        :class="imageClass"
        @mousemove="handleMouseMove"
        @mousedown="handleMouseButton($event, true)"
        @mouseup="handleMouseButton($event, false)"
        @wheel.prevent="handleWheel"
      />

      <img
        v-if="!hasH264Frame && frameDataUrl"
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

      <div
        v-else-if="!hasH264Frame"
        class="column items-center justify-center full-height q-pa-xl text-center"
      >
        <q-icon name="desktop_windows" size="56px" color="grey-7" class="q-mb-sm" />
        <div class="text-h6 text-grey-3">Esperando transmisión de pantalla</div>
        <div class="text-body2 text-grey-5 q-mt-xs" style="max-width: 520px">
          Conéctate desde <strong>Nueva conexión</strong>, solicita acceso al ID remoto y espera a
          que el equipo anfitrión acepte la conexión.
        </div>
        <div v-if="videoStats" class="text-caption text-grey-6 q-mt-md mono-id">
          H.264 · Chunks: {{ videoStats.chunks_rx }} · Frames: {{ videoStats.frames_completed }} ·
          Decodificados: {{ videoStats.frames_decoded }} · Perdidos: {{ videoStats.frames_lost }}
          <span v-if="videoStats.last_res"> · {{ videoStats.last_res }}</span>
        </div>
        <div v-if="videoStats?.last_error" class="text-caption text-negative q-mt-xs">
          {{ videoStats.last_error }}
        </div>
      </div>

      <!-- Overlay de arrastrar y soltar archivos -->
      <div v-if="isDraggingFile || sendingDropped" class="drop-overlay flex flex-center column">
        <q-icon name="cloud_upload" size="64px" color="primary" />
        <div class="text-h6 text-white q-mt-sm">
          {{
            sendingDropped
              ? 'Enviando archivo al equipo remoto…'
              : 'Suelta aquí para enviar el archivo a Escritorio'
          }}
        </div>
      </div>
    </div>

    <!-- Panel flotante de Chat de sesión -->
    <div v-if="chatOpen" class="chat-panel column shadow-8">
      <div class="chat-header row items-center justify-between q-px-sm q-py-xs">
        <div class="row items-center q-gutter-xs">
          <q-icon name="chat" size="16px" color="primary" />
          <span class="text-subtitle2">Chat de sesión</span>
        </div>
        <q-btn flat dense round size="xs" icon="close" @click="chatOpen = false" />
      </div>

      <div ref="chatScrollEl" class="chat-messages col q-pa-sm column q-gutter-xs no-wrap">
        <div v-if="chatMessages.length === 0" class="text-caption text-grey-5 text-center q-mt-md">
          Inicia una conversación con el equipo remoto.
        </div>
        <div
          v-for="msg in chatMessages"
          :key="msg.id"
          class="chat-bubble q-px-sm q-py-xs"
          :class="isMyMessage(msg) ? 'chat-bubble--mine self-end' : 'chat-bubble--peer self-start'"
        >
          <div class="text-caption text-weight-bold" style="font-size: 11px; opacity: 0.8">
            {{ isMyMessage(msg) ? 'Tú' : msg.sender_name }}
          </div>
          <div class="text-body2" style="word-break: break-word">{{ msg.text }}</div>
        </div>
      </div>

      <div class="chat-input row items-center no-wrap q-pa-xs q-gutter-xs">
        <input
          v-model="chatInput"
          type="text"
          class="col chat-text-field"
          placeholder="Escribe un mensaje..."
          @keyup.enter="handleSendChat"
        />
        <q-btn
          unelevated
          dense
          round
          size="sm"
          color="primary"
          icon="send"
          @click="handleSendChat"
        />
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
  position: relative;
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

.drop-overlay {
  position: absolute;
  inset: 12px;
  border: 3px dashed var(--brand-primary);
  border-radius: 12px;
  background: rgba(10, 18, 12, 0.8);
  pointer-events: none;
  z-index: 20;
}

.chat-panel {
  position: absolute;
  right: 12px;
  bottom: 12px;
  width: 300px;
  height: 360px;
  border-radius: 10px;
  background: #141923;
  border: 1px solid rgba(255, 255, 255, 0.14);
  color: #f3f4f6;
  z-index: 25;
  overflow: hidden;
}

.chat-header {
  background: #0f131b;
  border-bottom: 1px solid rgba(255, 255, 255, 0.08);
}

.chat-messages {
  overflow-y: auto;
}

.chat-bubble {
  max-width: 85%;
  border-radius: 8px;
}

.chat-bubble--mine {
  background: #16a34a;
  color: #ffffff;
}

.chat-bubble--peer {
  background: #232a36;
  color: #e5e7eb;
}

.chat-input {
  border-top: 1px solid rgba(255, 255, 255, 0.08);
  background: #0f131b;
}

.chat-text-field {
  background: transparent;
  border: none;
  outline: none;
  color: #f3f4f6;
  font-size: 13px;
  padding: 4px 6px;
}

.chat-blink {
  animation: xis-chat-pulse 0.9s ease-in-out infinite;
}

@keyframes xis-chat-pulse {
  0%,
  100% {
    transform: scale(1);
    box-shadow: 0 0 0 0 rgba(239, 68, 68, 0.7);
  }
  50% {
    transform: scale(1.18);
    box-shadow: 0 0 0 7px rgba(239, 68, 68, 0);
  }
}
</style>
