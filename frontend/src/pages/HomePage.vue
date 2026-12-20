<script setup lang="ts">
import { ref } from 'vue'
import { useQuasar } from 'quasar'
import { useAppStore } from '../stores/appStore'
import { registerDeviceOnline, validateRemoteId } from '../services/ipc'

const $q = useQuasar()
const store = useAppStore()
const remoteId = ref('')
const statusMessage = ref<string | null>(null)
const statusError = ref<string | null>(null)
const registering = ref(false)
const registeredOnline = ref(false)

async function copyDeviceId(): Promise<void> {
  if (!store.device?.device_id) return
  try {
    await navigator.clipboard.writeText(store.device.device_id)
    $q.notify({ type: 'positive', message: 'ID copiado al portapapeles' })
  } catch {
    $q.notify({ type: 'warning', message: 'No se pudo acceder al portapapeles' })
  }
}

async function handleRegisterOnline(): Promise<void> {
  statusError.value = null
  statusMessage.value = null
  if (!store.runtimeAvailable) {
    statusError.value = 'El runtime nativo Tauri no está activo en esta vista previa.'
    return
  }
  registering.value = true
  try {
    const rec = await registerDeviceOnline()
    registeredOnline.value = true
    statusMessage.value = `Equipo registrado en el servidor de identidad (${rec.device_id}).`
  } catch (err) {
    registeredOnline.value = false
    statusError.value = err instanceof Error ? err.message : String(err)
  } finally {
    registering.value = false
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
    const normalized = await validateRemoteId(remoteId.value)
    statusMessage.value = `ID validado (${normalized}). Registra ambos equipos en el servidor para iniciar sesión P2P/Relay.`
  } catch (err) {
    statusError.value = err instanceof Error ? err.message : String(err)
  }
}
</script>

<template>
  <div class="column q-gutter-lg">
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
              {{ store.device ? store.device.display_name : 'Identidad disponible al iniciar en Tauri' }}
            </div>
          </q-card-section>
          <q-separator />
          <q-card-section class="row items-center justify-between q-gutter-sm text-caption">
            <div class="row items-center q-gutter-xs">
              <q-icon
                name="circle"
                size="10px"
                :color="registeredOnline ? 'positive' : store.runtimeAvailable ? 'info' : 'warning'"
              />
              <span>
                {{
                  registeredOnline
                    ? 'Registrado en Identity Server'
                    : store.runtimeAvailable
                      ? 'Núcleo local listo · Sin registrar'
                      : 'Esperando entorno de escritorio Tauri 2'
                }}
              </span>
            </div>
            <q-btn
              flat
              dense
              color="primary"
              label="Registrar"
              :loading="registering"
              :disable="!store.runtimeAvailable"
              @click="handleRegisterOnline"
            />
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
              Aún no hay dispositivos sincronizados. La libreta empresarial se habilitará con
              <code>servers/identity</code> y <code>servers/api</code> (Fases 3 y 6).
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
