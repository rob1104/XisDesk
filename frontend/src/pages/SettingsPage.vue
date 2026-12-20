<script setup lang="ts">
import { useAppStore } from '../stores/appStore'
import type { ThemeMode } from '../branding/brand.config'

const store = useAppStore()

const themeOptions: { label: string; value: ThemeMode }[] = [
  { label: 'Oscuro', value: 'dark' },
  { label: 'Claro', value: 'light' },
  { label: 'Sistema', value: 'system' },
]
</script>

<template>
  <div class="column q-gutter-md">
    <q-card flat bordered>
      <q-card-section>
        <div class="text-h6">Apariencia y marca</div>
        <div class="text-caption text-grey">
          Configuración centralizada desde <code>brand.config.ts</code> y <code>BrandConfig</code> en Rust.
        </div>

        <div class="q-mt-md">
          <div class="text-subtitle2 q-mb-sm">Tema visual</div>
          <q-btn-toggle
            :model-value="store.themeMode"
            :options="themeOptions"
            unelevated
            toggle-color="primary"
            @update:model-value="store.setTheme"
          />
        </div>
      </q-card-section>
    </q-card>

    <q-card flat bordered>
      <q-card-section>
        <div class="text-h6">Endpoints de infraestructura</div>
        <div v-if="store.config" class="q-mt-sm">
          <q-list dense separator>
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
        <div v-else class="text-body2 text-grey q-mt-sm">
          Los endpoints activos se cargan desde variables <code>XISDESK_*</code> cuando la aplicación se ejecuta en Tauri 2.
        </div>
      </q-card-section>
    </q-card>
  </div>
</template>
