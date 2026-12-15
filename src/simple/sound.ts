// Interface sounds are synthesised with Web Audio, so nothing is shipped or
// downloaded. Everything is quiet, short, and off the moment the person says so.
import { useSyncExternalStore } from 'react'

const storeKey = 'custodian.sound'
let enabled = localStorage.getItem(storeKey) !== '0'
const listeners = new Set<() => void>()
let ctx: AudioContext | undefined
let master: GainNode | undefined

function audio() {
  if (!enabled) return
  try {
    if (!ctx) {
      ctx = new AudioContext()
      master = ctx.createGain()
      master.gain.value = 0.9
      const soft = ctx.createDynamicsCompressor()
      master.connect(soft).connect(ctx.destination)
    }
    if (ctx.state === 'suspended') void ctx.resume()
    return ctx
  } catch {
    return undefined
  }
}

type Tone = { type?: OscillatorType; gain?: number; at?: number; to?: number; attack?: number }
function tone(freq: number, dur: number, o: Tone = {}) {
  const c = audio()
  if (!c || !master) return
  const t0 = c.currentTime + (o.at ?? 0)
  const osc = c.createOscillator()
  const g = c.createGain()
  osc.type = o.type ?? 'sine'
  osc.frequency.setValueAtTime(freq, t0)
  if (o.to) osc.frequency.exponentialRampToValueAtTime(o.to, t0 + dur)
  g.gain.setValueAtTime(0.0001, t0)
  g.gain.exponentialRampToValueAtTime(o.gain ?? 0.08, t0 + (o.attack ?? 0.008))
  g.gain.exponentialRampToValueAtTime(0.0001, t0 + dur)
  osc.connect(g).connect(master)
  osc.start(t0)
  osc.stop(t0 + dur + 0.05)
}
function noise(dur: number, from: number, to: number, gain: number, at = 0) {
  const c = audio()
  if (!c || !master) return
  const t0 = c.currentTime + at
  const buf = c.createBuffer(1, Math.ceil(c.sampleRate * dur), c.sampleRate)
  const d = buf.getChannelData(0)
  for (let i = 0; i < d.length; i++) d[i] = Math.random() * 2 - 1
  const src = c.createBufferSource()
  src.buffer = buf
  const f = c.createBiquadFilter()
  f.type = 'bandpass'
  f.Q.value = 1.2
  f.frequency.setValueAtTime(from, t0)
  f.frequency.exponentialRampToValueAtTime(to, t0 + dur)
  const g = c.createGain()
  g.gain.setValueAtTime(0.0001, t0)
  g.gain.exponentialRampToValueAtTime(gain, t0 + dur * 0.35)
  g.gain.exponentialRampToValueAtTime(0.0001, t0 + dur)
  src.connect(f).connect(g).connect(master)
  src.start(t0)
}
const scale = [523.25, 659.25, 783.99, 1046.5, 1318.5] // C major pentatonic-ish
let lastTick = 0

export const sfx = {
  tap: () => tone(740, 0.07, { type: 'triangle', gain: 0.035, to: 520 }),
  select: (on: boolean) => tone(on ? 988 : 659, 0.09, { type: 'sine', gain: 0.06, to: on ? 1318 : 494 }),
  start: () => {
    noise(0.9, 300, 3200, 0.12)
    tone(220, 0.9, { type: 'sawtooth', gain: 0.03, to: 880 })
    tone(330, 0.9, { type: 'sine', gain: 0.05, to: 1320 })
  },
  // Rising pitch with progress. Throttled so a busy scan stays a soft patter.
  tick: (progress: number) => {
    const now = performance.now()
    if (now - lastTick < 140) return
    lastTick = now
    tone(scale[Math.min(4, Math.floor(progress * 5))] / 2, 0.12, { type: 'sine', gain: 0.03 })
  },
  found: () => scale.slice(0, 4).forEach((f, i) => tone(f, 0.5, { gain: 0.07, at: i * 0.09 })),
  clean: () => {
    noise(0.7, 4000, 400, 0.14)
    ;[1046.5, 1318.5, 1568, 2093].forEach((f, i) => tone(f, 0.45, { gain: 0.05, at: 0.25 + i * 0.07 }))
  },
  undo: () => {
    tone(880, 0.25, { type: 'triangle', gain: 0.06, to: 330 })
    noise(0.35, 1800, 300, 0.07)
  },
  error: () => {
    tone(196, 0.22, { type: 'square', gain: 0.04 })
    tone(147, 0.3, { type: 'square', gain: 0.04, at: 0.12 })
  },
}

export function setSound(on: boolean) {
  enabled = on
  localStorage.setItem(storeKey, on ? '1' : '0')
  listeners.forEach((l) => l())
  if (on) sfx.tap()
}
export function useSound() {
  return useSyncExternalStore(
    (l) => {
      listeners.add(l)
      return () => listeners.delete(l)
    },
    () => enabled,
  )
}
