<script setup lang="ts">
import { onBeforeUnmount, onMounted, ref } from 'vue'
import { useQuasar } from 'quasar'
import type { UnlistenFn } from '@tauri-apps/api/event'
import { getCurrentWindow } from '@tauri-apps/api/window'
import { useAppStore } from '../stores/appStore'
import {
  fileToBase64,
  listenFileTransferProgress,
  sendFileBytesOverSession,
  sendFileOverSession,
  type FileTransferProgressEvent,
} from '../services/ipc'

const $q = useQuasar()
const store = useAppStore()

const filePath = ref('')
const fileInputEl = ref<HTMLInputElement | null>(null)
const isDragging = ref(false)
const sending = ref(false)
const transfers = ref<FileTransferProgressEvent[]>([])

const unlisteners: UnlistenFn[] = []

onMounted(async () => {
  if (!store.runtimeAvailable) return
  unlisteners.push(
    await listenFileTransferProgress((ev) => {
      const idx = transfers.value.findIndex((t) => t.transfer_id === ev.transfer_id)
      if (idx >= 0) {
        transfers.value[idx] = ev
      } else {
        transfers.value.unshift(ev)
      }
    }),
  )
  unlisteners.push(
    await getCurrentWindow().onDragDropEvent(async (event) => {
      if (event.payload.type === 'enter' || event.payload.type === 'over') {
        isDragging.value = true
      } else if (event.payload.type === 'leave') {
        isDragging.value = false
      } else if (event.payload.type === 'drop') {
        isDragging.value = false
        const paths = event.payload.paths
        if (!paths || paths.length === 0) return
        sending.value = true
        try {
          for (const p of paths) {
            await sendFileOverSession(p)
          }
          $q.notify({
            type: 'positive',
            message:
              paths.length === 1
                ? 'Archivo enviado y verificado con SHA-256.'
                : `${paths.length} archivos enviados y verificados con SHA-256.`,
          })
        } catch (err) {
          $q.notify({
            type: 'negative',
            message: err instanceof Error ? err.message : String(err),
          })
        } finally {
          sending.value = false
        }
      }
    }),
  )
})

onBeforeUnmount(() => {
  for (const unlisten of unlisteners) {
    unlisten()
  }
})

async function sendFiles(files: FileList | File[]): Promise<void> {
  if (!store.runtimeAvailable) {
    $q.notify({ type: 'warning', message: 'El runtime nativo Tauri no está activo.' })
    return
  }
  const list = Array.from(files)
  if (list.length === 0) return

  sending.value = true
  try {
    for (const file of list) {
      const b64 = await fileToBase64(file)
      await sendFileBytesOverSession(file.name, b64)
    }
    $q.notify({
      type: 'positive',
      message:
        list.length === 1
          ? `Archivo "${list[0]?.name}" enviado y verificado con SHA-256.`
          : `${list.length} archivos enviados y verificados con SHA-256.`,
    })
  } catch (err) {
    $q.notify({ type: 'negative', message: err instanceof Error ? err.message : String(err) })
  } finally {
    sending.value = false
  }
}

function handleFileInputChange(e: Event): void {
  const input = e.target as HTMLInputElement
  if (input.files && input.files.length > 0) {
    void sendFiles(input.files)
    input.value = ''
  }
}

function handleDrop(e: DragEvent): void {
  isDragging.value = false
  if (e.dataTransfer?.files && e.dataTransfer.files.length > 0) {
    void sendFiles(e.dataTransfer.files)
  }
}

async function handleSendByPath(): Promise<void> {
  if (!store.runtimeAvailable) {
    $q.notify({ type: 'warning', message: 'El runtime nativo Tauri no está activo.' })
    return
  }
  const path = filePath.value.trim()
  if (!path) return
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
  <div class="q-pa-lg" style="max-width: 900px; margin: 0 auto">
    <div class="text-h5 text-weight-bold q-mb-xs">Transferencia bidireccional de archivos</div>
    <div class="text-body2 text-grey q-mb-lg">
      Envía y recibe archivos desde cualquiera de los dos equipos con verificación
      <strong>SHA-256</strong>. Los archivos recibidos se guardan en
      <code>Descargas/XisDesk</code>.
    </div>

    <!-- Zona de arrastrar y soltar / selector nativo -->
    <q-card
      flat
      bordered
      class="drop-zone q-mb-md cursor-pointer text-center q-pa-lg"
      :class="{ 'drop-zone--active': isDragging }"
      @click="fileInputEl?.click()"
      @dragover.prevent="isDragging = true"
      @dragleave.prevent="isDragging = false"
      @drop.prevent="handleDrop"
    >
      <input
        ref="fileInputEl"
        type="file"
        multiple
        style="display: none"
        @change="handleFileInputChange"
      />
      <q-icon name="cloud_upload" size="42px" color="primary" />
      <div class="text-subtitle1 text-weight-medium q-mt-sm">
        Arrastra archivos aquí o haz clic para seleccionarlos
      </div>
      <div class="text-caption text-grey">
        También puedes arrastrar archivos directamente sobre la ventana del escritorio remoto.
      </div>
    </q-card>

    <!-- Envío opcional por ruta local -->
    <q-card flat bordered class="q-mb-lg">
      <q-card-section class="q-py-sm">
        <div class="row q-col-gutter-sm items-center">
          <div class="col">
            <q-input
              v-model="filePath"
              outlined
              dense
              placeholder="O introduce una ruta local (ej: C:\Users\usuario\archivo.pdf)"
              @keyup.enter="handleSendByPath"
            />
          </div>
          <div class="col-auto">
            <q-btn
              unelevated
              color="primary"
              icon="upload_file"
              label="Enviar ruta"
              no-caps
              :loading="sending"
              @click="handleSendByPath"
            />
          </div>
        </div>
      </q-card-section>
    </q-card>

    <!-- Lista de transferencias (enviadas y recibidas) -->
    <q-card flat bordered>
      <q-card-section>
        <div class="text-subtitle1 text-weight-medium q-mb-sm">Transferencias en esta sesión</div>
        <div v-if="transfers.length === 0" class="text-body2 text-grey">
          No hay transferencias todavía.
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
                :color="
                  t.status === 'completed'
                    ? 'positive'
                    : t.status === 'error'
                      ? 'negative'
                      : 'primary'
                "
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

<style scoped>
.drop-zone {
  border: 2px dashed rgba(22, 163, 74, 0.45);
  transition: background 0.15s ease, border-color 0.15s ease;
}
.drop-zone:hover,
.drop-zone--active {
  border-color: var(--brand-primary);
  background: rgba(22, 163, 74, 0.08);
}
</style>
