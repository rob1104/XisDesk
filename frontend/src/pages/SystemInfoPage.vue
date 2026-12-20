<script setup lang="ts">
import { useAppStore } from '../stores/appStore'

const store = useAppStore()
</script>

<template>
  <q-card flat bordered>
    <q-card-section>
      <div class="text-h6">Información del sistema</div>
      <q-list dense separator class="q-mt-md">
        <q-item>
          <q-item-section>Producto</q-item-section>
          <q-item-section side>{{ store.brand.product_name }} v{{ store.brand.version }}</q-item-section>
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
          <q-item-section side class="mono-id">{{ store.formattedDeviceId }}</q-item-section>
        </q-item>
      </q-list>

      <div v-if="!store.system" class="text-caption text-grey q-mt-md">
        Los metadatos nativos del sistema operativo se consultan al iniciar dentro de Tauri 2.
      </div>
    </q-card-section>
  </q-card>
</template>
