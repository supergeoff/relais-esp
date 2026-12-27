// Makes the chimes of the badge and of the phone: a drop of water in a glass.
// Usage: node chimes.mjs <folder>. Raw PCM, 16 bit little-endian mono at 16 kHz, whole 20 ms blocks.
import { writeFileSync } from "node:fs";

const RATE = 16_000;
/** Level 3 of 4 of the board: louder saturates its own microphone. */
const PEAK = 4_096;
/** Ratio to the note, gain, and decay relative to the note's. */
const PARTIALS = [[1, 1, 1], [1.005, 0.2, 1], [2.76, 0.18, 0.35]];
/** Each note starts lower by this part of its pitch, and rises in this many seconds. */
const GLIDE = 0.35, GLIDE_TIME = 0.018;
const CHIMES = {
  // Notes: hertz, start in seconds.
  open: { blocks: 10, decay: 0.075, fade: 0.05, notes: [[1175, 0], [1760, 0.075]] },
  sent: { blocks: 30, decay: 0.105, fade: 0.12, notes: [[1175, 0], [1480, 0.085], [1976, 0.17]] },
  cancelled: { blocks: 28, decay: 0.105, fade: 0.12, notes: [[1568, 0], [1047, 0.11]] },
  alert: { blocks: 40, decay: 0.13, fade: 0.12, notes: [[1319, 0], [1976, 0.22]] },
};

for (const [name, { blocks, decay, fade, notes }] of Object.entries(CHIMES)) {
  const wave = new Float64Array(blocks * 320);
  for (const [hertz, start] of notes) {
    for (const [ratio, gain, length] of PARTIALS) {
      let phase = 0;
      for (let i = Math.round(start * RATE); i < wave.length; i++) {
        const t = i / RATE - start;
        phase += (2 * Math.PI * hertz * ratio * (1 - GLIDE * Math.exp(-t / GLIDE_TIME))) / RATE;
        wave[i] += gain * Math.min(1, t / 0.002) * Math.exp(-t / (decay * length)) * Math.sin(phase);
      }
    }
  }
  wave.forEach((v, i) => (wave[i] = v * Math.min(1, (wave.length - 1 - i) / (fade * RATE))));
  const top = wave.reduce((most, v) => Math.max(most, Math.abs(v)), 0);
  writeFileSync(`${process.argv[2]}/${name}.pcm`, new Uint8Array(Int16Array.from(wave, (v) => Math.round((v / top) * PEAK)).buffer));
}
