import { invoke } from '@tauri-apps/api/core'
import type { BrandConfig } from '../branding/brand.config'

export interface SystemInfo {
  os_name: string
  os_family: string
  arch: string
  hostname: string
  client_version: string
}

export interface DeviceIdentity {
  internal_id: string
  device_id: string
  display_name: string
  created_at: string
  system: SystemInfo
}

export interface ServiceEndpoints {
  identity_url: string
  signaling_url: string
  relay_addr: string
  api_url: string
}

export interface AppConfig {
  environment: 'development' | 'staging' | 'production'
  log_level: string
  alpn: string
  endpoints: ServiceEndpoints
}

export function isTauriRuntime(): boolean {
  return typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window
}

export async function fetchBrandConfig(): Promise<BrandConfig> {
  return invoke<BrandConfig>('get_brand_config')
}

export async function fetchDeviceInfo(): Promise<DeviceIdentity> {
  return invoke<DeviceIdentity>('get_device_info')
}

export async function fetchSystemInfo(): Promise<SystemInfo> {
  return invoke<SystemInfo>('get_system_info')
}

export async function fetchServiceEndpoints(): Promise<AppConfig> {
  return invoke<AppConfig>('get_service_endpoints')
}

export interface DevicePublicRecord {
  device_id: string
  display_name: string
  public_key_hex: string
  os_name: string
  client_version: string
  revoked: boolean
}

export async function validateRemoteId(remoteId: string): Promise<string> {
  return invoke<string>('validate_remote_id', { remoteId })
}

export async function registerDeviceOnline(identityUrl?: string): Promise<DevicePublicRecord> {
  return invoke<DevicePublicRecord>('register_device_online', { identityUrl: identityUrl ?? null })
}
