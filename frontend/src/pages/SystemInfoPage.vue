<script setup lang="ts">
import { useQuasar } from 'quasar'
import { useRouter } from 'vue-router'
import { useAppStore } from '../stores/appStore'

const $q = useQuasar()
const router = useRouter()
const store = useAppStore()

async function copyId(): Promise<void> {
  if (!store.device) return
  try {
    await navigator.clipboard.writeText(store.device.device_id)
    $q.notify({ type: 'positive', message: 'ID copiado al portapapeles' })
  } catch {
    $q.notify({ type: 'warning', message: 'No se pudo copiar automáticamente' })
  }
}

async function checkUpdates(): Promise<void> {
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
</script>

<template>
  <div class="q-pa-lg" style="max-width: 720px; margin: 0 auto">
    <div class="row items-center justify-between q-mb-md">
      <div>
        <div class="text-h5 text-weight-bold">Información del sistema</div>
        <div class="text-body2 text-grey">
          Datos técnicos de este equipo y versión instalada de {{ store.brand.product_name }}.
        </div>
      </div>
      <q-btn
        flat
        dense
        no-caps
        icon="arrow_back"
        label="Volver"
        @click="router.push('/')"
      />
    </div>

    <q-card flat bordered>
      <q-list dense separator>
        <q-item>
          <q-item-section>Producto</q-item-section>
          <q-item-section side class="text-weight-medium">
            {{ store.brand.product_name }} v{{ store.brand.version }}
            <q-badge
              v-if="store.isPortable"
              color="grey-7"
              label="Portable"
              class="q-ml-xs"
            />
          </q-item-section>
        </q-item>
        <q-item>
          <q-item-section>Estado del servidor</q-item-section>
          <q-item-section side>
            <q-chip
              dense
              size="sm"
              :color="store.onlineConnected ? 'positive' : 'negative'"
              text-color="white"
              :icon="store.onlineConnected ? 'check_circle' : 'error_outline'"
            >
              {{ store.onlineConnected ? `En línea (${store.serverHost})` : 'Desconectado' }}
            </q-chip>
          </q-item-section>
        </q-item>
        <q-item>
          <q-item-section>Fabricante</q-item-section>
          <q-item-section side>{{ store.brand.vendor_name }}</q-item-section>
        </q-item>
        <q-item>
          <q-item-section>ID de aplicación</q-item-section>
          <q-item-section side><code>{{ store.brand.app_id }}</code></q-item-section>
        </q-item>
        <q-item v-if="store.system">
          <q-item-section>Sistema operativo</q-item-section>
          <q-item-section side>{{ store.system.os_name }} ({{ store.system.os_family }})</q-item-section>
        </q-item>
        <q-item v-if="store.system">
          <q-item-section>Arquitectura</q-item-section>
          <q-item-section side>{{ store.system.arch }}</q-item-section>
        </q-item>
        <q-item v-if="store.system">
          <q-item-section>Nombre del equipo</q-item-section>
          <q-item-section side>{{ store.system.hostname }}</q-item-section>
        </q-item>
        <q-item v-if="store.device">
          <q-item-section>ID de dispositivo</q-item-section>
          <q-item-section side>
            <div class="row items-center q-gutter-xs">
              <span class="mono-id text-weight-bold text-primary">{{ store.formattedDeviceId }}</span>
              <q-btn flat dense round size="xs" icon="content_copy" @click="copyId">
                <q-tooltip>Copiar ID</q-tooltip>
              </q-btn>
            </div>
          </q-item-section>
        </q-item>
      </q-list>

      <div v-if="!store.system" class="text-caption text-grey q-pa-md">
        Los metadatos nativos del sistema operativo se consultan al iniciar dentro de la app de escritorio.
      </div>

      <q-separator />

      <q-card-actions align="right" class="q-px-md q-py-sm">
        <q-btn
          flat
          dense
          no-caps
          icon="system_update"
          label="Buscar actualizaciones"
          color="primary"
          @click="checkUpdates"
        />
      </q-card-actions>
    </q-card>
  </div>
</template>
