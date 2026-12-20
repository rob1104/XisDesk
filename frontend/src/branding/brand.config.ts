import { setCssVar } from 'quasar'

export type ThemeMode = 'light' | 'dark' | 'system'

export interface BrandConfig {
  product_name: string
  vendor_name: string
  version: string
  app_id: string
  tagline: string
  primary_color: string
  secondary_color: string
  accent_color: string
  dark_surface: string
  light_surface: string
  default_theme: ThemeMode
}

export const DEFAULT_BRAND: BrandConfig = {
  product_name: 'XisDesk',
  vendor_name: 'XisDesk',
  version: '0.8.0',
  app_id: 'com.xisdesk.desktop',
  tagline: 'Acceso y asistencia remota empresarial',
  primary_color: '#16A34A',
  secondary_color: '#0F172A',
  accent_color: '#2563EB',
  dark_surface: '#0B1120',
  light_surface: '#F8FAFC',
  default_theme: 'dark',
}

export function applyBrandCssVariables(brand: BrandConfig): void {
  const root = document.documentElement
  root.style.setProperty('--brand-primary', brand.primary_color)
  root.style.setProperty('--brand-secondary', brand.secondary_color)
  root.style.setProperty('--brand-accent', brand.accent_color)
  root.style.setProperty('--brand-dark-surface', brand.dark_surface)
  root.style.setProperty('--brand-light-surface', brand.light_surface)
  setCssVar('primary', brand.primary_color)
  setCssVar('accent', brand.accent_color)
  document.title = brand.product_name
}
