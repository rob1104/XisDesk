import { defineStore } from 'pinia'
import { Dark } from 'quasar'
import { ref, computed } from 'vue'
import {
  DEFAULT_BRAND,
  applyBrandCssVariables,
  type BrandConfig,
  type ThemeMode,
} from '../branding/brand.config'
import {
  fetchBrandConfig,
  fetchDeviceInfo,
  fetchServiceEndpoints,
  fetchSystemInfo,
  isTauriRuntime,
  type AppConfig,
  type DeviceIdentity,
  type SystemInfo,
} from '../services/ipc'

export const useAppStore = defineStore('app', () => {
  const brand = ref<BrandConfig>(DEFAULT_BRAND)
  const device = ref<DeviceIdentity | null>(null)
  const system = ref<SystemInfo | null>(null)
  const config = ref<AppConfig | null>(null)
  const runtimeAvailable = ref(isTauriRuntime())
  const initError = ref<string | null>(null)
  const themeMode = ref<ThemeMode>(DEFAULT_BRAND.default_theme)

  const formattedDeviceId = computed(() => {
    const id = device.value?.device_id
    if (!id || id.length !== 9) return '--- --- ---'
    return `${id.slice(0, 3)} ${id.slice(3, 6)} ${id.slice(6, 9)}`
  })

  function setTheme(mode: ThemeMode): void {
    themeMode.value = mode
    if (mode === 'system') {
      Dark.set('auto')
    } else {
      Dark.set(mode === 'dark')
    }
  }

  function toggleTheme(): void {
    setTheme(Dark.isActive ? 'light' : 'dark')
  }

  async function initialize(): Promise<void> {
    applyBrandCssVariables(brand.value)
    setTheme(themeMode.value)

    if (!isTauriRuntime()) {
      runtimeAvailable.value = false
      return
    }

    try {
      const [loadedBrand, loadedDevice, loadedSystem, loadedConfig] = await Promise.all([
        fetchBrandConfig(),
        fetchDeviceInfo(),
        fetchSystemInfo(),
        fetchServiceEndpoints(),
      ])
      brand.value = loadedBrand
      device.value = loadedDevice
      system.value = loadedSystem
      config.value = loadedConfig
      applyBrandCssVariables(loadedBrand)
      setTheme(loadedBrand.default_theme)
    } catch (err) {
      initError.value = err instanceof Error ? err.message : String(err)
    }
  }

  return {
    brand,
    device,
    system,
    config,
    runtimeAvailable,
    initError,
    themeMode,
    formattedDeviceId,
    setTheme,
    toggleTheme,
    initialize,
  }
})
