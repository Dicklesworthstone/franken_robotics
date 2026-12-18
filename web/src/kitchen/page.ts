import { escape, host, origin, repo } from "../layout";
import type { Station } from "./meal_service";

const stationNames = {
  cooler: "Walk-in cooler", freezer: "Freezer", pantry: "Pantry", sink: "Produce sink", "dish-return": "Soiled-dish table",
  board: "Cutting board", soup: "Soup range", pasta: "Pasta range", combi: "Combi oven",
  warmer: "Hot holding cabinet", pass: "Serving table",
} satisfies Record<Station, string>;

export function patrolPage(script: string, share: { src: string; alt: string }) {
  return `<!doctype html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width, initial-scale=1, viewport-fit=cover">
  <title>Kitchen patrol · FrankenRobotics</title>
  <meta name="theme-color" content="#0c1318">
  <meta property="og:image" content="${host}${escape(share.src)}">
  <meta property="og:image:alt" content="${escape(share.alt)}">
  <meta name="twitter:image" content="${host}${escape(share.src)}">
  <meta name="twitter:image:alt" content="${escape(share.alt)}">
  <link rel="icon" href="/icon.svg">
  <style>
    * { box-sizing: border-box }
    body { color-scheme: dark; background: #0c1318; color: #eff6f4; margin: 0; font: 15px system-ui, sans-serif }
    main { max-width: 560px; margin: auto; padding: max(16px, env(safe-area-inset-top)) 16px calc(96px + env(safe-area-inset-bottom, 0px)) }
    header, footer { display: flex; align-items: center; gap: 8px; flex-wrap: wrap }
    h1 { font-size: 22px; margin: 0 auto 0 0 }
    a { color: #ffd595; padding-block: 10px }
    p { margin: 6px 0 14px; color: #b6c6cb; line-height: 1.4 }
    svg { display: block; width: 100%; height: clamp(310px, 59svh, 650px); background: #111e26; border-radius: 12px }
    #telemetry { display: block; color: #8be4cc; padding: 12px 0; font: 14px ui-monospace, monospace }
    button, select { background: #1a313d; border: 1px solid #3a5664; color: inherit; border-radius: 9px; padding: 10px; font: inherit; min-height: 44px }
    select { flex: 1 1 100%; min-width: 0 }
    button { flex: 1 }
    [aria-pressed=true] { background: #f2c37f; color: #111e26 }
  </style>
</head>
<body>
  <main>
    <header><h1>Kitchen patrol</h1><a href="/kitchen/">Try 3D service</a></header>
    <p>Live 2D fleet control on the commissary floor. Select a robot to follow its route or block the aisle with a speed rack.</p>
    <svg id="floor" role="img" aria-label="Robot positions and planned paths on the surveyed kitchen floor"></svg>
    <span id="telemetry">Starting patrol…</span>
    <footer>
      <select id="follow" aria-label="Follow robot"></select>
      <button id="pause" type="button">Pause</button>
      <button id="rack" type="button" aria-pressed="false">Block aisle</button>
      <button id="reset" type="button">Reset</button>
    </footer>
  </main>
  <script type="module" src="${escape(script)}" onerror="document.getElementById('telemetry').textContent='Patrol could not load. Check your connection and reload.'"></script>
</body>
</html>`;
}

export function kitchenPage(o: { appScript: string; asset: (name: string) => string; share: { src: string; wide?: string; alt: string } }) {
  const path = "/kitchen/";
  const full = "Commissary Kitchen · FrankenRobotics";
  const description =
    "Run a family-style meal service in the FrankenThreeD commissary kitchen. Follow the cooks and robots, inspect onboard BADAS predictions, and watch SE(3) control and physical contacts.";

  return `<!doctype html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width, initial-scale=1, viewport-fit=cover">
  <meta name="theme-color" content="#0c1318">
  <title>${escape(full)}</title>
  <meta name="description" content="${escape(description)}">
  <link rel="canonical" href="${origin + path}">
  <meta property="og:type" content="website">
  <meta property="og:site_name" content="FrankenRobotics">
  <meta property="og:title" content="${escape(full)}">
  <meta property="og:description" content="${escape(description)}">
  <meta property="og:url" content="${host + path}">
  <meta property="og:image" content="${host + o.share.src}">
  <meta property="og:image:type" content="image/jpeg">
  <meta property="og:image:width" content="1200">
  <meta property="og:image:height" content="630">
  <meta property="og:image:alt" content="${escape(o.share.alt)}">
  <meta name="twitter:card" content="summary_large_image">
  <meta name="twitter:title" content="${escape(full)}">
  <meta name="twitter:description" content="${escape(description)}">
  <meta name="twitter:image" content="${host + o.share.src}">
  <meta name="twitter:image:alt" content="${escape(o.share.alt)}">
  <link rel="icon" href="/icon.svg" type="image/svg+xml">
  <script type="importmap">
    {
      "imports": {
        "/kitchen/kitchen_scene.mjs": "/${o.asset('kitchen/kitchen_scene.mjs')}",
        "/kitchen/f3d_renderer.mjs": "/${o.asset('kitchen/f3d_renderer.mjs')}",
        "three": "/kitchen/vendor/three/build/three.module.js",
        "three/addons/": "/kitchen/vendor/three/examples/jsm/",
        "three/examples/jsm/": "/kitchen/vendor/three/examples/jsm/",
        "three/webgpu": "/kitchen/vendor/three/build/three.webgpu.js",
        "three/tsl": "/kitchen/vendor/three/build/three.tsl.js"
      }
    }
  </script>
  <link rel="modulepreload" href="${escape(o.appScript)}">
  <link rel="modulepreload" href="/kitchen/vendor/three/build/three.module.js">
  <link rel="modulepreload" href="/kitchen/vendor/three/build/three.core.js">
  <script>
    (function () {
      var pendingError = '';
      function showBootError(msg) {
        if (!msg) return;
        var el = document.getElementById('stage-message');
        if (!el) {
          pendingError = msg;
          return;
        }
        var status = document.getElementById('stage-status') || el;
        status.textContent = 'Kitchen failed to start: ' + msg;
        el.hidden = false;
      }
      document.addEventListener('DOMContentLoaded', function () {
        if (pendingError && !window.__KITCHEN_DEMO__) showBootError(pendingError);
      });
      window.addEventListener('error', function (ev) {
        if (window.__KITCHEN_DEMO__) return;
        // Resource errors do not bubble. Ignore unrelated images and scripts.
        if (ev.target !== window && (!ev.target || ev.target.id !== 'kitchen-module')) return;
        showBootError(ev && (ev.message || (ev.error && ev.error.message)) || 'script load error');
      }, true);
      window.addEventListener('unhandledrejection', function (ev) {
        if (window.__KITCHEN_DEMO__) return;
        var reason = ev && ev.reason;
        showBootError(reason && reason.message ? reason.message : String(reason || 'unhandled startup error'));
      });
    })();
  </script>
  <style>
    :root {
      color-scheme: dark;
      --bg: #0c1318;
      --surface: #111b22;
      --surface-2: #16232c;
      --panel: rgba(13, 21, 27, 0.94);
      --line: #253842;
      --line-hi: #3a5664;
      --ink: #f0f4ee;
      --muted: #b6c6cb;
      --dim: #8ba2aa;
      --warm: #f2c37f;
      --mint: #5df2be;
      --sky: #60c8ff;
      --risk-hi: #ff695d;
      --mono: ui-monospace, "SF Mono", "JetBrains Mono Variable", Consolas, monospace;
      font-family: Inter, -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif;
      background: var(--bg);
      color: var(--ink);
    }
    * { box-sizing: border-box; }
    html, body { margin: 0; padding: 0; min-width: 300px; background: var(--bg); }
    button, select { font: inherit; }
    button, select {
      border: 1px solid var(--line);
      background: #17242c;
      color: var(--ink);
      border-radius: 7px;
      min-height: 34px;
      transition: background 140ms ease, border-color 140ms ease, color 140ms ease;
    }
    button { cursor: pointer; }
    button:hover:not(:disabled), select:hover:not(:disabled) {
      background: #22343f;
      border-color: var(--line-hi);
    }
    button:disabled, select:disabled { opacity: .48; cursor: default; }
    :focus-visible { outline: 2px solid var(--warm); outline-offset: 2px; }
    .mono { font-family: var(--mono); font-variant-numeric: tabular-nums; }
    .muted { color: var(--muted); }
    .eyebrow {
      margin: 0;
      color: var(--dim);
      font: 600 10px/1.2 var(--mono);
      text-transform: uppercase;
      letter-spacing: .1em;
    }

    /* Top Header */
    .top {
      position: sticky;
      top: 0;
      z-index: 20;
      display: flex;
      align-items: center;
      justify-content: space-between;
      min-height: 58px;
      gap: 12px;
      padding: 8px 16px;
      border-bottom: 1px solid var(--line);
      background: #0d151be8;
      -webkit-backdrop-filter: blur(10px);
      backdrop-filter: blur(10px);
    }
    .identity { display: flex; gap: 12px; align-items: center; min-width: 0; }
    .mark {
      flex: none;
      display: grid;
      place-items: center;
      width: 36px;
      height: 36px;
      border: 1px solid #755b39;
      border-radius: 9px;
      background: linear-gradient(155deg, #2d261d, #1c1813);
      color: var(--warm);
      font: 700 13px var(--mono);
      text-decoration: none;
      box-shadow: inset 0 1px 0 rgba(255,255,255,.08);
    }
    h1 { font-size: clamp(16px, 1.5vw, 20px); font-weight: 680; letter-spacing: -.025em; margin: 1px 0 0; }
    .site-links { display: flex; gap: 11px; align-items: center; font-size: 11px; flex-wrap: wrap; }
    .site-links a { color: var(--muted); text-decoration: none; }
    .site-links a:hover { color: var(--warm); text-decoration: underline; }
    .status-track { display: flex; flex-wrap: wrap; justify-content: end; gap: 7px; }
    .pill {
      display: inline-flex;
      align-items: center;
      gap: 6px;
      white-space: nowrap;
      padding: 5px 10px;
      min-height: 28px;
      border: 1px solid var(--line);
      border-radius: 999px;
      background: #142027;
      color: var(--muted);
      font: 500 10.5px var(--mono);
      box-shadow: inset 0 1px 0 rgba(255,255,255,.04);
    }
    .physics-pill { cursor: pointer; }
    .physics-pill:hover, .physics-pill:focus-visible { border-color: var(--mint); color: var(--ink); }
    .physics-pill[data-world="true"] { color: var(--mint); border-color: #5df2be66; }
    .world-kpis[hidden] { display: none; }
    .lamp { display: inline-block; width: 7px; height: 7px; border-radius: 50%; background: #d5a85f; }
    [data-live="true"] .lamp { background: var(--mint); box-shadow: 0 0 10px #5df2be99; }

    /* Desktop 3-Zone Command Workstation */
    .workspace {
      display: grid;
      grid-template-columns: 262px minmax(0, 1fr) 480px;
      height: calc(100dvh - 58px);
      min-height: 620px;
    }
    .workspace[data-hud-hidden="true"] {
      grid-template-columns: 262px minmax(0, 1fr) 0px;
    }
    @media (max-width: 1239px) and (min-width: 861px) {
      .workspace { grid-template-columns: 232px minmax(0, 1fr) 392px; }
      .workspace[data-hud-hidden="true"] { grid-template-columns: 232px minmax(0, 1fr) 0px; }
    }

    /* Left Rail */
    .rail {
      padding: 12px 13px;
      background: var(--surface);
      border-right: 1px solid var(--line);
      overflow-y: auto;
      scrollbar-width: thin;
    }
    .rail section + section { padding-top: 12px; margin-top: 12px; border-top: 1px solid var(--line); }
    h2 { margin: 0 0 7px; font-size: 12px; font-weight: 660; letter-spacing: -.01em; }
    .section-title { display: flex; align-items: baseline; justify-content: space-between; margin-bottom: 7px; }
    .section-title h2 { margin: 0; }
    .fleet { display: grid; gap: 6px; }
    .robot-row { display: grid; grid-template-columns: minmax(0, 1fr) auto; gap: 4px; align-items: stretch; }
    .robot {
      display: grid;
      grid-template-columns: 28px minmax(0, 1fr) auto;
      align-items: center;
      gap: 8px;
      width: 100%;
      text-align: left;
      padding: 7px 9px;
      background: #152128;
      min-height: 44px;
      border-left: 3px solid transparent;
    }
    .robot[aria-pressed="true"] {
      border-color: var(--robot);
      border-left-width: 3px;
      background: #1d2d35;
      box-shadow: 0 4px 14px rgba(0,0,0,.3), inset 0 1px 0 rgba(255,255,255,.06);
    }
    .robot-remove { min-height: 44px; padding: 0 10px; font: 600 13px var(--mono); color: var(--muted); }
    .robot-icon {
      display: grid;
      place-items: center;
      width: 28px;
      height: 28px;
      border: 1px solid var(--robot);
      color: var(--robot);
      border-radius: 6px;
      font: 700 9.5px var(--mono);
      background: #0d161b;
    }
    .robot-name { display: block; font-size: 11.5px; font-weight: 670; line-height: 1.2; }
    .robot-drive { display: block; color: var(--muted); font-size: 9.5px; margin-top: 2px; }
    .robot-speed { font: 600 10.5px var(--mono); color: var(--muted); }
    .catalog { display: grid; gap: 6px; }
    .catalog select { width: 100%; padding: 0 8px; font-size: 11.5px; min-height: 36px; }
    .btn-row { display: grid; grid-template-columns: 1fr 1fr; gap: 6px; }
    .btn-row button { font-size: 11px; padding: 0 8px; font-weight: 620; min-height: 36px; }
    .btn-accent { background: #18342f; border-color: #3d8774; color: #bbf9e4; }
    .goals { display: grid; gap: 6px; }
    .goals select, .goals button { width: 100%; padding: 0 9px; font-size: 11.5px; min-height: 36px; }
    .goals button { background: #3b2f21; border-color: #826643; color: #ffdeae; font-weight: 660; }
    .scenario-grid { display: grid; grid-template-columns: 1fr 1fr; gap: 6px; }
    .scenario-grid button { min-height: 34px; padding: 0 6px; font: 600 10px var(--mono); background: #16232b; }
    .scenario-grid button[aria-pressed="true"] { border-color: var(--mint); background: #15332b; color: var(--mint); }
    .meal-service select, .meal-service button { font-family: inherit; font-size: 12px; min-height: 34px; }
    .meal-service select { width: 100%; margin: 3px 0 7px; }
    .meal-service progress { accent-color: var(--mint); width: 100%; height: 5px; }
    .meal-service dl { margin: 6px 0; font-size: 11px; }
    .meal-service dd { margin: 0 0 5px; color: var(--mint); }
    #meal-study { margin-top: 8px; border-bottom: 1px solid var(--line); }
    #meal-ranges dd span { display: inline-block; max-width: 100%; }
    .meal-service p, .meal-service summary, .meal-service label { font-size: 12px; }
    .meal-service p { margin: 5px 0; }
    .meal-service summary { cursor: pointer; }
    .hazards { display: grid; gap: 6px; }
    .hazards button {
      display: flex;
      align-items: center;
      justify-content: space-between;
      width: 100%;
      gap: 6px;
      padding: 6px 9px;
      font-size: 11px;
      min-height: 36px;
    }
    .hazards button[aria-pressed="true"] { background: #3f2722; border-color: #aa624a; color: #ffd7c0; }
    .switch { width: 24px; height: 12px; border-radius: 20px; background: #435359; padding: 2px; flex: none; }
    .switch::before { content: ""; display: block; width: 8px; height: 8px; border-radius: 50%; background: #ced8d9; transition: transform 120ms ease; }
    [aria-pressed="true"] .switch { background: #b45339; }
    [aria-pressed="true"] .switch::before { transform: translateX(12px); background: #ffe8db; }

    /* Center 3D Stage — Unobstructed on Desktop */
    .stage { position: relative; isolation: isolate; overflow: hidden; min-height: 0; background: #141f27; }
    #viewport, #viewport canvas { position: absolute; inset: 0; width: 100%; height: 100%; display: block; }
    #viewport canvas { touch-action: none; }
    .stage-bar {
      position: absolute;
      top: 10px;
      left: 12px;
      right: 12px;
      display: flex;
      justify-content: space-between;
      align-items: flex-start;
      gap: 8px;
      pointer-events: none;
      z-index: 2;
    }
    .view-controls { display: flex; flex-wrap: wrap; justify-content: end; gap: 5px; }
    .view-controls button {
      pointer-events: auto;
      padding: 0 10px;
      min-height: 32px;
      font: 500 10.5px var(--mono);
      background: rgba(14, 23, 29, 0.9);
      border-color: #364b54;
      -webkit-backdrop-filter: blur(8px);
      backdrop-filter: blur(8px);
    }
    .view-controls button[aria-pressed="true"] { color: var(--warm); border-color: #93764d; background: #26221ae6; }
    .view-info {
      background: rgba(14, 23, 29, 0.88);
      padding: 7px 11px;
      border-radius: 7px;
      border: 1px solid var(--line);
      -webkit-backdrop-filter: blur(8px);
      backdrop-filter: blur(8px);
    }
    .view-info strong { font-size: 11.5px; }
    .view-info .eyebrow { margin-top: 2px; }
    .overlay[hidden] { display: none !important; }
    #route-key {
      position: absolute;
      left: 12px;
      bottom: 12px;
      padding: 6px 10px;
      border-radius: 6px;
      border: 1px solid var(--line);
      background: rgba(13, 21, 27, 0.86);
      -webkit-backdrop-filter: blur(8px);
      backdrop-filter: blur(8px);
      font: 10px var(--mono);
      color: var(--muted);
      pointer-events: none;
      z-index: 2;
    }
    #route-key i { font-style: normal; margin-left: 7px; font-weight: 700; }
    #fleet-pins { position: absolute; inset: 0; pointer-events: none; z-index: 1; }
    .pin-chip {
      position: absolute;
      pointer-events: auto;
      transform: translate(-50%, -100%);
      background: #0d161ce8;
      border: 1px solid var(--pin, var(--line));
      border-radius: 6px;
      padding: 3px 7px;
      min-height: 22px;
      font: 620 10px var(--mono);
      color: var(--pin, var(--ink));
      white-space: nowrap;
      box-shadow: 0 4px 14px #0008;
    }
    .pin-chip[data-focal="true"] { background: #182730f7; border-width: 1.5px; font-weight: 700; z-index: 2; }
    .pin-chip:not([data-focal="true"]) { opacity: .84; }
    .pin-chip::after { content: ""; position: absolute; top: 100%; left: 50%; height: 8px; width: 1px; background: var(--pin, var(--warm)); }

    @keyframes flowPulse {
      0%, 100% { opacity: .65; }
      50% { opacity: 1; }
    }

    /* Right Closed-Loop Causal Workbench (Desktop High-Resolution Showcase) */
    .pipeline-dock {
      display: flex;
      flex-direction: column;
      gap: 10px;
      padding: 12px 14px 16px;
      background: linear-gradient(180deg, #0f181f 0%, #0b1217 100%);
      border-left: 1px solid var(--line);
      overflow-y: auto;
      overflow-x: hidden;
      min-height: 0;
      scrollbar-width: thin;
    }
    .pipeline-dock[hidden] { display: none !important; }

    .card {
      background: var(--panel);
      border: 1px solid var(--line);
      border-radius: 10px;
      padding: 11px 12px;
      min-width: 0;
      box-shadow: 0 8px 24px rgba(0,0,0,.35), inset 0 1px 0 rgba(255,255,255,.05);
    }
    .card-head { display: flex; justify-content: space-between; align-items: center; gap: 8px; margin-bottom: 8px; }
    .card-head strong { font-size: 12.5px; font-weight: 680; letter-spacing: -.01em; color: var(--ink); }
    .card-head button { min-height: 28px; padding: 0 9px; font: 600 10px var(--mono); }
    .card-head button[aria-pressed="true"] { border-color: var(--mint); color: var(--mint); background: #153129; }
    .flow-tag { color: var(--mint); font: 600 10px var(--mono); }

    /* Causal Connectors */
    .pipe-link {
      display: flex;
      align-items: center;
      justify-content: space-between;
      gap: 8px;
      padding: 5px 10px;
      border-radius: 7px;
      background: #102124;
      border: 1px solid #264d47;
      color: var(--mint);
      font: 600 10px var(--mono);
      animation: flowPulse 1.6s ease-in-out infinite;
    }
    .pipe-tag {
      background: #16322d;
      border: 1px solid #357d6c;
      color: #a7fae0;
      border-radius: 5px;
      padding: 2px 7px;
      font: 650 10px var(--mono);
      white-space: nowrap;
    }
    .pipe-arrow { color: var(--warm); font-weight: 700; letter-spacing: .04em; }

    /* 1. Large Eye Camera Module */
    .vision-split {
      display: grid;
      grid-template-columns: minmax(156px, 212px) minmax(0, 1fr);
      gap: 11px;
      align-items: stretch;
    }
    .screen {
      position: relative;
      display: grid;
      align-self: start;
      width: 100%;
      max-width: 100%;
      min-width: 0;
      aspect-ratio: 1;
      border: 1px solid #344a55;
      border-radius: 7px;
      overflow: hidden;
      background: #091015;
    }
    #fpv-canvas { grid-area: 1 / 1; width: 100%; height: 100%; min-width: 0; min-height: 0; display: block; }
    .screen-id {
      position: absolute;
      bottom: 6px;
      left: 6px;
      background: #0d161ce8;
      padding: 3px 6px;
      font-size: 9.5px;
      border-radius: 4px;
      border: 1px solid #334952;
    }
    .reticle { pointer-events: none; position: absolute; inset: 40% 40%; display: grid; place-items: center; }
    .reticle::before, .reticle::after { content: ""; grid-area: 1 / 1; background: #fff9; box-shadow: 0 0 4px #111b; }
    .reticle::before { width: 14px; height: 1.5px; }
    .reticle::after { width: 1.5px; height: 14px; }
    .vision-meta {
      min-width: 0;
      display: flex;
      flex-direction: column;
      justify-content: space-between;
      gap: 8px;
      padding: 8px 10px;
      border-radius: 7px;
      background: #0c1419;
      border: 1px solid #22333b;
    }
    .vision-desc { margin: 0; font-size: 11px; line-height: 1.4; color: var(--muted); }
    .vision-kv { display: grid; gap: 5px; font: 10.5px var(--mono); }
    .vision-kv div { display: flex; justify-content: space-between; gap: 6px; border-top: 1px solid #1d2c33; padding-top: 4px; }
    .vision-kv span { color: var(--dim); }
    .vision-kv b { color: var(--ink); font-weight: 600; }
    .monitor-footer {
      margin-top: 8px;
      display: flex;
      justify-content: space-between;
      gap: 6px;
      color: var(--muted);
      font: 500 10.5px var(--mono);
    }
    #fpv-status { display: flex; align-items: center; gap: 5px; }

    /* 2. Large BADAS World Model Module */
    .wm-grid { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 10px; }
    .wm-box { display: grid; gap: 5px; min-width: 0; }
    .wm-box canvas {
      width: 100%;
      max-width: 100%;
      aspect-ratio: 1;
      border: 1px solid #2b3f48;
      border-radius: 7px;
      background: #081014;
      display: block;
    }
    #wm-spark-canvas {
      width: 100%;
      height: 40px;
      margin-top: 8px;
      border: 1px solid #243740;
      border-radius: 6px;
      background: #081014;
      display: block;
    }
    .wm-modes-list {
      display: grid;
      grid-template-columns: repeat(3, minmax(0, 1fr));
      gap: 5px;
      margin-top: 7px;
    }
    .wm-mode-pill {
      padding: 4px 6px;
      border-radius: 5px;
      background: #0e181d;
      border: 1px solid #24363e;
      font: 9.5px/1.25 var(--mono);
      color: var(--muted);
      display: flex;
      justify-content: space-between;
      align-items: center;
      gap: 4px;
    }
    .wm-mode-pill[data-chosen="true"] {
      border-color: var(--mint);
      background: #132d27;
      color: var(--mint);
      font-weight: 700;
    }
    .wm-mode-pill[data-lawful="false"] { border-color: #7e332d; color: #ff9c94; }
    .wm-stats { display: grid; grid-template-columns: repeat(3, 1fr); gap: 8px; margin-top: 8px; }
    .wm-stat-box {
      padding: 6px 8px;
      border-radius: 6px;
      background: #0c151a;
      border: 1px solid #22333b;
      font: 10px/1.3 var(--mono);
    }
    .wm-stat-box span { color: var(--dim); display: block; font-size: 9.5px; }
    .wm-stat-box b { color: var(--ink); font-weight: 680; font-size: 13px; margin-top: 2px; display: block; }
    #wm-mode-detail { margin: 7px 0 0; color: var(--mint); font: 10.5px/1.4 var(--mono); }
    #checkpoint-status, #model-guide { margin: 0 0 8px; color: var(--muted); font-size: 11.5px; line-height: 1.45; }
    .checkpoint-actions { display: flex; flex-wrap: wrap; gap: 6px; margin-bottom: 8px; }
    .checkpoint-actions:not(:has(button:not([hidden]))) { display: none; }
    .checkpoint-actions button { padding: 0 11px; font: 600 11px var(--mono); }
    #checkpoint-retry { background: #18342f; border-color: #3d8774; color: #bbf9e4; }

    /* Dedicated Causal Bridge Card: World Model -> SE(3) Control Transform */
    .bridge-card {
      background: linear-gradient(135deg, #101e23 0%, #14222b 100%);
      border-color: #2f5759;
    }
    .bridge-chain {
      display: grid;
      grid-template-columns: repeat(3, minmax(0, 1fr));
      gap: 6px;
      margin-top: 6px;
    }
    .bridge-step {
      padding: 6px 8px;
      border-radius: 6px;
      background: #0b1419;
      border: 1px solid #253d46;
      font: 10px/1.3 var(--mono);
    }
    .bridge-step span { display: block; color: var(--dim); font-size: 9px; text-transform: uppercase; letter-spacing: .06em; }
    .bridge-step strong { display: block; color: var(--warm); font-size: 11.5px; margin-top: 2px; }
    .bridge-step[data-active="true"] strong { color: var(--mint); }
    .bridge-formula { margin: 7px 0 0; color: var(--muted); font: 10px/1.35 var(--mono); overflow-wrap: anywhere; }

    /* 3 & 4. Large SE(3) Lie Group Control + FrankenSim Contact Mechanics */
    .dual-canvas-row {
      display: grid;
      grid-template-columns: repeat(2, minmax(0, 1fr));
      gap: 10px;
      margin-bottom: 10px;
    }
    .lie-diagram-wrap { display: grid; gap: 5px; min-width: 0; }
    #lie-diagram-canvas, #friction-cone-canvas {
      width: 100%;
      max-width: 100%;
      aspect-ratio: 1.18;
      border: 1px solid #2b3f48;
      border-radius: 7px;
      background: #081014;
      display: block;
    }
    .telemetry-head { display: flex; justify-content: space-between; align-items: baseline; gap: 8px; }
    .telemetry-head h2 { margin: 0; font-size: 13px; }
    #mission { margin: 2px 0 9px; font-size: 11px; }
    .kpi-grid { display: grid; grid-template-columns: repeat(4, minmax(0, 1fr)); gap: 6px; margin: 0 0 9px; }
    .kpi-card {
      padding: 6px 7px;
      border-radius: 6px;
      background: #0c1419;
      border: 1px solid #22333b;
    }
    .kpi-grid dt { color: var(--dim); font: 9.5px var(--mono); }
    .kpi-grid dd { margin: 2px 0 0; font: 680 14px var(--mono); color: var(--ink); }
    .meters { display: grid; gap: 6px; padding: 8px 0; border-top: 1px solid var(--line); border-bottom: 1px solid var(--line); }
    .meter-row { display: grid; grid-template-columns: 106px minmax(0, 1fr) 108px; align-items: center; gap: 8px; font: 10px var(--mono); }
    .meter-label { color: var(--muted); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
    .meter-track { height: 7px; background: #19262d; border-radius: 4px; overflow: hidden; }
    .meter-fill { height: 100%; background: var(--mint); transition: width .08s linear; }
    .meter-val { text-align: right; color: var(--ink); min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    .corner-strip {
      display: grid;
      grid-template-columns: repeat(4, minmax(0, 1fr));
      gap: 5px;
      margin-top: 8px;
    }
    .corner-cell {
      padding: 4px 6px;
      border-radius: 5px;
      background: #0b1419;
      border: 1px solid #22333b;
      font: 9.5px/1.25 var(--mono);
      color: var(--muted);
    }
    .corner-cell b { display: block; color: var(--ink); font-size: 10.5px; }
    .corner-strip[hidden] { display: none; }
    #self-contact > :first-child { grid-column: span 2; overflow-wrap: anywhere; }
    .act-head {
      display: flex;
      justify-content: space-between;
      align-items: center;
      margin-top: 8px;
      font: 9.5px var(--mono);
      color: var(--muted);
      letter-spacing: 0.04em;
      text-transform: uppercase;
    }
    .act-head #actuator-heading { color: var(--mint); text-transform: none; }
    .actuators-grid { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 5px 12px; margin-top: 4px; }
    .act-item { display: grid; grid-template-columns: minmax(0, 1fr) 52px 58px; align-items: center; gap: 5px; font: 9.5px var(--mono); }
    .act-name { color: var(--muted); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    .act-bar { position: relative; height: 6px; background: #18252c; border-radius: 3px; overflow: hidden; }
    .act-bar::after { content: ""; position: absolute; left: 50%; top: 0; bottom: 0; width: 1px; background: #465b63; }
    .act-fill { position: absolute; top: 0; bottom: 0; background: var(--warm); }
    .act-val { text-align: right; color: var(--warm); }
    .telemetry-footer {
      display: flex;
      flex-wrap: wrap;
      gap: 6px 12px;
      margin-top: 9px;
      padding-top: 7px;
      border-top: 1px solid #1e2d35;
      color: var(--dim);
      font: 10px var(--mono);
    }
    .telemetry-footer strong { color: var(--ink); font-weight: 600; }

    #stage-message {
      position: absolute;
      top: 44%;
      left: 50%;
      transform: translate(-50%, -50%);
      width: min(85%, 390px);
      overflow-wrap: anywhere;
      margin: 0;
      padding: 12px 16px;
      background: #121d23f2;
      border: 1px solid #526771;
      border-radius: 8px;
      color: var(--ink);
      font-size: 13px;
      text-align: center;
      z-index: 3;
    }
    #stage-message a { display: inline-block; color: var(--warm); padding: 12px 8px 4px; }
    #notice { margin: 8px 0 0; color: var(--warm); font-size: 10.5px; line-height: 1.35; overflow-wrap: anywhere; }

    /* Hi-Res Desktop Bento Workbench (>= 1360px): All 4 causal modules visible above the fold */
    @media (min-width: 1360px) {
      .workspace { grid-template-columns: 242px minmax(380px, 1fr) minmax(650px, 46vw); }
      .workspace[data-hud-hidden="true"] { grid-template-columns: 242px minmax(0, 1fr) 0px; }
      .pipeline-dock {
        display: grid;
        grid-template-columns: minmax(0, 1.08fr) minmax(0, 0.92fr);
        align-content: start;
        gap: 8px;
        padding: 9px 11px 11px;
      }
      .card { padding: 9px 10px; }
      .card-head { margin-bottom: 6px; }
      #pipe-vision-to-wm, #pipe-wm-to-lie { display: none; }
      #monitor { grid-column: 1; grid-row: 1; display: flex; flex-direction: column; justify-content: space-between; }
      #causal-bridge-card { grid-column: 2; grid-row: 1; display: flex; flex-direction: column; justify-content: space-between; }
      #wm-panel { grid-column: 1 / -1; grid-row: 2; }
      #telemetry { grid-column: 1 / -1; grid-row: 3; }
      .vision-split { grid-template-columns: 144px minmax(0, 1fr); gap: 9px; }
      .vision-desc { font-size: 10px; line-height: 1.3; }
      .vision-meta { padding: 7px 8px; gap: 5px; }
      .bridge-chain { grid-template-columns: 1fr; gap: 4px; margin-top: 2px; }
      .bridge-step { padding: 5px 8px; display: flex; justify-content: space-between; align-items: baseline; gap: 6px; }
      .bridge-step strong { margin-top: 0; font-size: 11px; text-align: right; }
      .bridge-formula { margin-top: 5px; font-size: 9.5px; }
      .wm-bento-row { display: grid; grid-template-columns: minmax(0, 1.1fr) minmax(0, 0.9fr); gap: 10px; align-items: start; }
      .wm-bento-side { display: grid; gap: 6px; min-width: 0; }
      .wm-modes-list { grid-template-columns: repeat(2, minmax(0, 1fr)); margin-top: 0; gap: 4px; }
      #wm-spark-canvas { height: 34px; margin-top: 0; }
      .wm-stats { margin-top: 0; gap: 6px; }
      .wm-stat-box { padding: 5px 7px; }
      .wm-stat-box b { font-size: 12px; }
      .telem-bento-row { display: grid; grid-template-columns: minmax(0, 0.94fr) minmax(0, 1.06fr); gap: 10px; align-items: start; }
      .dual-canvas-row { margin-bottom: 0; gap: 8px; }
      .telem-stats-col { min-width: 0; }
      #mission { margin: 1px 0 6px; font-size: 10.5px; }
      .kpi-grid { gap: 5px; margin-bottom: 6px; }
      .kpi-card { padding: 4px 6px; }
      .kpi-grid dd { font-size: 12.5px; }
      .meters { padding: 5px 0; gap: 4px; }
      .meter-row { grid-template-columns: 92px minmax(0, 1fr) 92px; }
      .corner-strip { margin-top: 6px; gap: 4px; }
      .act-head { margin-top: 6px; }
      .actuators-grid { gap: 4px 8px; }
      .telemetry-footer { margin-top: 6px; padding-top: 5px; }
    }
    @media (min-width: 1760px) {
      .workspace { grid-template-columns: 274px minmax(480px, 1fr) clamp(760px, 44vw, 880px); }
      .workspace[data-hud-hidden="true"] { grid-template-columns: 274px minmax(0, 1fr) 0px; }
      .vision-split { grid-template-columns: 184px minmax(0, 1fr); gap: 11px; }
    }

    /* Mobile Segmented Tab Bar (hidden on Desktop > 860px) */
    .mobile-tabs { display: none; }

    /* Purpose-Built Mobile Layout (<= 860px): Live 3D Top + Segmented 44px Tabbed Bottom Deck */
    @media (max-width: 860px) {
      html { scroll-padding-top: calc(56px + env(safe-area-inset-top, 0px)); }
      .top {
        position: relative;
        min-height: 50px;
        padding: max(6px, env(safe-area-inset-top)) max(12px, env(safe-area-inset-right)) 6px max(12px, env(safe-area-inset-left));
        gap: 8px;
      }
      .mark { width: 32px; height: 32px; font-size: 12px; }
      .site-links { display: none; }
      h1 { font-size: 16px; }
      .pill { padding: 4px 8px; min-height: 24px; font-size: 9.5px; }
      #renderer-badge { display: none; }
      .physics-pill .wide-only { display: none; }

      .workspace {
        display: grid;
        grid-template-columns: 1fr;
        grid-template-rows: clamp(275px, 44dvh, 390px) 48px auto;
        height: auto;
        min-height: calc(100dvh - 50px);
      }
      .workspace[data-hud-hidden="true"] {
        grid-template-columns: 1fr;
        grid-template-rows: 78dvh 48px auto;
      }
      .stage { grid-row: 1; grid-column: 1; min-height: 275px; }
      .stage-bar { top: 8px; left: 8px; right: 8px; flex-direction: column; align-items: stretch; gap: 6px; }
      .view-info { display: none; }
      .view-controls {
        flex-wrap: nowrap;
        justify-content: flex-start;
        overflow-x: auto;
        scrollbar-width: none;
        padding-bottom: 2px;
        gap: 6px;
      }
      .view-controls button {
        flex: none;
        min-height: 38px;
        padding: 0 12px;
        font-size: 11px;
        border-radius: 999px;
      }
      #route-key { display: none; }

      .mobile-tabs {
        grid-row: 2;
        grid-column: 1;
        position: sticky;
        top: 0;
        z-index: 15;
        display: grid;
        grid-template-columns: repeat(4, 1fr);
        gap: 4px;
        padding: max(4px, env(safe-area-inset-top)) max(8px, env(safe-area-inset-right)) 4px max(8px, env(safe-area-inset-left));
        background: #0e161c;
        border-top: 1px solid var(--line);
        border-bottom: 1px solid var(--line);
      }
      .mobile-tabs button {
        min-height: 40px;
        border-radius: 7px;
        padding: 0 4px;
        font: 620 11px var(--mono);
        color: var(--muted);
        background: #142027;
        white-space: nowrap;
      }
      .mobile-tabs button[aria-selected="true"] {
        background: #1b3630;
        border-color: var(--mint);
        color: var(--mint);
      }

      .pipeline-dock, .rail {
        grid-row: 3;
        grid-column: 1;
        border: 0;
        overflow: visible;
        padding: 10px max(10px, env(safe-area-inset-right)) calc(96px + env(safe-area-inset-bottom, 0px)) max(10px, env(safe-area-inset-left));
      }

      /* Strictly show ONLY the selected mobile tab section */
      .workspace[data-mobile-tab="vision"] .rail { display: none; }
      .workspace[data-mobile-tab="vision"] #causal-bridge-card,
      .workspace[data-mobile-tab="vision"] #pipe-wm-to-lie,
      .workspace[data-mobile-tab="vision"] #telemetry { display: none; }

      .workspace[data-mobile-tab="control"] .rail { display: none; }
      .workspace[data-mobile-tab="control"] #monitor,
      .workspace[data-mobile-tab="control"] #pipe-vision-to-wm,
      .workspace[data-mobile-tab="control"] #wm-panel { display: none; }

      .workspace[data-mobile-tab="fleet"] .pipeline-dock { display: none; }
      .workspace[data-mobile-tab="fleet"] .rail-scenarios,
      .workspace[data-mobile-tab="fleet"] .rail-hazards { display: none; }

      .workspace[data-mobile-tab="scenarios"] .pipeline-dock { display: none; }
      .workspace[data-mobile-tab="scenarios"] .rail-fleet,
      .workspace[data-mobile-tab="scenarios"] .rail-catalog,
      .workspace[data-mobile-tab="scenarios"] .rail-dispatch { display: none; }

      .vision-split { grid-template-columns: 140px minmax(0, 1fr); gap: 9px; align-items: start; }
      .vision-desc { font-size: 10px; line-height: 1.32; }
      .vision-kv { font-size: 9.5px; }
      .wm-modes-list { grid-template-columns: repeat(2, 1fr); }
      .bridge-chain { grid-template-columns: 1fr; }
      .kpi-grid { grid-template-columns: repeat(2, 1fr); }
      .meter-row { grid-template-columns: 82px minmax(0, 1fr) minmax(0, 132px); }
      .meter-val { white-space: normal; overflow-wrap: anywhere; line-height: 1.25; }
      .telemetry-head { flex-wrap: wrap; }
      .corner-strip { grid-template-columns: repeat(2, 1fr); }
      .actuators-grid { grid-template-columns: 1fr; }
      .fleet { grid-template-columns: 1fr; }
      .robot, .robot-remove, .catalog select, .btn-row button, .goals select, .goals button, .hazards button, .scenario-grid button, .checkpoint-actions button {
        min-height: 44px;
      }
    }
  </style>
</head>
<body>
  <header class="top">
    <div class="identity">
      <a class="mark" href="/" aria-label="FrankenRobotics home">FR</a>
      <div>
        <div class="site-links">
          <a href="/">Overview</a>
          <a href="/plan/">Plan</a>
          <a href="/search/">Search</a>
          <a href="${escape(repo)}">GitHub</a>
          <a href="${escape(repo)}/blob/main/web/README.md#run-the-kitchen-with-badas">Kitchen controls</a>
        </div>
        <h1>Commissary Kitchen</h1>
      </div>
    </div>
    <div class="status-track">
      <span class="pill" id="connection" data-live="false"><i class="lamp" aria-hidden="true"></i><span id="connection-text">Awaiting simulation</span></span>
      <button class="pill physics-pill" id="physics-mode" type="button" data-world="true">FrankenSim starting</button>
      <span class="pill" id="renderer-badge">Initializing renderer</span>
    </div>
  </header>
  <main class="workspace" id="workspace" data-mobile-tab="vision" data-hud-hidden="false">
    <aside class="rail" aria-label="Fleet controls">
      <section class="meal-service" id="meal-service" aria-label="Family-style catering">
        <div class="section-title"><h2>Family-style service</h2><span class="eyebrow">25 guests</span></div>
        <label for="meal-menu">Menu</label>
        <select id="meal-menu"><option value="minestrone">Minestrone with macaroni</option><option value="soup-and-broccoli">Minestrone and lemon broccoli</option></select>
        <label for="meal-crew">Crew</label>
        <select id="meal-crew">
          <option value="hybrid">Cooks + Optimus, G1 and arm-dog</option>
          <option value="optimus-dog">Cooks + Optimus and arm-dog</option>
          <option value="human">Cooks only</option>
          <option value="one-cook">One cook only</option>
          <option value="one-cook-supply">One cook + Optimus and arm-dog on supply duty</option>
          <option value="one-cook-supply-g1">One cook + Optimus on trays and hot pasta, arm-dog on supplies, G1 on pot fillers</option>
          <option value="one-cook-dog">One cook + arm-dog on supply duty</option>
          <option value="one-cook-g1">One cook + G1 on the pot fillers</option>
          <option value="one-cook-mobile">One cook + mobile arm on pasta water</option>
          <option value="prep-relief">Line cook + prep cook through raw prep</option>
          <option value="prep-relief-supply">Line cook + prep cook through raw prep, Optimus and arm-dog on supply</option>
        </select>
        <label for="meal-opening">Starting inventory</label>
        <select id="meal-opening"><option value="storage">Raw ingredients in storage</option><option value="pass">Cooked pans at the pass</option></select>
        <label for="meal-station-view">Station camera</label>
        <select id="meal-station-view" disabled><option value="">Choose a station</option>${Object.entries(stationNames).map(([id, name]) => `<option value="${id}">${name}</option>`).join("")}</select>
        <div class="btn-row"><button id="meal-start" type="button" disabled>Start service</button>
          <button id="meal-heat" type="button" disabled>Advance cooking</button>
          <button id="meal-view" type="button" aria-pressed="false" disabled>View serving pass</button></div>
        <p id="meal-status" role="status">Preparing the kitchen</p>
        <progress id="meal-progress" aria-label="Completed recipe steps"></progress>
        <dl id="meal-crew-comparison" aria-label="Simulated completion times from raw storage" hidden>
          <dt>Latest step completed by both crews</dt>
          <dd><strong id="meal-shared-step"></strong><br><span id="meal-crew-times"></span></dd>
        </dl>
        <details><summary>Stations, temperatures and labour</summary>
          <div id="meal-readings">
            <div id="meal-study" hidden>
              <label for="meal-variation">Compare recorded shifts by</label>
              <select id="meal-variation">
                <option value="labour">Labour time and step rate</option>
                <option value="timing">Start timing and step rate</option>
              </select>
              <dl id="meal-ranges"></dl>
            </div>
            <dl id="meal-live"></dl>
          </div>
          <a href="https://fns-prod.azureedge.us/sites/default/files/resource-files/Minestrone%20Soup%20As%20Vegetable%2025%20Servings.pdf" target="_blank" rel="noreferrer">USDA minestrone</a> · <a href="https://web.archive.org/web/20240629030310id_/https://education.ohio.gov/getattachment/Topics/Other-Resources/Food-and-Nutrition/Resources-and-Tools-for-Food-and-Nutrition/Menus-that-Move/ES_Spring_Recipes.pdf.aspx#page=25" target="_blank" rel="noreferrer">Ohio lemon broccoli</a>
        </details>
      </section>
      <section class="rail-fleet">
        <div class="section-title"><h2>Active fleet</h2><span class="eyebrow" id="fleet-count">0 / 8</span></div>
        <div class="fleet" id="fleet" aria-label="Select focal robot"></div>
        <p class="eyebrow" style="margin-top:7px">Click any robot in 3D to inspect</p>
      </section>
      <section class="rail-catalog">
        <div class="section-title"><h2>Robot catalog</h2><span class="eyebrow">Swap / Spawn</span></div>
        <div class="catalog">
          <select id="archetype-select" aria-label="Choose robot archetype"></select>
          <div class="btn-row">
            <button id="swap-archetype" type="button" class="btn-accent" disabled>Swap body</button>
            <button id="add-robot" type="button" disabled>+ Add to kitchen</button>
          </div>
        </div>
      </section>
      <section class="rail-dispatch">
        <h2>Dispatch to waypoint</h2>
        <form class="goals" id="goal-form">
          <select id="waypoint" aria-label="Destination waypoint" disabled></select>
          <button id="send-goal" type="submit" disabled>Dispatch robot</button>
          <button id="return-service" type="button" hidden>Return to meal service</button>
        </form>
      </section>
      <section class="rail-scenarios">
        <h2>Physics scenarios</h2>
        <div class="scenario-grid" id="scenarios">
          <button type="button" data-scenario="shift" aria-pressed="true">Shift Patrol</button>
          <button type="button" data-scenario="squeeze" aria-pressed="false">Traffic Squeeze</button>
          <button type="button" data-scenario="wet_skid" aria-pressed="false">Wet Skid</button>
          <button type="button" data-scenario="blocked_aisle" aria-pressed="false">Blocked Aisle</button>
        </div>
      </section>
      <section class="rail-hazards">
        <h2>Hazards &amp; friction</h2>
        <div class="hazards">
          <button type="button" data-hazard="speedrack_aisle" aria-pressed="false" disabled>Speed rack in aisle <i class="switch" aria-hidden="true"></i></button>
          <button type="button" data-hazard="combi_door" aria-pressed="false" disabled>Combi oven door <i class="switch" aria-hidden="true"></i></button>
          <button type="button" data-hazard="walkin_door" aria-pressed="false" disabled>Walk-in cooler door <i class="switch" aria-hidden="true"></i></button>
          <button type="button" data-hazard="wet_floor" aria-pressed="false" disabled>Wet floor spill (µ=0.14) <i class="switch" aria-hidden="true"></i></button>
        </div>
      </section>
      <p id="notice" role="status" hidden></p>
    </aside>

    <section class="stage" aria-label="Kitchen simulation">
      <div id="viewport"></div>
      <div class="stage-bar">
        <div class="view-info">
          <strong>Kitchen floor</strong>
          <p class="eyebrow mono" id="room-size">Commissary 3200</p>
        </div>
        <div class="view-controls">
          <button id="overview" type="button" aria-pressed="true" title="3/4 Studio Overview (O)">Overview</button>
          <button id="top-plan" type="button" aria-pressed="false" title="Top-Down Floor Plan (T)">Top Plan</button>
          <button id="track" type="button" aria-pressed="false" title="Follow Moving Robot Orbit (F)" disabled>Chase</button>
          <button id="inspect" type="button" aria-pressed="false" title="Close-up CAD & Actuator Inspect (C)" disabled>Inspect</button>
          <button id="eye-pov" type="button" aria-pressed="false" title="Ride Focal Robot Optical Eye (E)" disabled>Eye POV</button>
          <button id="speed-scale" type="button" title="Cycle Time Speed: 1x / 0.25x / 2x (M)">1× Speed</button>
          <button id="pause-sim" type="button" aria-pressed="false" title="Pause / Resume Physics (Space)">Pause</button>
          <button id="step-sim" type="button" title="Step Single Physics Frame (.)" hidden>+1 Tick</button>
          <button id="reset-sim" type="button" title="Reset Kitchen Simulation (R)">Reset</button>
          <button id="guides" type="button" aria-pressed="true" title="Toggle Overlays (G)">Guides</button>
          <button id="hide-hud" type="button" aria-pressed="false" title="Toggle Workbench (H)">Hide Panel</button>
        </div>
      </div>
      <div class="overlay" id="route-key">
        <span id="route-label">Camera · predicted paths · SE(3) twist · traction cone</span>
        <i style="color:#ff8f86">X</i><i style="color:#a6f3a8">Y</i><i style="color:#a9c9ff">Z</i>
      </div>
      <div class="overlay" id="fleet-pins"></div>
      <div id="stage-message">
        <span id="stage-status" role="status">Loading the 3D kitchen…</span><br>
        <a href="/kitchen/patrol/">Open live 2D patrol</a>
        <a href="/kitchen/">Retry 3D</a>
      </div>
    </section>

    <nav class="mobile-tabs" id="mobile-tabs" role="tablist" aria-label="Kitchen views">
      <button type="button" role="tab" data-tab="vision" aria-selected="true">1. Vision</button>
      <button type="button" role="tab" data-tab="control" aria-selected="false">2. SE(3)</button>
      <button type="button" role="tab" data-tab="fleet" aria-selected="false">3. Fleet</button>
      <button type="button" role="tab" data-tab="scenarios" aria-selected="false">4. Hazards</button>
    </nav>

    <aside class="pipeline-dock overlay" id="pipeline-dock" aria-label="Closed-loop Vision, BADAS, SE(3) Lie Control & FrankenSim Workbench">
      <section class="card monitor" id="monitor" aria-label="Selected robot’s onboard camera feed">
        <div class="card-head">
          <strong>1. Onboard Robot Vision</strong>
        </div>
        <div class="vision-split">
          <div class="screen">
            <canvas id="fpv-canvas" width="256" height="256" aria-label="First-person camera from the focal robot"></canvas>
            <span class="reticle" aria-hidden="true"></span>
            <span class="screen-id mono" id="fpv-robot">No camera</span>
          </div>
          <div class="vision-meta">
            <p class="vision-desc" id="vision-feed-description">Camera mounted on the selected robot.</p>
            <div class="vision-kv">
              <div><span>Resolution</span><b>256 × 256 RGB</b></div>
              <div><span>Optics FOV</span><b>76° pinhole</b></div>
              <div><span>Clip</span><b id="vision-window-tag">0 / 16</b></div>
              <div><span>Stream</span><b id="vision-fps-tag">—</b></div>
            </div>
          </div>
        </div>
        <div class="monitor-footer">
          <span id="fpv-status" data-live="false"><i class="lamp" aria-hidden="true"></i><span id="fpv-status-text">Awaiting pose</span></span>
          <span>Live Focal Eye</span>
        </div>
      </section>

      <div class="pipe-link" id="pipe-vision-to-wm" aria-hidden="true" title="Camera tensor flows into 16-frame spatiotemporal token arena">
        <span class="pipe-tag">16 RGB frames · 256 × 256</span>
        <span class="pipe-arrow">▼ INFER ▼</span>
      </div>

      <section class="card wm-panel" id="wm-panel" aria-labelledby="model-title">
        <div class="card-head">
          <strong id="model-title">2. BADAS 3.0 · awaiting checkpoint</strong>
          <span class="flow-tag" id="wm-ring-fill">Clip 0/16</span>
        </div>
        <p id="checkpoint-status" role="status">Starting the simulation. On phones the 4.11 GB model stays paused until you choose to load it.</p>
        <p id="model-guide">The camera preview works while BADAS is paused. After a WebGPU prediction, <strong>Applied</strong> shows which frame the controller used. <strong>Baseline</strong> means it used none.</p>
        <div class="checkpoint-actions">
          <button type="button" id="checkpoint-retry" hidden>Retry model loading</button>
          <button type="button" id="checkpoint-continue" hidden>Continue without BADAS</button>
        </div>
        <div class="wm-bento-row">
          <div class="wm-grid">
            <div class="wm-box">
              <span class="eyebrow" id="wm-feature-label">Pooled channel activations · RMS</span>
              <canvas id="wm-patch-canvas" width="240" height="240" aria-labelledby="wm-feature-label"></canvas>
            </div>
            <div class="wm-box">
              <span class="eyebrow" id="wm-trajectory-label">6 Trajectory modes (a, κ)</span>
              <canvas id="wm-traj-canvas" width="240" height="240" aria-labelledby="wm-trajectory-label"></canvas>
            </div>
          </div>
          <div class="wm-bento-side">
            <div class="wm-modes-list" id="wm-mode-bars" aria-label="Candidate rollout mode probabilities"></div>
            <p id="wm-mode-detail" hidden></p>
            <canvas id="wm-spark-canvas" width="480" height="48" aria-label="Latent surprise Δz over time"></canvas>
            <div class="wm-stats">
              <div class="wm-stat-box"><span>Collision Risk</span><b id="wm-risk-pct">—</b></div>
              <div class="wm-stat-box"><span>Steer Heading</span><b id="wm-steer-bias">—</b></div>
              <div class="wm-stat-box"><span>Latent ||z|| / Δz</span><b id="wm-latent-norm">—</b></div>
            </div>
          </div>
        </div>
      </section>

      <div class="pipe-link" id="pipe-wm-to-lie" aria-hidden="true" title="World model trajectory warps SE(3) reference frame">
        <span class="pipe-tag" id="pipe-steer-tag">Δy · v* → SE(3)</span>
        <span class="pipe-arrow">▼ CONTROL ▼</span>
      </div>

      <section class="card bridge-card" id="causal-bridge-card" aria-label="Causal World Model to SE(3) Lie Control Transform">
        <div class="card-head">
          <strong id="control-source-title">3. Vision → SE(3) control</strong>
          <span class="flow-tag" id="bridge-source-badge">Baseline</span>
        </div>
        <div class="bridge-chain">
          <div class="bridge-step" id="bridge-step-wm"><span>1. WM Proposal</span><strong id="bridge-wm-val">δ=0.0° · v*</strong></div>
          <div class="bridge-step" id="bridge-step-warp"><span>2. Ref Frame Shift</span><strong id="bridge-shift-val">Δy +0.0 mm</strong></div>
          <div class="bridge-step" id="bridge-step-lie"><span>3. Body Log Twist</span><strong id="bridge-xi-val">||log(gₑ)|| —</strong></div>
        </div>
        <p class="bridge-formula" id="bridge-formula">g_ref = g_wp · Exp(Δy_wm) → ξ_e = Log_SE(3)(g⁻¹ g_ref) → Ad_{g_e⁻¹} v_ff + K·ξ_e</p>
      </section>

      <section class="card telemetry" id="telemetry" aria-label="SE(3) Lie control and frankensim actuators">
        <div class="telemetry-head">
          <h2 id="focal-name">Focal robot</h2>
          <span class="flow-tag" id="focal-arch-meta">—</span>
        </div>
        <p id="mission" class="muted">Awaiting robot poses</p>
        <div class="telem-bento-row">
          <div class="dual-canvas-row">
            <div class="lie-diagram-wrap">
              <span class="eyebrow">4. SE(3) gₑ / g_ref Manifold</span>
              <canvas id="lie-diagram-canvas" width="260" height="220" aria-label="SE(3) Lie algebra twist and BADAS-warped target frame"></canvas>
            </div>
            <div class="lie-diagram-wrap">
              <span class="eyebrow">Coulomb Cone &amp; Split-<span style="text-transform:none">µ</span></span>
              <canvas id="friction-cone-canvas" width="260" height="220" aria-label="Coulomb traction cone limit versus active force"></canvas>
            </div>
          </div>
          <div class="telem-stats-col">
            <dl class="kpi-grid">
              <div class="kpi-card"><dt>Speed</dt><dd id="speed">—</dd></div>
              <div class="kpi-card" title="Collision shield force or % requested traction clipped by Coulomb saturation"><dt>Shield / Traction</dt><dd id="risk">—</dd></div>
              <div class="kpi-card" title="Clearance used by the safety shield before each step. It includes space reserved for moving racks and doors."><dt>Shield gap</dt><dd id="clearance">—</dd></div>
              <div class="kpi-card"><dt>||log(gₑ)||</dt><dd id="pose-error">—</dd></div>
            </dl>
            <dl class="kpi-grid world-kpis" id="world-kpis" hidden aria-label="This robot in FrankenSim's world">
              <div class="kpi-card" title="The largest contact force on this robot from anything but the floor, as FrankenSim finds it"><dt>World contact</dt><dd id="world-contact">—</dd></div>
              <div class="kpi-card" title="Time to reach a fixture box starting below 1 m or a robot with a live world reading, holding current velocity"><dt>Time to contact</dt><dd id="world-ttc">—</dd></div>
              <div class="kpi-card" title="Planar footprint gap to fixture boxes starting below 1 m and robots with live world readings"><dt>Footprint gap</dt><dd id="world-gap">—</dd></div>
              <div class="kpi-card" title="Contacts counted at every physics tick and footprint approaches sampled on redraw"><dt>Contacts · close</dt><dd id="world-tally">—</dd></div>
            </dl>
            <div class="meters">
              <div class="meter-row">
                <span class="meter-label" title="FROB-REF-212 bounded Cayley step">Cayley ‖ωh‖²</span>
                <div class="meter-track"><div class="meter-fill" id="cayley-bar-fill" style="width:0%"></div></div>
                <span class="meter-val" id="cayley-val">—</span>
              </div>
              <div class="meter-row">
                <span class="meter-label" title="Aggregate traction available to the planar body drive">Drive μFₙ</span>
                <div class="meter-track"><div class="meter-fill" id="friction-bar-fill" style="width:0%"></div></div>
                <span class="meter-val" id="friction-val">—</span>
              </div>
              <div class="meter-row">
                <span class="meter-label">Body twist ξ</span>
                <span class="mono" style="grid-column:2 / 4;text-align:right;color:var(--warm)" id="lie-twist-readout">—</span>
              </div>
            </div>
            <div class="corner-strip" id="corner-loads" aria-label="Planar drive model corner loads and floor friction">
              <div class="corner-cell"><span>Planar FL (µ / N)</span><b id="corner-fl">—</b></div>
              <div class="corner-cell"><span>Planar FR (µ / N)</span><b id="corner-fr">—</b></div>
              <div class="corner-cell"><span>Planar RL (µ / N)</span><b id="corner-rl">—</b></div>
              <div class="corner-cell"><span>Planar RR (µ / N)</span><b id="corner-rr">—</b></div>
            </div>
            <div class="corner-strip" id="sole-contacts" hidden aria-label="Shoe geometry at the floor" title="Signed distance from the lowest shoe surface to the floor. Stance travel accumulates the tangential motion of the lowest supporting shoe material within 3 mm of the floor. A partial stance is marked ≥.">
              <div class="corner-cell"><span>Left floor gap</span><b id="sole-left-gap">—</b></div>
              <div class="corner-cell"><span>Right floor gap</span><b id="sole-right-gap">—</b></div>
              <div class="corner-cell"><span>Left stance travel</span><b id="sole-left-travel">—</b></div>
              <div class="corner-cell"><span>Right stance travel</span><b id="sole-right-travel">—</b></div>
            </div>
            <div class="corner-strip" id="self-contact" hidden title="Of the robot's reported self-contact pairs, this pair has the smallest gap in the accepted pose. The trial gap was recorded during the last physics sweep. Negative values mean overlap.">
              <div class="corner-cell"><span>Self-contact pair</span><b id="self-contact-pair"></b></div>
              <div class="corner-cell"><span>Accepted gap</span><b id="self-contact-committed"></b></div>
              <div class="corner-cell"><span>Trial gap</span><b id="self-contact-trial"></b></div>
            </div>
            <div class="corner-strip" id="tray-grip" hidden aria-label="Selected robot's produce tray">
              <div class="corner-cell" title="Signed distance between each lining and the handle. Negative means compression, positive means an air gap."><span>Tray grip</span><b id="tray-pads"></b><span id="tray-pad-gaps"></span></div>
              <div class="corner-cell"><span>Loaded tray</span><b id="tray-weight"></b></div>
              <div class="corner-cell" title="Static gravity moment about the midpoint of the two fingertip contacts"><span>Gravity moment</span><b id="tray-moment"></b></div>
              <div class="corner-cell" title="Part of the gravity moment about the line joining the fingertips. The grip must resist this twist."><span>Twist about pinch</span><b id="tray-twist"></b></div>
            </div>
            <div class="act-head"><span>Drive effort</span><span id="actuator-heading">Body wrench</span></div>
            <div class="actuators-grid" id="actuator-bars" role="group" aria-label="Solved drive effort and actuator torque channels" title="Native solver drive forces & yaw moment or modeled joint torques"></div>
          </div>
        </div>
        <div class="telemetry-footer">
          <span>Solver <strong id="physics-engine">—</strong></span>
          <span>WM <strong id="world-model">—</strong></span>
          <span>Applied <strong id="applied-frame">Baseline</strong></span>
          <span>Lie target <strong id="target-shift">Baseline</strong></span>
          <span>Lat <strong id="latency">—</strong></span>
          <span>Chart <strong id="lie-chart">—</strong></span>
          <span>P <strong id="mech-power">—</strong></span>
          <span>Tick <strong id="tick">—</strong></span>
        </div>
      </section>
    </aside>
  </main>
  <script type="module" id="kitchen-module" src="${escape(o.appScript)}"></script>
</body>
</html>
`;
}
