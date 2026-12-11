import {BufferAttribute, BufferGeometry} from 'three';

/** Index a newly merged rigid CAD link before its first upload. Preserve every position, normal and UV bit. */
export function indexCadGeometry(geometry: BufferGeometry): BufferGeometry {
  if (geometry.index || Object.keys(geometry.morphAttributes).length) return geometry;
  const vertices = geometry.getAttribute('position')?.count;
  if (!vertices) return geometry;
  const streams = [];
  for (const [name, attr] of Object.entries(geometry.attributes)) {
    if (!(attr instanceof BufferAttribute) || !(attr.array instanceof Float32Array) || attr.count !== vertices) return geometry;
    const words = new Uint32Array(attr.array.buffer, attr.array.byteOffset, attr.array.length);
    streams.push({name, attr, words, size: attr.itemSize});
  }
  // Build the index in first-occurrence order, without allocating a string per vertex.
  // Zero means vacant. Even if every record differs, at least a third of the table stays free.
  const stride = 4 * streams.reduce((width, stream) => width + stream.size, 0);
  const slots = new Uint32Array(2 ** Math.ceil(Math.log2(vertices * 1.5)));
  const mask = slots.length - 1;
  const sources = new Uint32Array(vertices);
  const indices = new Uint32Array(vertices);
  let unique = 0;
  for (let i = 0; i < vertices; i++) {
    let hash = 0x811c9dc5;
    for (const {words, size} of streams) {
      for (let j = 0; j < size; j++) hash = Math.imul(hash ^ words[i * size + j]!, 0x01000193);
    }
    // Mix the high bits of the floats into the bucket. A hash match alone
    // cannot establish equality, even at coincident positions (UV seams).
    hash = Math.imul(hash ^ (hash >>> 16), 0x85ebca6b);
    let bucket = (hash ^ (hash >>> 16)) & mask;
    probe: while (slots[bucket]) {
      const source = sources[slots[bucket]! - 1]!;
      for (const {words, size} of streams) {
        for (let j = 0; j < size; j++) {
          if (words[i * size + j] !== words[source * size + j]) {
            bucket = (bucket + 1) & mask;
            continue probe;
          }
        }
      }
      break;
    }
    if (!slots[bucket]) {
      sources[unique] = i;
      slots[bucket] = ++unique;
    }
    indices[i] = slots[bucket]! - 1;
  }
  const small = unique <= 65535;
  if (unique * stride + vertices * (small ? 2 : 4) >= vertices * stride) return geometry;
  for (const {name, attr, words, size} of streams) {
    const packed = new Uint32Array(unique * size);
    for (let i = 0; i < unique; i++) {
      const start = sources[i]! * size;
      for (let j = 0; j < size; j++) packed[i * size + j] = words[start + j]!;
    }
    const compact = new BufferAttribute(new Float32Array(packed.buffer), size, attr.normalized);
    compact.name = attr.name;
    compact.gpuType = attr.gpuType;
    compact.setUsage(attr.usage);
    geometry.setAttribute(name, compact);
  }
  geometry.setIndex(new BufferAttribute(small ? new Uint16Array(indices) : indices, 1));
  return geometry;
}
