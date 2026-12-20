<script setup lang="ts">
import { ref } from 'vue'
import { useQuasar } from 'quasar'
import { useAppStore } from '../stores/appStore'

const $q = useQuasar()
const store = useAppStore()

const viewportEl = ref<HTMLElement | null>(null)
const selectedMonitor = ref(0)
const qualityPreset = ref<'auto' | 'low_bandwidth' | 'balanced' | 'high_quality'>('auto')
const targetFps = ref(30)
const scaleMode = ref<'fit' | 'actual'>('fit')
const isFullscreen = ref(false)

const monitorOptions = [
  { label: 'Monitor 1 (principal)', value: 0 },
  { label: 'Monitor 2', value: 1 },
]

const qualityOptions = [
  { label: 'Automática', value: 'auto' },
  { label: 'Bajo consumo', value: 'low_bandwidth' },
  { label: 'Balanceada', value: 'balanced' },
  { label: 'Alta calidad', value: 'high_quality' },
]

const fpsOptions = [15, 30, 60]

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

function sendSpecialCombo(combo: string): void {
  $q.notify({
    type: 'info',
    message: `No hay sesión remota activa para enviar ${combo}.`,
  })
}
</script>

<template>
  <div ref="viewportEl" class="column q-gutter-md">
    <q-card flat bordered>
      <q-card-section class="q-py-sm row items-center q-col-gutter-sm">
        <div class="col-auto">
          <q-select
            v-model="selectedMonitor"
            :options="monitorOptions"
            emit-value
            map-options
            dense
            outlined
            label="Monitor"
            style="min-width: 185px"
          />
        </div>

        <div class="col-auto">
          <q-select
            v-model="qualityPreset"
            :options="qualityOptions"
            emit-value
            map-options
            dense
            outlined
            label="Calidad"
            style="min-width: 155px"
          />
        </div>

        <div class="col-auto">
          <q-select
            v-model="targetFps"
            :options="fpsOptions"
            dense
            outlined
            label="FPS"
            style="min-width: 90px"
          />
        </div>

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

        <q-space />

        <div class="col-auto row items-center q-gutter-xs">
          <q-btn-dropdown flat dense icon="keyboard" label="Atajos">
            <q-list dense>
              <q-item clickable v-close-popup @click="sendSpecialCombo('Ctrl+Alt+Supr')">
                <q-item-section>Ctrl + Alt + Supr</q-item-section>
              </q-item>
              <q-item clickable v-close-popup @click="sendSpecialCombo('Win+L')">
                <q-item-section>Bloquear (Win + L)</q-item-section>
              </q-item>
              <q-item clickable v-close-popup @click="sendSpecialCombo('Ctrl+Shift+Esc')">
                <q-item-section>Administrador de tareas</q-item-section>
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
        </div>
      </q-card-section>
    </q-card>

    <q-card flat bordered class="remote-canvas flex flex-center text-center q-pa-xl">
      <div class="column items-center q-gutter-sm" style="max-width: 560px">
        <q-icon name="desktop_windows" size="56px" color="grey-6" />
        <div class="text-h6">Sin transmisión de video activa</div>
        <div class="text-body2 text-grey">
          Los traits <code>CaptureBackend</code>, <code>VideoEncoder</code>,
          <code>InputBackend</code> y el controlador adaptativo de bitrate ya están listos en Rust
          (<code>crates/capture</code>, <code>crates/input</code> y
          <code>crates/platform-windows</code>).
        </div>
        <div class="text-caption text-grey">
          Configuración actual: monitor #{{ selectedMonitor + 1 }}, calidad
          <strong>{{ qualityPreset }}</strong>, límite <strong>{{ targetFps }} FPS</strong>, escala
          <strong>{{ scaleMode === 'fit' ? 'Ajustar' : '1:1' }}</strong>.
        </div>
        <q-chip
          dense
          :color="store.runtimeAvailable ? 'info' : 'warning'"
          text-color="white"
          icon="info"
          class="q-mt-sm"
        >
          {{
            store.runtimeAvailable
              ? 'La captura DXGI nativa se compilará en Windows 10/11 con Windows SDK.'
              : 'Vista previa web: sin runtime Tauri 2 activo.'
          }}
        </q-chip>
      </div>
    </q-card>
  </div>
</template>

<style scoped>
.remote-canvas {
  min-height: 440px;
}
</style>
