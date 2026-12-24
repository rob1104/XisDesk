<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { useQuasar } from 'quasar'
import { useRoute, useRouter } from 'vue-router'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import { useAppStore } from '../stores/appStore'
import {
  acceptIncomingSession,
  disconnectSession,
  formatFriendlyConnectionError,
  listenIncomingSession,
  listenRemoteChat,
  listenSessionAuthRequired,
  listenSessionRejected,
  listenSessionStatus,
  rejectIncomingSession,
  requestRemoteSession,
  sendChatMessage,
  type ChatMessage,
  type IncomingSessionEvent,
  type SavedDeviceRecord,
} from '../services/ipc'
import { flashTaskbar, playChatChime } from '../utils/notifySound'

const $q = useQuasar()
const route = useRoute()
const router = useRouter()
const store = useAppStore()

const remoteId = ref('')
type HomeTab = 'devices' | 'favorites' | 'recent' | 'history'
function resolveTabFromQuery(q: unknown): HomeTab {
  if (q === 'devices' || q === 'favorites' || q === 'recent' || q === 'history') return q
  return store.accountUser ? 'devices' : 'recent'
}
const activeTab = ref<HomeTab>(resolveTabFromQuery(route.query.tab))
watch(
  () => route.query.tab,
  (q) => {
    if (q) activeTab.value = resolveTabFromQuery(q)
  },
)

// Alias legible de este equipo (estilo AnyDesk)
const aliasDialogOpen = ref(false)
const aliasInput = ref('')
const aliasError = ref<string | null>(null)
const aliasSaving = ref(false)

function openAliasDialog(): void {
  aliasInput.value = store.deviceAlias ?? ''
  aliasError.value = null
  aliasDialogOpen.value = true
}

async function submitAlias(): Promise<void> {
  aliasError.value = null
  aliasSaving.value = true
  try {
    const saved = await store.updateDeviceAlias(aliasInput.value.trim() || null)
    aliasDialogOpen.value = false
    $q.notify({
      type: 'positive',
      message: saved ? `Alias guardado: ${saved}` : 'Alias eliminado',
    })
  } catch (err) {
    aliasError.value = err instanceof Error ? err.message : String(err)
  } finally {
    aliasSaving.value = false
  }
}

function formatDuration(secs: number): string {
  const s = Math.max(0, Math.round(secs))
  const m = Math.floor(s / 60)
  const rem = s % 60
  if (m >= 60) {
    const h = Math.floor(m / 60)
    return `${h}h ${m % 60}m`
  }
  return `${m}m ${String(rem).padStart(2, '0')}s`
}

function formatDateTime(iso: string): string {
  try {
    return new Date(iso).toLocaleString()
  } catch {
    return iso
  }
}

const viewMode = ref<'grid' | 'list'>('grid')
const selectedGroup = ref<string>('Todos')
const searchQuery = ref('')

// Autocompletado estilo AnyDesk en la barra de dirección
const showSuggestions = ref(false)
const activeSuggestionIdx = ref(-1)

const statusMessage = ref<string | null>(null)
const statusError = ref<string | null>(null)
const incoming = ref<IncomingSessionEvent | null>(null)
const hostSessionActive = ref(false)
const hostChatOpen = ref(false)
const hostChatMessages = ref<ChatMessage[]>([])
const hostChatInput = ref('')
const hostChatUnread = ref(0)

// Diálogo de contraseña al conectar (se abre automáticamente si el host tiene contraseña)
const passwordDialogOpen = ref(false)
const pendingConnectTarget = ref('')
const connectPassword = ref('')
const rememberPassword = ref(false)
const lastConnectUsedSavedPwd = ref(false)
const lastConnectTarget = ref('')
const passwordHint = ref('Introduce la contraseña de acceso desatendido o espera a que el usuario acepte tu solicitud.')

// Diálogo visible mientras se espera que el anfitrión acepte la conexión
const waitingAcceptOpen = ref(false)
const waitingAcceptTarget = ref('')
const waitingAcceptLabel = ref('')

// Diálogo para guardar / renombrar / agrupar dispositivo
const editDialogOpen = ref(false)
const editDeviceId = ref('')
const editCustomName = ref('')
const editGroupName = ref('General')
const editFavorite = ref(false)
const editNotes = ref('')
const editSaving = ref(false)

const unlisteners: UnlistenFn[] = []

onMounted(async () => {
  if (!store.runtimeAvailable) return
  unlisteners.push(
    await listenIncomingSession((ev) => {
      incoming.value = ev
      void flashTaskbar(true)
      $q.notify({
        type: 'info',
        message: `Solicitud de conexión entrante de ${ev.controller_device_id}`,
      })
    }),
  )
  unlisteners.push(
    await listenSessionAuthRequired((ev) => {
      waitingAcceptOpen.value = false
      pendingConnectTarget.value = ev.host_device_id
      connectPassword.value = ''
      rememberPassword.value = store.hasSavedPassword(ev.host_device_id)
      passwordHint.value =
        'Este equipo permite contraseña de acceso desatendido. Introdúcela ahora o espera a que el usuario acepte manualmente.'
      passwordDialogOpen.value = true
    }),
  )
  unlisteners.push(
    await listenSessionRejected((ev) => {
      waitingAcceptOpen.value = false
      passwordDialogOpen.value = false
      statusMessage.value = null
      const lowerReason = (ev.reason || '').toLowerCase()
      if (
        lastConnectUsedSavedPwd.value &&
        lastConnectTarget.value &&
        (lowerReason.includes('contraseña') || lowerReason.includes('password'))
      ) {
        lastConnectUsedSavedPwd.value = false
        void store.forgetHostPassword(lastConnectTarget.value)
        pendingConnectTarget.value = lastConnectTarget.value
        connectPassword.value = ''
        rememberPassword.value = true
        passwordHint.value =
          'La contraseña guardada para este equipo ya no es válida. Introduce la nueva contraseña.'
        passwordDialogOpen.value = true
        return
      }
      statusError.value = formatFriendlyConnectionError(ev.reason)
    }),
  )
  unlisteners.push(
    await listen<string>('signaling-incoming-cleared', () => {
      incoming.value = null
    }),
  )
  unlisteners.push(
    await listenSessionStatus((ev) => {
      if (ev.state === 'active' && ev.role === 'controller') {
        waitingAcceptOpen.value = false
        passwordDialogOpen.value = false
        statusError.value = null
        statusMessage.value = null
        const targetId = remoteId.value.trim() || store.activeRemoteDeviceId || ''
        if (ev.session_id) {
          store.openRemoteTab(ev.session_id, targetId)
        }
        void router.push('/remote')
      } else if (ev.state === 'active' && ev.role === 'host') {
        incoming.value = null
        hostSessionActive.value = true
        statusMessage.value = null
      } else if (ev.state === 'closed' || ev.state === 'remote_disconnected') {
        hostSessionActive.value = false
        hostChatOpen.value = false
        hostChatMessages.value = []
      } else if (ev.state === 'error' && ev.detail) {
        waitingAcceptOpen.value = false
        statusMessage.value = null
        statusError.value = formatFriendlyConnectionError(ev.detail)
      } else if (ev.state === 'signaling_disconnected') {
        store.onlineConnected = false
      }
    }),
  )
  unlisteners.push(
    await listenRemoteChat((msg) => {
      hostSessionActive.value = true
      hostChatMessages.value.push(msg)
      playChatChime()
      void flashTaskbar(true)
      hostChatOpen.value = true
      hostChatUnread.value = 0
      $q.notify({
        type: 'positive',
        position: 'top-right',
        timeout: 10000,
        icon: 'chat',
        message: `Nuevo mensaje de ${msg.sender_name}: ${msg.text}`,
      })
    }),
  )
})

onBeforeUnmount(() => {
  for (const unlisten of unlisteners) {
    unlisten()
  }
})

const groupFilterOptions = computed(() => ['Todos', ...store.availableGroups])

interface SuggestionItem {
  device_id: string
  custom_name?: string
  thumbnail?: string
  source: 'recent' | 'saved'
}

const addressSuggestions = computed<SuggestionItem[]>(() => {
  const raw = remoteId.value.trim().toLowerCase()
  const digits = raw.replace(/\D/g, '')
  const map = new Map<string, SuggestionItem>()

  for (const r of store.recentHosts) {
    map.set(r.device_id, {
      device_id: r.device_id,
      custom_name: r.custom_name,
      thumbnail: r.thumbnail,
      source: 'recent',
    })
  }
  for (const s of store.savedDevices) {
    const existing = map.get(s.device_id)
    map.set(s.device_id, {
      device_id: s.device_id,
      custom_name: s.custom_name || existing?.custom_name,
      thumbnail: existing?.thumbnail,
      source: 'saved',
    })
  }

  return Array.from(map.values())
    .filter((item) => {
      if (!raw) return true
      if (digits && item.device_id.includes(digits)) return true
      if (item.custom_name && item.custom_name.toLowerCase().includes(raw)) return true
      return false
    })
    .slice(0, 6)
})

const filteredDevices = computed(() => {
  const q = searchQuery.value.trim().toLowerCase()
  return store.savedDevices.filter((d) => {
    if (activeTab.value === 'favorites' && !d.favorite) return false
    if (selectedGroup.value !== 'Todos' && d.group_name !== selectedGroup.value) return false
    if (q) {
      const hit =
        d.custom_name.toLowerCase().includes(q) ||
        d.device_id.includes(q) ||
        d.group_name.toLowerCase().includes(q)
      if (!hit) return false
    }
    return true
  })
})

function formatId(id: string): string {
  if (id.length !== 9) return id
  return `${id.slice(0, 3)} ${id.slice(3, 6)} ${id.slice(6, 9)}`
}

function formatRelativeTime(iso: string): string {
  const diffSec = Math.max(0, Math.floor((Date.now() - new Date(iso).getTime()) / 1000))
  if (diffSec < 60) return 'Hace unos segundos'
  const min = Math.floor(diffSec / 60)
  if (min < 60) return `Hace ${min} min`
  const hrs = Math.floor(min / 60)
  if (hrs < 24) return `Hace ${hrs} h`
  const days = Math.floor(hrs / 24)
  return days === 1 ? 'Ayer' : `Hace ${days} días`
}

function selectSuggestion(item: SuggestionItem): void {
  remoteId.value = formatId(item.device_id)
  showSuggestions.value = false
  activeSuggestionIdx.value = -1
  void connectToId(item.device_id)
}

function onAddressKeydown(e: KeyboardEvent): void {
  const list = addressSuggestions.value
  if (e.key === 'ArrowDown' && list.length > 0) {
    e.preventDefault()
    showSuggestions.value = true
    activeSuggestionIdx.value = (activeSuggestionIdx.value + 1) % list.length
  } else if (e.key === 'ArrowUp' && list.length > 0) {
    e.preventDefault()
    showSuggestions.value = true
    activeSuggestionIdx.value = (activeSuggestionIdx.value - 1 + list.length) % list.length
  } else if (e.key === 'Escape') {
    showSuggestions.value = false
    activeSuggestionIdx.value = -1
  } else if (e.key === 'Enter') {
    const picked = showSuggestions.value ? list[activeSuggestionIdx.value] : undefined
    if (picked) {
      e.preventDefault()
      selectSuggestion(picked)
    } else {
      showSuggestions.value = false
      void connectToId(remoteId.value)
    }
  }
}

function hideSuggestionsDelayed(): void {
  window.setTimeout(() => {
    showSuggestions.value = false
  }, 150)
}

async function copyDeviceId(): Promise<void> {
  if (!store.device?.device_id) return
  try {
    await navigator.clipboard.writeText(store.device.device_id)
    $q.notify({ type: 'positive', message: 'ID copiado al portapapeles' })
  } catch {
    $q.notify({ type: 'warning', message: 'No se pudo acceder al portapapeles' })
  }
}

async function connectToId(targetId: string, pwd?: string): Promise<void> {
  statusMessage.value = null
  statusError.value = null
  if (!store.runtimeAvailable) {
    statusError.value = 'El runtime nativo Tauri no está activo en esta vista previa.'
    return
  }
  const clean = targetId.replace(/\D/g, '')
  const resolvedTarget = clean || targetId
  lastConnectTarget.value = resolvedTarget
  let effectivePwd = pwd
  if (!effectivePwd) {
    const savedPwd = await store.getRememberedPassword(resolvedTarget)
    if (savedPwd) {
      effectivePwd = savedPwd
      lastConnectUsedSavedPwd.value = true
    } else {
      lastConnectUsedSavedPwd.value = false
    }
  } else {
    lastConnectUsedSavedPwd.value = false
  }
  try {
    const sessionId = await requestRemoteSession(resolvedTarget, effectivePwd)
    store.recordRecentHost(resolvedTarget)
    const saved = store.savedDevices.find((d) => d.device_id === resolvedTarget)
    waitingAcceptTarget.value = formatId(resolvedTarget)
    waitingAcceptLabel.value = saved?.custom_name || formatId(resolvedTarget)
    waitingAcceptOpen.value = true
    statusMessage.value = `Esperando aceptación de ${waitingAcceptLabel.value} (sesión ${sessionId.slice(0, 8)}…).`
  } catch (err) {
    waitingAcceptOpen.value = false
    statusError.value = err instanceof Error ? err.message : String(err)
  }
}

async function submitPasswordConnect(): Promise<void> {
  const target = pendingConnectTarget.value
  const pwd = connectPassword.value
  const shouldRemember = rememberPassword.value
  passwordDialogOpen.value = false
  connectPassword.value = ''
  if (shouldRemember && pwd) {
    await store.rememberHostPassword(target, pwd).catch(() => {})
  }
  await connectToId(target, pwd)
}

async function handleForgetPassword(deviceId: string): Promise<void> {
  await store.forgetHostPassword(deviceId)
  $q.notify({ type: 'info', icon: 'key_off', message: 'Contraseña guardada eliminada para este equipo.' })
}

function openAddDeviceDialog(): void {
  if (!store.accountUser) {
    store.accountDialogOpen = true
    return
  }
  editDeviceId.value = remoteId.value.trim()
  editCustomName.value = ''
  editGroupName.value = 'General'
  editFavorite.value = false
  editNotes.value = ''
  editDialogOpen.value = true
}

function openEditDeviceDialog(dev: SavedDeviceRecord): void {
  editDeviceId.value = dev.device_id
  editCustomName.value = dev.custom_name
  editGroupName.value = dev.group_name
  editFavorite.value = dev.favorite
  editNotes.value = dev.notes
  editDialogOpen.value = true
}

async function submitSaveDevice(): Promise<void> {
  editSaving.value = true
  statusError.value = null
  try {
    await store.saveDevice(
      editDeviceId.value,
      editCustomName.value,
      editGroupName.value,
      editFavorite.value,
      editNotes.value,
    )
    editDialogOpen.value = false
    $q.notify({ type: 'positive', message: 'Dispositivo guardado' })
  } catch (err) {
    statusError.value = err instanceof Error ? err.message : String(err)
  } finally {
    editSaving.value = false
  }
}

async function toggleFavorite(dev: SavedDeviceRecord): Promise<void> {
  try {
    await store.saveDevice(
      dev.device_id,
      dev.custom_name,
      dev.group_name,
      !dev.favorite,
      dev.notes,
    )
  } catch (err) {
    statusError.value = err instanceof Error ? err.message : String(err)
  }
}

async function deleteDevice(dev: SavedDeviceRecord): Promise<void> {
  try {
    await store.removeSavedDevice(dev.device_id)
    $q.notify({ type: 'info', message: `${dev.custom_name} eliminado` })
  } catch (err) {
    statusError.value = err instanceof Error ? err.message : String(err)
  }
}

async function handleAccept(): Promise<void> {
  if (!incoming.value) return
  const ev = incoming.value
  incoming.value = null
  try {
    await acceptIncomingSession(ev.session_id)
    statusMessage.value = `Conexión aceptada. Compartiendo pantalla con ${ev.controller_device_id}.`
  } catch (err) {
    statusError.value = err instanceof Error ? err.message : String(err)
  }
}

async function handleReject(): Promise<void> {
  if (!incoming.value) return
  const ev = incoming.value
  incoming.value = null
  try {
    await rejectIncomingSession(ev.session_id, 'Rechazada por el usuario')
  } catch (err) {
    statusError.value = err instanceof Error ? err.message : String(err)
  }
}

async function handleSendHostChat(): Promise<void> {
  const text = hostChatInput.value.trim()
  if (!text) return
  hostChatInput.value = ''
  try {
    const sent = await sendChatMessage(text)
    hostChatMessages.value.push(sent)
  } catch (err) {
    $q.notify({ type: 'warning', message: err instanceof Error ? err.message : String(err) })
  }
}

async function handleHostDisconnect(): Promise<void> {
  try {
    await disconnectSession()
  } finally {
    hostSessionActive.value = false
    hostChatOpen.value = false
    hostChatMessages.value = []
    incoming.value = null
  }
}
</script>

<template>
  <div class="column">
    <!-- Barra de dirección remota estilo AnyDesk (todo el ancho) -->
    <div
      class="address-bar row items-center q-px-md q-py-xs q-gutter-sm"
      :class="$q.dark.isActive ? 'address-dark' : 'address-light'"
    >
      <q-icon
        name="circle"
        size="12px"
        :color="store.onlineConnected ? 'positive' : 'warning'"
        class="cursor-pointer"
        @click="store.serverDialogOpen = true"
      >
        <q-tooltip>
          {{
            store.onlineConnected
              ? `En línea en ${store.serverHost}`
              : 'Desconectado del servidor (clic para conectar)'
          }}
        </q-tooltip>
      </q-icon>

      <div class="col relative-position">
        <input
          v-model="remoteId"
          type="text"
          class="full-width address-input mono-id"
          placeholder="Escribe el ID remoto del equipo a conectar (9 dígitos)..."
          @focus="
            () => {
              showSuggestions = true
              void store.refreshPresence()
            }
          "
          @blur="hideSuggestionsDelayed"
          @input="
            () => {
              showSuggestions = true
              activeSuggestionIdx = -1
              const d = remoteId.replace(/\D/g, '')
              if (d.length === 9) {
                void store.refreshPresence([d])
              }
            }
          "
          @keydown="onAddressKeydown"
        />

        <div
          v-if="showSuggestions && addressSuggestions.length > 0"
          class="autocomplete-menu shadow-6"
          :class="$q.dark.isActive ? 'autocomplete-dark' : 'autocomplete-light'"
        >
          <div
            v-for="(item, idx) in addressSuggestions"
            :key="item.device_id"
            class="autocomplete-item row items-center no-wrap q-px-sm q-py-xs cursor-pointer"
            :class="{ 'autocomplete-item--active': idx === activeSuggestionIdx }"
            @mousedown.prevent="selectSuggestion(item)"
          >
            <img
              v-if="item.thumbnail"
              :src="item.thumbnail"
              alt=""
              class="autocomplete-thumb q-mr-sm"
            />
            <div v-else class="autocomplete-thumb autocomplete-thumb--empty flex flex-center q-mr-sm">
              <q-icon name="desktop_windows" size="16px" color="grey-5" />
            </div>
            <div class="col ellipsis">
              <div class="row items-center no-wrap q-gutter-x-xs">
                <span
                  class="presence-dot"
                  :class="
                    store.isDeviceOnline(item.device_id) === true
                      ? 'presence-dot--online'
                      : store.isDeviceOnline(item.device_id) === false
                        ? 'presence-dot--offline'
                        : 'presence-dot--unknown'
                  "
                />
                <div class="text-body2 text-weight-medium ellipsis">
                  {{ item.custom_name || formatId(item.device_id) }}
                </div>
              </div>
              <div class="text-caption text-grey mono-id">
                {{ formatId(item.device_id) }}
                <span class="q-ml-xs">· {{ item.source === 'saved' ? 'Guardado' : 'Reciente' }}</span>
              </div>
            </div>
            <q-icon name="arrow_forward" size="16px" color="primary" />
          </div>
        </div>
      </div>

      <span
        v-if="remoteId.replace(/\D/g, '').length === 9 && store.isDeviceOnline(remoteId) !== undefined"
        class="row items-center no-wrap q-gutter-x-xs text-caption"
      >
        <span
          class="presence-dot"
          :class="store.isDeviceOnline(remoteId) ? 'presence-dot--online' : 'presence-dot--offline'"
        />
        <span :class="store.isDeviceOnline(remoteId) ? 'text-positive' : 'text-negative'">
          {{ store.isDeviceOnline(remoteId) ? 'En línea' : 'Sin conexión' }}
        </span>
      </span>

      <q-btn
        v-if="remoteId"
        flat
        dense
        round
        size="sm"
        icon="close"
        color="grey"
        aria-label="Limpiar ID"
        @click="remoteId = ''"
      >
        <q-tooltip>Limpiar ID</q-tooltip>
      </q-btn>

      <q-btn
        flat
        dense
        round
        size="sm"
        icon="bookmark_add"
        aria-label="Guardar dispositivo"
        @click="openAddDeviceDialog"
      >
        <q-tooltip>Guardar en mis dispositivos</q-tooltip>
      </q-btn>

      <q-btn
        unelevated
        dense
        color="primary"
        icon="arrow_forward"
        label="Conectar"
        no-caps
        class="q-px-md"
        @click="connectToId(remoteId)"
      />
    </div>

    <!-- Banner de sesión remota activa (reemplaza Aceptar/Rechazar cuando ya se conectaron) -->
    <q-banner v-if="hostSessionActive" class="bg-positive text-white">
      <template #avatar><q-icon name="screen_share" /></template>
      <strong>Sesión remota activa:</strong> un usuario está viendo y controlando tu escritorio.
      <template #action>
        <q-btn
          unelevated
          color="negative"
          icon="call_end"
          label="Finalizar conexión"
          no-caps
          @click="handleHostDisconnect"
        />
      </template>
    </q-banner>

    <!-- Banner de conexión entrante -->
    <q-banner v-else-if="incoming" class="bg-primary text-white">
      <template #avatar><q-icon name="screen_share" /></template>
      El equipo <strong>{{ formatId(incoming.controller_device_id) }}</strong> solicita ver y
      controlar tu escritorio.
      <template #action>
        <q-btn flat color="white" label="Rechazar" @click="handleReject" />
        <q-btn unelevated color="positive" label="Aceptar" @click="handleAccept" />
      </template>
    </q-banner>

    <!-- Cabecera hero estilo AnyDesk: Este puesto de trabajo + Guía rápida / Accesos -->
    <div class="hero-strip q-py-lg q-px-lg" style="max-width: 1280px; width: 100%; margin: 0 auto">
      <div class="row q-col-gutter-md items-stretch">
        <!-- Tarjeta principal: Este puesto de trabajo -->
        <div class="col-12 col-md-7">
          <q-card
            flat
            bordered
            class="hero-card hero-card--primary full-height column justify-between q-pa-md"
          >
            <div>
              <div class="row items-center justify-between q-gutter-sm q-mb-sm">
                <div class="row items-center q-gutter-xs">
                  <q-icon name="computer" size="18px" color="primary" />
                  <span class="text-subtitle2 text-weight-medium">Este puesto de trabajo</span>
                </div>
                <q-chip
                  dense
                  size="sm"
                  :color="store.onlineConnected ? 'positive' : 'warning'"
                  text-color="white"
                  :icon="store.onlineConnected ? 'wifi' : 'wifi_off'"
                  class="q-ma-none"
                >
                  {{
                    store.onlineConnected
                      ? 'En línea · Listo'
                      : store.autoReconnecting
                        ? 'Reconectando…'
                        : 'Sin conexión'
                  }}
                </q-chip>
              </div>

              <div class="row items-center q-gutter-md flex-wrap q-mt-xs">
                <span
                  class="text-h3 text-weight-bold mono-id hero-id cursor-pointer"
                  @click="copyDeviceId"
                >
                  {{ store.formattedDeviceId }}
                  <q-tooltip>Clic para copiar tu ID</q-tooltip>
                </span>
                <q-btn
                  unelevated
                  dense
                  no-caps
                  color="primary"
                  icon="content_copy"
                  label="Copiar ID"
                  class="q-px-md q-py-xs"
                  @click="copyDeviceId"
                />
              </div>

              <div class="row items-center q-gutter-xs q-mt-xs">
                <q-chip
                  v-if="store.deviceAlias"
                  dense
                  clickable
                  outline
                  color="primary"
                  icon="alternate_email"
                  class="q-ma-none"
                  @click="openAliasDialog"
                >
                  {{ store.deviceAlias }}
                  <q-tooltip>Alias local · Clic para editar</q-tooltip>
                </q-chip>
                <q-btn
                  v-else
                  flat
                  dense
                  no-caps
                  size="xs"
                  icon="edit"
                  color="primary"
                  label="Asignar alias (ej. oficina.pc)"
                  @click="openAliasDialog"
                />
              </div>

              <div class="text-caption text-grey q-mt-sm">
                Comparte este ID con quien vaya a ayudarte. Solo podrán entrar si aceptas la
                solicitud o usan tu contraseña desatendida.
              </div>
            </div>

            <div class="row items-center q-gutter-sm flex-wrap q-mt-md">
              <q-btn
                outline
                dense
                no-caps
                size="sm"
                :icon="store.unattendedStatus.password_configured ? 'lock' : 'lock_open'"
                :color="store.unattendedStatus.password_configured ? 'positive' : 'grey'"
                :label="
                  store.unattendedStatus.password_configured
                    ? 'Acceso desatendido activo'
                    : 'Configurar contraseña'
                "
                class="q-px-sm"
                @click="router.push('/security')"
              />
              <q-btn
                flat
                dense
                no-caps
                size="sm"
                icon="info_outline"
                color="grey"
                label="Info del equipo"
                class="q-px-sm"
                @click="router.push('/system')"
              />
            </div>
          </q-card>
        </div>

        <!-- Tarjeta secundaria: Guía rápida + Accesos directos -->
        <div class="col-12 col-md-5">
          <q-card flat bordered class="hero-card full-height column justify-between q-pa-md">
            <div>
              <div class="row items-center q-gutter-xs q-mb-sm">
                <q-icon name="tips_and_updates" size="18px" color="primary" />
                <span class="text-subtitle2 text-weight-medium">Inicio rápido</span>
              </div>
              <div class="column q-gutter-xs text-caption">
                <div class="row items-center no-wrap q-gutter-sm">
                  <span class="step-badge">1</span>
                  <span><strong>Recibir ayuda:</strong> comparte tu ID de la izquierda.</span>
                </div>
                <div class="row items-center no-wrap q-gutter-sm">
                  <span class="step-badge">2</span>
                  <span><strong>Conectar a otro PC:</strong> escribe su ID arriba y pulsa <em>Conectar</em>.</span>
                </div>
                <div class="row items-center no-wrap q-gutter-sm">
                  <span class="step-badge">3</span>
                  <span><strong>Varias sesiones:</strong> cada conexión se abre en su propia pestaña.</span>
                </div>
              </div>
            </div>

            <div class="row items-center q-gutter-xs flex-wrap q-mt-md">
              <q-btn
                flat
                dense
                no-caps
                size="sm"
                icon="folder_copy"
                label="Archivos"
                @click="router.push('/files')"
              />
              <q-btn
                flat
                dense
                no-caps
                size="sm"
                icon="shield"
                label="Seguridad"
                @click="router.push('/security')"
              />
              <q-btn
                flat
                dense
                no-caps
                size="sm"
                icon="settings"
                label="Configuración"
                @click="router.push('/settings')"
              />
            </div>
          </q-card>
        </div>
      </div>

      <q-card
        v-if="statusError"
        flat
        bordered
        class="status-alert-card status-alert-card--error q-mt-md q-px-md q-py-sm row items-center no-wrap q-gutter-sm"
      >
        <q-icon name="error_outline" color="negative" size="22px" />
        <div class="col text-body2">{{ statusError }}</div>
        <q-btn
          v-if="remoteId.replace(/\D/g, '').length === 9 || store.activeRemoteDeviceId"
          unelevated
          dense
          no-caps
          size="sm"
          color="primary"
          icon="refresh"
          label="Reintentar"
          class="q-px-sm"
          @click="
            connectToId(
              remoteId.replace(/\D/g, '').length === 9 ? remoteId : store.activeRemoteDeviceId || '',
            )
          "
        />
        <q-btn flat dense round size="xs" icon="close" color="grey" @click="statusError = null" />
      </q-card>

      <q-card
        v-if="statusMessage"
        flat
        bordered
        class="status-alert-card status-alert-card--info q-mt-md q-px-md q-py-sm row items-center no-wrap q-gutter-sm"
      >
        <q-spinner-dots color="primary" size="20px" />
        <div class="col text-body2">{{ statusMessage }}</div>
        <q-btn flat dense round size="xs" icon="close" color="grey" @click="statusMessage = null" />
      </q-card>
    </div>

    <!-- Pestañas horizontales estilo AnyDesk + RustDesk -->
    <div class="q-px-lg q-pb-xl" style="max-width: 1280px; width: 100%; margin: 0 auto">
      <div class="row items-center justify-between q-mb-md flex-wrap q-gutter-sm">
        <q-tabs
          v-model="activeTab"
          dense
          no-caps
          active-color="primary"
          indicator-color="primary"
          align="left"
        >
          <q-tab name="devices" label="Dispositivos" />
          <q-tab name="favorites" label="Favoritos" />
          <q-tab name="recent" label="Sesiones recientes" />
          <q-tab name="history" label="Historial" />
        </q-tabs>

        <div class="row items-center q-gutter-sm">
          <q-btn
            v-if="activeTab === 'history' && store.sessionHistory.length > 0"
            flat
            dense
            no-caps
            size="sm"
            color="negative"
            icon="delete_sweep"
            label="Limpiar historial"
            @click="store.clearHistory()"
          />
          <q-input
            v-if="store.accountUser && activeTab !== 'recent' && activeTab !== 'history'"
            v-model="searchQuery"
            dense
            outlined
            placeholder="Buscar..."
            style="min-width: 170px"
          >
            <template #prepend><q-icon name="search" size="18px" /></template>
          </q-input>

          <q-btn
            v-if="store.accountUser && activeTab !== 'history'"
            unelevated
            dense
            no-caps
            color="primary"
            icon="add"
            label="Agregar"
            class="q-px-sm"
            @click="openAddDeviceDialog"
          />

          <q-btn-toggle
            v-if="activeTab !== 'history'"
            v-model="viewMode"
            dense
            flat
            toggle-color="primary"
            :options="[
              { icon: 'grid_view', value: 'grid' },
              { icon: 'view_list', value: 'list' },
            ]"
          />
        </div>
      </div>

      <!-- Filtros por grupo -->
      <div
        v-if="
          store.accountUser &&
          activeTab !== 'recent' &&
          activeTab !== 'history' &&
          store.availableGroups.length > 0
        "
        class="row q-gutter-xs q-mb-md"
      >
        <q-chip
          v-for="group in groupFilterOptions"
          :key="group"
          clickable
          dense
          :outline="selectedGroup !== group"
          :color="selectedGroup === group ? 'primary' : 'grey'"
          :text-color="selectedGroup === group ? 'white' : undefined"
          @click="selectedGroup = group"
        >
          {{ group }}
        </q-chip>
      </div>

      <!-- Estado: historial auditable de sesiones (funciona sin iniciar sesión) -->
      <template v-if="activeTab === 'history'">
        <q-card v-if="store.sessionHistory.length === 0" flat bordered class="q-pa-xl text-center">
          <q-icon name="receipt_long" size="48px" color="grey-6" />
          <div class="text-subtitle1 q-mt-sm">Sin historial de sesiones todavía</div>
          <div class="text-body2 text-grey">
            Cada conexión entrante o saliente se registrará aquí con fecha, duración y motivo de cierre.
          </div>
        </q-card>
        <q-list v-else bordered separator class="rounded-borders">
          <q-item v-for="entry in store.sessionHistory" :key="entry.id">
            <q-item-section avatar>
              <q-icon
                :name="entry.direction === 'incoming' ? 'call_received' : 'call_made'"
                :color="entry.direction === 'incoming' ? 'info' : 'positive'"
              />
            </q-item-section>
            <q-item-section>
              <q-item-label class="row items-center q-gutter-xs">
                <span class="text-weight-medium">{{ entry.label }}</span>
                <q-badge
                  dense
                  :color="entry.direction === 'incoming' ? 'info' : 'positive'"
                  :label="entry.direction === 'incoming' ? 'Entrante' : 'Saliente'"
                />
              </q-item-label>
              <q-item-label caption>
                <span v-if="entry.device_id" class="mono-id q-mr-sm">{{ formatId(entry.device_id) }}</span>
                <span>{{ formatDateTime(entry.started_at) }}</span>
                <span class="q-mx-xs">·</span>
                <span>{{ formatDuration(entry.duration_secs) }}</span>
                <span class="q-mx-xs">·</span>
                <span>{{ entry.end_reason }}</span>
              </q-item-label>
            </q-item-section>
            <q-item-section v-if="entry.device_id" side>
              <q-btn
                flat
                dense
                no-caps
                size="sm"
                color="primary"
                icon="play_arrow"
                label="Conectar"
                @click="connectToId(entry.device_id)"
              />
            </q-item-section>
          </q-item>
        </q-list>
      </template>

      <!-- Estado: sin sesión de cuenta -->
      <q-card
        v-else-if="activeTab !== 'recent' && !store.accountUser"
        flat
        bordered
        class="q-pa-xl text-center"
      >
        <q-icon name="manage_accounts" size="48px" color="primary" />
        <div class="text-h6 q-mt-sm">Inicia sesión para ver tus dispositivos</div>
        <div class="text-body2 text-grey q-mt-xs q-mb-md">
          Guarda equipos con nombre personalizado, organízalos por grupos y sincroniza tu libreta
          entre tu laptop y tu PC del trabajo.
        </div>
        <q-btn
          unelevated
          color="primary"
          icon="login"
          label="Iniciar sesión o crear cuenta"
          @click="store.accountDialogOpen = true"
        />
      </q-card>

      <!-- Estado: sesiones recientes con miniaturas (funciona sin iniciar sesión) -->
      <template v-else-if="activeTab === 'recent'">
        <q-card v-if="store.recentHosts.length === 0" flat bordered class="q-pa-xl text-center">
          <q-icon name="history" size="48px" color="grey-6" />
          <div class="text-subtitle1 q-mt-sm">Sin sesiones recientes</div>
          <div class="text-body2 text-grey">
            Las conexiones realizadas aparecerán aquí con su miniatura para reconectar en un clic.
          </div>
        </q-card>

        <div v-else-if="viewMode === 'grid'" class="row q-col-gutter-md">
          <div
            v-for="rec in store.recentHosts"
            :key="rec.device_id"
            class="col-12 col-sm-6 col-md-4 col-lg-3"
          >
            <q-card flat bordered class="device-card">
              <div
                class="recent-thumb-wrap cursor-pointer relative-position"
                @click="connectToId(rec.device_id)"
              >
                <img
                  v-if="rec.thumbnail"
                  :src="rec.thumbnail"
                  :alt="rec.custom_name || formatId(rec.device_id)"
                  class="recent-thumb-img"
                />
                <div v-else class="device-banner flex flex-center">
                  <q-icon name="desktop_windows" size="34px" color="white" style="opacity: 0.75" />
                </div>
                <q-badge
                  color="dark"
                  class="absolute-top-left q-ma-xs"
                  :label="formatRelativeTime(rec.last_connected_at)"
                />
                <span
                  class="presence-dot presence-dot--card absolute-top-right q-ma-sm"
                  :class="
                    store.isDeviceOnline(rec.device_id) === true
                      ? 'presence-dot--online'
                      : store.isDeviceOnline(rec.device_id) === false
                        ? 'presence-dot--offline'
                        : 'presence-dot--unknown'
                  "
                >
                  <q-tooltip>
                    {{
                      store.isDeviceOnline(rec.device_id) === true
                        ? 'En línea'
                        : store.isDeviceOnline(rec.device_id) === false
                          ? 'Sin conexión'
                          : 'Consultando estado…'
                    }}
                  </q-tooltip>
                </span>
              </div>

              <q-card-section class="row items-center justify-between q-py-sm">
                <div class="cursor-pointer col ellipsis" @click="connectToId(rec.device_id)">
                  <div class="text-subtitle2 text-weight-bold ellipsis">
                    {{ rec.custom_name || formatId(rec.device_id) }}
                  </div>
                  <div class="text-caption text-grey mono-id">{{ formatId(rec.device_id) }}</div>
                </div>

                <q-btn flat dense round size="sm" icon="more_vert">
                  <q-menu auto-close>
                    <q-list dense style="min-width: 175px">
                      <q-item clickable @click="connectToId(rec.device_id)">
                        <q-item-section avatar><q-icon name="play_arrow" size="18px" /></q-item-section>
                        <q-item-section>Conectar</q-item-section>
                      </q-item>
                      <q-item
                        clickable
                        @click="
                          () => {
                            remoteId = rec.device_id
                            openAddDeviceDialog()
                          }
                        "
                      >
                        <q-item-section avatar><q-icon name="bookmark_add" size="18px" /></q-item-section>
                        <q-item-section>Guardar en cuenta</q-item-section>
                      </q-item>
                      <q-item
                        v-if="store.hasSavedPassword(rec.device_id)"
                        clickable
                        @click="handleForgetPassword(rec.device_id)"
                      >
                        <q-item-section avatar><q-icon name="key_off" size="18px" /></q-item-section>
                        <q-item-section>Olvidar contraseña</q-item-section>
                      </q-item>
                      <q-separator />
                      <q-item clickable @click="store.removeRecentHost(rec.device_id)">
                        <q-item-section avatar
                          ><q-icon name="delete" size="18px" color="negative"
                        /></q-item-section>
                        <q-item-section class="text-negative">Quitar de recientes</q-item-section>
                      </q-item>
                    </q-list>
                  </q-menu>
                </q-btn>
              </q-card-section>
            </q-card>
          </div>
        </div>

        <q-list v-else bordered separator class="rounded-borders">
          <q-item v-for="rec in store.recentHosts" :key="rec.device_id" clickable>
            <q-item-section avatar>
              <img v-if="rec.thumbnail" :src="rec.thumbnail" alt="" class="autocomplete-thumb" />
              <div v-else class="autocomplete-thumb autocomplete-thumb--empty flex flex-center">
                <q-icon name="desktop_windows" size="16px" color="grey-5" />
              </div>
            </q-item-section>
            <q-item-section @click="connectToId(rec.device_id)">
              <q-item-label class="text-weight-medium">
                {{ rec.custom_name || formatId(rec.device_id) }}
              </q-item-label>
              <q-item-label caption class="mono-id">
                {{ formatId(rec.device_id) }} · {{ formatRelativeTime(rec.last_connected_at) }}
              </q-item-label>
            </q-item-section>
            <q-item-section side>
              <div class="row q-gutter-xs">
                <q-btn
                  flat
                  dense
                  round
                  size="sm"
                  icon="delete"
                  color="negative"
                  @click.stop="store.removeRecentHost(rec.device_id)"
                />
                <q-btn
                  unelevated
                  dense
                  no-caps
                  size="sm"
                  color="primary"
                  label="Conectar"
                  @click.stop="connectToId(rec.device_id)"
                />
              </div>
            </q-item-section>
          </q-item>
        </q-list>
      </template>

      <!-- Estado: cuenta iniciada pero sin dispositivos -->
      <q-card
        v-else-if="filteredDevices.length === 0"
        flat
        bordered
        class="q-pa-xl text-center"
      >
        <q-icon name="devices" size="48px" color="grey-6" />
        <div class="text-subtitle1 q-mt-sm">No hay dispositivos en esta vista</div>
        <div class="text-body2 text-grey q-mb-md">
          Agrega un equipo por su ID de 9 dígitos para renombrarlo y organizarlo en un grupo.
        </div>
        <q-btn
          unelevated
          color="primary"
          icon="add"
          label="Agregar dispositivo"
          @click="openAddDeviceDialog"
        />
      </q-card>

      <!-- Vista en cuadrícula (tarjetas estilo AnyDesk/RustDesk) -->
      <div v-else-if="viewMode === 'grid'" class="row q-col-gutter-md">
        <div
          v-for="dev in filteredDevices"
          :key="dev.device_id"
          class="col-12 col-sm-6 col-md-4 col-lg-3"
        >
          <q-card flat bordered class="device-card">
            <div
              class="recent-thumb-wrap cursor-pointer relative-position"
              @click="connectToId(dev.device_id)"
            >
              <img
                v-if="store.getDeviceThumbnail(dev.device_id)"
                :src="store.getDeviceThumbnail(dev.device_id)"
                :alt="dev.custom_name"
                class="recent-thumb-img"
              />
              <div v-else class="device-banner flex flex-center">
                <q-icon name="desktop_windows" size="34px" color="white" style="opacity: 0.75" />
              </div>

              <div class="row items-center q-gutter-x-xs absolute-top-left q-ma-xs">
                <span
                  class="presence-dot presence-dot--card"
                  :class="
                    store.isDeviceOnline(dev.device_id) === true
                      ? 'presence-dot--online'
                      : store.isDeviceOnline(dev.device_id) === false
                        ? 'presence-dot--offline'
                        : 'presence-dot--unknown'
                  "
                >
                  <q-tooltip>
                    {{
                      store.isDeviceOnline(dev.device_id) === true
                        ? 'En línea'
                        : store.isDeviceOnline(dev.device_id) === false
                          ? 'Sin conexión'
                          : 'Consultando estado…'
                    }}
                  </q-tooltip>
                </span>
                <q-badge color="dark" :label="dev.group_name" />
              </div>

              <q-btn
                flat
                dense
                round
                size="sm"
                class="absolute-top-right q-ma-xs"
                style="background: rgba(0, 0, 0, 0.35)"
                :icon="dev.favorite ? 'star' : 'star_border'"
                :color="dev.favorite ? 'amber' : 'white'"
                @click.stop="toggleFavorite(dev)"
              />
            </div>

            <q-card-section class="row items-center justify-between q-py-sm">
              <div class="cursor-pointer col" @click="connectToId(dev.device_id)">
                <div class="text-subtitle2 text-weight-bold ellipsis">{{ dev.custom_name }}</div>
                <div class="text-caption text-grey mono-id">{{ formatId(dev.device_id) }}</div>
              </div>

              <q-btn flat dense round size="sm" icon="more_vert">
                <q-menu auto-close>
                  <q-list dense style="min-width: 170px">
                    <q-item clickable @click="connectToId(dev.device_id)">
                      <q-item-section avatar><q-icon name="play_arrow" size="18px" /></q-item-section>
                      <q-item-section>Conectar</q-item-section>
                    </q-item>
                    <q-item clickable @click="openEditDeviceDialog(dev)">
                      <q-item-section avatar><q-icon name="edit" size="18px" /></q-item-section>
                      <q-item-section>Renombrar / Grupo</q-item-section>
                    </q-item>
                    <q-item
                      v-if="store.hasSavedPassword(dev.device_id)"
                      clickable
                      @click="handleForgetPassword(dev.device_id)"
                    >
                      <q-item-section avatar><q-icon name="key_off" size="18px" /></q-item-section>
                      <q-item-section>Olvidar contraseña</q-item-section>
                    </q-item>
                    <q-separator />
                    <q-item clickable @click="deleteDevice(dev)">
                      <q-item-section avatar
                        ><q-icon name="delete" size="18px" color="negative"
                      /></q-item-section>
                      <q-item-section class="text-negative">Eliminar</q-item-section>
                    </q-item>
                  </q-list>
                </q-menu>
              </q-btn>
            </q-card-section>
          </q-card>
        </div>
      </div>

      <!-- Vista en lista -->
      <q-list v-else bordered separator class="rounded-borders">
        <q-item v-for="dev in filteredDevices" :key="dev.device_id" clickable>
          <q-item-section avatar>
            <div class="row items-center no-wrap q-gutter-x-xs">
              <q-btn
                flat
                dense
                round
                size="sm"
                :icon="dev.favorite ? 'star' : 'star_border'"
                :color="dev.favorite ? 'amber' : 'grey'"
                @click.stop="toggleFavorite(dev)"
              />
              <img
                v-if="store.getDeviceThumbnail(dev.device_id)"
                :src="store.getDeviceThumbnail(dev.device_id)"
                alt=""
                class="autocomplete-thumb"
              />
              <div v-else class="autocomplete-thumb autocomplete-thumb--empty flex flex-center">
                <q-icon name="desktop_windows" size="16px" color="grey-5" />
              </div>
            </div>
          </q-item-section>
          <q-item-section @click="connectToId(dev.device_id)">
            <q-item-label class="text-weight-medium">{{ dev.custom_name }}</q-item-label>
            <q-item-label caption class="mono-id">
              {{ formatId(dev.device_id) }} · {{ dev.group_name }}
            </q-item-label>
          </q-item-section>
          <q-item-section side>
            <div class="row q-gutter-xs">
              <q-btn
                flat
                dense
                round
                size="sm"
                icon="edit"
                @click.stop="openEditDeviceDialog(dev)"
              />
              <q-btn
                flat
                dense
                round
                size="sm"
                icon="delete"
                color="negative"
                @click.stop="deleteDevice(dev)"
              />
              <q-btn
                unelevated
                dense
                no-caps
                size="sm"
                color="primary"
                label="Conectar"
                @click.stop="connectToId(dev.device_id)"
              />
            </div>
          </q-item-section>
        </q-item>
      </q-list>
    </div>

    <!-- Diálogo: Conectar con contraseña (se abre automáticamente si el host tiene contraseña) -->
    <!-- Diálogo visible mientras se espera aceptación del equipo anfitrión -->
    <q-dialog v-model="waitingAcceptOpen">
      <q-card style="min-width: 390px" class="q-pa-sm">
        <q-card-section class="row items-center no-wrap q-gutter-md">
          <q-spinner-rings color="primary" size="42px" />
          <div>
            <div class="text-h6">Esperando aceptación…</div>
            <div class="text-caption text-grey mono-id">
              {{ waitingAcceptLabel }}
              <span v-if="waitingAcceptLabel !== waitingAcceptTarget">
                ({{ waitingAcceptTarget }})
              </span>
            </div>
          </div>
        </q-card-section>
        <q-card-section class="q-pt-none text-body2">
          Se envió la solicitud de conexión. Esperando a que el usuario en el equipo remoto acepte
          la sesión en su pantalla.
        </q-card-section>
        <q-card-actions align="right" class="q-px-md q-pb-sm">
          <q-btn
            flat
            no-caps
            color="grey"
            label="Ocultar aviso"
            @click="waitingAcceptOpen = false"
          />
        </q-card-actions>
      </q-card>
    </q-dialog>

    <q-dialog v-model="passwordDialogOpen">
      <q-card style="min-width: 380px">
        <q-card-section>
          <div class="text-h6">Acceso desatendido disponible</div>
          <div class="text-caption text-grey mono-id">{{ formatId(pendingConnectTarget) }}</div>
          <div class="text-body2 text-grey-4 q-mt-xs">{{ passwordHint }}</div>
        </q-card-section>
        <q-card-section class="q-pt-none">
          <q-input
            v-model="connectPassword"
            outlined
            dense
            type="password"
            label="Contraseña (opcional si aceptan manualmente)"
            autofocus
            @keyup.enter="submitPasswordConnect"
          />
          <q-checkbox
            v-model="rememberPassword"
            dense
            color="primary"
            label="Recordar contraseña para este equipo"
            class="q-mt-sm"
          />
        </q-card-section>
        <q-card-actions align="right" class="q-px-md q-pb-md">
          <q-btn flat label="Esperar aceptación" v-close-popup />
          <q-btn unelevated color="primary" label="Entrar con contraseña" @click="submitPasswordConnect" />
        </q-card-actions>
      </q-card>
    </q-dialog>

    <!-- Chat flotante para el equipo anfitrión durante una sesión activa -->
    <template v-if="hostSessionActive">
      <q-btn
        v-if="!hostChatOpen"
        fab-mini
        :class="{ 'chat-blink': hostChatUnread > 0 }"
        :color="hostChatUnread > 0 ? 'warning' : 'primary'"
        icon="chat"
        class="fixed-bottom-right q-ma-md"
        style="z-index: 1500"
        @click="
          () => {
            hostChatOpen = true
            hostChatUnread = 0
          }
        "
      >
        <q-badge v-if="hostChatUnread > 0" color="negative" floating>{{ hostChatUnread }}</q-badge>
      </q-btn>

      <div v-else class="host-chat-panel column shadow-8">
        <div class="row items-center justify-between q-px-sm q-py-xs bg-dark text-white">
          <div class="row items-center q-gutter-xs">
            <q-icon name="chat" size="16px" color="primary" />
            <span class="text-subtitle2">Chat de sesión</span>
          </div>
          <q-btn flat dense round size="xs" icon="close" @click="hostChatOpen = false" />
        </div>
        <div class="col q-pa-sm column q-gutter-xs no-wrap" style="overflow-y: auto">
          <div
            v-if="hostChatMessages.length === 0"
            class="text-caption text-grey text-center q-mt-md"
          >
            Sin mensajes aún.
          </div>
          <div
            v-for="msg in hostChatMessages"
            :key="msg.id"
            class="q-px-sm q-py-xs"
            style="border-radius: 8px; max-width: 85%"
            :class="
              msg.sender_device_id === store.device?.device_id
                ? 'bg-primary text-white self-end'
                : 'bg-grey-8 text-white self-start'
            "
          >
            <div class="text-caption text-weight-bold" style="font-size: 11px; opacity: 0.8">
              {{ msg.sender_device_id === store.device?.device_id ? 'Tú' : msg.sender_name }}
            </div>
            <div class="text-body2" style="word-break: break-word">{{ msg.text }}</div>
          </div>
        </div>
        <div class="row items-center no-wrap q-pa-xs q-gutter-xs bg-dark">
          <input
            v-model="hostChatInput"
            type="text"
            class="col"
            style="background: transparent; border: none; outline: none; color: #fff; font-size: 13px; padding: 4px 6px"
            placeholder="Responder..."
            @keyup.enter="handleSendHostChat"
          />
          <q-btn
            unelevated
            dense
            round
            size="sm"
            color="primary"
            icon="send"
            @click="handleSendHostChat"
          />
        </div>
      </div>
    </template>

    <!-- Diálogo: Guardar / Renombrar / Grupo -->
    <!-- Diálogo: Editar alias legible de este equipo -->
    <q-dialog v-model="aliasDialogOpen">
      <q-card style="min-width: 380px">
        <q-card-section>
          <div class="text-h6">Alias de este equipo</div>
          <div class="text-caption text-grey">
            Asigna un nombre corto y fácil de recordar (ej. <code>oficina.pc</code> o
            <code>soporte-caja1</code>). Déjalo vacío para eliminarlo.
          </div>
        </q-card-section>
        <q-card-section class="column q-gutter-sm">
          <q-input
            v-model="aliasInput"
            outlined
            dense
            autofocus
            prefix="@"
            label="Alias (3-32 caracteres)"
            :error="Boolean(aliasError)"
            :error-message="aliasError || undefined"
            @keyup.enter="submitAlias"
          />
        </q-card-section>
        <q-card-actions align="right" class="q-px-md q-pb-md">
          <q-btn flat label="Cancelar" v-close-popup />
          <q-btn
            unelevated
            color="primary"
            label="Guardar alias"
            :loading="aliasSaving"
            @click="submitAlias"
          />
        </q-card-actions>
      </q-card>
    </q-dialog>

    <q-dialog v-model="editDialogOpen">
      <q-card style="min-width: 390px">
        <q-card-section>
          <div class="text-h6">Guardar / Editar dispositivo</div>
        </q-card-section>
        <q-card-section class="column q-gutter-sm">
          <q-input
            v-model="editDeviceId"
            outlined
            dense
            label="ID de 9 dígitos"
            class="mono-id"
          />
          <q-input
            v-model="editCustomName"
            outlined
            dense
            label="Nombre personalizado (ej. PC Contabilidad)"
          />
          <q-input
            v-model="editGroupName"
            outlined
            dense
            label="Grupo (ej. Oficina, Casa, Servidores)"
          />
          <q-input v-model="editNotes" outlined dense label="Notas (opcional)" />
          <q-toggle v-model="editFavorite" color="amber" label="Marcar como favorito" />
        </q-card-section>
        <q-card-actions align="right" class="q-px-md q-pb-md">
          <q-btn flat label="Cancelar" v-close-popup />
          <q-btn
            unelevated
            color="primary"
            label="Guardar"
            :loading="editSaving"
            @click="submitSaveDevice"
          />
        </q-card-actions>
      </q-card>
    </q-dialog>
  </div>
</template>

<style scoped>
.address-bar {
  border-bottom: 1px solid rgba(148, 163, 184, 0.2);
}
.address-dark {
  background: #10131a;
}
.address-light {
  background: #eef2f7;
}
.address-input {
  background: transparent;
  border: none;
  outline: none;
  color: inherit;
  font-size: 0.95rem;
  padding: 6px 4px;
}
.hero-id {
  color: var(--brand-primary);
  letter-spacing: 0.06em;
}
.hero-card {
  border-radius: 12px;
  transition: border-color 0.15s ease;
}
.hero-card--primary {
  border-left: 4px solid var(--brand-primary);
}
.step-badge {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 18px;
  height: 18px;
  border-radius: 50%;
  background: rgba(22, 163, 74, 0.18);
  color: var(--brand-primary);
  font-size: 11px;
  font-weight: 700;
  flex-shrink: 0;
}
.device-card {
  overflow: hidden;
  transition: border-color 0.15s ease;
}
.device-card:hover {
  border-color: var(--brand-primary);
}
.device-banner {
  height: 100%;
  background: linear-gradient(135deg, #14532d 0%, #16a34a 55%, #2563eb 100%);
}
.recent-thumb-wrap {
  height: 120px;
  background: #0d1117;
  overflow: hidden;
}
.recent-thumb-img {
  width: 100%;
  height: 100%;
  object-fit: cover;
  display: block;
}
.autocomplete-menu {
  position: absolute;
  top: 100%;
  left: 0;
  right: 0;
  z-index: 200;
  border-radius: 0 0 8px 8px;
  border: 1px solid rgba(148, 163, 184, 0.25);
  border-top: none;
  overflow: hidden;
}
.autocomplete-dark {
  background: #141923;
  color: #f3f4f6;
}
.autocomplete-light {
  background: #ffffff;
  color: #111827;
}
.autocomplete-item:hover,
.autocomplete-item--active {
  background: rgba(22, 163, 74, 0.16);
}
.autocomplete-thumb {
  width: 44px;
  height: 28px;
  border-radius: 4px;
  object-fit: cover;
  flex-shrink: 0;
}
.autocomplete-thumb--empty {
  background: rgba(148, 163, 184, 0.14);
}
.host-chat-panel {
  position: fixed;
  right: 16px;
  bottom: 16px;
  width: 300px;
  height: 360px;
  border-radius: 10px;
  overflow: hidden;
  background: #141923;
  border: 1px solid rgba(255, 255, 255, 0.14);
  z-index: 1500;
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
.presence-dot {
  display: inline-block;
  width: 9px;
  height: 9px;
  border-radius: 50%;
  flex-shrink: 0;
}

.presence-dot--card {
  width: 11px;
  height: 11px;
  box-shadow: 0 0 0 2px rgba(0, 0, 0, 0.45);
}

.presence-dot--online {
  background: #22c55e;
  box-shadow: 0 0 6px rgba(34, 197, 94, 0.75);
}

.presence-dot--offline {
  background: #ef4444;
}

.presence-dot--unknown {
  background: #6b7280;
}

.status-alert-card {
  max-width: 660px;
  width: 100%;
  border-radius: 10px;
}

.status-alert-card--error {
  border-color: rgba(239, 68, 68, 0.45);
  background: rgba(239, 68, 68, 0.08);
}

.status-alert-card--info {
  border-color: rgba(22, 163, 74, 0.35);
  background: rgba(22, 163, 74, 0.08);
}
</style>
