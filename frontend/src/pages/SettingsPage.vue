<script setup lang="ts">
import { onMounted, ref } from 'vue'
import { useQuasar } from 'quasar'
import { useAppStore } from '../stores/appStore'
import { usePreferencesStore } from '../stores/preferencesStore'
import {
  getWindowsServiceStatus,
  installWindowsService,
  isTauriRuntime,
  openFolderInExplorer,
  uninstallWindowsService,
  type WindowsServiceStatus,
} from '../services/ipc'
import type { ThemeMode } from '../branding/brand.config'

const $q = useQuasar()
const store = useAppStore()
const prefStore = usePreferencesStore()
const activeTab = ref<'display' | 'recording' | 'misc' | 'general'>('display')

const themeOptions: { label: string; value: ThemeMode }[] = [
  { label: 'Oscuro', value: 'dark' },
  { label: 'Claro', value: 'light' },
  { label: 'Sistema', value: 'system' },
]

const serviceStatus = ref<WindowsServiceStatus>({
  installed: false,
  running: false,
  agent_ready: false,
  elevated: false,
})
const serviceBusy = ref(false)

async function refreshServiceStatus(): Promise<void> {
  if (!isTauriRuntime()) return
  try {
    serviceStatus.value = await getWindowsServiceStatus()
  } catch {
    // ignorar fuera de Windows
  }
}

async function handleInstallService(): Promise<void> {
  if (!isTauriRuntime()) return
  serviceBusy.value = true
  try {
    await installWindowsService()
    $q.notify({
      type: 'positive',
      message: 'Servicio solicitado. Acepta el permiso de Windows si aparece y espera unos segundos.',
    })
    setTimeout(() => {
      void refreshServiceStatus()
    }, 2500)
  } catch (err) {
    $q.notify({
      type: 'warning',
      message: err instanceof Error ? err.message : String(err),
    })
  } finally {
    serviceBusy.value = false
  }
}

async function handleUninstallService(): Promise<void> {
  if (!isTauriRuntime()) return
  serviceBusy.value = true
  try {
    await uninstallWindowsService()
    $q.notify({
      type: 'info',
      message: 'Eliminación del servicio solicitada.',
    })
    setTimeout(() => {
      void refreshServiceStatus()
    }, 2000)
  } catch (err) {
    $q.notify({
      type: 'warning',
      message: err instanceof Error ? err.message : String(err),
    })
  } finally {
    serviceBusy.value = false
  }
}

onMounted(() => {
  void prefStore.loadDefaultPaths()
  void refreshServiceStatus()
})

async function openDir(path: string): Promise<void> {
  if (!isTauriRuntime() || !path) return
  try {
    await openFolderInExplorer(path)
  } catch (err) {
    $q.notify({ type: 'warning', message: `No se pudo abrir carpeta: ${String(err)}` })
  }
}

function handleReset(): void {
  prefStore.resetDefaults()
  $q.notify({ type: 'positive', message: 'Preferencias restauradas a los valores predeterminados' })
}
</script>

<template>
  <div class="column q-gutter-md">
    <div class="row items-center justify-between">
      <div>
        <div class="text-h6 text-weight-bold">Configuración de XisDesk</div>
        <div class="text-caption text-grey">
          Todos los cambios se guardan automáticamente y se aplican a tus sesiones remotas.
        </div>
      </div>
      <q-btn
        flat
        dense
        color="grey"
        icon="restart_alt"
        label="Restaurar valores"
        @click="handleReset"
      />
    </div>

    <q-card flat bordered>
      <q-tabs
        v-model="activeTab"
        dense
        align="left"
        active-color="primary"
        indicator-color="primary"
        class="text-grey"
      >
        <q-tab name="display" icon="monitor" label="Visualización" />
        <q-tab name="recording" icon="fiber_manual_record" label="Grabación" />
        <q-tab name="misc" icon="tune" label="Diversos y Chat" />
        <q-tab name="general" icon="settings" label="General y Servidor" />
      </q-tabs>

      <q-separator />

      <q-tab-panels v-model="activeTab" animated>
        <!-- TAB 1: VISUALIZACIÓN -->
        <q-tab-panel name="display" class="q-gutter-lg">
          <div>
            <div class="text-subtitle1 text-weight-medium q-mb-xs">Calidad</div>
            <q-separator class="q-mb-sm" />
            <q-option-group
              v-model="prefStore.prefs.qualityPreset"
              color="primary"
              :options="[
                { label: 'Obtener una mejor calidad de imagen y sonido', value: 'quality' },
                { label: 'Equilibrio entre calidad y velocidad', value: 'balanced' },
                { label: 'Mejor velocidad de reacción', value: 'speed' },
              ]"
            />
          </div>

          <div>
            <div class="text-subtitle1 text-weight-medium q-mb-xs">Funciones de accesibilidad</div>
            <q-separator class="q-mb-sm" />
            <q-option-group
              v-model="prefStore.prefs.cursorMode"
              color="primary"
              :options="[
                { label: 'Desactivar cursor remoto', value: 'disabled' },
                { label: 'Mostrar cursor remoto', value: 'show' },
                { label: 'Mostrar automáticamente el cursor remoto', value: 'auto' },
              ]"
            />
            <div class="column q-gutter-xs q-mt-sm">
              <q-checkbox
                v-model="prefStore.prefs.followRemoteCursor"
                label="Seguir el cursor remoto"
                color="primary"
                dense
              />
              <q-checkbox
                v-model="prefStore.prefs.followRemoteFocus"
                label="Seguir foco de la ventana remota"
                color="primary"
                dense
              />
              <q-checkbox
                v-model="prefStore.prefs.showResizeAssistant"
                label="Mostrar el asistente de tamaño y desplazamiento"
                color="primary"
                dense
              />
            </div>
          </div>

          <div>
            <div class="text-subtitle1 text-weight-medium q-mb-xs">Modo de visualización</div>
            <q-separator class="q-mb-sm" />
            <q-option-group
              v-model="prefStore.prefs.viewMode"
              color="primary"
              :options="[
                { label: 'Tamaño original', value: 'original' },
                { label: 'Obtener la mejor calidad de visualización (Ajustar)', value: 'best_fit' },
                { label: 'Aprovechar el monitor al máximo (16:9 / Estirar)', value: 'stretch' },
              ]"
            />
            <q-checkbox
              v-model="prefStore.prefs.autoScrollOriginalMode"
              label="Desplazar la imagen en modo de tamaño original si se aproxima al borde de la pantalla"
              color="primary"
              dense
              class="q-mt-sm"
            />
          </div>

          <div>
            <div class="text-subtitle1 text-weight-medium q-mb-xs">Modo de pantalla completa</div>
            <q-separator class="q-mb-sm" />
            <q-checkbox
              v-model="prefStore.prefs.startInFullscreen"
              label="Iniciar la conexión en modo de pantalla completa"
              color="primary"
              dense
              class="q-mb-sm"
            />
            <q-option-group
              v-model="prefStore.prefs.fullscreenBehavior"
              color="primary"
              :options="[
                { label: 'Activar automáticamente el modo de pantalla completa', value: 'auto' },
                { label: 'Modo de pantalla completa exclusiva', value: 'exclusive' },
                { label: 'Modo de pantalla completa con ventanas', value: 'windowed' },
              ]"
            />
          </div>

          <div>
            <div class="text-subtitle1 text-weight-medium q-mb-xs">Aceleración de gráficos</div>
            <q-separator class="q-mb-sm" />
            <q-option-group
              v-model="prefStore.prefs.graphicsAccel"
              color="primary"
              :options="[
                { label: 'Direct 3D / GPU del navegador (recomendado)', value: 'direct3d' },
                { label: 'OpenGL (experimental)', value: 'opengl' },
                { label: 'Direct Draw (compatibilidad)', value: 'directdraw' },
                { label: 'Desactivar la aceleración del hardware', value: 'software' },
              ]"
            />
            <q-checkbox
              v-model="prefStore.prefs.color16Bit"
              label="Activar presentación (profundidad de color reducida / menor ancho de banda)"
              color="primary"
              dense
              class="q-mt-sm"
            />
          </div>

          <div>
            <div class="text-subtitle1 text-weight-medium q-mb-xs">Configuración individual</div>
            <q-separator class="q-mb-sm" />
            <q-option-group
              v-model="prefStore.prefs.perHostConfigMode"
              color="primary"
              :options="[
                { label: 'Utilizar configuración estándar', value: 'standard' },
                { label: 'Recordar configuración para cada puesto de trabajo', value: 'remember_per_host' },
              ]"
            />
          </div>
        </q-tab-panel>

        <!-- TAB 2: GRABACIÓN -->
        <q-tab-panel name="recording" class="q-gutter-lg">
          <div>
            <div class="text-subtitle1 text-weight-medium q-mb-xs">Grabación de sesiones</div>
            <q-separator class="q-mb-sm" />
            <div class="column q-gutter-xs">
              <q-checkbox
                v-model="prefStore.prefs.recordIncoming"
                label="Grabar las sesiones entrantes automáticamente"
                color="primary"
                dense
              />
              <q-checkbox
                v-model="prefStore.prefs.recordOutgoing"
                label="Grabar las sesiones salientes automáticamente"
                color="primary"
                dense
              />
            </div>
            <div class="text-caption text-grey q-mt-sm">
              También puedes iniciar o detener una grabación manualmente en cualquier momento desde la barra superior de la sesión remota (formato <code>.webm</code>).
            </div>
          </div>

          <div>
            <div class="text-subtitle1 text-weight-medium q-mb-xs">Ruta de grabaciones</div>
            <q-separator class="q-mb-sm" />
            <q-option-group
              v-model="prefStore.prefs.recordingPathMode"
              color="primary"
              :options="[
                { label: 'Definir ruta automáticamente', value: 'auto' },
                { label: 'Definir ruta personalizada', value: 'custom' },
              ]"
            />
            <div class="row items-center q-gutter-sm q-mt-sm">
              <q-input
                v-if="prefStore.prefs.recordingPathMode === 'custom'"
                v-model="prefStore.prefs.recordingCustomPath"
                outlined
                dense
                placeholder="Ej: D:\Videos\XisDesk"
                style="min-width: 320px"
              />
              <q-btn
                flat
                dense
                no-caps
                color="primary"
                icon="folder_open"
                :label="
                  prefStore.prefs.recordingPathMode === 'custom' && prefStore.prefs.recordingCustomPath
                    ? prefStore.prefs.recordingCustomPath
                    : prefStore.defaultPaths.videos_dir
                "
                @click="
                  openDir(
                    prefStore.prefs.recordingPathMode === 'custom' && prefStore.prefs.recordingCustomPath
                      ? prefStore.prefs.recordingCustomPath
                      : prefStore.defaultPaths.videos_dir,
                  )
                "
              />
            </div>
          </div>
        </q-tab-panel>

        <!-- TAB 3: DIVERSOS, CAPTURAS Y CHAT -->
        <q-tab-panel name="misc" class="q-gutter-lg">
          <div>
            <div class="text-subtitle1 text-weight-medium q-mb-xs">Diversos</div>
            <q-separator class="q-mb-sm" />
            <div class="column q-gutter-xs">
              <q-checkbox
                v-model="prefStore.prefs.overlapTaskbarWhenMaximized"
                label="Si XisDesk está maximizado, solapar barra de inicio propia"
                color="primary"
                dense
              />
              <q-checkbox
                v-model="prefStore.prefs.commentOnSessionClose"
                label="Realizar comentarios al cerrar sesión"
                color="primary"
                dense
              />
              <q-checkbox
                v-model="prefStore.prefs.openAddressBookOnStart"
                label="Abrir libreta de dispositivos al iniciar el programa"
                color="primary"
                dense
              />
              <q-checkbox
                v-model="prefStore.prefs.showIncomingWindowOnChat"
                label="Mostrar la ventana de sesiones entrantes cuando se recibe un mensaje de chat"
                color="primary"
                dense
              />
              <q-checkbox
                v-model="prefStore.prefs.showIncomingNotifications"
                label="Mostrar notificaciones sobre invitaciones a sesiones entrantes"
                color="primary"
                dense
              />
              <q-checkbox
                v-model="prefStore.prefs.soundOnIncomingRequest"
                label="Sonido en la solicitud de conexión entrante"
                color="primary"
                dense
              />
              <q-checkbox
                v-model="prefStore.prefs.transferHotkeys"
                label="Transferir las teclas rápidas (Ctrl+Alt, Win, Alt+Tab)"
                color="primary"
                dense
              />
            </div>
          </div>

          <div>
            <div class="text-subtitle1 text-weight-medium q-mb-xs">Lista de capturas de pantalla</div>
            <q-separator class="q-mb-sm" />
            <q-option-group
              v-model="prefStore.prefs.screenshotPathMode"
              color="primary"
              :options="[
                { label: 'Automático', value: 'auto' },
                { label: 'Personalizado', value: 'custom' },
              ]"
            />
            <div class="row items-center q-gutter-sm q-mt-sm">
              <q-input
                v-if="prefStore.prefs.screenshotPathMode === 'custom'"
                v-model="prefStore.prefs.screenshotCustomPath"
                outlined
                dense
                placeholder="Ej: D:\Imagenes\XisDesk"
                style="min-width: 320px"
              />
              <q-btn
                flat
                dense
                no-caps
                color="primary"
                icon="folder_open"
                :label="
                  prefStore.prefs.screenshotPathMode === 'custom' && prefStore.prefs.screenshotCustomPath
                    ? prefStore.prefs.screenshotCustomPath
                    : prefStore.defaultPaths.pictures_dir
                "
                @click="
                  openDir(
                    prefStore.prefs.screenshotPathMode === 'custom' && prefStore.prefs.screenshotCustomPath
                      ? prefStore.prefs.screenshotCustomPath
                      : prefStore.defaultPaths.pictures_dir,
                  )
                "
              />
            </div>
          </div>

          <div>
            <div class="text-subtitle1 text-weight-medium q-mb-xs">Historial de chat</div>
            <q-separator class="q-mb-sm" />
            <q-option-group
              v-model="prefStore.prefs.chatHistoryMode"
              color="primary"
              :options="[
                { label: 'Desactivar', value: 'disabled' },
                { label: 'Definir ruta automáticamente', value: 'auto' },
                { label: 'Definir ruta personalizada', value: 'custom' },
              ]"
            />
            <div v-if="prefStore.prefs.chatHistoryMode !== 'disabled'" class="row items-center q-gutter-sm q-mt-sm">
              <q-input
                v-if="prefStore.prefs.chatHistoryMode === 'custom'"
                v-model="prefStore.prefs.chatCustomPath"
                outlined
                dense
                placeholder="Ej: C:\Users\Usuario\AppData\Roaming\XisDesk\chat"
                style="min-width: 320px"
              />
              <q-btn
                flat
                dense
                no-caps
                color="primary"
                icon="folder_open"
                :label="
                  prefStore.prefs.chatHistoryMode === 'custom' && prefStore.prefs.chatCustomPath
                    ? prefStore.prefs.chatCustomPath
                    : prefStore.defaultPaths.chat_dir
                "
                @click="
                  openDir(
                    prefStore.prefs.chatHistoryMode === 'custom' && prefStore.prefs.chatCustomPath
                      ? prefStore.prefs.chatCustomPath
                      : prefStore.defaultPaths.chat_dir,
                  )
                "
              />
            </div>
          </div>

          <div>
            <div class="text-subtitle1 text-weight-medium q-mb-xs">Visibilidad del estado en línea</div>
            <q-separator class="q-mb-sm" />
            <q-checkbox
              v-model="prefStore.prefs.showOnlineStatus"
              label="Mostrar mi estado en línea a otros dispositivos de XisDesk"
              color="primary"
              dense
            />
          </div>
        </q-tab-panel>

        <!-- TAB 4: GENERAL Y SERVIDOR -->
        <q-tab-panel name="general" class="q-gutter-md">
          <div>
            <div class="text-subtitle1 text-weight-medium q-mb-xs">Apariencia y bandeja del sistema</div>
            <q-separator class="q-mb-sm" />
            <div class="q-mb-md">
              <div class="text-caption text-grey q-mb-xs">Tema visual</div>
              <q-btn-toggle
                :model-value="store.themeMode"
                :options="themeOptions"
                unelevated
                toggle-color="primary"
                @update:model-value="store.setTheme"
              />
            </div>
            <q-checkbox
              :model-value="store.minimizeToTray"
              label="Minimizar a la bandeja del sistema al cerrar la ventana (mantener disponible en segundo plano)"
              color="primary"
              dense
              @update:model-value="(v) => store.toggleMinimizeToTray(Boolean(v))"
            />
            <div class="q-mt-sm">
              <q-checkbox
                :model-value="store.startWithWindows"
                label="Iniciar XisDesk automáticamente con Windows (minimizado en la bandeja)"
                color="primary"
                dense
                @update:model-value="
                  async (v) => {
                    try {
                      await store.toggleStartWithWindows(Boolean(v))
                      $q.notify({
                        type: 'positive',
                        message: v
                          ? 'Inicio automático con Windows activado'
                          : 'Inicio automático con Windows desactivado',
                      })
                    } catch (err) {
                      $q.notify({
                        type: 'warning',
                        message: err instanceof Error ? err.message : String(err),
                      })
                    }
                  }
                "
              />
              <div class="text-caption text-grey q-ml-lg">
                Útil para acceso desatendido automático tras reiniciar el equipo.
              </div>
            </div>

            <q-separator class="q-my-sm" />

            <div class="row items-center justify-between q-gutter-sm">
              <div>
                <div class="text-body2 text-weight-medium row items-center q-gutter-xs">
                  <span>Servicio elevado de Windows (UAC)</span>
                  <q-badge
                    dense
                    :color="
                      serviceStatus.agent_ready
                        ? 'positive'
                        : serviceStatus.running
                          ? 'warning'
                          : 'grey-7'
                    "
                    :label="
                      serviceStatus.agent_ready
                        ? 'Activo · Listo para UAC'
                        : serviceStatus.running
                          ? 'Servicio activo'
                          : 'No instalado'
                    "
                  />
                </div>
                <div class="text-caption text-grey">
                  Permite abrir XisDesk sin pedir permisos y controlar diálogos UAC y ventanas de
                  administrador durante la sesión remota.
                </div>
              </div>
              <div class="row q-gutter-xs">
                <q-btn
                  flat
                  dense
                  round
                  size="sm"
                  icon="refresh"
                  :loading="serviceBusy"
                  @click="refreshServiceStatus"
                >
                  <q-tooltip>Comprobar estado</q-tooltip>
                </q-btn>
                <q-btn
                  v-if="serviceStatus.installed"
                  outline
                  dense
                  no-caps
                  size="sm"
                  color="negative"
                  label="Desinstalar servicio"
                  :loading="serviceBusy"
                  @click="handleUninstallService"
                />
                <q-btn
                  unelevated
                  dense
                  no-caps
                  size="sm"
                  color="primary"
                  :label="serviceStatus.installed ? 'Reparar servicio' : 'Instalar servicio'"
                  :loading="serviceBusy"
                  @click="handleInstallService"
                />
              </div>
            </div>
          </div>

          <div>
            <div class="text-subtitle1 text-weight-medium q-mb-xs">Endpoints de infraestructura</div>
            <q-separator class="q-mb-sm" />
            <div v-if="store.config">
              <q-list dense separator bordered class="rounded-borders">
                <q-item>
                  <q-item-section>Entorno</q-item-section>
                  <q-item-section side>{{ store.config.environment }}</q-item-section>
                </q-item>
                <q-item>
                  <q-item-section>ALPN QUIC</q-item-section>
                  <q-item-section side><code>{{ store.config.alpn }}</code></q-item-section>
                </q-item>
                <q-item>
                  <q-item-section>Identity</q-item-section>
                  <q-item-section side><code>{{ store.config.endpoints.identity_url }}</code></q-item-section>
                </q-item>
                <q-item>
                  <q-item-section>Signaling</q-item-section>
                  <q-item-section side><code>{{ store.config.endpoints.signaling_url }}</code></q-item-section>
                </q-item>
                <q-item>
                  <q-item-section>Relay</q-item-section>
                  <q-item-section side><code>{{ store.config.endpoints.relay_addr }}</code></q-item-section>
                </q-item>
              </q-list>
            </div>
            <div v-else class="text-body2 text-grey">
              Los endpoints activos se cargan desde variables <code>XISDESK_*</code> al ejecutar XisDesk en escritorio.
            </div>
          </div>
        </q-tab-panel>
      </q-tab-panels>
    </q-card>
  </div>
</template>
