<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { useQuasar } from 'quasar'
import { useRouter } from 'vue-router'
import type { UnlistenFn } from '@tauri-apps/api/event'
import { getCurrentWindow } from '@tauri-apps/api/window'
import { useAppStore } from '../stores/appStore'
import { usePreferencesStore } from '../stores/preferencesStore'
import {
  appendChatHistory,
  disconnectSession,
  fileToBase64,
  formatFriendlyConnectionError,
  getVideoStats,
  listenRemoteChat,
  listenRemoteClipboard,
  listenRemoteFrame,
  listenRemoteMonitors,
  listenSessionRejected,
  listenSessionStatus,
  moveWindowNextMonitor,
  pullLatestVideoFrame,
  requestRemoteKeyframe,
  requestRemoteMonitors,
  requestRemoteSession,
  saveRecordingFile,
  saveScreenshotFile,
  selectRemoteMonitor,
  sendChatMessage,
  sendClipboardText,
  sendFileBytesOverSession,
  sendFileOverSession,
  sendInputEvent,
  setClipboardSyncEnabled,
  setRemoteHotkeyGrab,
  setStreamQuality,
  type ChatMessage,
  type MonitorInfo,
  type MouseButton,
  type SpecialCombo,
  type VideoStats,
} from '../services/ipc'
import { flashTaskbar, playChatChime } from '../utils/notifySound'

const ALL_MONITORS_ID = 999

const $q = useQuasar()
const router = useRouter()
const store = useAppStore()
const prefStore = usePreferencesStore()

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
const shortcutsDialogOpen = ref(false)
const waitingTooLong = ref(false)
const uacActive = ref(false)
let waitingTimer: ReturnType<typeof setTimeout> | null = null
let moveTimer: ReturnType<typeof setTimeout> | null = null
let chatToastTimer: ReturnType<typeof setTimeout> | null = null
const chatToastMsg = ref<ChatMessage | null>(null)
function openChatFromAlert(): void {
  chatToastMsg.value = null
  if (chatToastTimer) {
    clearTimeout(chatToastTimer)
    chatToastTimer = null
  }
  if (!chatOpen.value) {
    toggleChat()
  }
}
async function retryInitialFrame(): Promise<void> {
  waitingTooLong.value = false
  if (waitingTimer) clearTimeout(waitingTimer)
  waitingTimer = setTimeout(() => {
    if (!hasH264Frame.value && !frameDataUrl.value && !disconnectedTitle.value) {
      waitingTooLong.value = true
    }
  }, 8000)
  await requestRemoteMonitors().catch(() => {})
  await requestRemoteKeyframe().catch(() => {})
}
const qualityHealth = computed<'good' | 'fair' | 'poor'>(() => {
  if (liveFps.value >= 18) return 'good'
  if (liveFps.value >= 9) return 'fair'
  return 'poor'
})
function optimizeForSpeed(): void {
  qualityPreset.value = 'low'
  targetFps.value = 15
  void applyQuality()
  $q.notify({
    type: 'info',
    icon: 'speed',
    message: 'Modo red lenta activado (15 fps, compresión optimizada).',
  })
}
const videoStats = ref<VideoStats | null>(null)
const disconnectedTitle = ref<string | null>(null)
const disconnectedDetail = ref<string | null>(null)
const reconnecting = ref(false)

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

const monitorButtons = computed(() => {
  if (monitors.value.length === 0) {
    return [{ id: 0, short: '1', tooltip: 'Monitor 1', isAll: false }]
  }
  let idx = 0
  return monitors.value.map((m) => {
    if (m.id === ALL_MONITORS_ID) {
      return {
        id: m.id,
        short: 'All',
        tooltip: `Todas las pantallas (${m.width}×${m.height})`,
        isAll: true,
      }
    }
    idx += 1
    return {
      id: m.id,
      short: String(idx),
      tooltip: `Monitor ${idx} (${m.width}×${m.height})${m.is_primary ? ' · Principal' : ''}`,
      isAll: false,
    }
  })
})

const qualityOptions = [
  { label: 'Baja', value: 'low' },
  { label: 'Media', value: 'balanced' },
  { label: 'FHD', value: 'high' },
  { label: 'Nativa', value: 'native' },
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

// Mapa completo de KeyboardEvent.code -> Scan Code PS/2 Set 1 (0xE0xx = tecla extendida Windows).
const CODE_TO_SCANCODE: Record<string, number> = {
  Escape: 0x01,
  Digit1: 0x02,
  Digit2: 0x03,
  Digit3: 0x04,
  Digit4: 0x05,
  Digit5: 0x06,
  Digit6: 0x07,
  Digit7: 0x08,
  Digit8: 0x09,
  Digit9: 0x0a,
  Digit0: 0x0b,
  Minus: 0x0c,
  Equal: 0x0d,
  Backspace: 0x0e,
  Tab: 0x0f,
  KeyQ: 0x10,
  KeyW: 0x11,
  KeyE: 0x12,
  KeyR: 0x13,
  KeyT: 0x14,
  KeyY: 0x15,
  KeyU: 0x16,
  KeyI: 0x17,
  KeyO: 0x18,
  KeyP: 0x19,
  BracketLeft: 0x1a,
  BracketRight: 0x1b,
  Enter: 0x1c,
  ControlLeft: 0x1d,
  KeyA: 0x1e,
  KeyS: 0x1f,
  KeyD: 0x20,
  KeyF: 0x21,
  KeyG: 0x22,
  KeyH: 0x23,
  KeyJ: 0x24,
  KeyK: 0x25,
  KeyL: 0x26,
  Semicolon: 0x27,
  Quote: 0x28,
  Backquote: 0x29,
  ShiftLeft: 0x2a,
  Backslash: 0x2b,
  KeyZ: 0x2c,
  KeyX: 0x2d,
  KeyC: 0x2e,
  KeyV: 0x2f,
  KeyB: 0x30,
  KeyN: 0x31,
  KeyM: 0x32,
  Comma: 0x33,
  Period: 0x34,
  Slash: 0x35,
  ShiftRight: 0x36,
  NumpadMultiply: 0x37,
  AltLeft: 0x38,
  Space: 0x39,
  CapsLock: 0x3a,
  F1: 0x3b,
  F2: 0x3c,
  F3: 0x3d,
  F4: 0x3e,
  F5: 0x3f,
  F6: 0x40,
  F7: 0x41,
  F8: 0x42,
  F9: 0x43,
  F10: 0x44,
  NumLock: 0x45,
  ScrollLock: 0x46,
  Numpad7: 0x47,
  Numpad8: 0x48,
  Numpad9: 0x49,
  NumpadSubtract: 0x4a,
  Numpad4: 0x4b,
  Numpad5: 0x4c,
  Numpad6: 0x4d,
  NumpadAdd: 0x4e,
  Numpad1: 0x4f,
  Numpad2: 0x50,
  Numpad3: 0x51,
  Numpad0: 0x52,
  NumpadDecimal: 0x53,
  IntlBackslash: 0x56,
  F11: 0x57,
  F12: 0x58,
  // Teclas extendidas (prefijo 0xE0)
  NumpadEnter: 0xe01c,
  ControlRight: 0xe01d,
  NumpadDivide: 0xe035,
  PrintScreen: 0xe037,
  AltRight: 0xe038,
  Home: 0xe047,
  ArrowUp: 0xe048,
  PageUp: 0xe049,
  ArrowLeft: 0xe04b,
  ArrowRight: 0xe04d,
  End: 0xe04f,
  ArrowDown: 0xe050,
  PageDown: 0xe051,
  Insert: 0xe052,
  Delete: 0xe053,
  MetaLeft: 0xe05b,
  MetaRight: 0xe05c,
  ContextMenu: 0xe05d,
}

const pressedScanCodes = new Set<number>()

function isTypingInLocalInput(e: KeyboardEvent): boolean {
  const el = e.target as HTMLElement | null
  if (!el) return false
  const tag = el.tagName
  return tag === 'INPUT' || tag === 'TEXTAREA' || el.isContentEditable
}

function onKeyDown(e: KeyboardEvent): void {
  // Ctrl+Alt+F alterna pantalla completa sin enviarse al host.
  if (e.ctrlKey && e.altKey && e.code === 'KeyF') {
    e.preventDefault()
    void toggleFullscreen()
    return
  }
  if (isTypingInLocalInput(e)) return
  if (!hasH264Frame.value && !frameDataUrl.value) {
    if (e.key === 'Escape' && isFullscreen.value) {
      void setFullscreenState(false)
    }
    return
  }
  const scan = CODE_TO_SCANCODE[e.code]
  if (scan === undefined) return
  e.preventDefault()
  e.stopPropagation()
  pressedScanCodes.add(scan)
  void sendInputEvent({ type: 'key', scan_code: scan, pressed: true }).catch(() => {})
}

function onKeyUp(e: KeyboardEvent): void {
  if (isTypingInLocalInput(e)) return
  if (!hasH264Frame.value && !frameDataUrl.value) return
  const scan = CODE_TO_SCANCODE[e.code]
  if (scan === undefined) return
  e.preventDefault()
  e.stopPropagation()
  pressedScanCodes.delete(scan)
  void sendInputEvent({ type: 'key', scan_code: scan, pressed: false }).catch(() => {})
}

function releaseAllRemoteKeys(): void {
  if (pressedScanCodes.size === 0) return
  for (const scan of Array.from(pressedScanCodes)) {
    void sendInputEvent({ type: 'key', scan_code: scan, pressed: false }).catch(() => {})
  }
  pressedScanCodes.clear()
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

  // Doble buffer offscreen: los tiles se dibujan primero en `backCanvas` y se vuelcan
  // atómicamente al <canvas> visible para eliminar tanto barridos como mosaicos.
  const backCanvas = document.createElement('canvas')
  let backCtx: CanvasRenderingContext2D | null = null

  const presentBackBuffer = () => {
    const canvas = canvasEl.value
    if (!canvas || backCanvas.width === 0 || backCanvas.height === 0) return
    if (canvas.width !== backCanvas.width || canvas.height !== backCanvas.height) {
      canvas.width = backCanvas.width
      canvas.height = backCanvas.height
    }
    const ctx = canvas.getContext('2d')
    if (!ctx) return
    ctx.drawImage(backCanvas, 0, 0)
    fpsFramesSinceTick += 1
    frameCount.value += 1
    captureCanvasThumbnail(canvas)
  }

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
            const resized = backCanvas.width !== cw || backCanvas.height !== ch
            hasH264Frame.value = true
            remoteWidth.value = cw
            remoteHeight.value = ch

            if (resized) {
              backCanvas.width = cw
              backCanvas.height = ch
              backCtx = backCanvas.getContext('2d')
            } else if (!backCtx) {
              backCtx = backCanvas.getContext('2d')
            }
            if (!backCtx) {
              for (const b of bitmaps) b.close()
              return
            }
            for (let i = 0; i < bitmaps.length; i++) {
              const job = jobs[i]
              const bmp = bitmaps[i]
              if (job && bmp) {
                backCtx.drawImage(bmp, job.x, job.y, job.w, job.h)
                bmp.close()
              }
            }

            // El backend Rust ya sincroniza el fin de cada frame (RELAY_MSG_VIDEO_FRAME_DONE),
            // así que volcamos todo el backCanvas atómicamente en un solo drawImage sin mosaicos.
            presentBackBuffer()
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
  window.addEventListener('keyup', onKeyUp)
  window.addEventListener('blur', releaseAllRemoteKeys)
  window.addEventListener('paste', handlePasteEvent)
  document.addEventListener('fullscreenchange', onBrowserFullscreenChange)

  if (!store.runtimeAvailable) return
  if (store.remoteTabs.length === 0) {
    void router.replace('/')
    return
  }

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

  void retryInitialFrame()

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
      void persistChatLine(msg.sender_name, msg.text)
      if (!chatOpen.value) {
        unreadChat.value += 1
        chatToastMsg.value = msg
        if (chatToastTimer) clearTimeout(chatToastTimer)
        chatToastTimer = setTimeout(() => {
          chatToastMsg.value = null
        }, 12000)
        playChatChime()
        void flashTaskbar(true)
        $q.notify({
          type: 'positive',
          position: 'top-right',
          timeout: 8000,
          icon: 'chat',
          message: `Nuevo mensaje de ${msg.sender_name}: ${msg.text}`,
          actions: [{ label: 'Responder', color: 'white', handler: () => openChatFromAlert() }],
        })
      } else {
        scrollChatToBottom()
      }
    }),
  )
  unlisteners.push(
    await listenSessionStatus((status) => {
      if (status.role === 'host') return
      if (status.session_id && store.activeTabSessionId && status.session_id !== store.activeTabSessionId) {
        return
      }
      if (status.state === 'active') {
        disconnectedTitle.value = null
        disconnectedDetail.value = null
        reconnecting.value = false
        uacActive.value = false
      } else if (status.state === 'uac_active') {
        uacActive.value = true
      } else if (status.state === 'uac_cleared') {
        uacActive.value = false
      } else if (status.state === 'remote_disconnected') {
        void stopRecordingAndSave()
        disconnectedTitle.value = 'Sesión finalizada'
        disconnectedDetail.value =
          status.detail || 'El equipo anfitrión finalizó la sesión.'
        reconnecting.value = false
      } else if (status.state === 'error' || status.state === 'signaling_disconnected') {
        void stopRecordingAndSave()
        disconnectedTitle.value = 'Conexión interrumpida'
        disconnectedDetail.value = formatFriendlyConnectionError(
          status.detail || 'Se perdió la comunicación con el equipo remoto.',
        )
        reconnecting.value = false
      }
    }),
  )
  unlisteners.push(
    await listenSessionRejected((ev) => {
      disconnectedTitle.value = 'Solicitud no aceptada'
      disconnectedDetail.value = formatFriendlyConnectionError(ev.reason)
      reconnecting.value = false
    }),
  )

  // Aplicar preferencias guardadas del usuario (y por puesto de trabajo si está activado).
  const hp = prefStore.getHostPrefs(store.activeRemoteDeviceId)
  qualityPreset.value =
    hp.qualityPreset === 'speed'
      ? 'low'
      : hp.qualityPreset === 'balanced'
        ? 'balanced'
        : 'native'
  aspectMode.value =
    hp.viewMode === 'original' ? 'actual' : hp.viewMode === 'stretch' ? 'stretch' : 'fit'
  void applyQuality()
  if (prefStore.prefs.startInFullscreen) {
    void setFullscreenState(true)
  }
  if (prefStore.prefs.recordOutgoing) {
    // Iniciar grabación automáticamente tan pronto llegue el primer frame al canvas.
    const waitRec = window.setInterval(() => {
      if (hasH264Frame.value && canvasEl.value && canvasEl.value.width > 0) {
        window.clearInterval(waitRec)
        startRecording()
      }
    }, 400)
    window.setTimeout(() => window.clearInterval(waitRec), 15000)
  }
  // Activar captura nativa de combinaciones del sistema (Win+R, Win+E, Alt+Tab, etc.)
  // mientras esta sesión remota está abierta y no se está escribiendo en el chat/diálogos.
  watch(
    () =>
      store.runtimeAvailable &&
      prefStore.prefs.transferHotkeys &&
      !chatOpen.value &&
      !shortcutsDialogOpen.value &&
      !disconnectedTitle.value,
    (active) => {
      void setRemoteHotkeyGrab(active).catch(() => {})
    },
    { immediate: true },
  )
})

onBeforeUnmount(() => {
  if (store.runtimeAvailable) {
    void setRemoteHotkeyGrab(false).catch(() => {})
  }
  if (waitingTimer) {
    clearTimeout(waitingTimer)
    waitingTimer = null
  }
  if (moveTimer) {
    clearTimeout(moveTimer)
    moveTimer = null
  }
  if (chatToastTimer) {
    clearTimeout(chatToastTimer)
    chatToastTimer = null
  }
  void stopRecordingAndSave()
  releaseAllRemoteKeys()
  renderLoopActive = false
  if (rafId !== null) {
    window.cancelAnimationFrame(rafId)
    rafId = null
  }
  window.removeEventListener('keydown', onKeyDown)
  window.removeEventListener('keyup', onKeyUp)
  window.removeEventListener('blur', releaseAllRemoteKeys)
  window.removeEventListener('paste', handlePasteEvent)
  document.removeEventListener('fullscreenchange', onBrowserFullscreenChange)
  for (const unlisten of unlisteners) {
    unlisten()
  }
  if (isFullscreen.value || store.remoteFullscreen) {
    void setFullscreenState(false)
  }
})

// Grabación de sesión (.webm) y capturas de pantalla (.png)
const isRecording = ref(false)
const recordingSeconds = ref(0)
let mediaRecorder: MediaRecorder | null = null
let recordedChunks: Blob[] = []
let recordingTimer: number | null = null

const recordingClock = computed(() => {
  const m = String(Math.floor(recordingSeconds.value / 60)).padStart(2, '0')
  const s = String(recordingSeconds.value % 60).padStart(2, '0')
  return `${m}:${s}`
})

function formatTimestampForFile(): string {
  const d = new Date()
  const p = (n: number) => String(n).padStart(2, '0')
  return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())}_${p(d.getHours())}-${p(d.getMinutes())}-${p(d.getSeconds())}`
}

function startRecording(): void {
  if (isRecording.value) return
  const canvas = canvasEl.value
  if (!canvas || canvas.width === 0 || canvas.height === 0) {
    $q.notify({ type: 'warning', message: 'Espera a que cargue la pantalla remota para grabar.' })
    return
  }
  try {
    const stream = canvas.captureStream(30)
    const mimeType = MediaRecorder.isTypeSupported('video/webm;codecs=vp8')
      ? 'video/webm;codecs=vp8'
      : 'video/webm'
    recordedChunks = []
    const recorder = new MediaRecorder(stream, { mimeType, videoBitsPerSecond: 2_500_000 })
    recorder.ondataavailable = (ev) => {
      if (ev.data && ev.data.size > 0) {
        recordedChunks.push(ev.data)
      }
    }
    recorder.start(1000)
    mediaRecorder = recorder
    isRecording.value = true
    recordingSeconds.value = 0
    recordingTimer = window.setInterval(() => {
      recordingSeconds.value += 1
    }, 1000)
    $q.notify({ type: 'negative', icon: 'fiber_manual_record', message: 'Grabación de sesión iniciada.' })
  } catch (err) {
    $q.notify({ type: 'warning', message: `No se pudo iniciar grabación: ${String(err)}` })
  }
}

async function stopRecordingAndSave(): Promise<void> {
  if (!isRecording.value || !mediaRecorder) return
  const recorder = mediaRecorder
  mediaRecorder = null
  isRecording.value = false
  if (recordingTimer !== null) {
    window.clearInterval(recordingTimer)
    recordingTimer = null
  }
  const chunks = await new Promise<Blob[]>((resolve) => {
    recorder.onstop = () => resolve(recordedChunks.slice())
    if (recorder.state !== 'inactive') {
      recorder.stop()
    } else {
      resolve(recordedChunks.slice())
    }
  })
  recordedChunks = []
  if (chunks.length === 0) return

  try {
    const blob = new Blob(chunks, { type: 'video/webm' })
    const b64 = await fileToBase64(blob)
    const hostTag = (store.activeRemoteDeviceId ?? 'sesion').replace(/\D/g, '') || 'sesion'
    const fileName = `XisDesk_${hostTag}_${formatTimestampForFile()}.webm`
    const saved = await saveRecordingFile(fileName, b64, prefStore.effectiveRecordingDir())
    $q.notify({
      type: 'positive',
      icon: 'movie',
      timeout: 5000,
      message: `Grabación guardada: ${saved}`,
    })
  } catch (err) {
    $q.notify({ type: 'negative', message: `Error guardando grabación: ${String(err)}` })
  }
}

function toggleRecording(): void {
  if (isRecording.value) {
    void stopRecordingAndSave()
  } else {
    startRecording()
  }
}

async function takeScreenshot(): Promise<void> {
  const canvas = canvasEl.value
  if (!canvas || canvas.width === 0 || canvas.height === 0) {
    $q.notify({ type: 'warning', message: 'No hay imagen activa para capturar.' })
    return
  }
  try {
    const blob = await new Promise<Blob | null>((resolve) => canvas.toBlob(resolve, 'image/png'))
    if (!blob) throw new Error('no se pudo generar PNG')
    const b64 = await fileToBase64(blob)
    const hostTag = (store.activeRemoteDeviceId ?? 'sesion').replace(/\D/g, '') || 'sesion'
    const fileName = `Captura_${hostTag}_${formatTimestampForFile()}.png`
    const saved = await saveScreenshotFile(fileName, b64, prefStore.effectiveScreenshotDir())
    $q.notify({
      type: 'positive',
      icon: 'photo_camera',
      timeout: 4500,
      message: `Captura guardada: ${saved}`,
    })
  } catch (err) {
    $q.notify({ type: 'negative', message: `Error al capturar pantalla: ${String(err)}` })
  }
}

async function persistChatLine(sender: string, text: string): Promise<void> {
  if (prefStore.prefs.chatHistoryMode === 'disabled' || !store.runtimeAvailable) return
  const hostTag = (store.activeRemoteDeviceId ?? 'sesion').replace(/\D/g, '') || 'sesion'
  const ts = new Date().toLocaleString()
  try {
    await appendChatHistory(hostTag, `[${ts}] ${sender}: ${text}`, prefStore.effectiveChatDir())
  } catch {
    // no interrumpir sesión si falla escritura de log
  }
}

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
      ? { maxWidth: 1152, jpegQuality: 54 }
      : qualityPreset.value === 'balanced'
        ? { maxWidth: 1440, jpegQuality: 78 }
        : qualityPreset.value === 'native'
          ? { maxWidth: 0, jpegQuality: 88 }
          : { maxWidth: 1920, jpegQuality: 86 }
  const qPref =
    qualityPreset.value === 'low'
      ? 'speed'
      : qualityPreset.value === 'balanced'
        ? 'balanced'
        : 'quality'
  const vPref =
    aspectMode.value === 'actual'
      ? 'original'
      : aspectMode.value === 'stretch'
        ? 'stretch'
        : 'best_fit'
  prefStore.saveHostPrefs(store.activeRemoteDeviceId, {
    qualityPreset: qPref,
    viewMode: vPref,
  })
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

  let drawLeft = rect.left
  let drawTop = rect.top
  let drawW = rect.width
  let drawH = rect.height

  // En `fit` y `ratio169` el elemento CSS usa `object-fit: contain`, por lo que `rect`
  // incluye las franjas negras laterales o superior/inferior. Calculamos el rectángulo exacto
  // donde realmente está dibujado el escritorio remoto para que cada clic coincida al píxel.
  if (aspectMode.value === 'fit' || aspectMode.value === 'ratio169') {
    const elemAspect = rect.width / rect.height
    const contentAspect =
      aspectMode.value === 'ratio169' ? 16 / 9 : remoteWidth.value / remoteHeight.value
    if (elemAspect > contentAspect) {
      drawH = rect.height
      drawW = rect.height * contentAspect
      drawLeft = rect.left + (rect.width - drawW) / 2
    } else {
      drawW = rect.width
      drawH = rect.width / contentAspect
      drawTop = rect.top + (rect.height - drawH) / 2
    }
  }

  const nx = Math.max(0, Math.min(1, (e.clientX - drawLeft) / Math.max(1, drawW)))
  const ny = Math.max(0, Math.min(1, (e.clientY - drawTop) / Math.max(1, drawH)))
  return {
    x: Math.round(nx * (remoteWidth.value - 1)),
    y: Math.round(ny * (remoteHeight.value - 1)),
  }
}

const MOUSE_MOVE_INTERVAL_MS = 22

function flushMouseMove(): void {
  if (moveTimer) {
    clearTimeout(moveTimer)
    moveTimer = null
  }
  if (moveInFlight || !pendingMove) return
  const now = performance.now()
  const wait = MOUSE_MOVE_INTERVAL_MS - (now - lastMoveSent)
  if (wait > 0) {
    moveTimer = setTimeout(() => {
      moveTimer = null
      flushMouseMove()
    }, wait)
    return
  }
  const next = pendingMove
  pendingMove = null
  moveInFlight = true
  lastMoveSent = now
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
  if (!moveInFlight && !moveTimer) {
    flushMouseMove()
  }
}

function handleMouseButton(e: MouseEvent, pressed: boolean): void {
  const button = mapMouseButton(e.button)
  if (!button) return
  pendingMove = null
  if (moveTimer) {
    clearTimeout(moveTimer)
    moveTimer = null
  }
  const coords = mapCoords(e)
  void sendInputEvent({
    type: 'mouse_button',
    button,
    pressed,
    x: coords?.x,
    y: coords?.y,
    monitor_id: coords ? selectedMonitorId.value : undefined,
  }).catch(() => {})
}

async function handleWheel(e: WheelEvent): Promise<void> {
  const deltaY = e.deltaY < 0 ? 120 : e.deltaY > 0 ? -120 : 0
  const deltaX = e.deltaX < 0 ? 120 : e.deltaX > 0 ? -120 : 0
  await sendInputEvent({ type: 'mouse_wheel', delta_x: deltaX, delta_y: deltaY }).catch(() => {})
}

async function sendSpecialCombo(combo: SpecialCombo, label: string): Promise<void> {
  if (!hasH264Frame.value && !frameDataUrl.value) {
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
  const closingId = store.activeTabSessionId
  try {
    await setFullscreenState(false)
    await disconnectSession(closingId ?? undefined)
  } finally {
    frameDataUrl.value = null
    hasH264Frame.value = false
    frameCount.value = 0
    chatMessages.value = []
    chatOpen.value = false
    disconnectedTitle.value = null
    disconnectedDetail.value = null
    const next = closingId ? store.closeRemoteTab(closingId) : null
    if (!next) {
      void router.push('/')
    }
  }
}

async function handleQuickReconnect(): Promise<void> {
  const targetId = store.activeRemoteDeviceId
  if (!targetId) {
    void router.push('/')
    return
  }
  reconnecting.value = true
  disconnectedTitle.value = null
  disconnectedDetail.value = null
  try {
    await requestRemoteSession(targetId)
    $q.notify({
      type: 'info',
      icon: 'sync',
      message: `Reconectando con ${targetId.replace(/(\d{3})(\d{3})(\d{3})/, '$1 $2 $3')}…`,
    })
  } catch (err) {
    disconnectedTitle.value = 'No se pudo reconectar'
    disconnectedDetail.value = formatFriendlyConnectionError(
      err instanceof Error ? err.message : String(err),
    )
    reconnecting.value = false
  }
}

async function handleMinimizeWindow(): Promise<void> {
  if (!store.runtimeAvailable) return
  try {
    await getCurrentWindow().minimize()
  } catch {
    // ignorar
  }
}

async function handleMoveNextMonitor(): Promise<void> {
  if (!store.runtimeAvailable) return
  try {
    await moveWindowNextMonitor()
  } catch {
    // ignorar
  }
}

async function handleBarDrag(e: MouseEvent): Promise<void> {
  if (e.button !== 0 || !store.runtimeAvailable) return
  try {
    if (isFullscreen.value) {
      // Al arrastrar la barra en pantalla completa, salir brevemente para permitir moverla a otro monitor.
      await setFullscreenState(false)
    }
    await getCurrentWindow().startDragging()
  } catch {
    // ignorar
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
    <!-- Barra de herramientas profesional de 1 sola línea (sin saltos de renglón) -->
    <div
      v-if="!isFullscreen || toolbarExpanded"
      class="remote-toolbar row items-center no-wrap q-px-sm"
      :class="isFullscreen ? 'remote-toolbar--floating' : ''"
    >
      <!-- Botones compactos solo icono para cada monitor (1, 2, Todas) -->
      <div class="row items-center no-wrap q-gutter-x-xs">
        <q-btn
          v-for="mon in monitorButtons"
          :key="mon.id"
          flat
          dense
          no-caps
          size="sm"
          class="monitor-icon-btn"
          :class="selectedMonitorId === mon.id ? 'monitor-icon-btn--active' : ''"
          :color="selectedMonitorId === mon.id ? 'primary' : 'grey-4'"
          @click="handleSelectMonitor(mon.id)"
        >
          <q-icon :name="mon.isAll ? 'grid_view' : 'monitor'" size="16px" />
          <span v-if="!mon.isAll" class="monitor-num">{{ mon.short }}</span>
          <q-tooltip>{{ mon.tooltip }}</q-tooltip>
        </q-btn>

        <q-btn
          flat
          dense
          round
          size="xs"
          color="grey-5"
          icon="refresh"
          @click="requestRemoteMonitors()"
        >
          <q-tooltip>Detectar monitores</q-tooltip>
        </q-btn>
      </div>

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
        class="toolbar-select"
        style="min-width: 78px"
        @update:model-value="applyQuality"
      >
        <template #prepend>
          <q-icon name="hd" size="14px" color="primary" />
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
        class="toolbar-select"
        style="min-width: 58px"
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
        style="min-width: 74px"
        @update:model-value="applyQuality"
      >
        <template #prepend>
          <q-icon name="aspect_ratio" size="14px" color="grey-4" />
        </template>
      </q-select>

      <!-- Zona arrastrable para mover la ventana (incluso desde pantalla completa) -->
      <div
        class="toolbar-drag-spacer col row items-center justify-center no-wrap"
        @mousedown="handleBarDrag"
      >
        <span v-if="remoteWidth > 0" class="toolbar-telemetry row items-center no-wrap q-gutter-x-xs">
          <span
            class="quality-dot"
            :class="`quality-dot--${qualityHealth}`"
          />
          <span>{{ remoteWidth }}×{{ remoteHeight }} · {{ liveFps }} fps ·</span>
          <span :class="hasH264Frame ? 'text-positive' : 'text-warning'">
            {{ hasH264Frame ? 'Tiles HD' : 'JPEG' }}
          </span>
          <q-btn
            v-if="liveFps > 0 && liveFps < 10 && qualityPreset !== 'low'"
            unelevated
            dense
            no-caps
            size="xs"
            color="warning"
            text-color="dark"
            icon="speed"
            label="Optimizar"
            class="q-ml-xs q-px-xs"
            @mousedown.stop
            @click.stop="optimizeForSpeed"
          >
            <q-tooltip>Red lenta detectada · Optimizar para velocidad</q-tooltip>
          </q-btn>
        </span>
      </div>

      <div class="row items-center no-wrap q-gutter-x-xs">
        <q-btn
          flat
          dense
          :round="!isRecording"
          :rounded="isRecording"
          size="sm"
          :color="isRecording ? 'negative' : 'grey-3'"
          :icon="isRecording ? 'stop_circle' : 'fiber_manual_record'"
          :label="isRecording ? recordingClock : undefined"
          @click="toggleRecording"
        >
          <q-tooltip>
            {{ isRecording ? 'Detener y guardar grabación (.webm)' : 'Grabar sesión (.webm)' }}
          </q-tooltip>
        </q-btn>

        <q-btn
          flat
          dense
          round
          size="sm"
          color="grey-3"
          icon="photo_camera"
          aria-label="Capturar pantalla"
          @click="takeScreenshot"
        >
          <q-tooltip>Capturar pantalla (.png)</q-tooltip>
        </q-btn>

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
          <q-tooltip>Forzar envío de portapapeles</q-tooltip>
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
          <q-tooltip>Transferencia de archivos</q-tooltip>
        </q-btn>

        <q-btn-dropdown flat dense round size="sm" color="grey-3" icon="bolt" dropdown-icon="none">
          <q-tooltip>Acciones rápidas</q-tooltip>
          <q-list dense style="min-width: 210px">
            <q-item
              clickable
              v-close-popup
              @click="sendSpecialCombo('ctrl_shift_esc', 'Ctrl+Shift+Esc')"
            >
              <q-item-section avatar><q-icon name="monitoring" size="18px" /></q-item-section>
              <q-item-section>Administrador de tareas</q-item-section>
            </q-item>
            <q-item clickable v-close-popup @click="sendSpecialCombo('alt_tab', 'Alt+Tab')">
              <q-item-section avatar><q-icon name="tab" size="18px" /></q-item-section>
              <q-item-section>Cambiar ventana (Alt+Tab)</q-item-section>
            </q-item>
            <q-item clickable v-close-popup @click="sendSpecialCombo('win_lock', 'Win+L')">
              <q-item-section avatar><q-icon name="lock" size="18px" /></q-item-section>
              <q-item-section>Bloquear pantalla (Win+L)</q-item-section>
            </q-item>
            <q-item
              clickable
              v-close-popup
              @click="sendSpecialCombo('ctrl_alt_del', 'Ctrl+Alt+Supr')"
            >
              <q-item-section avatar><q-icon name="security" size="18px" /></q-item-section>
              <q-item-section>Enviar Ctrl + Alt + Supr</q-item-section>
            </q-item>
          </q-list>
        </q-btn-dropdown>

        <q-btn
          flat
          dense
          round
          size="sm"
          color="grey-3"
          icon="keyboard"
          aria-label="Atajos y paleta rápida"
          @click="shortcutsDialogOpen = true"
        >
          <q-tooltip>Atajos de teclado y paleta rápida</q-tooltip>
        </q-btn>

        <q-separator vertical dark inset class="q-mx-xs" />

        <q-btn
          flat
          dense
          round
          size="sm"
          color="grey-3"
          icon="open_with"
          @click="handleMoveNextMonitor"
        >
          <q-tooltip>Mover ventana al otro monitor</q-tooltip>
        </q-btn>

        <q-btn
          flat
          dense
          round
          size="sm"
          color="grey-3"
          icon="minimize"
          @click="handleMinimizeWindow"
        >
          <q-tooltip>Minimizar ventana</q-tooltip>
        </q-btn>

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
          round
          size="sm"
          color="negative"
          icon="call_end"
          class="q-ml-xs"
          @click="handleDisconnect"
        >
          <q-tooltip>Finalizar sesión</q-tooltip>
        </q-btn>
      </div>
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
        v-else-if="!hasH264Frame && !disconnectedTitle"
        class="column items-center justify-center full-height q-pa-xl text-center"
      >
        <q-spinner-rings color="primary" size="54px" class="q-mb-md" />
        <div class="text-h6 text-grey-2">Conectando con el escritorio remoto…</div>
        <div class="text-body2 text-grey-5 q-mt-xs" style="max-width: 460px">
          Esperando la primera imagen del equipo anfitrión.
        </div>
        <div
          v-if="waitingTooLong"
          class="column items-center q-mt-md q-pa-md rounded-borders"
          style="max-width: 480px; background: rgba(255, 255, 255, 0.05); border: 1px solid rgba(255, 255, 255, 0.1)"
        >
          <div class="text-caption text-grey-4 q-mb-sm">
            Está tardando más de lo normal. Si te conectas desde fuera de la red local, verifica que
            el puerto <strong>UDP 4433</strong> esté reenviado al servidor y que ambos equipos
            tengan la última versión.
          </div>
          <q-btn
            unelevated
            dense
            no-caps
            size="sm"
            color="primary"
            icon="refresh"
            label="Reintentar imagen"
            @click="retryInitialFrame"
          />
        </div>
      </div>

      <!-- Aviso flotante cuando el equipo anfitrión muestra un diálogo UAC / escritorio seguro -->
      <div
        v-if="uacActive && !disconnectedTitle"
        class="uac-banner row items-center no-wrap q-gutter-sm q-px-md q-py-sm shadow-6"
      >
        <q-icon name="admin_panel_settings" color="warning" size="22px" />
        <div class="text-caption text-white">
          <strong>Diálogo protegido de Windows (UAC) activo</strong> en el equipo remoto.
          La imagen se reanudará automáticamente al aceptarlo o cerrarlo.
        </div>
      </div>

      <!-- Notificación flotante muy visible cuando llega un mensaje de chat con el panel cerrado -->
      <div
        v-if="chatToastMsg && !chatOpen && !disconnectedTitle"
        class="chat-alert-card row items-center no-wrap q-gutter-sm q-pa-sm shadow-8"
      >
        <q-avatar size="34px" color="primary" text-color="white" icon="chat" />
        <div class="col" style="min-width: 0">
          <div class="text-caption text-weight-bold text-positive ellipsis">
            Mensaje de {{ chatToastMsg.sender_name }}
          </div>
          <div class="text-body2 text-white ellipsis-2-lines">{{ chatToastMsg.text }}</div>
        </div>
        <q-btn
          unelevated
          dense
          no-caps
          size="sm"
          color="primary"
          label="Responder"
          class="q-px-sm"
          @click="openChatFromAlert"
        />
        <q-btn
          flat
          dense
          round
          size="xs"
          icon="close"
          color="grey-4"
          @click="chatToastMsg = null"
        />
      </div>

      <!-- Tarjeta profesional de aviso de desconexión / error con reconexión rápida -->
      <div v-if="disconnectedTitle" class="disconnect-overlay flex flex-center q-pa-md">
        <q-card flat class="disconnect-card q-pa-lg text-center">
          <q-avatar size="56px" color="negative" text-color="white" class="q-mb-md">
            <q-icon name="link_off" size="30px" />
          </q-avatar>
          <div class="text-h6 text-white text-weight-bold">{{ disconnectedTitle }}</div>
          <div class="text-body2 text-grey-4 q-mt-xs q-mb-lg">
            {{ disconnectedDetail }}
          </div>
          <div class="row justify-center q-gutter-sm">
            <q-btn
              v-if="store.activeRemoteDeviceId"
              unelevated
              no-caps
              color="primary"
              icon="refresh"
              label="Volver a conectar"
              :loading="reconnecting"
              @click="handleQuickReconnect"
            />
            <q-btn
              outline
              no-caps
              color="grey-4"
              icon="home"
              label="Volver al inicio"
              @click="handleDisconnect"
            />
          </div>
        </q-card>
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

    <!-- Paleta rápida y atajos de teclado de la sesión remota -->
    <q-dialog v-model="shortcutsDialogOpen">
      <q-card style="min-width: 390px">
        <q-card-section class="row items-center justify-between">
          <div>
            <div class="text-h6">Atajos y paleta rápida</div>
            <div class="text-caption text-grey">
              Acciones frecuentes para controlar el equipo remoto sin buscar en menús.
            </div>
          </div>
          <q-btn flat dense round icon="close" v-close-popup />
        </q-card-section>
        <q-separator />
        <q-list dense separator>
          <q-item clickable v-close-popup @click="sendSpecialCombo('ctrl_alt_del', 'Ctrl+Alt+Supr')">
            <q-item-section avatar><q-icon name="security" size="18px" /></q-item-section>
            <q-item-section>Enviar Ctrl + Alt + Supr</q-item-section>
            <q-item-section side><q-badge color="grey-8" label="Ctrl+Alt+Supr" /></q-item-section>
          </q-item>
          <q-item clickable v-close-popup @click="sendSpecialCombo('ctrl_shift_esc', 'Ctrl+Shift+Esc')">
            <q-item-section avatar><q-icon name="monitoring" size="18px" /></q-item-section>
            <q-item-section>Administrador de tareas</q-item-section>
            <q-item-section side><q-badge color="grey-8" label="Ctrl+Shift+Esc" /></q-item-section>
          </q-item>
          <q-item clickable v-close-popup @click="sendSpecialCombo('alt_tab', 'Alt+Tab')">
            <q-item-section avatar><q-icon name="tab" size="18px" /></q-item-section>
            <q-item-section>Cambiar ventana</q-item-section>
            <q-item-section side><q-badge color="grey-8" label="Alt+Tab" /></q-item-section>
          </q-item>
          <q-item clickable v-close-popup @click="sendSpecialCombo('win_lock', 'Win+L')">
            <q-item-section avatar><q-icon name="lock" size="18px" /></q-item-section>
            <q-item-section>Bloquear equipo remoto</q-item-section>
            <q-item-section side><q-badge color="grey-8" label="Win+L" /></q-item-section>
          </q-item>
          <q-separator />
          <q-item clickable v-close-popup @click="toggleFullscreen">
            <q-item-section avatar><q-icon name="fullscreen" size="18px" /></q-item-section>
            <q-item-section>Alternar pantalla completa</q-item-section>
            <q-item-section side><q-badge color="grey-8" label="F11" /></q-item-section>
          </q-item>
          <q-item clickable v-close-popup @click="takeScreenshot">
            <q-item-section avatar><q-icon name="photo_camera" size="18px" /></q-item-section>
            <q-item-section>Capturar pantalla (.png)</q-item-section>
          </q-item>
          <q-item clickable v-close-popup @click="toggleRecording">
            <q-item-section avatar><q-icon name="fiber_manual_record" size="18px" color="negative" /></q-item-section>
            <q-item-section>{{ isRecording ? 'Detener grabación' : 'Grabar sesión (.webm)' }}</q-item-section>
          </q-item>
          <q-item clickable v-close-popup @click="toggleChat">
            <q-item-section avatar><q-icon name="chat" size="18px" /></q-item-section>
            <q-item-section>Abrir / cerrar chat</q-item-section>
          </q-item>
          <q-item clickable v-close-popup @click="optimizeForSpeed">
            <q-item-section avatar><q-icon name="speed" size="18px" color="warning" /></q-item-section>
            <q-item-section>Optimizar calidad para velocidad</q-item-section>
          </q-item>
          <q-separator />
          <q-item clickable v-close-popup @click="handleDisconnect">
            <q-item-section avatar><q-icon name="call_end" size="18px" color="negative" /></q-item-section>
            <q-item-section class="text-negative">Desconectar sesión actual</q-item-section>
          </q-item>
        </q-list>
      </q-card>
    </q-dialog>
  </div>
</template>

<style scoped>
.quality-dot {
  display: inline-block;
  width: 8px;
  height: 8px;
  border-radius: 50%;
  flex-shrink: 0;
}
.quality-dot--good {
  background: #22c55e;
  box-shadow: 0 0 6px rgba(34, 197, 94, 0.75);
}
.quality-dot--fair {
  background: #f59e0b;
  box-shadow: 0 0 6px rgba(245, 158, 11, 0.7);
}
.quality-dot--poor {
  background: #ef4444;
  box-shadow: 0 0 6px rgba(239, 68, 68, 0.75);
}
.uac-banner {
  position: absolute;
  top: 14px;
  left: 50%;
  transform: translateX(-50%);
  z-index: 25;
  max-width: 540px;
  border-radius: 10px;
  background: rgba(15, 23, 42, 0.92);
  border: 1px solid rgba(245, 158, 11, 0.55);
  pointer-events: none;
}
.chat-alert-card {
  position: absolute;
  right: 18px;
  bottom: 18px;
  z-index: 40;
  width: 340px;
  max-width: calc(100% - 36px);
  border-radius: 12px;
  background: rgba(15, 23, 42, 0.96);
  border: 2px solid #22c55e;
}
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
  min-height: 26px;
  height: 26px;
  font-size: 11.5px;
}

.toolbar-select :deep(.q-field__native) {
  min-height: 26px;
  padding-top: 0;
  padding-bottom: 0;
  white-space: nowrap;
}

.monitor-icon-btn {
  min-width: 30px;
  height: 26px;
  padding: 0 6px;
  border-radius: 6px;
  position: relative;
}

.monitor-icon-btn--active {
  background: rgba(22, 163, 74, 0.22);
  border: 1px solid rgba(22, 163, 74, 0.55);
}

.monitor-num {
  font-size: 10px;
  font-weight: 700;
  margin-left: 3px;
}

.toolbar-drag-spacer {
  min-width: 24px;
  height: 36px;
  cursor: grab;
  user-select: none;
  overflow: hidden;
}

.toolbar-drag-spacer:active {
  cursor: grabbing;
}

.toolbar-telemetry {
  font-size: 11px;
  color: #9ca3af;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.disconnect-overlay {
  position: absolute;
  inset: 0;
  background: rgba(8, 12, 18, 0.82);
  backdrop-filter: blur(8px);
  z-index: 30;
}

.disconnect-card {
  width: 100%;
  max-width: 400px;
  border-radius: 14px;
  background: #141a24;
  border: 1px solid rgba(255, 255, 255, 0.12);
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
