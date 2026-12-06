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
  // The key is an exact byte string. Sharing a position alone would smooth hard edges and break UV seams.
  const halves = new Uint16Array(2 * streams.reduce((width, stream) => width + stream.size, 0));
  const record = new Uint32Array(halves.buffer);
  const unique = new Map<string, number>();
  const sources: number[] = [];
  const indices = new Uint32Array(vertices);
  for (let i = 0; i < vertices; i++) {
    let k = 0;
    for (const {words, size} of streams) {
      for (let j = 0; j < size; j++) record[k++] = words[i * size + j]!;
    }
    const key = String.fromCharCode(...halves);
    let slot = unique.get(key);
    if (slot === undefined) {
      slot = sources.length;
      unique.set(key, slot);
      sources.push(i);
    }
    indices[i] = slot;
  }
  const small = sources.length <= 65535;
  if (sources.length * record.byteLength + vertices * (small ? 2 : 4) >= vertices * record.byteLength) return geometry;
  for (const {name, attr, words, size} of streams) {
    const packed = new Uint32Array(sources.length * size);
    for (let i = 0; i < sources.length; i++) {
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
