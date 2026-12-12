/**
 * Short completion chime, synthesised in the webview.
 *
 * No audio file ships with the app: two sine tones through a gain envelope are
 * enough, and they stay valid on every platform. Browsers block audio until the
 * user interacts, so `unlockSound` runs on the first click or key press.
 */

let context: AudioContext | null = null;

/** Create or resume the audio context. Safe to call many times. */
export function unlockSound(): void {
  if (typeof window === "undefined") return;
  try {
    context ??= new AudioContext();
    if (context.state === "suspended") void context.resume();
  } catch {
    // A missing audio device must never break a download.
  }
}

/** Play a soft two-note chime, about half a second long. */
export function playChime(): void {
  const audio = context;
  if (!audio) return;
  if (audio.state === "suspended") void audio.resume();

  const now = audio.currentTime;
  const notes = [880, 1318.51];
  for (const [index, frequency] of notes.entries()) {
    const oscillator = audio.createOscillator();
    const gain = audio.createGain();
    const start = now + index * 0.09;
    oscillator.type = "sine";
    oscillator.frequency.value = frequency;
    gain.gain.setValueAtTime(0.0001, start);
    gain.gain.exponentialRampToValueAtTime(0.11, start + 0.02);
    gain.gain.exponentialRampToValueAtTime(0.0001, start + 0.5);
    oscillator.connect(gain).connect(audio.destination);
    oscillator.start(start);
    oscillator.stop(start + 0.55);
  }
}
