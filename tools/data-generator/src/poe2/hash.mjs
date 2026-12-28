// The number in a trade id such as "explicit.stat_3299347043" comes from the game's stat ids.
export function murmur2(bytes, seed) {
  const m = 0x5bd1e995;
  let h = (seed ^ bytes.length) >>> 0, i = 0;
  for (; i + 4 <= bytes.length; i += 4) {
    let k = Math.imul(bytes.readUInt32LE(i), m);
    k = Math.imul(k ^ (k >>> 24), m);
    h = Math.imul(h, m) ^ k;
  }
  const left = bytes.length - i;
  if (left > 2) h ^= bytes[i + 2] << 16;
  if (left > 1) h ^= bytes[i + 1] << 8;
  if (left > 0) h = Math.imul(h ^ bytes[i], m);
  h = Math.imul(h ^ (h >>> 13), m);
  return (h ^ (h >>> 15)) >>> 0;
}

export function statNumber(ids) {
  const parts = Buffer.alloc(ids.length * 4);
  ids.forEach((id, i) => parts.writeUInt32LE(murmur2(Buffer.from(id), 0xC58F1A7B), i * 4));
  return murmur2(parts, 0x02312233);
}
