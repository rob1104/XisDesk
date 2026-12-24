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

export interface AccountPublic {
  user_id: string
  email: string
  display_name: string
  created_at: string
}

export interface AccountAuthResponse {
  token: string
  user: AccountPublic
}

export interface SavedDeviceRecord {
  device_id: string
  custom_name: string
  group_name: string
  favorite: boolean
  notes: string
  updated_at: string
}

export interface UnattendedSecurityStatus {
  password_configured: boolean
  allow_interactive: boolean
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
  session_id?: string | null
  state: string
  role: 'controller' | 'host' | null
  relay_addr: string | null
  detail: string | null
}

export type MouseButton = 'left' | 'right' | 'middle' | 'back' | 'forward'
export type SpecialCombo = 'ctrl_alt_del' | 'win_lock' | 'alt_tab' | 'ctrl_shift_esc'

export type InputEvent =
  | { type: 'mouse_move'; x: number; y: number; monitor_id: number }
  | {
      type: 'mouse_button'
      button: MouseButton
      pressed: boolean
      x?: number
      y?: number
      monitor_id?: number
    }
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

export async function getUnattendedSecurityStatus(): Promise<UnattendedSecurityStatus> {
  return invoke<UnattendedSecurityStatus>('get_unattended_security_status')
}

export async function setUnattendedPassword(
  password: string,
  allowInteractive: boolean,
): Promise<UnattendedSecurityStatus> {
  return invoke<UnattendedSecurityStatus>('set_unattended_password', {
    password,
    allowInteractive,
  })
}

export async function clearUnattendedPassword(): Promise<UnattendedSecurityStatus> {
  return invoke<UnattendedSecurityStatus>('clear_unattended_password')
}

export async function registerDeviceOnline(identityUrl?: string): Promise<DevicePublicRecord> {
  return invoke<DevicePublicRecord>('register_device_online', { identityUrl: identityUrl ?? null })
}

export async function accountRegister(
  email: string,
  displayName: string,
  password: string,
  identityUrl?: string,
): Promise<AccountAuthResponse> {
  return invoke<AccountAuthResponse>('account_register', {
    identityUrl: identityUrl ?? null,
    email,
    displayName,
    password,
  })
}

export async function accountLogin(
  email: string,
  password: string,
  identityUrl?: string,
): Promise<AccountAuthResponse> {
  return invoke<AccountAuthResponse>('account_login', {
    identityUrl: identityUrl ?? null,
    email,
    password,
  })
}

export async function accountListDevices(
  token: string,
  identityUrl?: string,
): Promise<SavedDeviceRecord[]> {
  return invoke<SavedDeviceRecord[]>('account_list_devices', {
    identityUrl: identityUrl ?? null,
    token,
  })
}

export async function accountUpsertDevice(
  token: string,
  deviceId: string,
  customName: string,
  groupName: string,
  favorite: boolean,
  notes: string,
  identityUrl?: string,
): Promise<SavedDeviceRecord> {
  return invoke<SavedDeviceRecord>('account_upsert_device', {
    identityUrl: identityUrl ?? null,
    token,
    deviceId,
    customName,
    groupName,
    favorite,
    notes,
  })
}

export async function accountDeleteDevice(
  token: string,
  deviceId: string,
  identityUrl?: string,
): Promise<void> {
  return invoke<void>('account_delete_device', {
    identityUrl: identityUrl ?? null,
    token,
    deviceId,
  })
}

export async function connectSignaling(signalingUrl?: string): Promise<void> {
  return invoke<void>('connect_signaling', { signalingUrl: signalingUrl ?? null })
}

export async function requestRemoteSession(
  targetDeviceId: string,
  password?: string,
): Promise<string> {
  return invoke<string>('request_remote_session', {
    targetDeviceId,
    password: password ?? null,
  })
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

export async function setRemoteHotkeyGrab(enabled: boolean): Promise<void> {
  return invoke<void>('set_remote_hotkey_grab', { enabled })
}

export async function setFocusedSession(sessionId: string): Promise<void> {
  return invoke<void>('set_focused_session', { sessionId })
}

export async function disconnectSession(sessionId?: string): Promise<void> {
  return invoke<void>('disconnect_session', { sessionId: sessionId ?? null })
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

export interface MonitorInfo {
  id: number
  name: string
  width: number
  height: number
  offset_x: number
  offset_y: number
  is_primary: boolean
  refresh_rate_hz: number
}

export interface ClipboardTextPayload {
  text: string
}

export interface FileTransferProgressEvent {
  transfer_id: string
  file_name: string
  direction: 'send' | 'receive'
  bytes_transferred: number
  total_bytes: number
  percent: number
  status: 'in_progress' | 'completed' | 'error'
  detail: string | null
}

export async function selectRemoteMonitor(monitorId: number): Promise<void> {
  return invoke<void>('select_remote_monitor', { monitorId })
}

export async function setStreamQuality(
  maxWidth: number,
  jpegQuality: number,
  fps: number,
): Promise<void> {
  return invoke<void>('set_stream_quality', { maxWidth, jpegQuality, fps })
}

export async function sendClipboardText(text: string): Promise<void> {
  return invoke<void>('send_clipboard_text', { text })
}

export async function sendFileOverSession(filePath: string): Promise<string> {
  return invoke<string>('send_file_over_session', { filePath })
}

export async function listenSessionStatus(
  handler: (payload: SessionStatusEvent) => void,
): Promise<UnlistenFn> {
  return listen<SessionStatusEvent>('session-status', (event) => handler(event.payload))
}

export async function listenRemoteMonitors(
  handler: (payload: MonitorInfo[]) => void,
): Promise<UnlistenFn> {
  return listen<MonitorInfo[]>('remote-monitors', (event) => handler(event.payload))
}

export async function listenRemoteClipboard(
  handler: (payload: ClipboardTextPayload) => void,
): Promise<UnlistenFn> {
  return listen<ClipboardTextPayload>('remote-clipboard', (event) => handler(event.payload))
}

export async function listenFileTransferProgress(
  handler: (payload: FileTransferProgressEvent) => void,
): Promise<UnlistenFn> {
  return listen<FileTransferProgressEvent>('file-transfer-progress', (event) =>
    handler(event.payload),
  )
}

export interface UpdateCheckResult {
  available: boolean
  current_version: string
  latest_version: string
  notes: string
  is_portable: boolean
  download_url: string | null
  expected_sha256: string | null
}

export async function checkForUpdate(identityUrl?: string): Promise<UpdateCheckResult> {
  return invoke<UpdateCheckResult>('check_for_update', { identityUrl: identityUrl ?? null })
}

export async function installUpdate(
  downloadUrl: string,
  expectedSha256: string | null,
  latestVersion: string,
  isPortable: boolean,
  identityUrl?: string,
): Promise<void> {
  return invoke<void>('install_update', {
    identityUrl: identityUrl ?? null,
    downloadUrl,
    expectedSha256,
    latestVersion,
    isPortable,
  })
}

export interface ChatMessage {
  id: string
  sender_device_id: string
  sender_name: string
  text: string
  timestamp_unix: number
}

export interface SessionAuthRequiredEvent {
  session_id: string
  host_device_id: string
}

export async function requestRemoteMonitors(): Promise<void> {
  return invoke<void>('request_remote_monitors')
}

export async function requestRemoteKeyframe(): Promise<void> {
  return invoke<void>('request_remote_keyframe')
}

export async function pullLatestVideoFrame(): Promise<ArrayBuffer> {
  return invoke<ArrayBuffer>('pull_latest_video_frame')
}

export interface VideoStats {
  chunks_rx: number
  frames_completed: number
  frames_lost: number
  frames_decoded: number
  last_error: string
  last_res: string
}

export async function getVideoStats(): Promise<VideoStats> {
  return invoke<VideoStats>('get_video_stats')
}

export async function setClipboardSyncEnabled(enabled: boolean): Promise<void> {
  return invoke<void>('set_clipboard_sync_enabled', { enabled })
}

export async function sendChatMessage(text: string): Promise<ChatMessage> {
  return invoke<ChatMessage>('send_chat_message', { text })
}

export async function sendFileBytesOverSession(
  fileName: string,
  dataBase64: string,
): Promise<string> {
  return invoke<string>('send_file_bytes_over_session', { fileName, dataBase64 })
}

export async function listenSessionAuthRequired(
  handler: (payload: SessionAuthRequiredEvent) => void,
): Promise<UnlistenFn> {
  return listen<SessionAuthRequiredEvent>('signaling-session-auth-required', (event) =>
    handler(event.payload),
  )
}

export async function listenRemoteChat(
  handler: (payload: ChatMessage) => void,
): Promise<UnlistenFn> {
  return listen<ChatMessage>('remote-chat', (event) => handler(event.payload))
}

export interface InstallStatus {
  is_portable: boolean
  minimize_to_tray: boolean
  device_alias?: string | null
  start_with_windows?: boolean
}

export interface SessionHistoryEntry {
  id: string
  session_id: string
  device_id: string
  label: string
  direction: 'incoming' | 'outgoing'
  started_at: string
  ended_at: string
  duration_secs: number
  end_reason: string
}

export async function checkDevicesPresence(
  deviceIds: string[],
  signalingUrl?: string,
): Promise<Record<string, boolean>> {
  return invoke<Record<string, boolean>>('check_devices_presence', {
    signalingUrl: signalingUrl ?? null,
    deviceIds,
  })
}

export async function moveWindowNextMonitor(): Promise<void> {
  return invoke<void>('move_window_next_monitor')
}

export async function getInstallStatus(): Promise<InstallStatus> {
  return invoke<InstallStatus>('get_install_status')
}

export async function setMinimizeToTray(enabled: boolean): Promise<void> {
  return invoke<void>('set_minimize_to_tray', { enabled })
}

export async function setDeviceAlias(alias: string | null): Promise<string | null> {
  return invoke<string | null>('set_device_alias', { alias })
}

export async function setStartWithWindows(enabled: boolean): Promise<void> {
  return invoke<void>('set_start_with_windows', { enabled })
}

export async function loadUserPreferences(): Promise<string | null> {
  return invoke<string | null>('load_user_preferences')
}

export async function saveUserPreferences(json: string): Promise<void> {
  return invoke<void>('save_user_preferences', { json })
}

export async function loadRecentHosts(): Promise<string | null> {
  return invoke<string | null>('load_recent_hosts')
}

export async function saveRecentHosts(json: string): Promise<void> {
  return invoke<void>('save_recent_hosts', { json })
}

export async function loadDeviceThumbnails(): Promise<string | null> {
  return invoke<string | null>('load_device_thumbnails')
}

export async function saveDeviceThumbnails(json: string): Promise<void> {
  return invoke<void>('save_device_thumbnails', { json })
}

export interface WindowsServiceStatus {
  installed: boolean
  running: boolean
  agent_ready: boolean
  elevated: boolean
}

export async function getWindowsServiceStatus(): Promise<WindowsServiceStatus> {
  return invoke<WindowsServiceStatus>('get_windows_service_status')
}

export async function installWindowsService(): Promise<void> {
  return invoke<void>('install_windows_service')
}

export async function uninstallWindowsService(): Promise<void> {
  return invoke<void>('uninstall_windows_service')
}

export async function loadSessionHistory(): Promise<SessionHistoryEntry[]> {
  return invoke<SessionHistoryEntry[]>('load_session_history')
}

export async function appendSessionHistory(entry: SessionHistoryEntry): Promise<void> {
  return invoke<void>('append_session_history', { entry })
}

export async function clearSessionHistory(): Promise<void> {
  return invoke<void>('clear_session_history')
}

export async function listSavedPasswordHosts(): Promise<string[]> {
  return invoke<string[]>('list_saved_password_hosts')
}

export async function getSavedHostPassword(deviceId: string): Promise<string | null> {
  return invoke<string | null>('get_saved_host_password', { deviceId })
}

export async function saveHostPassword(deviceId: string, password: string): Promise<void> {
  return invoke<void>('save_host_password', { deviceId, password })
}

export async function deleteSavedHostPassword(deviceId: string): Promise<void> {
  return invoke<void>('delete_saved_host_password', { deviceId })
}

export async function installFromServer(identityUrl?: string): Promise<void> {
  return invoke<void>('install_from_server', { identityUrl: identityUrl ?? null })
}

export function formatFriendlyConnectionError(raw: string): string {
  const lower = (raw || '').toLowerCase()
  if (lower.includes('no está en línea') || lower.includes('offline') || lower.includes('no encontrado')) {
    return 'El equipo remoto no está conectado en este momento.'
  }
  if (lower.includes('contraseña') || lower.includes('password')) {
    return 'La contraseña de acceso desatendido no es correcta.'
  }
  if (lower.includes('rechaz') || lower.includes('rejected')) {
    return 'La solicitud fue rechazada en el equipo remoto.'
  }
  if (lower.includes('no permite conexiones interactivas')) {
    return 'Este equipo solo acepta conexiones mediante contraseña desatendida.'
  }
  if (lower.includes('señalización') || lower.includes('signaling')) {
    return 'Sin conexión con el servidor central. Verifica tu red e intenta nuevamente.'
  }
  if (lower.includes('timeout') || lower.includes('tiempo de espera')) {
    return 'El equipo remoto no respondió a tiempo. Intenta nuevamente.'
  }
  if (lower.includes('10061') || lower.includes('refused') || lower.includes('denegó')) {
    return 'No se pudo establecer comunicación con el servidor XisDesk.'
  }
  if (lower.includes('no hay sesión remota activa')) {
    return 'La sesión remota ya no está activa.'
  }
  const clean = raw.replace(/^Error:\s*/i, '').trim()
  return clean || 'No se pudo completar la conexión con el equipo remoto.'
}

export async function fileToBase64(file: File | Blob): Promise<string> {
  const buf = await file.arrayBuffer()
  const bytes = new Uint8Array(buf)
  let binary = ''
  const chunk = 0x8000
  for (let i = 0; i < bytes.length; i += chunk) {
    binary += String.fromCharCode(...bytes.subarray(i, i + chunk))
  }
  return btoa(binary)
}

export interface DefaultPaths {
  videos_dir: string
  pictures_dir: string
  chat_dir: string
}

export async function getDefaultPaths(): Promise<DefaultPaths> {
  return invoke<DefaultPaths>('get_default_paths')
}

export async function saveRecordingFile(
  fileName: string,
  dataBase64: string,
  customDir?: string,
): Promise<string> {
  return invoke<string>('save_recording_file', {
    customDir: customDir?.trim() ? customDir.trim() : null,
    fileName,
    dataBase64,
  })
}

export async function saveScreenshotFile(
  fileName: string,
  dataBase64: string,
  customDir?: string,
): Promise<string> {
  return invoke<string>('save_screenshot_file', {
    customDir: customDir?.trim() ? customDir.trim() : null,
    fileName,
    dataBase64,
  })
}

export async function appendChatHistory(
  sessionLabel: string,
  line: string,
  customDir?: string,
): Promise<string> {
  return invoke<string>('append_chat_history', {
    customDir: customDir?.trim() ? customDir.trim() : null,
    sessionLabel,
    line,
  })
}

export async function openFolderInExplorer(path: string): Promise<void> {
  return invoke<void>('open_folder_in_explorer', { path })
}

