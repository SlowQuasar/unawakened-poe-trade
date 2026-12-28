/// The hash of the matcher index: FNV-1a with 32 bits over the UTF-8 text.
export default function fnv1a(text) {
  let hash = 0x811c9dc5;
  for (const byte of Buffer.from(text)) hash = Math.imul(hash ^ byte, 0x01000193) >>> 0;
  return hash;
}
