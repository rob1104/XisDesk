let sharedAudioCtx: AudioContext | null = null

/**
 * Reproduce un sonido breve y discreto usando Web Audio API (sin archivos externos)
 * cuando llega un mensaje de chat nuevo.
 */
export function playChatChime(): void {
  try {
    const AudioCtx =
      window.AudioContext ||
      (window as unknown as { webkitAudioContext: typeof AudioContext }).webkitAudioContext
    if (!AudioCtx) return
    if (!sharedAudioCtx || sharedAudioCtx.state === 'closed') {
      sharedAudioCtx = new AudioCtx()
    }
    if (sharedAudioCtx.state === 'suspended') {
      void sharedAudioCtx.resume().catch(() => {})
    }
    const ctx = sharedAudioCtx
    const now = ctx.currentTime
    const notes = [880, 1174.66]
    notes.forEach((freq, i) => {
      const osc = ctx.createOscillator()
      const gain = ctx.createGain()
      osc.type = 'sine'
      osc.frequency.setValueAtTime(freq, now + i * 0.11)
      gain.gain.setValueAtTime(0.001, now + i * 0.11)
      gain.gain.linearRampToValueAtTime(0.24, now + i * 0.11 + 0.015)
      gain.gain.exponentialRampToValueAtTime(0.001, now + i * 0.11 + 0.22)
      osc.connect(gain)
      gain.connect(ctx.destination)
      osc.start(now + i * 0.11)
      osc.stop(now + i * 0.11 + 0.24)
    })
  } catch {
    // Algunos contextos bloquean AudioContext sin interacción previa.
  }
}

/**
 * Hace parpadear el ícono de XisDesk en la barra de tareas de Windows cuando
 * ocurre un evento importante (chat, desconexión, solicitud entrante, error).
 * Windows detiene automáticamente el parpadeo cuando el usuario enfoca la ventana.
 */
export async function flashTaskbar(critical = false): Promise<void> {
  try {
    const { getCurrentWindow, UserAttentionType } = await import('@tauri-apps/api/window')
    const win = getCurrentWindow()
    await win.requestUserAttention(
      critical ? UserAttentionType.Critical : UserAttentionType.Informational,
    )
  } catch {
    // Ignorar fuera del entorno nativo de Tauri.
  }
}
