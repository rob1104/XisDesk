import { invoke } from '@tauri-apps/api/core'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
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

export interface DevicePublicRecord {
  device_id: string
  display_name: string
  public_key_hex: string
  os_name: string
  client_version: string
  revoked: boolean
}

export interface RemoteFrameEvent {
  jpeg_base64: string
  width: number
  height: number
}

export interface IncomingSessionEvent {
  session_id: string
  controller_device_id: string
}

export interface SessionRejectedEvent {
  session_id: string
  reason: string
}

export interface SessionStatusEvent {
  state: string
  role: 'controller' | 'host' | null
  relay_addr: string | null
  detail: string | null
}

export type MouseButton = 'left' | 'right' | 'middle' | 'back' | 'forward'
export type SpecialCombo = 'ctrl_alt_del' | 'win_lock' | 'alt_tab' | 'ctrl_shift_esc'

export type InputEvent =
  | { type: 'mouse_move'; x: number; y: number; monitor_id: number }
  | { type: 'mouse_button'; button: MouseButton; pressed: boolean }
  | { type: 'mouse_wheel'; delta_x: number; delta_y: number }
  | { type: 'key'; scan_code: number; pressed: boolean }
  | { type: 'special_combo'; combo: SpecialCombo }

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

export async function validateRemoteId(remoteId: string): Promise<string> {
  return invoke<string>('validate_remote_id', { remoteId })
}

export async function registerDeviceOnline(identityUrl?: string): Promise<DevicePublicRecord> {
  return invoke<DevicePublicRecord>('register_device_online', { identityUrl: identityUrl ?? null })
}

export async function connectSignaling(signalingUrl?: string): Promise<void> {
  return invoke<void>('connect_signaling', { signalingUrl: signalingUrl ?? null })
}

export async function requestRemoteSession(targetDeviceId: string): Promise<string> {
  return invoke<string>('request_remote_session', { targetDeviceId })
}

export async function acceptIncomingSession(sessionId: string): Promise<void> {
  return invoke<void>('accept_incoming_session', { sessionId })
}

export async function rejectIncomingSession(sessionId: string, reason?: string): Promise<void> {
  return invoke<void>('reject_incoming_session', { sessionId, reason: reason ?? null })
}

export async function sendInputEvent(event: InputEvent): Promise<void> {
  return invoke<void>('send_input_event', { event })
}

export async function disconnectSession(): Promise<void> {
  return invoke<void>('disconnect_session')
}

export async function listenRemoteFrame(
  handler: (payload: RemoteFrameEvent) => void,
): Promise<UnlistenFn> {
  return listen<RemoteFrameEvent>('remote-frame', (event) => handler(event.payload))
}

export async function listenIncomingSession(
  handler: (payload: IncomingSessionEvent) => void,
): Promise<UnlistenFn> {
  return listen<IncomingSessionEvent>('signaling-incoming-session', (event) =>
    handler(event.payload),
  )
}

export async function listenSessionRejected(
  handler: (payload: SessionRejectedEvent) => void,
): Promise<UnlistenFn> {
  return listen<SessionRejectedEvent>('signaling-session-rejected', (event) =>
    handler(event.payload),
  )
}

export async function listenSessionStatus(
  handler: (payload: SessionStatusEvent) => void,
): Promise<UnlistenFn> {
  return listen<SessionStatusEvent>('session-status', (event) => handler(event.payload))
}
