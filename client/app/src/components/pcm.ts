export function decodePcm(bytes: Uint8Array) {
  if (bytes.length < 4) return;
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.length);
  const rate = view.getUint32(0, true);
  const count = Math.floor(rate / 50);
  if (rate < 8000 || rate > 96000 || bytes.length !== 4 + count * 2) return;
  const samples = new Float32Array(count);
  for (let i = 0; i < count; i++) samples[i] = view.getInt16(4 + i * 2, true) / 32768;
  return { rate, samples };
}

export function playback(ctx: AudioContext) {
  let next = 0;
  return (bytes: Uint8Array) => {
    if (ctx.state !== "running" || next > ctx.currentTime + 0.12) return;
    const pcm = decodePcm(bytes);
    if (!pcm) return;
    const buffer = ctx.createBuffer(1, pcm.samples.length, pcm.rate);
    buffer.getChannelData(0).set(pcm.samples);
    const source = ctx.createBufferSource();
    source.buffer = buffer;
    source.connect(ctx.destination);
    if (next < ctx.currentTime + 0.002) next = ctx.currentTime + 0.04;
    source.start(next);
    next += buffer.duration;
  };
}
