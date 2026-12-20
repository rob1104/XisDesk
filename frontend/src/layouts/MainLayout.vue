<script setup lang="ts">
import { computed, ref } from 'vue'
import { useQuasar } from 'quasar'
import { useRoute } from 'vue-router'
import { useAppStore } from '../stores/appStore'

const $q = useQuasar()
const route = useRoute()
const store = useAppStore()
const leftDrawerOpen = ref(true)

const navItems = [
  { label: 'Inicio', icon: 'home', to: '/' },
  { label: 'Conexión remota', icon: 'desktop_windows', to: '/remote' },
  { label: 'Mis dispositivos', icon: 'devices', to: '/devices' },
  { label: 'Contactos', icon: 'contacts', to: '/contacts' },
  { label: 'Sesiones recientes', icon: 'history', to: '/recent' },
  { label: 'Transferencia de archivos', icon: 'folder_copy', to: '/files' },
  { label: 'Configuración', icon: 'settings', to: '/settings' },
  { label: 'Seguridad', icon: 'shield', to: '/security' },
  { label: 'Información del sistema', icon: 'info', to: '/system' },
]

const pageTitle = computed(() => String(route.meta.title ?? store.brand.product_name))
</script>

<template>
  <q-layout view="lHh Lpr lFf">
    <q-header bordered :class="$q.dark.isActive ? 'bg-slate-900 text-grey-2' : 'bg-white text-grey-9'">
      <q-toolbar>
        <q-btn flat dense round icon="menu" aria-label="Menú" @click="leftDrawerOpen = !leftDrawerOpen" />
        <q-toolbar-title class="text-weight-medium">
          {{ pageTitle }}
        </q-toolbar-title>

        <q-chip
          dense
          :color="store.runtimeAvailable ? 'positive' : 'warning'"
          text-color="white"
          :icon="store.runtimeAvailable ? 'verified_user' : 'warning'"
          class="q-mr-sm"
        >
          {{ store.runtimeAvailable ? 'Host Rust conectado' : 'Modo vista previa (sin Tauri)' }}
        </q-chip>

        <q-btn
          flat
          dense
          round
          :icon="$q.dark.isActive ? 'light_mode' : 'dark_mode'"
          aria-label="Cambiar tema"
          @click="store.toggleTheme"
        />
      </q-toolbar>
    </q-header>

    <q-drawer
      v-model="leftDrawerOpen"
      show-if-above
      bordered
      :width="248"
      :class="$q.dark.isActive ? 'bg-grey-10' : 'bg-grey-1'"
    >
      <div class="q-pa-md flex items-center q-gutter-sm">
        <q-avatar rounded size="36px" :style="{ backgroundColor: store.brand.primary_color }" text-color="white">
          <q-icon name="hub" size="22px" />
        </q-avatar>
        <div>
          <div class="text-subtitle1 text-weight-bold leading-tight">{{ store.brand.product_name }}</div>
          <div class="text-caption text-grey">v{{ store.brand.version }}</div>
        </div>
      </div>

      <q-separator />

      <q-list padding>
        <q-item
          v-for="item in navItems"
          :key="item.to"
          :to="item.to"
          exact
          clickable
          v-ripple
          active-class="text-primary text-weight-medium"
        >
          <q-item-section avatar>
            <q-icon :name="item.icon" />
          </q-item-section>
          <q-item-section>{{ item.label }}</q-item-section>
        </q-item>
      </q-list>
    </q-drawer>

    <q-page-container>
      <q-page class="q-pa-lg">
        <router-view />
      </q-page>
    </q-page-container>
  </q-layout>
</template>
