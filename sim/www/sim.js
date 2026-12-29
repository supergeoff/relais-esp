// What the browser alone can do for the page of the simulator: send the pointer, show the images
// that come, capture the microphone and play the beep. The server decides everything else.
// The same file is the processor of the audio thread.
"use strict";

// Runs in the audio thread: gathers the microphone, mono, and posts it to the page in blocks, but
// only while the page says a take records. A "stop" message ends the processor. A page that gives
// the turn of the take gets it with each block; with "flush", closing the gate hands over the
// block under way, then says that nothing more comes.
if (typeof AudioWorkletProcessor !== "undefined") {
  const BLOCK = 1024;

  class Capture extends AudioWorkletProcessor {
    constructor() {
      super();
      this.block = new Float32Array(BLOCK);
      this.filled = 0;
      this.gate = false;
      this.stopped = false;
      this.turn = null;
      this.port.onmessage = (event) => {
        if (event.data.stop) this.stopped = true;
        if (typeof event.data.gate === "boolean") {
          if (event.data.flush && !event.data.gate && this.turn !== null) this.flush();
          this.gate = event.data.gate;
          this.turn = event.data.gate ? (event.data.turn ?? null) : null;
          this.filled = 0;
        }
      };
    }

    post(samples) {
      const message = this.turn === null ? samples : { turn: this.turn, samples };
      this.port.postMessage(message, [samples.buffer]);
    }

    flush() {
      if (this.filled) this.post(this.block.slice(0, this.filled));
      this.port.postMessage({ turn: this.turn, done: true });
    }

    process(inputs) {
      if (this.stopped) return false;
      const channel = inputs[0] && inputs[0][0];
      if (!channel || !this.gate) return true;
      for (let at = 0; at < channel.length; at += 1) {
        this.block[this.filled] = channel[at];
        this.filled += 1;
        if (this.filled === BLOCK) {
          this.post(this.block);
          this.block = new Float32Array(BLOCK);
          this.filled = 0;
        }
      }
      return true;
    }
  }

  registerProcessor("capture", Capture);
} else {
  const SIZE = 466;
  const RATE = 16000;
  const NO_TURN = 0xffffffff;
  const byId = (id) => document.getElementById(id);
  const canvas = byId("disc");
  const context = canvas.getContext("2d");
  const socket = new WebSocket(`ws://${location.host}/ws?page=${document.body.dataset.page}`);
  socket.binaryType = "arraybuffer";
  const send = (message) => {
    if (socket.readyState === WebSocket.OPEN) socket.send(JSON.stringify(message));
  };

  // ---- sound

  let audio = null;
  // A browser only starts audio after a gesture.
  const ensureAudio = () => {
    if (!audio && window.AudioContext) audio = new AudioContext();
    if (audio?.state === "suspended") audio.resume().catch(() => {});
    return audio;
  };
  for (const gesture of ["pointerdown", "keydown"]) {
    window.addEventListener(gesture, ensureAudio, { capture: true, passive: true });
  }
  const beep = () => {
    if (audio?.state !== "running") return;
    const tone = audio.createOscillator();
    const volume = audio.createGain();
    tone.frequency.value = 880;
    volume.gain.value = 0.05;
    tone.connect(volume).connect(audio.destination);
    tone.start();
    tone.stop(audio.currentTime + 0.08);
  };

  // ---- microphone

  let mic = null;
  let opening = false;
  const loaded = new WeakSet();

  const sendVoice = (turn, samples) => {
    if (socket.readyState !== WebSocket.OPEN) return;
    const frame = new DataView(new ArrayBuffer(4 + samples.length * 4));
    frame.setUint32(0, turn, true);
    samples.forEach((sample, at) => frame.setFloat32(4 + at * 4, sample, true));
    socket.send(frame.buffer);
  };

  // With the relay, the capture runs at the rate that the voice leaves at.
  const openMic = async (toRelay) => {
    const capture = toRelay ? new AudioContext({ sampleRate: RATE }) : ensureAudio();
    if (!capture?.audioWorklet || !navigator.mediaDevices?.getUserMedia) throw new Error("unsupported");
    let stream = null;
    try {
      if (toRelay && capture.sampleRate !== RATE) throw new DOMException("", "NotSupportedError");
      // Automatic gain would raise the noise of a quiet room to the level of speech.
      stream = await navigator.mediaDevices.getUserMedia({ audio: { channelCount: 1, autoGainControl: false } });
      if (!loaded.has(capture)) {
        await capture.audioWorklet.addModule("sim.js");
        loaded.add(capture);
      }
      const source = capture.createMediaStreamSource(stream);
      const node = new AudioWorkletNode(capture, "capture", {
        numberOfInputs: 1,
        numberOfOutputs: 0,
        channelCount: 1,
        channelCountMode: "explicit",
      });
      node.port.onmessage = ({ data }) => {
        if (data.done) send({ done: data.turn });
        else if (data.samples) sendVoice(data.turn, data.samples);
        else sendVoice(NO_TURN, data);
      };
      source.connect(node);
      return { stream, source, node, own: toRelay ? capture : null };
    } catch (error) {
      stream?.getTracks().forEach((track) => track.stop());
      if (toRelay) capture.close();
      throw error;
    }
  };

  const release = (opened) => {
    opened.node.port.postMessage({ stop: true });
    // The relay mic may still owe the last block of a take: its handler stays for it.
    if (!opened.own) opened.node.port.onmessage = null;
    opened.source.disconnect();
    opened.stream.getTracks().forEach((track) => track.stop());
    if (opened.own) setTimeout(() => opened.own.close(), 500);
  };

  const closeMic = () => {
    if (mic) release(mic);
    mic = null;
  };

  // Not `disabled` while it opens: it takes the focus away, and the next Space would then press PWR.
  const startMic = async (toRelay) => {
    if (opening || mic) return;
    const button = byId("mic");
    opening = true;
    button.setAttribute("aria-busy", "true");
    try {
      const opened = await openMic(toRelay);
      mic = opened;
      const [track] = opened.stream.getTracks();
      const lost = () => {
        if (mic !== opened) return;
        closeMic();
        send({ mic: "lost" });
      };
      // A device that goes away ends its track, possibly before the handler was set.
      track.onended = lost;
      send({ mic: "on", relay: toRelay });
      if (track.readyState === "ended") lost();
    } catch (error) {
      send({ mic: "fail", why: error?.name ?? "", relay: toRelay });
    }
    opening = false;
    button.removeAttribute("aria-busy");
  };

  // ---- what comes from the server

  const patch = ([id, name, value]) => {
    const element = byId(id);
    if (name === "text") element.textContent = value;
    else if (value === null) element.removeAttribute(name);
    else element.setAttribute(name, value);
  };

  // A browser can restore form state on reload: htmx then sends what the page shows.
  socket.onopen = () => document.body.dispatchEvent(new Event("ready"));
  socket.onmessage = ({ data }) => {
    if (typeof data !== "string") {
      const [x, y, width, height] = new Uint16Array(data, 0, 4);
      context.putImageData(new ImageData(new Uint8ClampedArray(data, 8), width, height), x, y);
      return;
    }
    const message = JSON.parse(data);
    if (message.patch) message.patch.forEach(patch);
    else if (message.beep) beep();
    else if (message.mic === "start") startMic(message.relay);
    else if (message.mic === "stop") closeMic();
    else if (mic) mic.node.port.postMessage(message);
  };
  socket.onclose = () => {
    byId("error").hidden = false;
    closeMic();
  };

  // ---- pointer, keys and visibility

  const point = (kind) => (event) => {
    if (!event.isPrimary) return;
    // Only the press is filtered by button: a second button must not end or restart the touch.
    if (kind === 0 && event.pointerType === "mouse" && event.button !== 0) return;
    const box = canvas.getBoundingClientRect();
    const x = ((event.clientX - box.left) * SIZE) / box.width;
    const y = ((event.clientY - box.top) * SIZE) / box.height;
    if (kind === 0) canvas.setPointerCapture(event.pointerId);
    send({ p: kind, x, y });
    event.preventDefault();
  };
  canvas.addEventListener("pointerdown", point(0));
  canvas.addEventListener("pointermove", (event) => {
    if (canvas.hasPointerCapture(event.pointerId)) point(1)(event);
  });
  canvas.addEventListener("pointerup", point(2));
  canvas.addEventListener("pointercancel", point(3));
  canvas.addEventListener("contextmenu", (event) => event.preventDefault());

  // A held Enter would click again and again: the real button gives one press.
  document.querySelectorAll("[data-once]").forEach((button) =>
    button.addEventListener("keydown", (event) => {
      if (event.repeat) event.preventDefault();
    }),
  );
  window.addEventListener("keydown", (event) => {
    if (event.code !== "Space") return;
    if (event.target.closest("button, input, select, textarea, a")) return;
    // The repeats of a held bar must not scroll the page either.
    event.preventDefault();
    if (!event.repeat) byId("pwr").click();
  });
  // The button goes away with the notice: the focus must not fall back to the page.
  byId("relay-resume").addEventListener("click", () => byId("phone-relay").focus());
  document.addEventListener("visibilitychange", () => send({ hidden: document.visibilityState === "hidden" }));
}
