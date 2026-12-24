<script setup lang="ts">
import { onBeforeUnmount, onMounted, ref } from 'vue'
import { useQuasar } from 'quasar'
import { useRoute, useRouter } from 'vue-router'
import type { UnlistenFn } from '@tauri-apps/api/event'
import { getCurrentWindow } from '@tauri-apps/api/window'
import { useAppStore } from '../stores/appStore'
import {
  disconnectSession,
  isTauriRuntime,
  listenRemoteChat,
  listenSessionStatus,
} from '../services/ipc'
import { flashTaskbar, playChatChime } from '../utils/notifySound'
import xisLogo from '../assets/xislogo.png'

const $q = useQuasar()
const route = useRoute()
const router = useRouter()
const store = useAppStore()

// Aviso global cuando el cliente remoto se desconecta de este equipo (anfitrión)
const hostDisconnectDialogOpen = ref(false)
const hostDisconnectMessage = ref('')
const hostDisconnectTime = ref('')
let unlistenSessionStatus: UnlistenFn | null = null
let unlistenRemoteChatGlobal: UnlistenFn | null = null

async function switchToTab(sessionId: string): Promise<void> {
  await store.focusRemoteTab(sessionId)
  if (route.path !== '/remote') {
    await router.push('/remote')
  }
}

async function closeTab(sessionId: string): Promise<void> {
  try {
    await disconnectSession(sessionId)
  } catch {
    // ignorar si ya estaba cerrada
  }
  const next = store.closeRemoteTab(sessionId)
  if (!next && route.path === '/remote') {
    await router.push('/')
  }
}

onMounted(async () => {
  if (!isTauriRuntime()) return
  unlistenSessionStatus = await listenSessionStatus((ev) => {
    if (ev.state === 'signaling_disconnected') {
      store.handleSignalingDisconnected()
      return
    }
    if (ev.session_id && ev.state === 'active') {
      const direction = ev.role === 'host' ? 'incoming' : 'outgoing'
      const peerId = ev.role === 'host' ? '' : (store.activeRemoteDeviceId ?? '')
      store.recordSessionStart(ev.session_id, peerId, direction)
    }
    if (ev.state === 'remote_disconnected' && ev.role === 'host') {
      if (ev.session_id) {
        void store.recordSessionEnd(ev.session_id, 'Cliente desconectado')
      }
      hostDisconnectMessage.value =
        ev.detail || 'El cliente remoto se desconectó y finalizó la sesión.'
      hostDisconnectTime.value = new Date().toLocaleTimeString()
      hostDisconnectDialogOpen.value = true
      void flashTaskbar(true)
      try {
        const win = getCurrentWindow()
        void win.unminimize()
        void win.show()
        void win.setFocus()
      } catch {
        // ignorar si no es posible enfocar ventana
      }
      return
    }
    if (ev.session_id && ev.state === 'closed') {
      void store.recordSessionEnd(ev.session_id, 'Finalizada localmente')
    }
    if (
      ev.session_id &&
      (ev.state === 'remote_disconnected' || ev.state === 'closed' || ev.state === 'error') &&
      ev.role !== 'host'
    ) {
      if (ev.state !== 'closed') {
        void store.recordSessionEnd(
          ev.session_id,
          ev.state === 'remote_disconnected' ? 'Anfitrión desconectado' : 'Error de conexión',
        )
        void flashTaskbar(true)
      }
      const wasActive = store.activeTabSessionId === ev.session_id
      const next = store.closeRemoteTab(ev.session_id)
      if (wasActive && !next && route.path === '/remote') {
        void router.push('/')
      }
      if (ev.state === 'remote_disconnected' && ev.detail) {
        $q.notify({
          type: 'warning',
          icon: 'link_off',
          message: ev.detail,
        })
      }
    }
  })

  unlistenRemoteChatGlobal = await listenRemoteChat(async (msg) => {
    void flashTaskbar(true)
    let needsRestore = false
    try {
      const win = getCurrentWindow()
      const [visible, minimized, focused] = await Promise.all([
        win.isVisible(),
        win.isMinimized(),
        win.isFocused(),
      ])
      if (!visible || minimized) {
        needsRestore = true
        await win.show()
        await win.unminimize()
      }
      if (!focused) {
        needsRestore = true
      }
    } catch {
      // ignorar si no es posible consultar o mostrar ventana
    }
    if (needsRestore || (route.path !== '/' && route.path !== '/remote')) {
      playChatChime()
      $q.notify({
        type: 'positive',
        position: 'top-right',
        timeout: 12000,
        icon: 'chat',
        message: `Mensaje de ${msg.sender_name}: ${msg.text}`,
        actions: [
          {
            label: 'Ver chat',
            color: 'white',
            handler: () => {
              void router.push(store.remoteTabs.length > 0 ? '/remote' : '/')
            },
          },
        ],
      })
    }
  })
})

onBeforeUnmount(() => {
  if (unlistenSessionStatus) {
    unlistenSessionStatus()
    unlistenSessionStatus = null
  }
  if (unlistenRemoteChatGlobal) {
    unlistenRemoteChatGlobal()
    unlistenRemoteChatGlobal = null
  }
})

// Diálogo de cuenta (Iniciar sesión / Crear cuenta)
const authMode = ref<'login' | 'register'>('login')
const authEmail = ref('')
const authName = ref('')
const authPassword = ref('')
const authLoading = ref(false)
const authError = ref<string | null>(null)

// Diálogo de servidor LAN / privado
const serverInput = ref(store.serverHost)
const serverLoading = ref(false)
const serverError = ref<string | null>(null)

async function submitAuth(): Promise<void> {
  authError.value = null
  authLoading.value = true
  try {
    if (authMode.value === 'login') {
      await store.login(authEmail.value, authPassword.value)
      $q.notify({ type: 'positive', message: `Bienvenido, ${store.accountUser?.display_name}` })
    } else {
      await store.registerAccount(authEmail.value, authName.value, authPassword.value)
      $q.notify({ type: 'positive', message: 'Cuenta creada e iniciada correctamente' })
    }
    authPassword.value = ''
    store.accountDialogOpen = false
  } catch (err) {
    authError.value = err instanceof Error ? err.message : String(err)
  } finally {
    authLoading.value = false
  }
}

function handleLogout(): void {
  store.logout()
  $q.notify({ type: 'info', message: 'Sesión cerrada' })
}

async function submitServerConnect(): Promise<void> {
  serverError.value = null
  serverLoading.value = true
  try {
    store.setServerHost(serverInput.value)
    await store.connectToServer()
    $q.notify({ type: 'positive', message: `Conectado a ${store.serverHost}` })
    store.serverDialogOpen = false
  } catch (err) {
    serverError.value = err instanceof Error ? err.message : String(err)
  } finally {
    serverLoading.value = false
  }
}

async function handleCheckUpdates(): Promise<void> {
  const result = await store.checkUpdates(false)
  if (!result) {
    $q.notify({
      type: 'warning',
      message: store.updateError || 'No se pudo consultar actualizaciones.',
    })
  } else if (!result.available) {
    $q.notify({
      type: 'positive',
      message: `Ya tienes la última versión (v${result.current_version}).`,
    })
  }
}

async function handleInstallPortable(): Promise<void> {
  try {
    $q.notify({
      type: 'info',
      icon: 'download',
      message: 'Descargando el instalador oficial de XisDesk…',
    })
    await store.installPortableApp()
  } catch (err) {
    $q.notify({
      type: 'warning',
      message: err instanceof Error ? err.message : 'No se pudo iniciar el instalador.',
    })
  }
}
</script>

<template>
  <q-layout view="hHh lpR fFf">
    <!-- Barra superior compacta estilo AnyDesk con identidad propia XisDesk -->
    <q-header
      v-if="!store.remoteFullscreen"
      bordered
      :class="$q.dark.isActive ? 'bg-dark-bar text-grey-2' : 'bg-white text-grey-9'"
    >
      <q-toolbar class="q-px-sm" style="min-height: 44px">
        <div
          class="row items-center q-gutter-xs cursor-pointer q-mr-md"
          @click="router.push('/')"
        >
          <img :src="xisLogo" alt="XisDesk" width="24" height="24" style="object-fit: contain" />
          <span class="text-subtitle2 text-weight-bold">{{ store.brand.product_name }}</span>
        </div>

        <q-btn
          flat
          dense
          no-caps
          size="sm"
          icon="home"
          label="Nueva conexión"
          :class="route.path === '/' ? 'tab-pill-active' : 'text-grey'"
          @click="router.push('/')"
        />
        <div
          v-for="tab in store.remoteTabs"
          :key="tab.sessionId"
          class="remote-tab-pill row items-center no-wrap q-ml-xs cursor-pointer"
          :class="
            route.path === '/remote' && store.activeTabSessionId === tab.sessionId
              ? 'tab-pill-active'
              : 'remote-tab-inactive'
          "
          @click="switchToTab(tab.sessionId)"
        >
          <q-icon name="circle" size="7px" color="positive" class="q-mr-xs" />
          <q-icon name="desktop_windows" size="14px" class="q-mr-xs" />
          <span class="remote-tab-label">{{ tab.label }}</span>
          <q-btn
            flat
            dense
            round
            size="xs"
            icon="close"
            class="q-ml-xs remote-tab-close"
            @click.stop="closeTab(tab.sessionId)"
          >
            <q-tooltip>Desconectar y cerrar pestaña</q-tooltip>
          </q-btn>
        </div>

        <q-space />

        <!-- Estado del servidor (auto-conexión; editable solo en caso de error) -->
        <q-btn
          v-if="store.serverConnecting"
          flat
          dense
          no-caps
          size="sm"
          disable
          class="q-mr-xs"
        >
          <q-spinner size="12px" color="primary" class="q-mr-xs" />
          <span class="text-caption">Conectando…</span>
        </q-btn>
        <div
          v-else-if="store.onlineConnected"
          class="row items-center q-px-sm q-mr-xs text-caption"
        >
          <q-icon name="circle" size="9px" color="positive" class="q-mr-xs" />
          <span>{{ store.serverHost }}</span>
        </div>
        <q-btn
          v-else
          flat
          dense
          no-caps
          size="sm"
          class="q-mr-xs"
          @click="
            () => {
              serverInput = store.serverHost
              serverError = store.serverError
              store.serverDialogOpen = true
            }
          "
        >
          <q-icon name="circle" size="9px" color="negative" class="q-mr-xs" />
          <span class="text-caption">Error de servidor · Editar</span>
        </q-btn>

        <!-- Botón de cuenta -->
        <q-btn
          v-if="!store.accountUser"
          flat
          dense
          no-caps
          size="sm"
          icon="account_circle"
          label="Iniciar sesión"
          class="q-mr-xs"
          @click="
            () => {
              authError = null
              store.accountDialogOpen = true
            }
          "
        />
        <q-btn-dropdown
          v-else
          flat
          dense
          no-caps
          size="sm"
          icon="account_circle"
          :label="store.accountUser.display_name"
          class="q-mr-xs"
        >
          <q-list dense style="min-width: 210px">
            <q-item>
              <q-item-section>
                <q-item-label class="text-weight-medium">{{
                  store.accountUser.display_name
                }}</q-item-label>
                <q-item-label caption>{{ store.accountUser.email }}</q-item-label>
              </q-item-section>
            </q-item>
            <q-separator />
            <q-item clickable v-close-popup @click="router.push('/security')">
              <q-item-section avatar><q-icon name="lock" size="18px" /></q-item-section>
              <q-item-section>Seguridad y contraseñas</q-item-section>
            </q-item>
            <q-item clickable v-close-popup @click="handleLogout">
              <q-item-section avatar><q-icon name="logout" size="18px" /></q-item-section>
              <q-item-section>Cerrar sesión</q-item-section>
            </q-item>
          </q-list>
        </q-btn-dropdown>

        <!-- Enlace discreto para instalar si está corriendo la versión portable -->
        <q-btn
          v-if="store.isPortable && store.runtimeAvailable"
          flat
          dense
          no-caps
          size="xs"
          color="grey-6"
          icon="download"
          label="Instalar en este equipo"
          :loading="store.installingApp"
          class="q-mr-xs gt-xs"
          @click="handleInstallPortable"
        >
          <q-tooltip>Estás usando XisDesk portable · Clic para instalarlo en Windows</q-tooltip>
        </q-btn>

        <q-btn
          flat
          dense
          round
          size="sm"
          :icon="$q.dark.isActive ? 'light_mode' : 'dark_mode'"
          aria-label="Cambiar tema"
          @click="store.toggleTheme"
        />

        <!-- Menú principal -->
        <q-btn flat dense round size="sm" icon="menu" aria-label="Menú">
          <q-menu>
            <q-list dense style="min-width: 260px">
              <q-item-label header class="q-py-xs text-caption text-uppercase text-grey">
                Navegación
              </q-item-label>
              <q-item clickable v-close-popup @click="router.push('/')">
                <q-item-section avatar><q-icon name="home" size="18px" /></q-item-section>
                <q-item-section>Inicio</q-item-section>
              </q-item>
              <q-item clickable v-close-popup @click="router.push('/files')">
                <q-item-section avatar><q-icon name="folder_copy" size="18px" /></q-item-section>
                <q-item-section>Transferencia de archivos</q-item-section>
              </q-item>
              <q-item clickable v-close-popup @click="router.push('/security')">
                <q-item-section avatar><q-icon name="shield" size="18px" /></q-item-section>
                <q-item-section>Seguridad y acceso desatendido</q-item-section>
              </q-item>
              <q-item clickable v-close-popup @click="router.push('/settings')">
                <q-item-section avatar><q-icon name="settings" size="18px" /></q-item-section>
                <q-item-section>Configuración</q-item-section>
              </q-item>
              <q-separator />
              <q-item-label header class="q-py-xs text-caption text-uppercase text-grey">
                Preferencias rápidas
              </q-item-label>
              <q-item tag="label">
                <q-item-section avatar><q-icon name="system_update_alt" size="18px" /></q-item-section>
                <q-item-section>Minimizar a bandeja al cerrar</q-item-section>
                <q-item-section side>
                  <q-toggle
                    dense
                    color="primary"
                    :model-value="store.minimizeToTray"
                    @update:model-value="(val) => store.toggleMinimizeToTray(Boolean(val))"
                  />
                </q-item-section>
              </q-item>
              <q-item
                v-if="store.isPortable && store.runtimeAvailable"
                clickable
                v-close-popup
                @click="handleInstallPortable"
              >
                <q-item-section avatar><q-icon name="download" size="18px" color="primary" /></q-item-section>
                <q-item-section>Instalar XisDesk en este equipo</q-item-section>
              </q-item>
              <q-separator />
              <q-item-label header class="q-py-xs text-caption text-uppercase text-grey">
                Sistema
              </q-item-label>
              <q-item clickable v-close-popup @click="handleCheckUpdates">
                <q-item-section avatar><q-icon name="system_update" size="18px" /></q-item-section>
                <q-item-section>Buscar actualizaciones</q-item-section>
              </q-item>
              <q-item clickable v-close-popup @click="router.push('/system')">
                <q-item-section avatar><q-icon name="info" size="18px" /></q-item-section>
                <q-item-section>Información del sistema</q-item-section>
              </q-item>
              <q-separator />
              <q-item dense class="text-caption text-grey">
                <q-item-section>
                  {{ store.brand.product_name }} v{{ store.brand.version }}
                  {{ store.isPortable ? '· Portable' : '' }}
                </q-item-section>
              </q-item>
            </q-list>
          </q-menu>
        </q-btn>
      </q-toolbar>
    </q-header>

    <q-page-container>
      <q-page
        :class="[
          $q.dark.isActive ? 'page-dark' : 'page-light',
          store.remoteFullscreen ? 'page-fullscreen' : '',
        ]"
      >
        <router-view
          :key="route.path === '/remote' ? (store.activeTabSessionId ?? 'remote') : route.path"
        />
      </q-page>
    </q-page-container>

    <!-- Diálogo de inicio de sesión / registro de cuenta -->
    <q-dialog v-model="store.accountDialogOpen">
      <q-card style="min-width: 390px">
        <q-card-section class="row items-center q-gutter-sm">
          <img :src="xisLogo" alt="XisDesk" width="28" height="28" style="object-fit: contain" />
          <div class="text-h6">
            {{ authMode === 'login' ? 'Iniciar sesión en XisDesk' : 'Crear cuenta XisDesk' }}
          </div>
        </q-card-section>
        <q-separator />
        <q-card-section class="column q-gutter-sm">
          <div class="text-caption text-grey">
            Servidor de cuentas: <code>{{ store.identityUrl }}</code>
          </div>
          <q-input
            v-if="authMode === 'register'"
            v-model="authName"
            outlined
            dense
            label="Nombre para mostrar"
          />
          <q-input v-model="authEmail" outlined dense type="email" label="Correo electrónico" />
          <q-input
            v-model="authPassword"
            outlined
            dense
            type="password"
            label="Contraseña"
            @keyup.enter="submitAuth"
          />
          <q-banner v-if="authError" dense rounded class="bg-negative text-white">
            {{ authError }}
          </q-banner>
        </q-card-section>
        <q-card-actions align="between" class="q-px-md q-pb-md">
          <q-btn
            flat
            dense
            no-caps
            color="primary"
            :label="authMode === 'login' ? 'Crear una cuenta' : 'Ya tengo cuenta'"
            @click="authMode = authMode === 'login' ? 'register' : 'login'"
          />
          <div class="row q-gutter-xs">
            <q-btn flat label="Cancelar" v-close-popup />
            <q-btn
              unelevated
              color="primary"
              :label="authMode === 'login' ? 'Entrar' : 'Registrarme'"
              :loading="authLoading"
              @click="submitAuth"
            />
          </div>
        </q-card-actions>
      </q-card>
    </q-dialog>

    <!-- Diálogo de configuración rápida de servidor -->
    <q-dialog v-model="store.serverDialogOpen">
      <q-card style="min-width: 390px">
        <q-card-section>
          <div class="text-h6">Servidor XisDesk</div>
          <div class="text-caption text-grey">
            Introduce la IP o dominio donde corren <code>identity</code> (8443),
            <code>signaling</code> (8444) y <code>relay</code> (4433/udp).
          </div>
        </q-card-section>
        <q-card-section class="column q-gutter-sm">
          <q-input
            v-model="serverInput"
            outlined
            dense
            label="IP o dominio"
            placeholder="xis.myftp.biz"
            @keyup.enter="submitServerConnect"
          />
          <q-banner
            v-if="serverError || store.serverError"
            dense
            rounded
            class="bg-negative text-white"
          >
            {{ serverError || store.serverError }}
          </q-banner>
        </q-card-section>
        <q-card-actions align="right" class="q-px-md q-pb-md">
          <q-btn flat label="Cerrar" v-close-popup />
          <q-btn
            unelevated
            color="primary"
            label="Conectar servidor"
            :loading="serverLoading"
            @click="submitServerConnect"
          />
        </q-card-actions>
      </q-card>
    </q-dialog>

    <!-- Diálogo de actualización disponible (instalable y portable) -->
    <q-dialog v-model="store.updateDialogOpen" :persistent="store.updateInstalling">
      <q-card style="min-width: 400px">
        <q-card-section class="row items-center q-gutter-sm">
          <q-icon name="system_update_alt" color="primary" size="28px" />
          <div>
            <div class="text-h6">Nueva actualización disponible</div>
            <div v-if="store.updateInfo" class="text-caption text-grey">
              v{{ store.updateInfo.current_version }} →
              <strong>v{{ store.updateInfo.latest_version }}</strong>
              <q-badge
                outline
                color="primary"
                class="q-ml-xs"
                :label="store.updateInfo.is_portable ? 'Portable' : 'Instalada'"
              />
            </div>
          </div>
        </q-card-section>
        <q-separator />
        <q-card-section class="column q-gutter-sm">
          <div v-if="store.updateInfo?.notes" class="text-body2" style="white-space: pre-line">
            {{ store.updateInfo.notes }}
          </div>
          <div v-else class="text-body2 text-grey">
            Se descargará y verificará con SHA-256 antes de reiniciar XisDesk.
          </div>
          <q-banner v-if="store.updateError" dense rounded class="bg-negative text-white">
            {{ store.updateError }}
          </q-banner>
        </q-card-section>
        <q-card-actions align="right" class="q-px-md q-pb-md">
          <q-btn flat label="Más tarde" :disable="store.updateInstalling" v-close-popup />
          <q-btn
            unelevated
            color="primary"
            icon="download"
            label="Actualizar ahora"
            :loading="store.updateInstalling"
            @click="store.applyUpdate"
          />
        </q-card-actions>
      </q-card>
    </q-dialog>

    <!-- Aviso global cuando el cliente remoto se desconecta de este equipo -->
    <q-dialog v-model="hostDisconnectDialogOpen" persistent>
      <q-card style="min-width: 340px; max-width: 420px">
        <q-card-section class="row items-center q-gutter-sm q-pb-xs">
          <q-avatar color="warning" text-color="dark" icon="link_off" size="38px" />
          <div>
            <div class="text-subtitle1 text-weight-bold">Cliente desconectado</div>
            <div v-if="hostDisconnectTime" class="text-caption text-grey">
              Hora: {{ hostDisconnectTime }}
            </div>
          </div>
        </q-card-section>
        <q-card-section class="text-body2 q-pt-sm">
          {{ hostDisconnectMessage }}
        </q-card-section>
        <q-card-actions align="right" class="q-px-md q-pb-md">
          <q-btn unelevated color="primary" label="Aceptar" v-close-popup />
        </q-card-actions>
      </q-card>
    </q-dialog>
  </q-layout>
</template>

<style scoped>
.bg-dark-bar {
  background: #14171f;
}
.page-dark {
  background: #181c24;
  min-height: calc(100vh - 45px);
}
.page-light {
  background: #f4f6fa;
  min-height: calc(100vh - 45px);
}
.page-fullscreen {
  min-height: 100vh !important;
  height: 100vh;
  overflow: hidden;
  background: #000 !important;
}
.tab-pill-active {
  background: rgba(22, 163, 74, 0.18);
  color: #4ade80;
  border-radius: 6px;
}
.remote-tab-pill {
  padding: 2px 6px 2px 8px;
  border-radius: 6px;
  font-size: 12px;
  max-width: 190px;
  height: 28px;
  transition: background 0.15s ease;
}
.remote-tab-inactive {
  background: rgba(255, 255, 255, 0.05);
  color: #cbd5e1;
}
.remote-tab-inactive:hover {
  background: rgba(255, 255, 255, 0.1);
}
.remote-tab-label {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.remote-tab-close {
  opacity: 0.7;
}
.remote-tab-close:hover {
  opacity: 1;
  color: #ff6b6b;
}
</style>
