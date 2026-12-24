/**
 * Reproduce un sonido breve y discreto usando Web Audio API (sin archivos externos)
 * cuando llega un mensaje de chat nuevo.
 */
export function playChatChime(): void {
  try {
    const AudioCtx = window.AudioContext || (window as unknown as { webkitAudioContext: typeof AudioContext }).webkitAudioContext
    if (!AudioCtx) return
    const ctx = new AudioCtx()
    const osc = ctx.createOscillator()
    const gain = ctx.createGain()
    osc.type = 'sine'
    osc.frequency.setValueAtTime(880, ctx.currentTime)
    osc.frequency.exponentialRampToValueAtTime(1174, ctx.currentTime + 0.08)
    gain.gain.setValueAtTime(0.08, ctx.currentTime)
    gain.gain.exponentialRampToValueAtTime(0.001, ctx.currentTime + 0.25)
    osc.connect(gain)
    gain.connect(ctx.destination)
    osc.start()
    osc.stop(ctx.currentTime + 0.26)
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
