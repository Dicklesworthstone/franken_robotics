#!/usr/bin/env node
/**
 * FrankenThreeD compatibility validator and manifest builder for the
 * FrankenRobotics Commissary Kitchen Multi-Robot Demo.
 *
 * Strictly read-only with respect to sibling repositories (`../franken_threed`
 * and `../frankensim`). When `../franken_threed/tools/node_modules` is absent,
 * stages the pinned lockfile dependencies into an isolated temporary directory
 * (`/tmp/f3d-tools` by default) and resolves bare package specifiers via Node's
 * ESM module hook so FrankenThreeD's own `cli.mjs`, `route_bridge.mjs`,
 * `route_decider.mjs`, and `three_renderer.mjs` run unmodified.
 *
 * Writes the validation manifest to `tools/kitchen_demo/dist/f3d_validation.json`.
 */

import crypto from 'node:crypto';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { spawnSync } from 'node:child_process';
import { register as registerModuleHook, registerHooks } from 'node:module';
import { fileURLToPath, pathToFileURL } from 'node:url';

const HERE = path.dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = path.resolve(HERE, '..', '..');

const DEFAULT_F3D_ROOT = process.env.F3D_ROOT || path.resolve(REPO_ROOT, '..', 'franken_threed');
const DEFAULT_FRANKENSIM_ROOT = process.env.FRANKENSIM_ROOT || path.resolve(REPO_ROOT, '..', 'frankensim');
const DEFAULT_THREE_ROOT = path.join(DEFAULT_FRANKENSIM_ROOT, 'apps', 'kitchen-studio', 'node_modules', 'three');
const DEFAULT_ASSETS_ROOT = path.join(
  DEFAULT_FRANKENSIM_ROOT,
  'assets',
  'kitchens',
  'exemplars',
  'commissary_catering_3200',
);
const DEFAULT_VIEWER_DIR = path.join(HERE, 'viewer');
const DEFAULT_DIST_DIR = path.join(HERE, 'dist');
const DEFAULT_MANIFEST_PATH = path.join(DEFAULT_DIST_DIR, 'f3d_validation.json');
const DEFAULT_STAGING_DIR = process.env.F3D_TOOLS_STAGING || '/tmp/f3d-tools';

// Pinned Three.js r186 build SHA-256 digests from franken_threed/tools/ingest/pinned_renderer_builds.mjs.
const PINNED_R186_SHA256 = Object.freeze({
  'three.core.js': '9edde002b066a9a05676a6127f67735b62baf399bdea529f2f7e31657da769e6',
  'three.module.js': '9052042d676cb0fdc1ddfefe193053f34b7ac0513a616fdac4535d49987812ea',
  'three.tsl.js': '6e6b92d8ce467818944f73815a96abadc6392fb34de577d479a23810b6aeeed0',
  'three.webgpu.js': 'a78400fa1d359e81fcc12b84ed0a89a7fbecb4b8373e28ae8f9d2b11f6ea13bc',
  'three.webgpu.nodes.js': 'a6a3a3b59fff0496783cd77162f1733141af31d4b596a5a77004b4f1790d53f6',
});

function parseArgs(argv) {
  const opts = {
    viewerDir: DEFAULT_VIEWER_DIR,
    entry: null,
    outPath: DEFAULT_MANIFEST_PATH,
    f3dRoot: DEFAULT_F3D_ROOT,
    threeRoot: DEFAULT_THREE_ROOT,
    assetsRoot: DEFAULT_ASSETS_ROOT,
    stagingDir: DEFAULT_STAGING_DIR,
    skipAppBuild: false,
    printJson: false,
  };
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    if (a === '--help' || a === '-h') {
      console.log(`Usage: node tools/kitchen_demo/f3d_build.mjs [options]

Options:
  --viewer-dir <dir>   Viewer directory (default: tools/kitchen_demo/viewer)
  --entry <file>       Entry HTML or ESM file (default: <viewer-dir>/index.html)
  --out <file>         Output manifest path (default: tools/kitchen_demo/dist/f3d_validation.json)
  --f3d-root <dir>     Read-only path to franken_threed repo
  --three-root <dir>   Read-only path to Three.js package dir
  --assets-root <dir>  Read-only path to commissary_catering_3200 asset dir
  --staging-dir <dir>  Isolated temp dir for f3d npm deps (default: /tmp/f3d-tools)
  --skip-app-build     Skip cli.mjs --build-app bundling probe
  --json               Print full validation manifest JSON to stdout
`);
      process.exit(0);
    } else if (a === '--viewer-dir') {
      opts.viewerDir = path.resolve(argv[++i]);
    } else if (a === '--entry') {
      opts.entry = path.resolve(argv[++i]);
    } else if (a === '--out') {
      opts.outPath = path.resolve(argv[++i]);
    } else if (a === '--f3d-root') {
      opts.f3dRoot = path.resolve(argv[++i]);
    } else if (a === '--three-root') {
      opts.threeRoot = path.resolve(argv[++i]);
    } else if (a === '--assets-root') {
      opts.assetsRoot = path.resolve(argv[++i]);
    } else if (a === '--staging-dir') {
      opts.stagingDir = path.resolve(argv[++i]);
    } else if (a === '--skip-app-build') {
      opts.skipAppBuild = true;
    } else if (a === '--json') {
      opts.printJson = true;
    } else {
      throw new Error(`Unknown argument: ${a}`);
    }
  }
  return opts;
}

function sha256File(filePath) {
  const h = crypto.createHash('sha256');
  const buf = fs.readFileSync(filePath);
  h.update(buf);
  return h.digest('hex');
}

function listFilesRecursive(dir, base = dir) {
  if (!fs.existsSync(dir)) return [];
  const results = [];
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) {
      results.push(...listFilesRecursive(full, base));
    } else if (entry.isFile()) {
      results.push({
        abs: full,
        rel: path.relative(base, full).split(path.sep).join('/'),
        bytes: fs.statSync(full).size,
        sha256: sha256File(full),
      });
    }
  }
  return results.sort((a, b) => a.rel.localeCompare(b.rel));
}

function ensureF3dToolchain(f3dToolsDir, stagingDir) {
  const pkgPath = path.join(f3dToolsDir, 'package.json');
  const lockPath = path.join(f3dToolsDir, 'package-lock.json');
  if (!fs.existsSync(pkgPath)) {
    throw new Error(`FrankenThreeD tools/package.json not found at ${pkgPath}`);
  }
  const pkg = JSON.parse(fs.readFileSync(pkgPath, 'utf8'));
  const requiredDeps = Object.keys(pkg.dependencies || {});

  const hasAllDeps = (nmDir) =>
    requiredDeps.every((dep) => fs.existsSync(path.join(nmDir, dep, 'package.json')));

  const nativeNodeModules = path.join(f3dToolsDir, 'node_modules');
  const nativePresent = hasAllDeps(nativeNodeModules);

  let activeNodeModules = nativeNodeModules;
  let stagingUsed = false;
  let npmInstallStatus = 'native-present';

  if (!nativePresent) {
    stagingUsed = true;
    fs.mkdirSync(stagingDir, { recursive: true });
    const stagedNm = path.join(stagingDir, 'node_modules');
    const stagedPkg = path.join(stagingDir, 'package.json');
    const stagedLock = path.join(stagingDir, 'package-lock.json');
    const srcLockHash = fs.existsSync(lockPath) ? sha256File(lockPath) : null;
    const dstLockHash = fs.existsSync(stagedLock) ? sha256File(stagedLock) : null;

    if (!hasAllDeps(stagedNm) || (srcLockHash && srcLockHash !== dstLockHash)) {
      fs.copyFileSync(pkgPath, stagedPkg);
      if (fs.existsSync(lockPath)) {
        fs.copyFileSync(lockPath, stagedLock);
      }
      const npmArgs = fs.existsSync(stagedLock)
        ? ['ci', '--prefer-offline', '--no-audit', '--no-fund']
        : ['install', '--prefer-offline', '--no-audit', '--no-fund'];
      const res = spawnSync('npm', npmArgs, {
        cwd: stagingDir,
        encoding: 'utf8',
        timeout: 60_000,
      });
      if (res.status !== 0) {
        throw new Error(
          `Failed to stage FrankenThreeD npm deps in ${stagingDir}: ${(res.stderr || res.stdout || '').trim()}`,
        );
      }
      npmInstallStatus = 'staged-via-npm-ci';
    } else {
      npmInstallStatus = 'staged-cache-reused';
    }
    activeNodeModules = stagedNm;
  }

  // Write isolated ESM loader hooks into stagingDir (never touching ../franken_threed).
  fs.mkdirSync(stagingDir, { recursive: true });
  const loaderPath = path.join(stagingDir, '_f3d_esm_loader.mjs');
  const registerPath = path.join(stagingDir, '_f3d_esm_register.mjs');
  const anchorPkgUrl = pathToFileURL(
    path.join(stagingUsed ? stagingDir : f3dToolsDir, 'package.json'),
  ).href;

  const loaderSource = `export function resolve(specifier, context, nextResolve) {
  try {
    return nextResolve(specifier, context);
  } catch (err) {
    if (
      err &&
      err.code === 'ERR_MODULE_NOT_FOUND' &&
      !specifier.startsWith('.') &&
      !specifier.startsWith('/') &&
      !specifier.startsWith('file:') &&
      !specifier.startsWith('node:')
    ) {
      return nextResolve(specifier, { ...context, parentURL: ${JSON.stringify(anchorPkgUrl)} });
    }
    throw err;
  }
}
`;
  const registerSource = `import * as nodeModule from 'node:module';
import * as hooks from ${JSON.stringify(pathToFileURL(loaderPath).href)};
if (typeof nodeModule.registerHooks === 'function') {
  nodeModule.registerHooks({ resolve: hooks.resolve });
} else {
  nodeModule.register(${JSON.stringify(pathToFileURL(loaderPath).href)});
}
`;
  fs.writeFileSync(loaderPath, loaderSource, 'utf8');
  fs.writeFileSync(registerPath, registerSource, 'utf8');

  // Register hook in this process as well so direct imports of franken_threed modules resolve deps.
  if (typeof registerHooks === 'function') {
    registerHooks({
      resolve(specifier, context, nextResolve) {
        try {
          return nextResolve(specifier, context);
        } catch (err) {
          if (
            err &&
            err.code === 'ERR_MODULE_NOT_FOUND' &&
            !specifier.startsWith('.') &&
            !specifier.startsWith('/') &&
            !specifier.startsWith('file:') &&
            !specifier.startsWith('node:')
          ) {
            return nextResolve(specifier, { ...context, parentURL: anchorPkgUrl });
          }
          throw err;
        }
      },
    });
  } else {
    registerModuleHook(pathToFileURL(loaderPath).href);
  }

  return {
    f3d_package_name: pkg.name,
    f3d_package_version: pkg.version,
    required_dependencies: pkg.dependencies || {},
    native_node_modules_present: nativePresent,
    staging_used: stagingUsed,
    staging_dir: stagingUsed ? stagingDir : null,
    active_node_modules: activeNodeModules,
    install_status: npmInstallStatus,
    register_hook_path: registerPath,
    f3d_repo_modified: false,
  };
}

function checkPinnedThreeBuilds(threeRoot) {
  const pkgPath = path.join(threeRoot, 'package.json');
  const version = fs.existsSync(pkgPath)
    ? JSON.parse(fs.readFileSync(pkgPath, 'utf8')).version
    : null;
  const buildDir = path.join(threeRoot, 'build');
  const files = {};
  for (const [name, expectedSha] of Object.entries(PINNED_R186_SHA256)) {
    const p = path.join(buildDir, name);
    if (!fs.existsSync(p)) {
      files[name] = { present: false, sha256: null, expected_r186_sha256: expectedSha, matches_r186_pin: false };
      continue;
    }
    const actual = sha256File(p);
    files[name] = {
      present: true,
      sha256: actual,
      expected_r186_sha256: expectedSha,
      matches_r186_pin: actual === expectedSha,
    };
  }
  const coreAndModulePinned =
    Boolean(files['three.core.js']?.matches_r186_pin) &&
    Boolean(files['three.module.js']?.matches_r186_pin);
  return {
    three_root: threeRoot,
    version,
    core_and_module_match_r186_pin: coreAndModulePinned,
    files,
  };
}

async function verifyThreeRendererContract(f3dIngestDir, threeRoot) {
  const threeRendererPath = path.join(f3dIngestDir, 'three_renderer.mjs');
  const threeModulePath = path.join(threeRoot, 'build', 'three.module.js');
  const threeWebGpuPath = path.join(threeRoot, 'build', 'three.webgpu.js');

  const result = {
    three_renderer_path: threeRendererPath,
    three_renderer_exists: fs.existsSync(threeRendererPath),
    three_renderer_sha256: fs.existsSync(threeRendererPath) ? sha256File(threeRendererPath) : null,
    exports_verified: false,
    required_exports: {},
    webgpu_class_factory_ok: false,
    webgl_class_factory_ok: false,
    pmrem_class_factory_ok: false,
    error: null,
  };

  if (!result.three_renderer_exists) {
    result.error = `Missing ${threeRendererPath}`;
    return result;
  }

  try {
    const f3dMod = await import(pathToFileURL(threeRendererPath).href);
    const required = [
      'createWebGPURendererClass',
      'createWebGLRendererClass',
      'createPMREMGeneratorClass',
      'F3DRendererError',
      'sourceThreeRendererConstructor',
    ];
    for (const name of required) {
      result.required_exports[name] = typeof f3dMod[name];
    }
    result.exports_verified = required.every((name) => typeof f3dMod[name] === 'function');

    if (fs.existsSync(threeModulePath)) {
      const THREE = await import(pathToFileURL(threeModulePath).href);
      const gpuThree = fs.existsSync(threeWebGpuPath)
        ? await import(pathToFileURL(threeWebGpuPath).href)
        : THREE;
      const WebGPURenderer = f3dMod.createWebGPURendererClass(gpuThree);
      result.webgpu_class_factory_ok =
        typeof WebGPURenderer === 'function' &&
        typeof WebGPURenderer.prototype.render === 'function' &&
        typeof WebGPURenderer.prototype.init === 'function';

      const WebGLRenderer = f3dMod.createWebGLRendererClass({ ...THREE, ...gpuThree });
      result.webgl_class_factory_ok =
        typeof WebGLRenderer === 'function' &&
        typeof WebGLRenderer.prototype.render === 'function';

      const PMREMGenerator = f3dMod.createPMREMGeneratorClass(THREE);
      result.pmrem_class_factory_ok = typeof PMREMGenerator === 'function';
    }
  } catch (err) {
    result.error = err.stack || err.message;
  }
  return result;
}

/**
 * Copy a lightweight, self-contained virtual document root inside stagingDir so
 * FrankenThreeD's `documentRelativePath` physical-containment check admits
 * `/viewer/*`, `/vendor/three/*`, `/f3d/*`, and `/assets/kitchen/*` without
 * symlinks escaping the document root and without touching sibling repos.
 */
function buildVirtualDocumentRoot({ stagingDir, viewerDir, f3dIngestDir, threeRoot, assetsRoot }) {
  const docRoot = fs.mkdtempSync(path.join(stagingDir, 'docroot-'));

  // 1. Copy viewer files to BOTH `/` (matches server.mjs `/` -> viewer/index.html)
  //    and `/viewer/` (matches server.mjs `/viewer/*` -> viewer/*).
  fs.cpSync(viewerDir, docRoot, { recursive: true });
  fs.cpSync(viewerDir, path.join(docRoot, 'viewer'), { recursive: true });

  // 2. Copy Three.js package files required by browser ESM + addons.
  const vendorThree = path.join(docRoot, 'vendor', 'three');
  fs.mkdirSync(vendorThree, { recursive: true });
  if (fs.existsSync(path.join(threeRoot, 'package.json'))) {
    fs.copyFileSync(path.join(threeRoot, 'package.json'), path.join(vendorThree, 'package.json'));
  }
  if (fs.existsSync(path.join(threeRoot, 'build'))) {
    fs.cpSync(path.join(threeRoot, 'build'), path.join(vendorThree, 'build'), { recursive: true });
  }
  if (fs.existsSync(path.join(threeRoot, 'examples', 'jsm'))) {
    fs.cpSync(
      path.join(threeRoot, 'examples', 'jsm'),
      path.join(vendorThree, 'examples', 'jsm'),
      { recursive: true },
    );
  }

  // 3. Copy FrankenThreeD runtime `.mjs` modules (skip tests and markdown docs) to `/f3d/`.
  const f3dDest = path.join(docRoot, 'f3d');
  fs.mkdirSync(f3dDest, { recursive: true });
  for (const entry of fs.readdirSync(f3dIngestDir, { withFileTypes: true })) {
    if (!entry.isFile()) continue;
    if (!entry.name.endsWith('.mjs')) continue;
    if (entry.name.includes('.test.') || entry.name.endsWith('.browser.mjs')) continue;
    fs.copyFileSync(path.join(f3dIngestDir, entry.name), path.join(f3dDest, entry.name));
  }

  // 4. Copy kitchen assets if present (lightweight ~700 KB GLB + JSON manifests).
  if (fs.existsSync(assetsRoot)) {
    const assetsDest = path.join(docRoot, 'assets', 'kitchen');
    fs.mkdirSync(assetsDest, { recursive: true });
    for (const entry of fs.readdirSync(assetsRoot, { withFileTypes: true })) {
      if (!entry.isFile()) continue;
      if (!/\.(glb|gltf|json)$/i.test(entry.name)) continue;
      fs.copyFileSync(path.join(assetsRoot, entry.name), path.join(assetsDest, entry.name));
    }
  }

  return docRoot;
}

function runF3dCli({ registerHookPath, cliPath, args, timeoutMs = 60_000 }) {
  const started = Date.now();
  const proc = spawnSync(process.execPath, ['--import', registerHookPath, cliPath, ...args], {
    encoding: 'utf8',
    timeout: timeoutMs,
    maxBuffer: 32 * 1024 * 1024,
  });
  return {
    status: proc.status,
    signal: proc.signal,
    duration_ms: Date.now() - started,
    stdout: proc.stdout || '',
    stderr: proc.stderr || '',
    error: proc.error ? proc.error.message : null,
  };
}

function parseImportMapFromHtml(htmlContent) {
  const maps = [];
  const re = /<script\b[^>]*type\s*=\s*["']importmap["'][^>]*>([\s\S]*?)<\/script>/gi;
  let m;
  while ((m = re.exec(htmlContent)) !== null) {
    maps.push(JSON.parse(m[1]));
  }
  const merged = { imports: {}, scopes: {} };
  for (const map of maps) {
    Object.assign(merged.imports, map.imports || {});
    Object.assign(merged.scopes, map.scopes || {});
  }
  return merged;
}

async function analyzeViewerAstAndImports({ viewerDir, f3dIngestDir, threeRoot }) {
  const acorn = await import('acorn');
  const walk = await import('acorn-walk');

  const files = listFilesRecursive(viewerDir);
  const htmlPath = path.join(viewerDir, 'index.html');
  const importMap = fs.existsSync(htmlPath)
    ? parseImportMapFromHtml(fs.readFileSync(htmlPath, 'utf8'))
    : { imports: {}, scopes: {} };

  const moduleReports = [];
  const brokenImports = [];
  const syntaxErrors = [];
  let referencesF3dRenderer = false;
  let callsF3dWebGpuFactory = false;
  let callsF3dWebGlFactory = false;
  let usesPreserveDrawingBuffer = false;
  let directGetContextCalls = [];

  function resolveMappedSpecifier(spec, fromAbs) {
    if (spec.startsWith('./') || spec.startsWith('../')) {
      const target = path.resolve(path.dirname(fromAbs), spec);
      return { kind: 'local', resolvedPath: target, exists: fs.existsSync(target) };
    }
    if (spec.startsWith('/f3d/')) {
      const target = path.join(f3dIngestDir, spec.slice('/f3d/'.length));
      return { kind: 'f3d', resolvedPath: target, exists: fs.existsSync(target) };
    }
    if (spec.startsWith('/vendor/three/')) {
      const target = path.join(threeRoot, spec.slice('/vendor/three/'.length));
      return { kind: 'three', resolvedPath: target, exists: fs.existsSync(target) };
    }
    if (spec.startsWith('/viewer/')) {
      const target = path.join(viewerDir, spec.slice('/viewer/'.length));
      return { kind: 'viewer', resolvedPath: target, exists: fs.existsSync(target) };
    }
    // Import map exact or prefix match.
    const imports = importMap.imports || {};
    if (Object.hasOwn(imports, spec)) {
      return resolveMappedSpecifier(imports[spec], htmlPath);
    }
    const prefixKeys = Object.keys(imports)
      .filter((k) => k.endsWith('/') && spec.startsWith(k))
      .sort((a, b) => b.length - a.length);
    if (prefixKeys.length > 0) {
      const key = prefixKeys[0];
      return resolveMappedSpecifier(imports[key] + spec.slice(key.length), htmlPath);
    }
    return { kind: 'bare-unmapped', resolvedPath: null, exists: false };
  }

  for (const file of files) {
    if (!/\.(mjs|js)$/.test(file.rel)) continue;
    const code = fs.readFileSync(file.abs, 'utf8');
    let ast;
    try {
      ast = acorn.parse(code, { ecmaVersion: 'latest', sourceType: 'module', locations: true });
    } catch (err) {
      syntaxErrors.push({ file: file.rel, message: err.message, loc: err.loc || null });
      continue;
    }

    const staticImports = [];
    const dynamicImports = [];
    const rendererCtors = [];

    walk.simple(ast, {
      ImportDeclaration(node) {
        const spec = node.source.value;
        const resolved = resolveMappedSpecifier(spec, file.abs);
        staticImports.push({ specifier: spec, ...resolved });
        if (!resolved.exists) {
          brokenImports.push({ file: file.rel, kind: 'static', specifier: spec, resolved });
        }
      },
      ExportNamedDeclaration(node) {
        if (node.source) {
          const spec = node.source.value;
          const resolved = resolveMappedSpecifier(spec, file.abs);
          staticImports.push({ specifier: spec, ...resolved });
          if (!resolved.exists) {
            brokenImports.push({ file: file.rel, kind: 're-export', specifier: spec, resolved });
          }
        }
      },
      ExportAllDeclaration(node) {
        const spec = node.source.value;
        const resolved = resolveMappedSpecifier(spec, file.abs);
        staticImports.push({ specifier: spec, ...resolved });
        if (!resolved.exists) {
          brokenImports.push({ file: file.rel, kind: 're-export-all', specifier: spec, resolved });
        }
      },
      ImportExpression(node) {
        if (node.source?.type === 'Literal' && typeof node.source.value === 'string') {
          const spec = node.source.value;
          if (spec === '/f3d/three_renderer.mjs' || spec.endsWith('/three_renderer.mjs')) {
            referencesF3dRenderer = true;
          }
          const resolved = resolveMappedSpecifier(spec, file.abs);
          dynamicImports.push({ specifier: spec, ...resolved });
          if (!resolved.exists) {
            brokenImports.push({ file: file.rel, kind: 'dynamic', specifier: spec, resolved });
          }
        } else {
          dynamicImports.push({ specifier: '<non-literal>', kind: 'dynamic-expr', exists: null });
        }
      },
      CallExpression(node) {
        const propName =
          node.callee?.type === 'MemberExpression' && !node.callee.computed
            ? node.callee.property?.name
            : node.callee?.type === 'Identifier'
              ? node.callee.name
              : null;
        if (propName === 'createWebGPURendererClass') callsF3dWebGpuFactory = true;
        if (propName === 'createWebGLRendererClass') callsF3dWebGlFactory = true;
        if (propName === 'getContext') {
          const ctxType = node.arguments?.[0]?.type === 'Literal' ? node.arguments[0].value : '<expr>';
          // Ignore ordinary 2d canvas HUD/FPV preview contexts; record webgl/webgpu context escapes.
          if (ctxType !== '2d') {
            directGetContextCalls.push({
              file: file.rel,
              line: node.loc?.start?.line ?? 0,
              context_type: ctxType,
            });
          }
        }
      },
      NewExpression(node) {
        const ctorName =
          node.callee?.type === 'MemberExpression' && !node.callee.computed
            ? node.callee.property?.name
            : node.callee?.type === 'Identifier'
              ? node.callee.name
              : null;
        if (ctorName && /Renderer$/.test(ctorName)) {
          rendererCtors.push({ name: ctorName, line: node.loc?.start?.line ?? 0 });
        }
      },
      Property(node) {
        const keyName =
          node.key?.type === 'Identifier'
            ? node.key.name
            : node.key?.type === 'Literal'
              ? String(node.key.value)
              : null;
        if (keyName === 'preserveDrawingBuffer' && node.value?.type === 'Literal' && node.value.value === true) {
          usesPreserveDrawingBuffer = true;
        }
      },
    });

    moduleReports.push({
      file: file.rel,
      bytes: file.bytes,
      sha256: file.sha256,
      static_imports: staticImports,
      dynamic_imports: dynamicImports,
      renderer_constructors: rendererCtors,
    });
  }

  return {
    import_map: importMap,
    viewer_files: files.map(({ rel, bytes, sha256 }) => ({ rel, bytes, sha256 })),
    module_reports: moduleReports,
    syntax_errors: syntaxErrors,
    broken_imports: brokenImports,
    f3d_integration: {
      references_f3d_three_renderer: referencesF3dRenderer,
      calls_createWebGPURendererClass: callsF3dWebGpuFactory,
      calls_createWebGLRendererClass: callsF3dWebGlFactory,
      uses_preserveDrawingBuffer: usesPreserveDrawingBuffer,
      direct_gpu_getContext_calls: directGetContextCalls,
    },
  };
}

function summarizeBundleForViewer(bundle, docRoot, routeBridge, routeDecider) {
  const docRootUrl = pathToFileURL(docRoot + path.sep).href;
  const f3dPrefixUrl = pathToFileURL(path.join(docRoot, 'f3d') + path.sep).href;
  const vendorThreePrefixUrl = pathToFileURL(path.join(docRoot, 'vendor', 'three') + path.sep).href;

  // Whole-graph FrankenThreeD routing facts (verbatim).
  const wholeGraphFacts = routeBridge.extractGraphRoutingFacts(bundle, {
    packageRootUrl: vendorThreePrefixUrl,
  });

  // Viewer-only sub-bundle (excludes FrankenThreeD's own `/f3d/*` backend implementation
  // and vendored `/vendor/three/*` library internals so viewer application code's own
  // GL/context escapes are assessed independently, even when three@0.186.1's
  // three.webgpu.js patch hash differs from r186.0's pin).
  const viewerOnlyModules = {};
  for (const [id, mod] of Object.entries(bundle.modules || {})) {
    if (id.startsWith(f3dPrefixUrl) || id.startsWith(vendorThreePrefixUrl)) continue;
    viewerOnlyModules[id] = mod;
  }
  const viewerOnlyBundle = {
    ...bundle,
    modules: viewerOnlyModules,
  };
  const viewerOnlyFacts = routeBridge.extractGraphRoutingFacts(viewerOnlyBundle, {
    packageRootUrl: vendorThreePrefixUrl,
  });

  const profiles = {
    webgpu_capable: {
      hostCapabilities: { hasWebGPU: true, hasWebGL: true },
      generalWebGPUAvailable: true,
      generalWebGLAvailable: true,
    },
    webgl_only_headless: {
      hostCapabilities: { hasWebGPU: false, hasWebGL: true },
      generalWebGPUAvailable: false,
      generalWebGLAvailable: false,
    },
    strict_default: {
      hostCapabilities: { hasWebGPU: true, hasWebGL: true },
    },
  };

  const formatModuleId = (id) =>
    typeof id === 'string' && id.startsWith(docRootUrl)
      ? '/' + id.slice(docRootUrl.length)
      : id;

  const evaluateProfiles = (targetBundle) => {
    const out = {};
    for (const [name, env] of Object.entries(profiles)) {
      const decisions = routeDecider.evaluateModuleGraphRoutes(targetBundle, env);
      out[name] = decisions.map((d) => ({
        module: formatModuleId(d.moduleId),
        constructor_name: d.constructorName,
        route: d.decision.route,
        reasons: d.decision.reasons,
        source_span: formatModuleId(d.decision.sourceSpan),
      }));
    }
    return out;
  };

  const viewerAppEscapes = viewerOnlyFacts.escapes.filter(
    (esc) => !String(esc.moduleId || '').startsWith(vendorThreePrefixUrl),
  );
  const HARD_GL_ESCAPE_TYPES = new Set([
    'opaque_gl_method_access',
    'opaque_gl_method_call',
    'webgl_context_acquisition',
    'native_context_acquisition',
    'unresolved_native_context_access',
  ]);
  const formatEscape = (e) => ({
    ...e,
    moduleId: formatModuleId(e.moduleId),
    module_id: formatModuleId(e.module_id),
  });
  const rawGlOrContextEscapes = viewerAppEscapes
    .filter((e) => HARD_GL_ESCAPE_TYPES.has(e.type))
    .map(formatEscape);
  const rendererResourceAdvisories = viewerAppEscapes
    .filter((e) => !HARD_GL_ESCAPE_TYPES.has(e.type))
    .map(formatEscape);

  return {
    schema_version: bundle.schema_version,
    summary: bundle.summary,
    external_modules: bundle.external_modules || [],
    cycles_count: bundle.summary?.cycles_count ?? (bundle.cycles?.length || 0),
    whole_graph_routing_facts: {
      has_opaque_gl_escapes: wholeGraphFacts.hasOpaqueGLEscapes,
      has_native_context_access: wholeGraphFacts.hasNativeContextAccess,
      has_unresolved_context_access: wholeGraphFacts.hasUnresolvedContextAccess,
      has_unanalyzed_modules: wholeGraphFacts.hasUnanalyzedModules,
      construction_site_count: wholeGraphFacts.constructionSites.length,
      escape_count: wholeGraphFacts.escapes.length,
    },
    viewer_app_routing_facts: {
      has_opaque_gl_escapes: viewerOnlyFacts.hasOpaqueGLEscapes,
      has_raw_gl_or_context_escapes: rawGlOrContextEscapes.length > 0,
      has_native_context_access: viewerOnlyFacts.hasNativeContextAccess,
      has_unresolved_context_access: viewerOnlyFacts.hasUnresolvedContextAccess,
      has_unanalyzed_modules: viewerOnlyFacts.hasUnanalyzedModules,
      construction_sites: viewerOnlyFacts.constructionSites.map((s) => ({
        module: formatModuleId(s.moduleId),
        constructor_name: s.constructorName,
        force_webgl: s.options?.forceWebGL,
        source_span: formatModuleId(s.sourceSpan),
      })),
      raw_gl_or_context_escapes: rawGlOrContextEscapes,
      renderer_resource_advisories: rendererResourceAdvisories,
    },
    route_decisions_viewer_scoped: evaluateProfiles(viewerOnlyBundle),
    route_decisions_whole_graph: evaluateProfiles(bundle),
  };
}

async function main() {
  const opts = parseArgs(process.argv.slice(2));
  const f3dToolsDir = path.join(opts.f3dRoot, 'tools');
  const f3dIngestDir = path.join(f3dToolsDir, 'ingest');
  const f3dCliPath = path.join(f3dIngestDir, 'cli.mjs');

  const errors = [];
  const warnings = [];

  if (!fs.existsSync(opts.viewerDir)) {
    throw new Error(`Viewer directory does not exist: ${opts.viewerDir}`);
  }
  if (!fs.existsSync(f3dCliPath)) {
    throw new Error(`FrankenThreeD CLI not found at ${f3dCliPath}`);
  }

  // 1. Stage/verify FrankenThreeD JS toolchain without modifying ../franken_threed.
  const toolchain = ensureF3dToolchain(f3dToolsDir, opts.stagingDir);

  // 2. Verify pinned Three.js r186 builds.
  const pinnedThree = checkPinnedThreeBuilds(opts.threeRoot);
  if (!pinnedThree.core_and_module_match_r186_pin) {
    errors.push('Three.js build files three.core.js / three.module.js do not match FrankenThreeD r186 SHA-256 pins');
  }

  // 3. Direct import & contract verification of franken_threed/tools/ingest/three_renderer.mjs.
  const threeRendererContract = await verifyThreeRendererContract(f3dIngestDir, opts.threeRoot);
  if (!threeRendererContract.exports_verified) {
    errors.push(`three_renderer.mjs export verification failed: ${threeRendererContract.error || 'missing exports'}`);
  }
  if (!threeRendererContract.webgpu_class_factory_ok || !threeRendererContract.webgl_class_factory_ok) {
    errors.push('three_renderer.mjs WebGPU/WebGL renderer class factory instantiation check failed against Three.js r186');
  }

  // 4. Direct Acorn AST + import resolution check across tools/kitchen_demo/viewer/.
  const astCheck = await analyzeViewerAstAndImports({
    viewerDir: opts.viewerDir,
    f3dIngestDir,
    threeRoot: opts.threeRoot,
  });
  if (astCheck.syntax_errors.length > 0) {
    errors.push(`Viewer syntax errors in ${astCheck.syntax_errors.map((e) => e.file).join(', ')}`);
  }
  if (astCheck.broken_imports.length > 0) {
    errors.push(
      `Broken viewer imports: ${astCheck.broken_imports.map((b) => `${b.file} -> ${b.specifier}`).join('; ')}`,
    );
  }
  if (!astCheck.f3d_integration.references_f3d_three_renderer) {
    warnings.push('No viewer module dynamically imports /f3d/three_renderer.mjs');
  }
  if (astCheck.f3d_integration.direct_gpu_getContext_calls.length > 0) {
    errors.push(
      `Viewer calls native GPU getContext() directly: ${JSON.stringify(astCheck.f3d_integration.direct_gpu_getContext_calls)}`,
    );
  }

  // 5. Run FrankenThreeD's actual `cli.mjs` module graph ingestion & route analysis
  //    in an isolated virtual document root.
  const entryRel = opts.entry
    ? path.relative(opts.viewerDir, opts.entry).split(path.sep).join('/')
    : 'index.html';
  const entryAbs = opts.entry || path.join(opts.viewerDir, entryRel);
  const entryExists = fs.existsSync(entryAbs);
  if (!entryExists) {
    errors.push(`Primary viewer entry file not found: ${entryAbs}`);
  }

  let docRoot = null;
  let bundleOutPath = null;
  let appBuildOutDir = null;
  let cliIngestResult = null;
  let routeAnalysis = null;
  let appBuildProbe = null;

  try {
    docRoot = buildVirtualDocumentRoot({
      stagingDir: opts.stagingDir,
      viewerDir: opts.viewerDir,
      f3dIngestDir,
      threeRoot: opts.threeRoot,
      assetsRoot: opts.assetsRoot,
    });

    if (entryExists) {
      const stagedEntry = path.join(docRoot, entryRel);
      const stagedThreeRoot = path.join(docRoot, 'vendor', 'three');
      bundleOutPath = path.join(opts.stagingDir, `f3d-graph-${process.pid}-${Date.now()}.json`);

      const cliArgs = [
        '--entry',
        stagedEntry,
        '--document-root',
        docRoot,
        '--package-root',
        stagedThreeRoot,
        '--output',
        bundleOutPath,
      ];

      cliIngestResult = runF3dCli({
        registerHookPath: toolchain.register_hook_path,
        cliPath: f3dCliPath,
        args: cliArgs,
      });

      if (cliIngestResult.status !== 0 || !fs.existsSync(bundleOutPath)) {
        errors.push(
          `FrankenThreeD cli.mjs ingestion failed (exit ${cliIngestResult.status}): ${(cliIngestResult.stderr || cliIngestResult.stdout).trim()}`,
        );
      } else {
        const bundle = JSON.parse(fs.readFileSync(bundleOutPath, 'utf8'));
        const routeBridge = await import(pathToFileURL(path.join(f3dIngestDir, 'route_bridge.mjs')).href);
        const routeDecider = await import(
          pathToFileURL(path.join(f3dToolsDir, 'compat', 'route_decider.mjs')).href
        );
        routeAnalysis = summarizeBundleForViewer(bundle, docRoot, routeBridge, routeDecider);

        if (routeAnalysis.cycles_count > 0) {
          errors.push(`Module graph contains ${routeAnalysis.cycles_count} circular dependency cycle(s)`);
        }
        if (routeAnalysis.external_modules.length > 0) {
          errors.push(`Module graph contains external URL imports: ${routeAnalysis.external_modules.join(', ')}`);
        }
        if (routeAnalysis.viewer_app_routing_facts.has_raw_gl_or_context_escapes) {
          errors.push(
            `Viewer application modules contain raw GL/context escapes (${routeAnalysis.viewer_app_routing_facts.raw_gl_or_context_escapes.length})`,
          );
        }
        if (routeAnalysis.viewer_app_routing_facts.has_native_context_access) {
          errors.push('Viewer application modules contain direct native WebGL/WebGPU context access');
        }
        if (routeAnalysis.viewer_app_routing_facts.renderer_resource_advisories.length > 0) {
          warnings.push(
            `FrankenThreeD static auto-rewrite advisories (${routeAnalysis.viewer_app_routing_facts.renderer_resource_advisories.length} renderer_resource_escape sites, e.g. OrbitControls/factory wrapper); runtime explicitly uses /f3d/three_renderer.mjs`,
          );
        }

        // 6. Probe `cli.mjs --build-app` (non-fatal informational probe when HTML entry exists).
        if (!opts.skipAppBuild && /\.html?$/i.test(entryRel)) {
          appBuildOutDir = path.join(opts.stagingDir, `f3d-app-build-${process.pid}-${Date.now()}`);
          const appManifestOut = path.join(opts.stagingDir, `f3d-app-manifest-${process.pid}-${Date.now()}.json`);
          const buildRes = runF3dCli({
            registerHookPath: toolchain.register_hook_path,
            cliPath: f3dCliPath,
            args: [
              '--entry',
              stagedEntry,
              '--document-root',
              docRoot,
              '--package-root',
              stagedThreeRoot,
              '--build-app',
              appBuildOutDir,
              '--output',
              appManifestOut,
            ],
            timeoutMs: 90_000,
          });
          let parsedAppManifest = null;
          if (buildRes.status === 0 && fs.existsSync(appManifestOut)) {
            parsedAppManifest = JSON.parse(fs.readFileSync(appManifestOut, 'utf8'));
          }
          appBuildProbe = {
            attempted: true,
            ok: buildRes.status === 0,
            exit_code: buildRes.status,
            duration_ms: buildRes.duration_ms,
            emitted_file_count: parsedAppManifest?.emittedFiles?.length ?? 0,
            emitted_files: parsedAppManifest?.emittedFiles ?? [],
            entry_files: parsedAppManifest?.entryFiles ?? [],
            renderer_route: parsedAppManifest?.rendererRoute ?? null,
            stdout_excerpt: buildRes.stdout.trim().slice(0, 600),
            stderr_excerpt: buildRes.stderr.trim().slice(0, 600),
          };
          if (!appBuildProbe.ok) {
            errors.push(`cli.mjs --build-app exited ${buildRes.status}: ${appBuildProbe.stderr_excerpt}`);
          }
          try { fs.rmSync(appManifestOut, { force: true }); } catch {}
        }
      }
    }
  } finally {
    // Clean up ephemeral staging directories (preserve /tmp/f3d-tools/node_modules cache).
    if (docRoot) {
      try { fs.rmSync(docRoot, { recursive: true, force: true }); } catch {}
    }
    if (bundleOutPath) {
      try { fs.rmSync(bundleOutPath, { force: true }); } catch {}
    }
    if (appBuildOutDir) {
      try { fs.rmSync(appBuildOutDir, { recursive: true, force: true }); } catch {}
    }
  }

  const ok = errors.length === 0;
  const manifest = {
    schema: 'frob.kitchen_demo.f3d_validation.v1',
    ok,
    generated_at: new Date().toISOString(),
    viewer_dir: opts.viewerDir,
    entry: entryAbs,
    entry_exists: entryExists,
    f3d_root: opts.f3dRoot,
    three_root: opts.threeRoot,
    toolchain,
    pinned_three_builds: pinnedThree,
    three_renderer_contract: threeRendererContract,
    ast_and_import_check: astCheck,
    cli_ingest: cliIngestResult
      ? {
          ok: cliIngestResult.status === 0,
          exit_code: cliIngestResult.status,
          duration_ms: cliIngestResult.duration_ms,
          stdout_excerpt: cliIngestResult.stdout.trim().slice(0, 600),
          stderr_excerpt: cliIngestResult.stderr.trim().slice(0, 600),
        }
      : null,
    route_analysis: routeAnalysis,
    app_build_probe: appBuildProbe,
    warnings,
    errors,
  };

  fs.mkdirSync(path.dirname(opts.outPath), { recursive: true });
  fs.writeFileSync(opts.outPath, `${JSON.stringify(manifest, null, 2)}\n`, 'utf8');

  if (opts.printJson) {
    process.stdout.write(`${JSON.stringify(manifest, null, 2)}\n`);
  } else {
    console.log(`[f3d_build] status=${ok ? 'PASS' : 'FAIL'} manifest=${opts.outPath}`);
    console.log(
      `[f3d_build] three=v${pinnedThree.version} r186_pin=${pinnedThree.core_and_module_match_r186_pin} ` +
        `three_renderer_exports=${threeRendererContract.exports_verified} ` +
        `webgpu_factory=${threeRendererContract.webgpu_class_factory_ok} ` +
        `webgl_factory=${threeRendererContract.webgl_class_factory_ok}`,
    );
    if (routeAnalysis) {
      const s = routeAnalysis.summary || {};
      const va = routeAnalysis.viewer_app_routing_facts;
      console.log(
        `[f3d_build] graph: modules=${s.total_modules} static_imports=${s.total_static_imports} ` +
          `cycles=${routeAnalysis.cycles_count} viewer_sites=${va.construction_sites.length} ` +
          `raw_gl_escapes=${va.raw_gl_or_context_escapes.length} viewer_ctx_access=${va.has_native_context_access} ` +
          `resource_advisories=${va.renderer_resource_advisories.length}`,
      );
      if (appBuildProbe) {
        console.log(
          `[f3d_build] app_build_probe: ok=${appBuildProbe.ok} emitted_files=${appBuildProbe.emitted_file_count} duration_ms=${appBuildProbe.duration_ms}`,
        );
      }
    }
    for (const w of warnings) console.warn(`[f3d_build] WARN: ${w}`);
    for (const e of errors) console.error(`[f3d_build] ERROR: ${e}`);
  }

  process.exit(ok ? 0 : 1);
}

main().catch((err) => {
  console.error(`[f3d_build] FATAL: ${err.stack || err.message}`);
  process.exit(1);
});
