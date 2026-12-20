<script setup lang="ts">
import { onBeforeUnmount, onMounted, ref } from 'vue'
import { useQuasar } from 'quasar'
import type { UnlistenFn } from '@tauri-apps/api/event'
import { useAppStore } from '../stores/appStore'
import {
  listenFileTransferProgress,
  sendFileOverSession,
  type FileTransferProgressEvent,
} from '../services/ipc'

const $q = useQuasar()
const store = useAppStore()

const filePath = ref('')
const sending = ref(false)
const transfers = ref<FileTransferProgressEvent[]>([])

let unlisten: UnlistenFn | null = null

onMounted(async () => {
  if (!store.runtimeAvailable) return
  unlisten = await listenFileTransferProgress((ev) => {
    const idx = transfers.value.findIndex((t) => t.transfer_id === ev.transfer_id)
    if (idx >= 0) {
      transfers.value[idx] = ev
    } else {
      transfers.value.unshift(ev)
    }
  })
})

onBeforeUnmount(() => {
  if (unlisten) unlisten()
})

async function handleSendFile(): Promise<void> {
  if (!store.runtimeAvailable) {
    $q.notify({ type: 'warning', message: 'El runtime nativo Tauri no está activo.' })
    return
  }
  const path = filePath.value.trim()
  if (!path) {
    $q.notify({ type: 'info', message: 'Introduce la ruta completa del archivo a enviar.' })
    return
  }
  sending.value = true
  try {
    await sendFileOverSession(path)
    filePath.value = ''
    $q.notify({ type: 'positive', message: 'Archivo enviado y verificado con SHA-256.' })
  } catch (err) {
    $q.notify({ type: 'negative', message: err instanceof Error ? err.message : String(err) })
  } finally {
    sending.value = false
  }
}

function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`
  return `${(bytes / (1024 * 1024)).toFixed(2)} MB`
}
</script>

<template>
  <div class="q-pa-lg" style="max-width: 860px; margin: 0 auto">
    <div class="text-h5 text-weight-bold q-mb-xs">Transferencia de archivos</div>
    <div class="text-body2 text-grey q-mb-lg">
      Envío y recepción en chunks sobre la sesión activa con validación de integridad
      <strong>SHA-256</strong>. Los archivos recibidos se guardan en
      <code>Descargas/XisDesk</code>.
    </div>

    <q-card flat bordered class="q-mb-lg">
      <q-card-section>
        <div class="text-subtitle1 text-weight-medium q-mb-sm">Enviar archivo</div>
        <div class="row q-col-gutter-sm items-center">
          <div class="col">
            <q-input
              v-model="filePath"
              outlined
              dense
              placeholder="Ej: C:\Users\usuario\Documents\reporte.pdf"
              @keyup.enter="handleSendFile"
            />
          </div>
          <div class="col-auto">
            <q-btn
              unelevated
              color="primary"
              icon="upload_file"
              label="Enviar"
              :loading="sending"
              @click="handleSendFile"
            />
          </div>
        </div>
      </q-card-section>
    </q-card>

    <q-card flat bordered>
      <q-card-section>
        <div class="text-subtitle1 text-weight-medium q-mb-sm">Transferencias</div>
        <div v-if="transfers.length === 0" class="text-body2 text-grey">
          No hay transferencias en esta sesión.
        </div>

        <q-list v-else separator>
          <q-item v-for="t in transfers" :key="t.transfer_id">
            <q-item-section avatar>
              <q-icon
                :name="t.direction === 'send' ? 'upload' : 'download'"
                :color="
                  t.status === 'completed'
                    ? 'positive'
                    : t.status === 'error'
                      ? 'negative'
                      : 'primary'
                "
              />
            </q-item-section>
            <q-item-section>
              <q-item-label class="text-weight-medium">{{ t.file_name }}</q-item-label>
              <q-item-label caption>
                {{ t.direction === 'send' ? 'Enviado' : 'Recibido' }} ·
                {{ formatBytes(t.bytes_transferred) }} / {{ formatBytes(t.total_bytes) }}
                <span v-if="t.detail"> · {{ t.detail }}</span>
              </q-item-label>
              <q-linear-progress
                :value="t.percent / 100"
                :color="t.status === 'completed' ? 'positive' : t.status === 'error' ? 'negative' : 'primary'"
                class="q-mt-xs"
                rounded
              />
            </q-item-section>
            <q-item-section side>
              <q-badge
                :color="
                  t.status === 'completed'
                    ? 'positive'
                    : t.status === 'error'
                      ? 'negative'
                      : 'info'
                "
                :label="
                  t.status === 'completed'
                    ? 'SHA-256 OK'
                    : t.status === 'error'
                      ? 'Error'
                      : `${t.percent.toFixed(0)}%`
                "
              />
            </q-item-section>
          </q-item>
        </q-list>
      </q-card-section>
    </q-card>
  </div>
</template>
