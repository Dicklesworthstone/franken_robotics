import { execFile, spawn } from 'node:child_process';
import { createHash } from 'node:crypto';
import { constants, createReadStream } from 'node:fs';
import { access, realpath, stat } from 'node:fs/promises';
import { createServer } from 'node:http';
import { extname, isAbsolute, join, relative, resolve, sep } from 'node:path';
import { createInterface } from 'node:readline';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { promisify } from 'node:util';
import { BadasPipe, crewLimit, framePeriodS, frameSize, validSpeed, validateBadasDevice, windowSize } from './badas_pipe.mjs';

const demoDir = fileURLToPath(new URL('.', import.meta.url));
const repo = resolve(demoDir, '../..');
const scene = 'commissary_catering_3200';
const kitchen = resolve(repo, '../frankensim/assets/kitchens/exemplars', scene);
const bridgeExample = 'debug/examples/kitchen_bridge';
const rustTargets = {
  darwin: { arm64: 'aarch64-apple-darwin', x64: 'x86_64-apple-darwin' },
  linux: { arm64: 'aarch64-unknown-linux-gnu', x64: 'x86_64-unknown-linux-gnu' },
};
const mounts = new Map([
  ['/viewer/', join(demoDir, 'viewer')],
  ['/assets/kitchen/', kitchen],
  ['/vendor/three/', resolve(repo, '../frankensim/apps/kitchen-studio/node_modules/three')],
  ['/f3d/', resolve(repo, '../franken_threed/tools/ingest')],
  ['/dist/', join(demoDir, 'dist')],
]);
const mime = new Map([
  ['.html', 'text/html; charset=utf-8'],
  ['.mjs', 'application/javascript; charset=utf-8'],
  ['.js', 'application/javascript; charset=utf-8'],
  ['.css', 'text/css; charset=utf-8'],
  ['.json', 'application/json; charset=utf-8'],
  ['.glb', 'model/gltf-binary'],
  ['.gltf', 'model/gltf+json'],
  ['.wasm', 'application/wasm'],
  ['.png', 'image/png'],
  ['.jpg', 'image/jpeg'],
  ['.jpeg', 'image/jpeg'],
  ['.webp', 'image/webp'],
  ['.svg', 'image/svg+xml'],
  ['.woff2', 'font/woff2'],
]);
const defaultRobot = 'ackermann-tug-01';
const robots = new Set([defaultRobot, 'omni-courier-01', 'quadruped-spot-01', 'mobile-manip-01']);
const hazards = new Set(['speedrack_aisle', 'combi_door', 'walkin_door']);
const maxMessage = 384 * 1024;
const utf8 = new TextDecoder('utf-8', { fatal: true });
const dt = 1 / 30;
const inspectFile = promisify(execFile);

class RequestError extends Error {
  constructor(status, message) {
    super(message);
    this.status = status;
  }
}

class Bridge {
  #pending;
  #queue = Promise.resolve();
  #queued = 0;

  constructor(bin) {
    this.proc = spawn(bin, [
      '--site-metadata', join(kitchen, `${scene}.site_metadata.json`),
      '--scene3d', join(kitchen, `${scene}.scene3d.v1.json`),
    ], { cwd: repo, stdio: ['pipe', 'pipe', 'inherit'] });
    this.alive = false;
    this.proc.on('spawn', () => { this.alive = true; });
    this.proc.on('error', (error) => this.fail(error));
    this.proc.stdin.on('error', (error) => this.fail(error));
    this.exited = new Promise((done) => {
      this.proc.once('close', (code, signal) => {
        this.fail(new Error(`kitchen_bridge exited (${signal ?? code})`));
        done();
      });
    });

    const lines = createInterface({ input: this.proc.stdout });
    lines.on('line', (line) => {
      try {
        const reply = JSON.parse(line);
        if (reply.cmd === 'init') {
          if (!reply.ok) throw new Error(reply.error ?? 'kitchen_bridge init failed');
          return;
        }
        if (!this.#pending) throw new Error('unexpected kitchen_bridge response');
        this.#pending.resolve(reply);
      } catch (error) {
        this.fail(error);
        this.proc.kill();
      }
    });
  }

  fail(error) {
    this.alive = false;
    this.error ??= error;
    this.#pending?.reject(this.error);
  }

  get busy() { return this.#queued > 0; }

  request(message) {
    if (this.#queued >= 32) return Promise.reject(new RequestError(503, 'bridge queue is full'));
    this.#queued++;
    const result = this.#queue.then(() => this.#exchange(message));
    this.#queue = result.catch(() => {});
    return result.finally(() => { this.#queued--; });
  }

  async #exchange(message) {
    if (this.error) throw this.error;
    let timer;
    try {
      return await new Promise((resolveReply, reject) => {
        this.#pending = { resolve: resolveReply, reject };
        timer = setTimeout(() => {
          this.fail(new Error('kitchen_bridge response timed out'));
          this.proc.kill();
        }, 5000);
        this.proc.stdin.write(`${JSON.stringify(message)}\n`);
      });
    } finally {
      clearTimeout(timer);
      this.#pending = undefined;
    }
  }

  async close() {
    this.fail(new Error('kitchen demo is stopping'));
    this.proc.stdin.end();
    const force = setTimeout(() => this.proc.kill('SIGKILL'), 1500);
    try {
      await this.exited;
    } finally {
      clearTimeout(force);
    }
  }
}

function frame(opcode, payload) {
  const length = payload.length;
  const header = Buffer.allocUnsafe(length < 126 ? 2 : length < 65_536 ? 4 : 10);
  header[0] = 0x80 | opcode;
  if (header.length === 2) header[1] = length;
  else if (header.length === 4) {
    header[1] = 126;
    header.writeUInt16BE(length, 2);
  } else {
    header[1] = 127;
    header.writeBigUInt64BE(BigInt(length), 2);
  }
  return Buffer.concat([header, payload]);
}

function acceptWebSocket(socket, head, onMessage) {
  let buffer = Buffer.alloc(0);
  let fragments = [];
  let fragmentedLength = 0;
  let closing = false;

  function close(code, payload) {
    if (closing) return;
    closing = true;
    if (!payload) {
      payload = Buffer.alloc(2);
      payload.writeUInt16BE(code);
    }
    socket.end(frame(8, payload));
    socket.setTimeout(1000, () => socket.destroy());
  }

  function control(opcode, payload) {
    if (opcode === 9) socket.write(frame(10, payload));
    if (opcode !== 8) return;
    if (payload.length === 1) return close(1002);
    if (payload.length >= 2) {
      const code = payload.readUInt16BE();
      if (!(code >= 3000 && code <= 4999) && !(code >= 1000 && code <= 1014
          && ![1004, 1005, 1006].includes(code))) return close(1002);
      try { utf8.decode(payload.subarray(2)); } catch { return close(1007); }
    }
    close(undefined, payload);
  }

  function receive(chunk) {
    buffer = buffer.length ? Buffer.concat([buffer, chunk]) : chunk;
    while (!closing && buffer.length >= 2) {
      const fin = (buffer[0] & 0x80) !== 0;
      const opcode = buffer[0] & 15;
      let length = buffer[1] & 127;
      const controlFrame = opcode >= 8;
      if ((buffer[0] & 0x70) || !(buffer[1] & 0x80) || ![0, 1, 2, 8, 9, 10].includes(opcode)
          || (controlFrame && (!fin || length > 125))) return close(1002);
      if (opcode === 0 && fragments.length === 0) return close(1002);
      if ((opcode === 1 || opcode === 2) && fragments.length > 0) return close(1002);
      if (opcode === 2) return close(1003);

      let offset = 2;
      if (length === 126) {
        if (buffer.length < 4) return;
        length = buffer.readUInt16BE(2);
        if (length < 126) return close(1002);
        offset = 4;
      } else if (length === 127) {
        if (buffer.length < 10) return;
        const extended = buffer.readBigUInt64BE(2);
        if (extended < 65_536n || extended >> 63n) return close(1002);
        if (extended > BigInt(maxMessage)) return close(1009);
        length = Number(extended);
        offset = 10;
      }
      if (!controlFrame && fragmentedLength + length > maxMessage) return close(1009);
      if (buffer.length < offset + 4 + length) return;

      const mask = buffer.subarray(offset, offset + 4);
      const payload = buffer.subarray(offset + 4, offset + 4 + length);
      buffer = buffer.subarray(offset + 4 + length);
      for (let i = 0; i < length; i++) payload[i] ^= mask[i % 4];
      if (controlFrame) {
        control(opcode, payload);
        continue;
      }

      if (!fin) {
        fragments.push(Buffer.from(payload));
        fragmentedLength += length;
        if (fragments.length > 1024) return close(1009);
        continue;
      }
      const message = fragments.length ? Buffer.concat([...fragments, payload]) : payload;
      fragments = [];
      fragmentedLength = 0;
      let text;
      try { text = utf8.decode(message); } catch { return close(1007); }
      onMessage(text);
    }
    if (closing) buffer = Buffer.alloc(0);
  }

  // Upgraded HTTP sockets are half-open. A TCP FIN without a WebSocket Close
  // leaves no camera peer to read from; release the socket and its stream owner.
  socket.once('end', () => {
    if (!closing) socket.destroy();
  });
  socket.on('data', receive);
  if (head.length > 0) receive(head);
  return close;
}

function sendJson(response, status, value) {
  response.writeHead(status, { 'Content-Type': 'application/json; charset=utf-8', 'Cache-Control': 'no-store' });
  response.end(JSON.stringify(value));
}

function parseJson(text) {
  try {
    const value = JSON.parse(text);
    if (!value || typeof value !== 'object' || Array.isArray(value)) throw new Error();
    return value;
  } catch {
    throw new RequestError(400, 'expected a JSON object');
  }
}

async function readJson(request) {
  const chunks = [];
  let bytes = 0;
  for await (const chunk of request.iterator({ destroyOnReturn: false })) {
    bytes += chunk.length;
    if (bytes > maxMessage) {
      request.resume();
      throw new RequestError(413, 'JSON body exceeds 384 KiB');
    }
    chunks.push(chunk);
  }
  let text;
  try { text = utf8.decode(Buffer.concat(chunks, bytes)); } catch {
    throw new RequestError(400, 'JSON body must be UTF-8');
  }
  return parseJson(text);
}

function decodeFrame(packet) {
  const { width, height, rgb_base64: rgb, rgba_base64: rgba } = packet;
  if (width !== frameSize || height !== frameSize || (rgb === undefined) === (rgba === undefined)) {
    throw new RequestError(400, 'expected one 256×256 RGB or RGBA frame');
  }
  const encoded = rgb ?? rgba;
  const bytes = frameSize * frameSize * (rgb === undefined ? 4 : 3);
  if (typeof encoded !== 'string' || encoded.length !== 4 * Math.ceil(bytes / 3)) {
    throw new RequestError(400, 'invalid FPV base64 size');
  }
  const decoded = Buffer.from(encoded, 'base64');
  if (decoded.length !== bytes || decoded.toString('base64') !== encoded) {
    throw new RequestError(400, 'invalid FPV base64 encoding');
  }
  return decoded;
}

function sendPacket(socket, packet) {
  if (!socket.writable || socket.writableEnded) return;
  if (socket.writableLength > maxMessage) {
    socket.destroy();
    return;
  }
  socket.write(frame(1, Buffer.from(JSON.stringify(packet))));
}

// One socket owns the one pipe. Each focus, even a re-selection of the same robot,
// starts a fresh camera window. The worker discards outstanding jobs across resets.
function openCameraStream(socket, wm) {
  let robotId;
  let generation = 0;
  let acceptedSeq = 0;
  let lastExposure;
  let publishedSeq = 0;
  let reportedError = false;

  // Crew cameras (frob.kitchen.crew/1): one independent history per robot. A bad crew message is answered with a
  // crew_reject for that robot only; it never closes the socket or touches another camera.
  const reject = (packet, reason) => sendPacket(socket, {
    type: 'crew_reject', robot_id: typeof packet.robot_id === 'string' ? packet.robot_id.slice(0, 96) : null,
    generation: Number.isSafeInteger(packet.generation) ? packet.generation : null,
    frame_seq: Number.isSafeInteger(packet.frame_seq) ? packet.frame_seq : null, reason,
  });
  function receiveCrew(packet) {
    if (packet.type === 'crew_track' || packet.type === 'crew_untrack') {
      const result = packet.type === 'crew_track'
        ? wm.trackCrew(packet.robot_id, packet.generation)
        : wm.untrackCrew(packet.robot_id, packet.generation);
      if (!result.ok) reject(packet, result.reason);
      return;
    }
    let rgb;
    try {
      if (typeof packet.rgb_base64 !== 'string' || packet.rgba_base64 !== undefined) throw new Error('RGB only');
      rgb = decodeFrame(packet);
    } catch {
      return reject(packet, 'invalid');
    }
    const result = wm.pushCrewFrame(packet.robot_id, packet.generation, packet.frame_seq, packet.capture_time_s, rgb, packet.exposure_tick, packet.sensor_speed_mps);
    if (!result.accepted) return reject(packet, result.reason);
    if (result.windowStartSeq !== undefined) {
      sendPacket(socket, { type: 'crew_restart', robot_id: packet.robot_id, generation: packet.generation, frame_seq: result.windowStartSeq });
    }
    if (result.dropped) {
      sendPacket(socket, { type: 'crew_drop', robot_id: packet.robot_id, generation: packet.generation, frame_seq: result.dropped.frame_seq, reason: 'stale' });
    }
  }

  function receive(packet) {
    if (wm.error) throw new Error(wm.error);
    if (packet.type === 'crew_track' || packet.type === 'crew_untrack' || packet.type === 'crew_fpv') return receiveCrew(packet);
    if (packet.type === 'focus') {
      if (typeof packet.robot_id !== 'string' || !/^[A-Za-z0-9][A-Za-z0-9._-]{0,95}$/.test(packet.robot_id)
          || !Number.isSafeInteger(packet.generation) || packet.generation <= generation) {
        throw new RequestError(400, 'focus requires a robot ID and a newer positive integer generation');
      }
      wm.resetFrames();
      robotId = packet.robot_id;
      generation = packet.generation;
      acceptedSeq = publishedSeq = 0;
      lastExposure = undefined;
      return;
    }
    if (packet.type !== 'fpv') throw new RequestError(400, 'expected a focus or fpv message');
    if (!robotId || packet.robot_id !== robotId || packet.generation !== generation) {
      throw new RequestError(409, 'frame does not belong to the current camera generation');
    }
    if (!Number.isSafeInteger(packet.frame_seq) || packet.frame_seq !== acceptedSeq + 1) {
      throw new RequestError(409, 'expected the next consecutive camera frame');
    }
    if (typeof packet.rgb_base64 !== 'string') throw new RequestError(400, 'camera frames must be RGB');
    const {capture_time_s: timeS, exposure_tick: tick} = packet;
    const clocked = timeS !== undefined || tick !== undefined;
    if ((clocked && (!Number.isFinite(timeS) || timeS < 0 || !Number.isSafeInteger(tick) || tick < 0)) ||
        (acceptedSeq > 0 && clocked !== Boolean(lastExposure)) ||
        (lastExposure && (tick <= lastExposure.tick || Math.abs(timeS - lastExposure.timeS - framePeriodS) > 1e-6))) {
      throw new RequestError(409, 'expected consecutive physical camera exposures');
    }
    if (!validSpeed(packet.sensor_speed_mps)) {
      throw new RequestError(400, 'sensor_speed_mps must be a finite nonnegative float32 speed');
    }
    wm.pushRgbFrame(decodeFrame(packet), clocked ? timeS : (packet.frame_seq - 1) * framePeriodS, packet.sensor_speed_mps);
    if (clocked) lastExposure = {tick, timeS};
    acceptedSeq++;
  }

  function publish() {
    if (wm.error) {
      if (!reportedError) sendPacket(socket, { type: 'error', error: wm.error });
      reportedError = true;
      return;
    }
    const prediction = wm.latest;
    // Capture and physics continue while inference runs. The pipe keeps its newest
    // complete pending clip and may skip an older one if inference falls behind.
    for (const result of wm.takeCrewPredictions()) sendPacket(socket, { type: 'crew_prediction', ...result });
    if (!prediction || prediction.frame_seq <= publishedSeq || prediction.frame_seq > acceptedSeq) return;
    sendPacket(socket, { type: 'prediction', robot_id: robotId, generation, prediction });
    publishedSeq = prediction.frame_seq;
  }

  return { receive, publish };
}

function under(root, path) {
  const leaf = relative(root, path);
  return leaf && leaf !== '..' && !leaf.startsWith(`..${sep}`) && !isAbsolute(leaf);
}

export async function serveFile(response, method, path, siteRoot) {
  const urlPath = !siteRoot && path === '/' ? '/viewer/index.html' : path;
  const mount = siteRoot ? ['/', siteRoot] : [...mounts].find(([prefix]) => urlPath.startsWith(prefix));
  if (!mount) throw new RequestError(404, 'file not found');
  const [prefix, root] = mount;
  const target = resolve(root, urlPath.slice(prefix.length), urlPath.endsWith('/') ? 'index.html' : '');
  if (!under(root, target)) throw new RequestError(404, 'file not found');

  let canonicalFile;
  let info;
  try {
    const canonicalRoot = await realpath(root);
    canonicalFile = await realpath(target);
    if (!under(canonicalRoot, canonicalFile)) throw new RequestError(404, 'file not found');
    info = await stat(canonicalFile);
    if (!info.isFile()) throw new RequestError(404, 'file not found');
  } catch (error) {
    if (['ENOENT', 'ENOTDIR', 'EACCES'].includes(error.code)) throw new RequestError(404, 'file not found');
    throw error;
  }
  response.writeHead(200, {
    'Content-Type': mime.get(extname(target).toLowerCase()) ?? 'application/octet-stream',
    'Content-Length': info.size,
    'X-Content-Type-Options': 'nosniff',
  });
  if (method === 'HEAD') response.end();
  else {
    const stream = createReadStream(canonicalFile);
    stream.on('error', () => response.destroy());
    response.once('close', () => stream.destroy());
    stream.pipe(response);
  }
}

function readPath(request) {
  try {
    const path = decodeURIComponent(request.url.split('?')[0]);
    if (!path.startsWith('/') || path.includes('\0') || path.includes('\\')) throw new Error();
    return path;
  } catch {
    throw new RequestError(400, 'invalid URL path');
  }
}

function sameOrigin(request) {
  const { host, origin } = request.headers;
  return /^(localhost|127\.0\.0\.1)(:\d+)?$/.test(host ?? '')
    && (!origin || origin === `http://${host}`);
}

function parseArgs(argv) {
  const options = {
    port: 18795,
    openBrowser: false,
  };
  for (let i = 0; i < argv.length; i++) {
    const key = argv[i];
    if (key === '--help' || key === '-h') return null;
    if (key === '--open') {
      options.openBrowser = true;
      continue;
    }
    if (key === '--web-kitchen') {
      options.webKitchen = true;
      continue;
    }
    if (key === '--native-bridge') {
      options.nativeBridge = true;
      continue;
    }
    const value = argv[++i];
    if (!value || value.startsWith('--')) throw new Error(`missing value for ${key}`);
    switch (key) {
      case '--port':
        if (!/^\d+$/.test(value) || Number(value) > 65_535) throw new Error('--port must be 0 through 65535');
        options.port = Number(value);
        break;
      case '--wm-mode':
        if (!['auto', 'nexar-hf', 'synthetic'].includes(value)) throw new Error('invalid --wm-mode');
        options.mode = value;
        break;
      case '--wm-device': options.device = validateBadasDevice(value); break;
      case '--bridge-bin': options.bridgeBin = resolve(value); break;
      case '--check-bridge-bin': options.checkBridgeBin = resolve(value); break;
      case '--site-root': options.siteRoot = resolve(value); break;
      case '--menu':
        if (!['minestrone', 'soup-and-broccoli'].includes(value)) throw new Error('--menu must be minestrone or soup-and-broccoli');
        options.menu = value;
        break;
      case '--robot':
        if (!/^[a-z][a-z0-9-]*$/.test(value)) throw new Error('invalid robot id');
        options.robot = value;
        break;
      default: throw new Error(`unknown option ${key}`);
    }
  }
  const bridge = Boolean(options.nativeBridge || options.bridgeBin);
  if (bridge && (options.webKitchen || options.siteRoot || options.robot || options.menu)) {
    throw new Error('Choose either the native bridge or the web kitchen options (--web-kitchen, --robot, --menu, --site-root).');
  }
  options.webKitchen = !bridge;
  if (!bridge && options.mode) throw new Error('--wm-mode is only valid with the native research bridge');
  if (!bridge && options.device) throw new Error('--wm-device is only valid with the native research bridge');
  if (bridge) options.mode ??= 'auto';
  return options;
}

async function checkBridgeBinary(bin) {
  try {
    if (!(await stat(bin)).isFile()) throw new Error('expected a file');
    await access(bin, constants.X_OK);
  } catch {
    throw new Error(`kitchen_bridge is unavailable or non-executable at ${bin}`);
  }

  const { platform, arch } = process;
  const macArchitecture = { arm64: 'arm64(?:e)?', x64: 'x86_64h?' }[arch];
  const linuxArchitecture = {
    arm64: '(?:ARM )?aarch64', arm: 'ARM', x64: 'x86-64', ia32: 'Intel 80386',
    ppc64: '64-bit PowerPC(?: or cisco 7500)?', s390x: 'IBM S/390', riscv64: 'UCB RISC-V',
  }[arch];
  const mac = platform === 'darwin' && macArchitecture;
  const linux = platform === 'linux' && linuxArchitecture;
  if (!mac && !linux) throw new Error(`unsupported kitchen_bridge host ${platform}/${arch}`);

  if (platform === 'darwin' && bin === join(demoDir, 'remote_bridge_exec.sh')) {
    return bin;
  }

  let description;
  try {
    const result = await inspectFile('file', ['-bL', '--', bin], {
      env: { ...process.env, LC_ALL: 'C' }, timeout: 5000,
    });
    description = result.stdout.trim();
  } catch (error) {
    throw new Error(`could not inspect ${bin} with file: ${error.message}`);
  }

  const expected = mac
    ? new RegExp(`\\bMach-O 64-bit executable ${macArchitecture}\\b`)
    : new RegExp(`^ELF ${arch === 'ia32' || arch === 'arm' ? 32 : 64}-bit [^,]*executable, ${linuxArchitecture}\\b`);
  if (!expected.test(description)) {
    throw new Error(`kitchen_bridge at ${bin} does not match ${platform}/${arch} (expected ${mac ? 'Mach-O' : 'ELF'}, found ${description.split('\n')[0]})`);
  }
  return bin;
}

async function findBridge(explicitPath) {
  if (explicitPath) return checkBridgeBinary(explicitPath);
  const targetBase = process.env.RCH_TARGET_BASE || process.env.TMPDIR || '/tmp';
  const target = rustTargets[process.platform]?.[process.arch];
  const errors = [];
  for (const base of new Set([targetBase, '/tmp'])) {
    const root = join(base, 'frob-kitchen-bridge');
    const candidates = target ? [join(root, target, bridgeExample), join(root, bridgeExample)] : [join(root, bridgeExample)];
    for (const bin of candidates) {
      try {
        return await checkBridgeBinary(bin);
      } catch (error) {
        errors.push(error.message);
      }
    }
  }
  if (process.platform === 'darwin') {
    const remoteWrapper = join(demoDir, 'remote_bridge_exec.sh');
    try {
      await access(remoteWrapper, constants.X_OK);
      for (const base of new Set([targetBase, '/tmp'])) {
        for (const elfCand of [
          join(base, 'frob-kitchen-bridge', 'x86_64-unknown-linux-gnu', bridgeExample),
          join(base, 'frob-kitchen-bridge', bridgeExample),
        ]) {
          try {
            if (!(await stat(elfCand)).isFile()) continue;
            const desc = (await inspectFile('file', ['-bL', '--', elfCand], {
              env: { ...process.env, LC_ALL: 'C' }, timeout: 5000,
            })).stdout.trim();
            if (/\bELF 64-bit\b.*\bx86-64\b/.test(desc)) {
              process.env.KITCHEN_BRIDGE_ELF ??= elfCand;
              return remoteWrapper;
            }
          } catch (error) {
            if (error.code !== 'ENOENT') errors.push(error.message);
          }
        }
      }
    } catch (error) {
      if (error.code !== 'ENOENT') errors.push(error.message);
    }
  }
  throw new Error(`${errors.join('\n')}. Build it with run_demo.sh --native-bridge or pass --bridge-bin.`);
}

async function listen(server, port, path, openBrowser, mode, openPath = '/') {
  await new Promise((onListen, reject) => {
    server.once('error', reject);
    server.listen(port, '127.0.0.1', onListen);
  });
  const origin = `http://127.0.0.1:${server.address().port}`;
  console.log(`Kitchen demo listening at ${origin}${path} (${mode})`);
  if (openBrowser) {
    // The static entry applies menu/robot defaults itself. Only the fixed local entry reaches the OS opener.
    const url = origin + openPath;
    const opener = spawn(process.platform === 'darwin' ? 'open' : 'xdg-open', [url], {stdio: 'ignore'});
    opener.once('error', error => console.error(`[kitchen demo] Open ${url} in your browser (${error.message})`));
    opener.unref();
  }
}

async function runStaticKitchen({port, robot, menu, openBrowser, siteRoot = resolve(repo, 'web/out')}) {
  const entry = join(siteRoot, 'kitchen/index.html');
  if (!(await stat(entry).catch(() => null))?.isFile()) {
    throw new Error(`missing built kitchen at ${entry}; run bun run build in web/ or supply --site-root`);
  }
  const defaults = new URLSearchParams();
  if (menu) defaults.set('menu', menu);
  if (robot) defaults.set('robot', robot);
  async function handle(request, response) {
    if (!sameOrigin(request)) throw new RequestError(403, 'request origin must match the kitchen server');
    if (request.method !== 'GET' && request.method !== 'HEAD') throw new RequestError(405, 'method not allowed');
    const path = readPath(request);
    if (path === '/ws') throw new RequestError(404, 'file not found');
    if (path === '/kitchen' || path === '/kitchen/') {
      const url = new URL(request.url, 'http://localhost');
      if (path !== '/kitchen/' || url.searchParams.has('wm_ws') || (menu && !url.searchParams.has('menu')) ||
          (robot && !url.searchParams.has('robot'))) {
        url.searchParams.delete('wm_ws');
        for (const [key, value] of defaults) if (!url.searchParams.has(key)) url.searchParams.set(key, value);
        return response.writeHead(302, {Location: '/kitchen/' + url.search, 'Cache-Control': 'no-store'}).end();
      }
    }
    return serveFile(response, request.method, path, siteRoot);
  }
  const server = createServer((request, response) => {
    handle(request, response).catch(error => {
      if (!response.destroyed) sendJson(response, error.status ?? 500, {ok: false, error: error.message});
    });
  });
  await listen(server, port, '/kitchen/' + (defaults.size ? '?' + defaults : ''), openBrowser, 'static site; on-device BADAS', '/kitchen/');
}

// The offline camera protocol harness exercises sequencing and crew isolation without publishing a kitchen site.
export function runResearchCameraProtocol(port = 0) {
  return runResearch({port, mode: 'synthetic', cameraOnly: true});
}

async function runResearch({ port, mode, device = process.env.BADAS3_DEVICE || 'auto', bridgeBin, openBrowser, cameraOnly = false }) {
  validateBadasDevice(device);
  const bin = cameraOnly ? undefined : await findBridge(bridgeBin);
  const wm = await BadasPipe.start(mode, { device, strideFrames: cameraOnly ? windowSize : 1 });
  const bridge = bin ? new Bridge(bin) : undefined;
  let cameraStream;
  const clients = new Map();
  let latest;
  let focalRobot = defaultRobot;
  let viewRevision = 0;
  let framesReceived = 0;
  let stepping = false;
  let stopping = false;

  function submitFpv(packet) {
    if (!robots.has(packet.robot_id)) throw new RequestError(400, 'expected a kitchen robot_id');
    const decoded = decodeFrame(packet);
    if (packet.robot_id !== focalRobot) return { ok: true, accepted: false };
    if (packet.capture_time_s !== undefined && (!Number.isFinite(packet.capture_time_s) || packet.capture_time_s < 0))
      throw new RequestError(400, 'Invalid physical camera time');
    if (!validSpeed(packet.sensor_speed_mps))
      throw new RequestError(400, 'sensor_speed_mps must be a finite nonnegative float32 speed');
    if (packet.capture_time_s === undefined && !latest)
      throw new RequestError(503, 'waiting for kitchen_bridge state');
    const captureTimeS = packet.capture_time_s ?? latest.sim_time_s;
    if (packet.rgb_base64 === undefined) wm.pushRgbaFrame(decoded, captureTimeS, packet.sensor_speed_mps);
    else wm.pushRgbFrame(decoded, captureTimeS, packet.sensor_speed_mps);
    framesReceived++;
    return { ok: true, accepted: true, fpv_frames_received: framesReceived };
  }

  async function command(payload) {
    switch (payload?.cmd) {
      case 'select_focal': {
        if (!robots.has(payload.robot_id)) throw new RequestError(400, 'unknown focal robot');
        if (focalRobot !== payload.robot_id) {
          focalRobot = payload.robot_id;
          viewRevision++;
          wm.resetFrames();
        }
        return { ok: true, cmd: payload.cmd, focal_robot: focalRobot };
      }
      case 'set_goal': {
        const { robot_id, waypoint, pos_m } = payload;
        const named = typeof waypoint === 'string' && waypoint.length > 0 && waypoint.length <= 128;
        const position = Array.isArray(pos_m) && pos_m.length === 3 && pos_m.every(Number.isFinite);
        if (!robots.has(robot_id) || !(named || position) || (waypoint !== undefined && pos_m !== undefined)) {
          throw new RequestError(400, 'expected a kitchen robot_id and one waypoint or pos_m');
        }
        return forward({ cmd: payload.cmd, robot_id, waypoint, pos_m });
      }
      case 'toggle_hazard':
        if (!hazards.has(payload.hazard) || typeof payload.active !== 'boolean') {
          throw new RequestError(400, 'expected a kitchen hazard and boolean active');
        }
        return forward({ cmd: payload.cmd, hazard: payload.hazard, active: payload.active });
      case 'reset': {
        const reply = await forward({ cmd: 'reset' });
        latest = undefined;
        viewRevision++;
        wm.resetFrames();
        return reply;
      }
      default: throw new RequestError(400, 'unknown kitchen command');
    }
  }

  async function forward(payload) {
    const reply = await bridge.request(payload);
    if (!reply.ok) throw new RequestError(422, reply.error?.message ?? reply.error ?? 'bridge refused command');
    return reply;
  }

  function stateFrame() {
    return frame(1, Buffer.from(JSON.stringify({
      type: 'state', state: latest, wm: wm.latest, focal_robot: focalRobot, wm_mode: wm.mode,
    })));
  }

  async function tick() {
    if (stepping || bridge.busy || !bridge.alive || stopping) return;
    stepping = true;
    const revision = viewRevision;
    try {
      let result = wm.latest;
      let control;
      if (result?.control_plan) {
        const elapsed = latest ? latest.sim_time_s - result.capture_time_s : -1;
        const index = Number.isFinite(elapsed) && elapsed >= 0
          ? Math.floor((elapsed + 1e-9) / result.control_dt_s)
          : -1;
        control = result.control_plan[index];
        if (!control) result = null;
      }
      const reply = await forward({
        cmd: 'step', dt_s: dt, focal_robot: focalRobot,
        wm: result ? {
          collision_risk: result.collision_risk,
          steering_rad: control?.steering_rad ?? result.steering_rad,
          accel_mps2: control?.accel_mps2 ?? result.accel_mps2,
          speed_mps: control?.target_speed_mps ?? result.speed_mps,
          source: result.model_source,
          frame_seq: result.frame_seq,
          latency_ms: result.latency_ms,
        } : undefined,
      });
      if (revision !== viewRevision) return;
      latest = reply;
      if (clients.size === 0) return;
      const update = stateFrame();
      for (const socket of clients.keys()) {
        if (socket.writable && socket.writableLength === 0) socket.write(update);
      }
    } catch (error) {
      if (stopping) return;
      console.error(`[kitchen bridge] ${error.message}`);
      bridge.fail(error);
      bridge.proc.kill();
    } finally {
      stepping = false;
    }
  }

  async function handleHttp(request, response) {
    const path = readPath(request);
    const { method } = request;
    if (cameraOnly) {
      if (!sameOrigin(request)) throw new RequestError(403, 'request origin must match the kitchen server');
      if (method !== 'GET' && method !== 'HEAD') throw new RequestError(405, 'method not allowed');
      if (path === '/api/health') {
        return sendJson(response, wm.error ? 503 : 200, {
          ok: !wm.error, wm_mode: wm.mode, wm_device: wm.device, wm_inferences: wm.inferenceCount, ws_clients: clients.size,
          wm_error: wm.error ?? null,
        });
      }
      throw new RequestError(404, 'research camera endpoint');
    }
    if (method === 'GET' && path === '/api/health') {
      const ok = Boolean(latest && bridge.alive && !wm.error);
      return sendJson(response, ok ? 200 : 503, {
        ok, tick: latest?.tick ?? 0, wm_mode: wm.mode, wm_device: wm.device, wm_inferences: wm.inferenceCount,
        fpv_frames_received: framesReceived, ws_clients: clients.size, latest_wm: wm.latest,
        bridge_alive: bridge.alive, bridge_error: bridge.error?.message ?? null, wm_error: wm.error ?? null,
      });
    }
    if (method === 'GET' && path === '/api/state') {
      if (!latest) throw new RequestError(503, 'waiting for kitchen_bridge state');
      return sendJson(response, 200, { ...latest, wm: wm.latest, focal_robot: focalRobot });
    }
    if (method === 'POST' && ['/api/command', '/api/fpv-frame'].includes(path)) {
      if (!sameOrigin(request)) throw new RequestError(403, 'request origin must match the kitchen server');
      const payload = await readJson(request);
      return sendJson(response, 200, path === '/api/command' ? await command(payload) : submitFpv(payload));
    }
    if (method === 'GET' || method === 'HEAD') {
      if (path === '/favicon.ico') return response.writeHead(204).end();
      return serveFile(response, method, path);
    }
    throw new RequestError(405, 'method not allowed');
  }

  const server = createServer((request, response) => {
    handleHttp(request, response).catch((error) => {
      if (response.destroyed) return;
      if (!error.status) console.error(`[kitchen http] ${error.message}`);
      sendJson(response, error.status ?? 500, { ok: false, error: error.message });
    });
  });

  server.on('upgrade', (request, socket, head) => {
    socket.on('error', () => socket.destroy());
    const key = request.headers['sec-websocket-key'];
    const version = request.headers['sec-websocket-version'];
    if (request.url?.split('?')[0] !== '/ws' || !sameOrigin(request)) {
      return socket.end('HTTP/1.1 403 Forbidden\r\nConnection: close\r\n\r\n');
    }
    if (version !== '13') {
      return socket.end('HTTP/1.1 426 Upgrade Required\r\nSec-WebSocket-Version: 13\r\nConnection: close\r\n\r\n');
    }
    if (request.method !== 'GET' || request.headers.upgrade?.toLowerCase() !== 'websocket'
        || !request.headers.connection?.toLowerCase().split(/\s*,\s*/).includes('upgrade')
        || typeof key !== 'string' || !/^[\w+/]{22}==$/.test(key)
        || Buffer.from(key, 'base64').toString('base64') !== key) {
      return socket.end('HTTP/1.1 400 Bad Request\r\nConnection: close\r\n\r\n');
    }
    const accept = createHash('sha1').update(`${key}258EAFA5-E914-47DA-95CA-C5AB0DC85B11`).digest('base64');
    socket.write(`HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: ${accept}\r\n\r\n`);
    socket.setNoDelay(true);
    if (cameraOnly && cameraStream) {
      sendPacket(socket, { type: 'error', error: 'another tab owns the kitchen camera stream' });
      return acceptWebSocket(socket, Buffer.alloc(0), () => {})(1013);
    }
    const stream = cameraOnly ? openCameraStream(socket, wm) : undefined;
    if (stream) {
      cameraStream = stream;
      sendPacket(socket, {
        type: 'ready', mode: wm.mode, selected_exposure_clock: true,
        crew: { protocol: 'frob.kitchen.crew/1', window_frames: windowSize, fps: 8, width: frameSize, height: frameSize, max_robots: crewLimit },
      });
    }
    socket.on('close', () => {
      clients.delete(socket);
      if (stream && cameraStream === stream) {
        cameraStream = undefined;
        wm.resetFrames();
        wm.resetCrew();
      }
    });
    const close = acceptWebSocket(socket, head, async (message) => {
      try {
        const packet = parseJson(message);
        if (stream) stream.receive(packet);
        else if (packet.type === 'fpv') submitFpv(packet);
        else if (packet.type === 'cmd') {
          const result = await command(packet.payload);
          if (socket.writable) socket.write(frame(1, Buffer.from(JSON.stringify({ type: 'ack', ...result }))));
        } else throw new RequestError(400, 'unknown WebSocket message type');
      } catch (error) {
        sendPacket(socket, { type: 'error', error: error.message });
      }
    });
    clients.set(socket, close);
    if (latest && socket.writable) socket.write(stateFrame());
  });

  const timer = setInterval(cameraOnly ? () => cameraStream?.publish() : tick, dt * 1000);
  const signals = ['SIGINT', 'SIGTERM', 'SIGHUP'];
  const stop = async () => {
    if (stopping) return;
    stopping = true;
    clearInterval(timer);
    for (const signal of signals) process.removeListener(signal, onSignal);
    const closed = new Promise((done) => server.close(done));
    server.closeAllConnections();
    for (const close of clients.values()) close(1001);
    await Promise.all([closed, bridge?.close(), wm.close()]);
  };
  const onSignal = () => stop().catch(reportError);
  for (const signal of signals) process.on(signal, onSignal);

  try {
    await listen(server, port, '/', openBrowser, wm.mode);
  } catch (error) {
    await stop();
    throw error;
  }
}

function reportError(error) {
  console.error(`[kitchen demo] ${error.message}`);
  process.exitCode = 1;
}

async function main() {
  const options = parseArgs(process.argv.slice(2));
  if (options?.checkBridgeBin) await checkBridgeBinary(options.checkBridgeBin);
  else if (options?.webKitchen) await runStaticKitchen(options);
  else if (options) await runResearch(options);
  else console.log('Usage: node server.mjs [--web-kitchen] [--port N] [--site-root PATH] [--robot ID] [--menu minestrone|soup-and-broccoli] [--open]\nThe catalog kitchen serves static assets and runs trained BADAS on the visitor device. Use --native-bridge or --bridge-bin PATH with optional --wm-mode and --wm-device auto|cpu|mps|cuda|cuda:N for the original Rust research bridge.');
}

if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href) {
  await main().catch(reportError);
}
