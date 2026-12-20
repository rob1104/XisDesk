<script setup lang="ts">
import { onBeforeUnmount, onMounted, ref } from 'vue'
import { useQuasar } from 'quasar'
import { useRouter } from 'vue-router'
import type { UnlistenFn } from '@tauri-apps/api/event'
import { useAppStore } from '../stores/appStore'
import {
  acceptIncomingSession,
  connectSignaling,
  listenIncomingSession,
  listenSessionRejected,
  listenSessionStatus,
  registerDeviceOnline,
  rejectIncomingSession,
  requestRemoteSession,
  type IncomingSessionEvent,
} from '../services/ipc'

const $q = useQuasar()
const router = useRouter()
const store = useAppStore()

const serverHost = ref('127.0.0.1')
const remoteId = ref('')
const statusMessage = ref<string | null>(null)
const statusError = ref<string | null>(null)
const connectingServer = ref(false)
const onlineConnected = ref(false)
const incoming = ref<IncomingSessionEvent | null>(null)

const unlisteners: UnlistenFn[] = []

onMounted(async () => {
  if (!store.runtimeAvailable) return
  unlisteners.push(
    await listenIncomingSession((ev) => {
      incoming.value = ev
      $q.notify({
        type: 'info',
        message: `Solicitud de conexión entrante de ${ev.controller_device_id}`,
      })
    }),
  )
  unlisteners.push(
    await listenSessionRejected((ev) => {
      statusError.value = `Sesión rechazada: ${ev.reason}`
    }),
  )
  unlisteners.push(
    await listenSessionStatus((ev) => {
      if (ev.state === 'active' && ev.role === 'controller') {
        void router.push('/remote')
      } else if (ev.state === 'active' && ev.role === 'host') {
        statusMessage.value = 'Sesión activa: compartiendo tu pantalla.'
      } else if (ev.state === 'error' && ev.detail) {
        statusError.value = ev.detail
      } else if (ev.state === 'signaling_disconnected') {
        onlineConnected.value = false
      }
    }),
  )
})

onBeforeUnmount(() => {
  for (const unlisten of unlisteners) {
    unlisten()
  }
})

async function copyDeviceId(): Promise<void> {
  if (!store.device?.device_id) return
  try {
    await navigator.clipboard.writeText(store.device.device_id)
    $q.notify({ type: 'positive', message: 'ID copiado al portapapeles' })
  } catch {
    $q.notify({ type: 'warning', message: 'No se pudo acceder al portapapeles' })
  }
}

async function handleConnectServer(): Promise<void> {
  statusError.value = null
  statusMessage.value = null
  if (!store.runtimeAvailable) {
    statusError.value = 'El runtime nativo Tauri no está activo en esta vista previa.'
    return
  }

  const host = serverHost.value.trim()
  if (!host) {
    statusError.value = 'Introduce la IP o dominio del servidor.'
    return
  }

  connectingServer.value = true
  try {
    const idUrl = `http://${host}:8443`
    const sigUrl = `ws://${host}:8444/ws`
    await registerDeviceOnline(idUrl)
    await connectSignaling(sigUrl)
    onlineConnected.value = true
    statusMessage.value = `En línea y listo en ${host} (Identity + Signaling).`
  } catch (err) {
    onlineConnected.value = false
    statusError.value = err instanceof Error ? err.message : String(err)
  } finally {
    connectingServer.value = false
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

async function handleConnect(): Promise<void> {
  statusMessage.value = null
  statusError.value = null

  if (!store.runtimeAvailable) {
    statusError.value = 'El runtime nativo Tauri no está activo en esta vista previa del navegador.'
    return
  }

  try {
    const sessionId = await requestRemoteSession(remoteId.value)
    statusMessage.value = `Solicitud enviada (sesión ${sessionId.slice(0, 8)}…). Esperando aceptación.`
  } catch (err) {
    statusError.value = err instanceof Error ? err.message : String(err)
  }
}
</script>

<template>
  <div class="column q-gutter-lg">
    <q-banner v-if="incoming" rounded class="bg-primary text-white">
      <template #avatar>
        <q-icon name="screen_share" />
      </template>
      El equipo <strong>{{ incoming.controller_device_id }}</strong> solicita ver y controlar tu
      escritorio.
      <template #action>
        <q-btn flat color="white" label="Rechazar" @click="handleReject" />
        <q-btn unelevated color="positive" label="Aceptar" @click="handleAccept" />
      </template>
    </q-banner>

    <div class="row q-col-gutter-lg">
      <div class="col-12 col-md-5">
        <q-card flat bordered>
          <q-card-section>
            <div class="text-overline text-grey">Este equipo</div>
            <div class="row items-center justify-between q-mt-xs">
              <div class="text-h4 text-weight-bold mono-id">
                {{ store.formattedDeviceId }}
              </div>
              <q-btn
                flat
                round
                icon="content_copy"
                :disable="!store.device"
                aria-label="Copiar ID"
                @click="copyDeviceId"
              />
            </div>
            <div class="text-caption text-grey q-mt-sm">
              {{
                store.device ? store.device.display_name : 'Identidad disponible al iniciar en Tauri'
              }}
            </div>
          </q-card-section>
          <q-separator />
          <q-card-section class="column q-gutter-sm">
            <div class="row q-col-gutter-sm items-center">
              <div class="col">
                <q-input
                  v-model="serverHost"
                  dense
                  outlined
                  label="IP o host del servidor"
                  placeholder="192.168.1.50"
                />
              </div>
              <div class="col-auto">
                <q-btn
                  unelevated
                  color="primary"
                  :label="onlineConnected ? 'Reconectar' : 'Conectar servidor'"
                  :loading="connectingServer"
                  :disable="!store.runtimeAvailable"
                  @click="handleConnectServer"
                />
              </div>
            </div>
            <div class="row items-center q-gutter-xs text-caption">
              <q-icon
                name="circle"
                size="10px"
                :color="onlineConnected ? 'positive' : store.runtimeAvailable ? 'info' : 'warning'"
              />
              <span>
                {{
                  onlineConnected
                    ? `En línea en ${serverHost} · Esperando conexiones`
                    : store.runtimeAvailable
                      ? 'Sin conectar al servidor de señalización'
                      : 'Vista previa web (sin Tauri 2)'
                }}
              </span>
            </div>
          </q-card-section>
        </q-card>
      </div>

      <div class="col-12 col-md-7">
        <q-card flat bordered>
          <q-card-section>
            <div class="text-overline text-grey">Controlar equipo remoto</div>
            <div class="row q-col-gutter-sm items-center q-mt-xs">
              <div class="col">
                <q-input
                  v-model="remoteId"
                  outlined
                  dense
                  placeholder="Introduce el ID remoto (9 dígitos)"
                  class="mono-id"
                  @keyup.enter="handleConnect"
                />
              </div>
              <div class="col-auto">
                <q-btn
                  unelevated
                  color="primary"
                  icon="play_arrow"
                  label="Conectar"
                  @click="handleConnect"
                />
              </div>
            </div>
            <q-banner v-if="statusError" dense class="bg-negative text-white q-mt-md" rounded>
              {{ statusError }}
            </q-banner>
            <q-banner v-if="statusMessage" dense class="bg-info text-white q-mt-md" rounded>
              {{ statusMessage }}
            </q-banner>
          </q-card-section>
        </q-card>
      </div>
    </div>

    <div class="row q-col-gutter-lg">
      <div class="col-12 col-md-6">
        <q-card flat bordered>
          <q-card-section>
            <div class="text-subtitle1 text-weight-medium">Dispositivos registrados</div>
            <div class="text-body2 text-grey q-mt-sm">
              La libreta empresarial se sincroniza con <code>servers/identity</code> y
              <code>servers/api</code>.
            </div>
          </q-card-section>
        </q-card>
      </div>

      <div class="col-12 col-md-6">
        <q-card flat bordered>
          <q-card-section>
            <div class="text-subtitle1 text-weight-medium">Sesiones recientes</div>
            <div class="text-body2 text-grey q-mt-sm">
              No se han registrado sesiones en esta instalación.
            </div>
          </q-card-section>
        </q-card>
      </div>
    </div>
  </div>
</template>
