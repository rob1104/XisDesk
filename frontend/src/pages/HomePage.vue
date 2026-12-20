<script setup lang="ts">
import { ref } from 'vue'
import { useQuasar } from 'quasar'
import { useAppStore } from '../stores/appStore'
import { validateRemoteId } from '../services/ipc'

const $q = useQuasar()
const store = useAppStore()
const remoteId = ref('')
const statusMessage = ref<string | null>(null)
const statusError = ref<string | null>(null)

async function copyDeviceId(): Promise<void> {
  if (!store.device?.device_id) return
  try {
    await navigator.clipboard.writeText(store.device.device_id)
    $q.notify({ type: 'positive', message: 'ID copiado al portapapeles' })
  } catch {
    $q.notify({ type: 'warning', message: 'No se pudo acceder al portapapeles' })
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
    statusMessage.value = `ID validado (${normalized}). El establecimiento de sesión P2P/Relay se habilitará en la Fase 3.`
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
          <q-card-section class="row items-center q-gutter-sm text-caption">
            <q-icon name="circle" size="10px" :color="store.runtimeAvailable ? 'positive' : 'warning'" />
            <span>
              {{
                store.runtimeAvailable
                  ? 'Núcleo local listo · Sin conexión al servidor de señalización (Fase 3)'
                  : 'Esperando entorno de escritorio Tauri 2'
              }}
            </span>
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
