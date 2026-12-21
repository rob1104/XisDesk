<script setup lang="ts">
import { onMounted, ref } from 'vue'
import { useQuasar } from 'quasar'
import { useRouter } from 'vue-router'
import { useAppStore } from '../stores/appStore'
import { clearUnattendedPassword, setUnattendedPassword } from '../services/ipc'

const $q = useQuasar()
const router = useRouter()
const store = useAppStore()

const newPassword = ref('')
const confirmPassword = ref('')
const allowInteractive = ref(true)
const saving = ref(false)
const errorMsg = ref<string | null>(null)

onMounted(async () => {
  await store.refreshUnattendedStatus()
  allowInteractive.value = store.unattendedStatus.allow_interactive
})

async function handleSave(): Promise<void> {
  errorMsg.value = null
  if (!store.runtimeAvailable) {
    errorMsg.value = 'El runtime nativo Tauri no está activo.'
    return
  }
  if (newPassword.value.length < 6) {
    errorMsg.value = 'La contraseña debe tener al menos 6 caracteres.'
    return
  }
  if (newPassword.value !== confirmPassword.value) {
    errorMsg.value = 'Las contraseñas no coinciden.'
    return
  }

  saving.value = true
  try {
    store.unattendedStatus = await setUnattendedPassword(
      newPassword.value,
      allowInteractive.value,
    )
    newPassword.value = ''
    confirmPassword.value = ''
    $q.notify({
      type: 'positive',
      message: 'Contraseña de acceso desatendido guardada con Argon2id.',
    })
  } catch (err) {
    errorMsg.value = err instanceof Error ? err.message : String(err)
  } finally {
    saving.value = false
  }
}

async function handleClear(): Promise<void> {
  saving.value = true
  errorMsg.value = null
  try {
    store.unattendedStatus = await clearUnattendedPassword()
    allowInteractive.value = true
    $q.notify({ type: 'info', message: 'Contraseña de acceso desatendido eliminada.' })
  } catch (err) {
    errorMsg.value = err instanceof Error ? err.message : String(err)
  } finally {
    saving.value = false
  }
}
</script>

<template>
  <div class="q-pa-lg" style="max-width: 720px; margin: 0 auto">
    <div class="row items-center justify-between q-mb-md">
      <div>
        <div class="text-h5 text-weight-bold q-mb-xs">Seguridad y acceso desatendido</div>
        <div class="text-body2 text-grey">
          Protege este equipo con una contraseña cifrada mediante <strong>Argon2id</strong> (nunca se
          guarda en texto plano).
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
      <q-card-section class="row items-center justify-between">
        <div>
          <div class="text-subtitle1 text-weight-medium">Contraseña de acceso desatendido</div>
          <div class="text-caption text-grey">
            Permite conectarse sin aceptación manual cuando el técnico introduzca esta contraseña.
          </div>
        </div>
        <q-chip
          dense
          :color="store.unattendedStatus.password_configured ? 'positive' : 'grey-7'"
          text-color="white"
          :icon="store.unattendedStatus.password_configured ? 'lock' : 'lock_open'"
        >
          {{ store.unattendedStatus.password_configured ? 'Activa' : 'Sin configurar' }}
        </q-chip>
      </q-card-section>

      <q-separator />

      <q-card-section class="column q-gutter-md">
        <q-input
          v-model="newPassword"
          outlined
          dense
          type="password"
          label="Nueva contraseña (mínimo 6 caracteres)"
        />
        <q-input
          v-model="confirmPassword"
          outlined
          dense
          type="password"
          label="Confirmar contraseña"
          @keyup.enter="handleSave"
        />

        <q-toggle
          v-model="allowInteractive"
          color="primary"
          label="Permitir también aceptar conexiones manualmente cuando no se envíe contraseña"
        />

        <q-banner v-if="errorMsg" dense rounded class="bg-negative text-white">
          {{ errorMsg }}
        </q-banner>
      </q-card-section>

      <q-card-actions align="between" class="q-px-md q-pb-md">
        <q-btn
          v-if="store.unattendedStatus.password_configured"
          flat
          color="negative"
          label="Eliminar contraseña"
          :loading="saving"
          @click="handleClear"
        />
        <div v-else />
        <q-btn
          unelevated
          color="primary"
          icon="save"
          label="Guardar contraseña"
          :loading="saving"
          @click="handleSave"
        />
      </q-card-actions>
    </q-card>
  </div>
</template>
