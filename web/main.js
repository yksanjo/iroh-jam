// iroh-jam frontend. All networking lives in the Wasm module (an iroh node
// running in this tab); this file is UI + Web Audio.
import init, { startJam } from "./pkg/jam_wasm.js";

const ROWS = ["kick", "snare", "hat", "open hat", "clap", "bass"];
const STEPS = 16;
const LOOKAHEAD_MS = 120;
// A little bass line, indexed by step (MIDI notes).
const BASS_NOTES = [36, 36, 48, 36, 39, 36, 43, 41, 36, 36, 48, 36, 46, 43, 41, 39];

const $ = (id) => document.getElementById(id);
let jam = null;
let grid = ROWS.map(() => Array(STEPS).fill(false));
let bpm = 112;
let playing = true;
const peers = new Map(); // short id -> name

// ---------------------------------------------------------------- audio

let ctx = null;
let master = null;
let noise = null;

function setupAudio() {
  ctx = new AudioContext({ latencyHint: "interactive" });
  master = ctx.createGain();
  master.gain.value = 0.8;
  const comp = ctx.createDynamicsCompressor();
  master.connect(comp).connect(ctx.destination);
  noise = ctx.createBuffer(1, ctx.sampleRate, ctx.sampleRate);
  const d = noise.getChannelData(0);
  for (let i = 0; i < d.length; i++) d[i] = Math.random() * 2 - 1;
}

function env(t, peak, decay) {
  const g = ctx.createGain();
  g.gain.setValueAtTime(peak, t);
  g.gain.exponentialRampToValueAtTime(0.0001, t + decay);
  g.connect(master);
  return g;
}

function noiseVoice(t, type, freq, peak, decay) {
  const src = ctx.createBufferSource();
  src.buffer = noise;
  const f = ctx.createBiquadFilter();
  f.type = type;
  f.frequency.value = freq;
  src.connect(f).connect(env(t, peak, decay));
  src.start(t);
  src.stop(t + decay + 0.05);
}

const voices = [
  // kick: pitch-swept sine
  (t) => {
    const o = ctx.createOscillator();
    o.frequency.setValueAtTime(150, t);
    o.frequency.exponentialRampToValueAtTime(45, t + 0.12);
    o.connect(env(t, 1.0, 0.45));
    o.start(t);
    o.stop(t + 0.5);
  },
  // snare: tone body + noise
  (t) => {
    const o = ctx.createOscillator();
    o.type = "triangle";
    o.frequency.value = 185;
    o.connect(env(t, 0.35, 0.12));
    o.start(t);
    o.stop(t + 0.15);
    noiseVoice(t, "highpass", 1200, 0.5, 0.18);
  },
  (t) => noiseVoice(t, "highpass", 7500, 0.25, 0.05), // closed hat
  (t) => noiseVoice(t, "highpass", 6500, 0.22, 0.35), // open hat
  // clap: three quick noise bursts and a tail
  (t) => {
    for (const dt of [0, 0.012, 0.024]) noiseVoice(t + dt, "bandpass", 1500, 0.5, 0.03);
    noiseVoice(t + 0.03, "bandpass", 1400, 0.35, 0.16);
  },
  // bass: filtered saw, pitch from the bass line
  (t, step = 0) => {
    const o = ctx.createOscillator();
    o.type = "sawtooth";
    o.frequency.value = 440 * Math.pow(2, (BASS_NOTES[step % STEPS] - 69) / 12);
    const f = ctx.createBiquadFilter();
    f.type = "lowpass";
    f.frequency.setValueAtTime(1400, t);
    f.frequency.exponentialRampToValueAtTime(180, t + 0.18);
    o.connect(f).connect(env(t, 0.4, 0.22));
    o.start(t);
    o.stop(t + 0.25);
  },
];

// ------------------------------------------------------------ scheduler
//
// Phase lock by wall clock: step n starts at n * stepMs after the Unix
// epoch. Every peer computes the same grid, so with NTP-synced clocks all
// browsers play the same step at (nearly) the same moment, and no timing
// messages are needed.

const wallNow = () => performance.timeOrigin + performance.now();
const stepMs = () => 60000 / bpm / 4;
let nextStep = null; // absolute step index scheduled next

function schedule() {
  if (!ctx || !playing) return;
  const now = wallNow();
  const audioNow = ctx.currentTime;
  const sm = stepMs();
  if (nextStep === null) nextStep = Math.ceil(now / sm);
  while (nextStep * sm < now + LOOKAHEAD_MS) {
    const when = audioNow + (nextStep * sm - now) / 1000;
    const step = ((nextStep % STEPS) + STEPS) % STEPS;
    if (when >= audioNow) {
      ROWS.forEach((_, r) => grid[r][step] && voices[r](when, step));
    }
    nextStep++;
  }
}
setInterval(schedule, 25);

function drawPlayhead() {
  const step = playing ? Math.floor(wallNow() / stepMs()) % STEPS : -1;
  document.querySelectorAll(".cell").forEach((el) => {
    el.classList.toggle("now", Number(el.dataset.step) === step);
  });
  requestAnimationFrame(drawPlayhead);
}

// -------------------------------------------------------------------- UI

function buildGrid() {
  const g = $("grid");
  ROWS.forEach((name, r) => {
    const pad = document.createElement("button");
    pad.className = "pad";
    pad.textContent = name;
    pad.dataset.row = r;
    pad.onclick = () => liveHit(r);
    g.appendChild(pad);
    for (let s = 0; s < STEPS; s++) {
      const c = document.createElement("button");
      c.className = "cell" + (s % 4 === 0 ? " beat" : "");
      c.dataset.row = r;
      c.dataset.step = s;
      c.onclick = () => jam.toggle(r, s).catch(console.error);
      g.appendChild(c);
    }
  });
}

function renderGrid() {
  document.querySelectorAll(".cell").forEach((el) => {
    el.classList.toggle("on", grid[el.dataset.row][el.dataset.step]);
  });
  $("bpm").value = bpm;
  $("bpm-out").value = bpm;
}

function renderPeers() {
  const ul = $("peers");
  ul.innerHTML = "";
  const me = document.createElement("li");
  me.className = "me";
  me.textContent = ($("name").value || "you") + " (you)";
  ul.appendChild(me);
  for (const [id, name] of peers) {
    const li = document.createElement("li");
    li.textContent = name || "peer";
    const code = document.createElement("code");
    code.textContent = id;
    li.appendChild(code);
    ul.appendChild(li);
  }
}

function flashPad(row) {
  const pad = document.querySelector(`.pad[data-row="${row}"]`);
  pad.classList.add("flash");
  setTimeout(() => pad.classList.remove("flash"), 150);
}

function liveHit(row) {
  if (ctx) voices[row](ctx.currentTime, Math.floor(wallNow() / stepMs()));
  flashPad(row);
  jam.hit(row).catch(console.error);
}

function setStatus(text, cls = "") {
  const el = $("status");
  el.textContent = text;
  el.className = "status " + cls;
}

function handle(ev) {
  switch (ev.type) {
    case "pattern":
      grid = ev.grid;
      if (ev.bpm !== bpm) {
        bpm = ev.bpm;
        nextStep = null; // re-anchor to the new step grid
      }
      renderGrid();
      break;
    case "hit":
      if (ctx) voices[ev.row](ctx.currentTime, Math.floor(wallNow() / stepMs()));
      flashPad(ev.row);
      break;
    case "peerUp":
      if (!peers.has(ev.peer)) peers.set(ev.peer, "");
      renderPeers();
      break;
    case "peerDown":
      peers.delete(ev.peer);
      renderPeers();
      break;
    case "name":
      peers.set(ev.peer, ev.name);
      renderPeers();
      break;
  }
}

async function eventLoop() {
  for (;;) {
    const s = await jam.nextEvent();
    if (s === null) break;
    handle(JSON.parse(s));
  }
  setStatus("disconnected", "error");
}

async function start() {
  const ticket = location.hash.slice(1) || null;
  $("start").disabled = true;
  setupAudio(); // inside the click handler, so the browser allows audio
  setStatus("connecting to relay…");
  try {
    await init();
    jam = await startJam(ticket);
  } catch (e) {
    console.error(e);
    setStatus("failed: " + (e.message || e), "error");
    $("start").disabled = false;
    return;
  }
  const invite = `${location.origin}${location.pathname}#${jam.ticket()}`;
  history.replaceState(null, "", "#" + jam.ticket());
  $("invite").value = invite;
  setStatus(`online · ${jam.id()}`, "online");
  $("lobby").hidden = true;
  $("jam").hidden = false;
  renderPeers();
  eventLoop();
}

// -------------------------------------------------------------- wiring

buildGrid();
requestAnimationFrame(drawPlayhead);
if (location.hash.length > 1) {
  $("lobby-text").textContent = "You've been invited to a jam.";
  $("start").textContent = "Join the jam";
}
$("start").onclick = start;
$("copy").onclick = async () => {
  await navigator.clipboard.writeText($("invite").value);
  $("copy").textContent = "Copied";
  setTimeout(() => ($("copy").textContent = "Copy"), 1200);
};
$("name").onchange = () => {
  jam.setName($("name").value).catch(console.error);
  renderPeers();
};
$("bpm").oninput = () => ($("bpm-out").value = $("bpm").value);
$("bpm").onchange = () => jam.setBpm(Number($("bpm").value)).catch(console.error);
$("play").onclick = () => {
  playing = !playing;
  nextStep = null;
  $("play").textContent = playing ? "■ Stop" : "▶ Play";
  if (playing) ctx.resume();
};
addEventListener("keydown", (e) => {
  if (!jam || e.target.tagName === "INPUT") return;
  const n = Number(e.key);
  if (n >= 1 && n <= ROWS.length) liveHit(n - 1);
});
