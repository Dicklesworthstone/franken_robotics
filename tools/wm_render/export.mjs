// A diagnostic clip is delivered as a single intact archive. The admitted
// render-set capture lane has its own pinned browser and manifest contract.
const MAX_FRAMES = 512;
const MAX_BYTES = 128 * 1024 * 1024;
const utf8 = new TextEncoder();

async function sha256(blob) {
  const hash = new Uint8Array(await crypto.subtle.digest("SHA-256", await blob.arrayBuffer()));
  return Array.from(hash, value => value.toString(16).padStart(2, "0")).join("");
}

// The output names are short, generated ASCII paths. Fixed headers avoid
// recording a clock or filesystem owner in a reproducible capture.
function tarHeader(name, size) {
  const header = new Uint8Array(512);
  const write = (offset, text) => header.set(utf8.encode(text), offset);
  const octal = (offset, width, n) => write(offset, n.toString(8).padStart(width - 1, "0") + "\0");
  write(0, name);
  octal(100, 8, 0o644); octal(108, 8, 0); octal(116, 8, 0);
  octal(124, 12, size); octal(136, 12, 0);
  write(148, "        "); write(156, "0");
  write(257, "ustar\0"); write(263, "00");
  const checksum = header.reduce((sum, byte) => sum + byte, 0);
  write(148, checksum.toString(8).padStart(6, "0") + "\0 ");
  return header;
}

export async function captureArchive({ clip, canvas, render, identity }) {
  const { width, height } = clip.camera;
  if (!clip.frames.length || clip.frames.length > MAX_FRAMES || width * height * 4 * clip.frames.length > MAX_BYTES)
    throw new RangeError("Clip exceeds the diagnostic export frame or raw pixel limit");
  if (canvas.width !== width || canvas.height !== height)
    throw new Error("Preview dimensions differ from the clip");

  const parts = [];
  let bytes = 1024; // Two terminal zero blocks.
  function add(name, blob) {
    const padding = (512 - blob.size % 512) % 512;
    bytes += 512 + blob.size + padding;
    if (bytes > MAX_BYTES) throw new RangeError("Diagnostic archive exceeds its byte limit");
    parts.push(tarHeader(name, blob.size), blob, new Uint8Array(padding));
  }

  const clipBytes = new Blob([JSON.stringify(clip) + "\n"]);
  add("clip.json", clipBytes);
  const frames = [];
  async function capture(k) {
    await render(k);
    const png = await new Promise((resolve, reject) => canvas.toBlob(blob => {
      if (blob?.type === "image/png" && blob.size) resolve(blob);
      else reject(new Error("Browser could not encode the rendered PNG"));
    }, "image/png"));
    return { png, digest: await sha256(png) };
  }
  for (const frame of clip.frames) {
    const k = frame.frame_index;
    const { png, digest } = await capture(k);
    const path = "frames/" + String(k).padStart(6, "0") + ".png";
    add(path, png);
    frames.push({ frame_index: k, timestamp_ms: frame.timestamp_ms, path, bytes: png.size, sha256: digest });
  }

  const repeat = await capture(0);
  if (repeat.digest !== frames[0].sha256) throw new Error("Repeated base frame differs in this session");
  const manifest = {
    schema: "frob.wm.preview-export/1", dataset_scope: "synthetic", route: "plain-preview",
    capture_admitted: false, execution_authorized: false, hardware_safety_signoff: false,
    sim_to_real_certified: false, is_data_not_observation: true,
    renderer: identity, clip_path: "clip.json", clip_sha256: await sha256(clipBytes),
    width, height, frame_count: frames.length, frames,
    same_session_repeat: { frame_index: 0, sha256: repeat.digest },
  };
  add("manifest.json", new Blob([JSON.stringify(manifest, null, 2) + "\n"]));
  parts.push(new Uint8Array(1024));
  return { archive: new Blob(parts, { type: "application/x-tar" }), manifest };
}

export async function exportFrames(options) {
  return (await captureArchive(options)).archive;
}
