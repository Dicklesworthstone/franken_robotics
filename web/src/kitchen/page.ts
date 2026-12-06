import { escape, host, origin, repo } from "../layout";

export function kitchenPage(o: { appScript: string; share: { src: string; wide?: string; alt: string } }) {
  const path = "/kitchen/";
  const full = "Commissary Kitchen · FrankenRobotics";
  const description =
    "Select a robot in a FrankenThreeD commissary kitchen, look through its eye camera, and inspect contact forces and SE(3) control. The local demo connects the camera to the BADAS 3.0 checkpoint.";

  return `<!doctype html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width, initial-scale=1, viewport-fit=cover">
  <meta name="theme-color" content="#11191f">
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
        "three": "/kitchen/vendor/three/build/three.module.js",
        "three/addons/": "/kitchen/vendor/three/examples/jsm/",
        "three/examples/jsm/": "/kitchen/vendor/three/examples/jsm/",
        "three/webgpu": "/kitchen/vendor/three/build/three.webgpu.js",
        "three/tsl": "/kitchen/vendor/three/build/three.tsl.js"
      }
    }
  </script>
  <style>
    :root {
      color-scheme: dark;
      --ink: #eef1e9;
      --muted: #a4b3b8;
      --dim: #7b8c92;
      --surface: #131d23;
      --panel: #0e171de8;
      --line: #2c3d44;
      --warm: #f2c37f;
      --mint: #5df2be;
      --risk-hi: #ff695d;
      --mono: ui-monospace, "SF Mono", Consolas, monospace;
      font-family: Inter, -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif;
      background: #11191f;
      color: var(--ink);
    }
    * { box-sizing: border-box; }
    body { margin: 0; min-width: 300px; }
    button, select { font: inherit; }
    button, select {
      border: 1px solid var(--line); background: #1a272e; color: var(--ink);
      border-radius: 6px; min-height: 33px;
    }
    button { cursor: pointer; }
    button:hover:not(:disabled), select:hover:not(:disabled) { background: #273841; border-color: #52717a; }
    button:disabled, select:disabled { opacity: .53; cursor: default; }
    :focus-visible { outline: 2px solid var(--warm); outline-offset: 2px; }
    .mono { font-family: var(--mono); font-variant-numeric: tabular-nums; }
    .muted { color: var(--muted); }
    .eyebrow { margin: 0; color: var(--dim); font: 600 9px/1.2 var(--mono); text-transform: uppercase; letter-spacing: .11em; }
    .top {
      position: relative; z-index: 2; display: flex; align-items: center; justify-content: space-between;
      min-height: 64px; gap: 12px; padding: 8px 18px; border-bottom: 1px solid var(--line);
      background: #11191f;
    }
    .identity { display: flex; gap: 12px; align-items: center; }
    .mark {
      flex: none; display: grid; place-items: center; width: 36px; height: 36px; border: 1px solid #685437;
      border-radius: 9px; background: #2b261f; color: var(--warm); font: 700 13px var(--mono); text-decoration: none;
    }
    h1 { font-size: clamp(16px, 1.9vw, 21px); font-weight: 660; letter-spacing: -.03em; margin: 2px 0 0; }
    .site-links { display: flex; gap: 10px; align-items: center; font-size: 11px; }
    .site-links a { color: var(--muted); text-decoration: none; }
    .site-links a:hover { color: var(--warm); text-decoration: underline; }
    .status-track { display: flex; flex-wrap: wrap; justify-content: end; gap: 7px; }
    .pill {
      display: inline-flex; align-items: center; gap: 6px; white-space: nowrap; padding: 4px 9px;
      min-height: 26px; border: 1px solid var(--line); border-radius: 5px; background: #182329;
      color: var(--muted); font: 500 10px var(--mono);
    }
    .lamp { display: inline-block; width: 6px; height: 6px; border-radius: 50%; background: #d5a85f; }
    [data-live="true"] .lamp { background: #8aeaac; box-shadow: 0 0 9px #8aeaac80; }
    .workspace { display: grid; grid-template-columns: 262px minmax(0, 1fr); height: calc(100dvh - 64px); min-height: 600px; }
    .rail { padding: 12px; background: var(--surface); border-right: 1px solid var(--line); overflow: auto; }
    .rail section + section { padding-top: 12px; margin-top: 12px; border-top: 1px solid var(--line); }
    h2 { margin: 0 0 7px; font-size: 11.5px; font-weight: 660; }
    .section-title { display: flex; align-items: baseline; justify-content: space-between; margin-bottom: 6px; }
    .section-title h2 { margin: 0; }
    .fleet { display: grid; gap: 5px; }
    .robot-row { display: grid; grid-template-columns: minmax(0, 1fr) auto; gap: 4px; align-items: stretch; }
    .robot {
      display: grid; grid-template-columns: 24px minmax(0, 1fr) auto; align-items: center; gap: 7px;
      width: 100%; text-align: left; padding: 6px 8px; background: #172229; min-height: 42px;
    }
    .robot[aria-pressed="true"] { border-color: var(--robot); background: #233138; }
    .robot-remove { min-height: 42px; padding: 0 8px; font: 600 11px var(--mono); color: var(--muted); }
    .robot-icon {
      display: grid; place-items: center; width: 24px; height: 24px; border: 1px solid var(--robot);
      color: var(--robot); border-radius: 5px; font: 700 8.5px var(--mono);
    }
    .robot-name { display: block; font-size: 11px; font-weight: 680; line-height: 1.2; }
    .robot-drive { display: block; color: var(--muted); font-size: 9px; margin-top: 1px; }
    .robot-speed { font: 10px var(--mono); color: var(--muted); }
    .catalog { display: grid; gap: 6px; }
    .catalog select { width: 100%; padding: 0 7px; font-size: 11px; }
    .btn-row { display: grid; grid-template-columns: 1fr 1fr; gap: 6px; }
    .btn-row button { font-size: 10.5px; padding: 0 6px; font-weight: 620; }
    .btn-accent { background: #1d3531; border-color: #3f8472; color: #b5f8e2; }
    .goals { display: grid; gap: 6px; }
    .goals select, .goals button { width: 100%; padding: 0 8px; font-size: 11px; }
    .goals button { background: #3c3023; border-color: #7e6341; color: #ffdbab; font-weight: 660; }
    .scenario-grid { display: grid; grid-template-columns: 1fr 1fr; gap: 5px; }
    .scenario-grid button { min-height: 29px; padding: 0 6px; font: 600 9.5px var(--mono); background: #19262e; }
    .scenario-grid button[aria-pressed="true"] { border-color: var(--mint); background: #163029; color: var(--mint); }
    .hazards { display: grid; gap: 5px; }
    .hazards button {
      display: flex; align-items: center; justify-content: space-between; width: 100%; gap: 5px;
      padding: 0 8px; font-size: 10.5px;
    }
    .hazards button[aria-pressed="true"] { background: #432a24; border-color: #a8634a; color: #ffd4bc; }
    .switch { width: 20px; height: 10px; border-radius: 20px; background: #46555b; padding: 2px; flex: none; }
    .switch::before { content: ""; display: block; width: 6px; height: 6px; border-radius: 50%; background: #c9d3d4; }
    [aria-pressed="true"] .switch { background: #ac5137; }
    [aria-pressed="true"] .switch::before { transform: translateX(10px); background: #ffe5d5; }

    .stage { position: relative; isolation: isolate; overflow: hidden; min-height: 0; background: #19242c; }
    #viewport, #viewport canvas { position: absolute; inset: 0; width: 100%; height: 100%; display: block; }
    #viewport canvas { touch-action: none; }
    .stage-bar {
      position: absolute; top: 10px; left: 12px; right: 12px; display: flex; justify-content: space-between;
      align-items: flex-start; gap: 8px; pointer-events: none; z-index: 2;
    }
    .view-controls { display: flex; flex-wrap: wrap; justify-content: end; gap: 5px; }
    .view-controls button {
      pointer-events: auto; padding: 0 9px; min-height: 29px; font: 500 10px var(--mono);
      background: #111b22f2; border-color: #3c4e56;
    }
    .view-controls button[aria-pressed="true"] { color: var(--warm); border-color: #8e734c; }
    .view-info { background: #111b22e8; padding: 6px 9px; border-radius: 5px; border: 1px solid var(--line); }
    .view-info strong { font-size: 11px; }
    .view-info .eyebrow { margin-top: 2px; }
    .overlay[hidden] { display: none !important; }
    #route-key { position: absolute; top: 62px; left: 12px; padding: 4px 8px; border-radius: 4px; background: #111b22d9; font: 9px var(--mono); color: #d8e6e4; pointer-events: none; }
    #route-key i { font-style: normal; margin-left: 5px; }
    #fleet-pins { position: absolute; inset: 0; pointer-events: none; z-index: 1; }
    .pin-chip {
      position: absolute; pointer-events: auto; transform: translate(-50%, -100%);
      background: #0f181ee8; border: 1px solid var(--pin, var(--line));
      border-radius: 5px; padding: 2px 6px; min-height: 20px; font: 620 9.5px var(--mono);
      color: var(--pin, var(--ink)); white-space: nowrap; box-shadow: 0 4px 12px #0007;
    }
    .pin-chip[data-focal="true"] { background: #18272ff5; border-width: 1.5px; font-weight: 700; z-index: 2; }
    .pin-chip:not([data-focal="true"]) { opacity: .82; }
    .pin-chip::after { content: ""; position: absolute; top: 100%; left: 50%; height: 7px; width: 1px; background: var(--pin, var(--warm)); }

    @keyframes flowPulse {
      0%, 100% { opacity: .55; transform: translateX(0); }
      50% { opacity: 1; transform: translateX(3px); }
    }

    /* Causal Closed-Loop Dock */
    .pipeline-dock {
      position: absolute; left: 12px; right: 12px; bottom: 10px; z-index: 2;
      display: grid; grid-template-columns: 188px 64px 242px 64px minmax(360px, 1fr); gap: 4px;
      align-items: end; pointer-events: none;
    }
    .pipe-link {
      display: grid; place-items: center; align-self: center; gap: 2px;
      color: var(--mint); font: 700 10px var(--mono); text-shadow: 0 0 8px #5df2be99;
      animation: flowPulse 1.1s ease-in-out infinite;
    }
    .pipe-tag {
      background: #102421e8; border: 1px solid #2b6859; color: #9cf8dc;
      border-radius: 4px; padding: 1px 4px; font: 600 8px var(--mono); white-space: nowrap;
    }
    .card {
      pointer-events: auto; background: var(--panel); border: 1px solid #3c545d;
      border-radius: 8px; padding: 8px 9px; box-shadow: 0 10px 28px #0009;
      backdrop-filter: blur(7px);
    }
    .card-head { display: flex; justify-content: space-between; align-items: center; gap: 6px; margin-bottom: 5px; }
    .card-head strong { font-size: 10.5px; letter-spacing: -.01em; }
    .card-head button { min-height: 22px; padding: 0 6px; font: 500 9px var(--mono); }
    .card-head button[aria-pressed="true"] { border-color: var(--mint); color: var(--mint); background: #163029; }
    .flow-tag { color: var(--mint); font: 600 9px var(--mono); }

    .screen {
      position: relative; display: grid; aspect-ratio: 1; border: 1px solid #30424b; border-radius: 4px;
      overflow: hidden; background: #0e171a;
    }
    #fpv-canvas, #fpv-overlay-canvas { grid-area: 1 / 1; width: 100%; height: 100%; display: block; }
    #fpv-overlay-canvas { pointer-events: none; opacity: 0.78; }
    .screen-id { position: absolute; bottom: 5px; left: 5px; background: #10191fe6; padding: 2px 5px; font-size: 9px; border-radius: 3px; border: 1px solid #334952; }
    .reticle { pointer-events: none; position: absolute; inset: 42% 42%; display: grid; place-items: center; }
    .reticle::before, .reticle::after { content: ""; grid-area: 1 / 1; background: #fff9; box-shadow: 0 0 4px #111b; }
    .reticle::before { width: 12px; height: 1px; }
    .reticle::after { width: 1px; height: 12px; }
    .monitor-footer { margin-top: 5px; display: flex; justify-content: space-between; gap: 4px; color: var(--muted); font: 500 9px var(--mono); }
    #fpv-status { display: flex; align-items: center; gap: 4px; }

    .wm-grid { display: grid; grid-template-columns: 1fr 1fr; gap: 6px; }
    .wm-box { display: grid; gap: 3px; }
    .wm-box canvas { width: 100%; aspect-ratio: 1; border: 1px solid #2b3c44; border-radius: 4px; background: #091115; display: block; }
    #wm-spark-canvas { width: 100%; height: 26px; margin-top: 5px; border: 1px solid #24353d; border-radius: 4px; background: #091115; display: block; }
    .wm-stats { display: grid; grid-template-columns: repeat(3, 1fr); gap: 4px 6px; margin-top: 5px; font: 9px/1.25 var(--mono); }
    .wm-stats span { color: var(--dim); display: block; }
    .wm-stats b { color: var(--ink); font-weight: 600; font-size: 10px; }
    #wm-mode-detail { margin: 5px 0 0; color: var(--mint); font: 9px/1.4 var(--mono); }

    .telemetry-split { display: grid; grid-template-columns: 204px minmax(0, 1fr); gap: 10px; align-items: start; }
    .dual-canvas-row { display: grid; grid-template-columns: 112px 86px; gap: 6px; }
    .lie-diagram-wrap { display: grid; gap: 3px; }
    #lie-diagram-canvas { width: 112px; height: 112px; border: 1px solid #2b3c44; border-radius: 4px; background: #091115; display: block; }
    #friction-cone-canvas { width: 86px; height: 112px; border: 1px solid #2b3c44; border-radius: 4px; background: #091115; display: block; }
    .telemetry-head { display: flex; justify-content: space-between; align-items: baseline; gap: 8px; }
    .telemetry-head h2 { margin: 0; font-size: 11.5px; }
    #mission { margin: 1px 0 5px; font-size: 9.5px; }
    .kpi-grid { display: grid; grid-template-columns: repeat(4, minmax(0, 1fr)); gap: 4px 6px; margin: 0 0 5px; }
    .kpi-grid dt { color: var(--muted); font: 8.5px var(--mono); }
    .kpi-grid dd { margin: 1px 0 0; font: 650 12.5px var(--mono); }
    .meters { display: grid; gap: 3px; padding: 5px 0; border-top: 1px solid var(--line); border-bottom: 1px solid var(--line); }
    .meter-row { display: grid; grid-template-columns: 92px minmax(0, 1fr) 82px; align-items: center; gap: 6px; font: 9px var(--mono); }
    .meter-label { color: var(--muted); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
    .meter-track { height: 6px; background: #19262d; border-radius: 3px; overflow: hidden; }
    .meter-fill { height: 100%; background: var(--mint); transition: width .08s linear; }
    .meter-val { text-align: right; color: var(--ink); white-space: nowrap; }
    .actuators-grid { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 3px 10px; margin-top: 5px; }
    .act-item { display: grid; grid-template-columns: minmax(0, 1fr) 44px 52px; align-items: center; gap: 4px; font: 8.5px var(--mono); }
    .act-name { color: var(--muted); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    .act-bar { position: relative; height: 5px; background: #18252c; border-radius: 2px; overflow: hidden; }
    .act-bar::after { content: ""; position: absolute; left: 50%; top: 0; bottom: 0; width: 1px; background: #465b63; }
    .act-fill { position: absolute; top: 0; bottom: 0; background: var(--warm); }
    .act-val { text-align: right; color: var(--warm); }
    .telemetry-footer { display: flex; flex-wrap: wrap; gap: 4px 10px; margin-top: 5px; color: var(--muted); font: 8.5px var(--mono); }
    .telemetry-footer strong { color: var(--ink); font-weight: 500; }

    #stage-message {
      position: absolute; top: 44%; left: 50%; transform: translate(-50%, -50%);
      max-width: min(75%, 450px); margin: 0; padding: 12px 16px; background: #121d23f2;
      border: 1px solid #526771; border-radius: 7px; color: var(--ink); font-size: 13px; text-align: center;
      z-index: 3;
    }
    #notice { margin: 8px 0 0; color: var(--warm); font-size: 10px; line-height: 1.35; overflow-wrap: anywhere; }

    @media (max-width: 1180px) {
      .pipeline-dock { grid-template-columns: 158px 44px 206px 44px minmax(260px, 1fr); }
      .telemetry-split { grid-template-columns: 1fr; }
      .dual-canvas-row { display: none; }
      .kpi-grid { grid-template-columns: repeat(2, 1fr); }
      .actuators-grid { grid-template-columns: 1fr; }
    }
    @media (max-width: 820px) {
      .top { align-items: flex-start; flex-direction: column; gap: 6px; }
      .status-track { justify-content: start; }
      .workspace { display: flex; flex-direction: column-reverse; height: auto; min-height: 0; }
      .stage { min-height: 760px; height: auto; display: flex; flex-direction: column; justify-content: flex-end; }
      #viewport { height: 460px; bottom: auto; }
      .pipeline-dock { position: relative; left: 0; right: 0; bottom: 0; padding: 8px; grid-template-columns: 1fr; margin-top: 460px; }
      .pipe-link { display: none; }
      .rail { border-right: 0; border-top: 1px solid var(--line); }
      .fleet { grid-template-columns: 1fr 1fr; }
    }
  </style>
  <script type="module" src="${escape(o.appScript)}"></script>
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
          <a href="${escape(repo)}/blob/main/web/README.md#run-the-kitchen-with-badas">Run with BADAS</a>
        </div>
        <h1>Commissary Kitchen</h1>
      </div>
    </div>
    <div class="status-track">
      <span class="pill" id="connection" data-live="false"><i class="lamp" aria-hidden="true"></i><span id="connection-text">Awaiting simulation</span></span>
      <span class="pill" id="renderer-badge">Initializing renderer</span>
    </div>
  </header>
  <main class="workspace">
    <aside class="rail" aria-label="Fleet controls">
      <section>
        <div class="section-title"><h2>Active fleet</h2><span class="eyebrow" id="fleet-count">0 / 8</span></div>
        <div class="fleet" id="fleet" aria-label="Select focal robot"></div>
        <p class="eyebrow" style="margin-top:6px">Click any robot in 3D to inspect</p>
      </section>
      <section>
        <div class="section-title"><h2>Robot catalog</h2><span class="eyebrow">Swap / Spawn</span></div>
        <div class="catalog">
          <select id="archetype-select" aria-label="Choose robot archetype"></select>
          <div class="btn-row">
            <button id="swap-archetype" type="button" class="btn-accent" disabled>Swap body</button>
            <button id="add-robot" type="button" disabled>+ Add to kitchen</button>
          </div>
        </div>
      </section>
      <section>
        <h2>Dispatch to waypoint</h2>
        <form class="goals" id="goal-form">
          <select id="waypoint" aria-label="Destination waypoint" disabled></select>
          <button id="send-goal" type="submit" disabled>Dispatch robot</button>
        </form>
      </section>
      <section>
        <h2>Physics scenarios</h2>
        <div class="scenario-grid" id="scenarios">
          <button type="button" data-scenario="shift" aria-pressed="true">Shift Patrol</button>
          <button type="button" data-scenario="squeeze" aria-pressed="false">Traffic Squeeze</button>
          <button type="button" data-scenario="wet_skid" aria-pressed="false">Wet Skid</button>
          <button type="button" data-scenario="blocked_aisle" aria-pressed="false">Blocked Aisle</button>
        </div>
      </section>
      <section>
        <h2>Hazards & friction</h2>
        <div class="hazards">
          <button type="button" data-hazard="speedrack_aisle" aria-pressed="false" disabled>Speed rack in aisle <i class="switch" aria-hidden="true"></i></button>
          <button type="button" data-hazard="combi_door" aria-pressed="false" disabled>Combi oven door <i class="switch" aria-hidden="true"></i></button>
          <button type="button" data-hazard="walkin_door" aria-pressed="false" disabled>Walk-in cooler door <i class="switch" aria-hidden="true"></i></button>
          <button type="button" data-hazard="wet_floor" aria-pressed="false" disabled>Wet floor spill (µ=0.16) <i class="switch" aria-hidden="true"></i></button>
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
          <button id="hide-hud" type="button" aria-pressed="false" title="Toggle HUD (H)">Hide HUD</button>
        </div>
      </div>
      <div class="overlay" id="route-key">
        <span id="route-label">Camera · predicted paths · SE(3) twist · traction cone</span>
        <i style="color:#ff8f86">X</i><i style="color:#a6f3a8">Y</i><i style="color:#a9c9ff">Z</i>
      </div>
      <div class="overlay" id="fleet-pins"></div>

      <div class="pipeline-dock overlay" id="pipeline-dock">
        <section class="card monitor" id="monitor" aria-label="Selected robot’s onboard camera feed">
          <div class="card-head">
            <strong>1. Eye Camera</strong>
            <button id="fpv-heatmap-toggle" type="button" aria-pressed="true">Risk grid</button>
          </div>
          <div class="screen">
            <canvas id="fpv-canvas" width="256" height="256" aria-label="First-person camera from the focal robot"></canvas>
            <canvas id="fpv-overlay-canvas" width="256" height="256" aria-hidden="true"></canvas>
            <span class="reticle" aria-hidden="true"></span>
            <span class="screen-id mono" id="fpv-robot">No camera</span>
          </div>
          <div class="monitor-footer">
            <span id="fpv-status" data-live="false"><i class="lamp" aria-hidden="true"></i><span id="fpv-status-text">Awaiting pose</span></span>
            <span>256×256 RGB</span>
          </div>
        </section>

        <div class="pipe-link" aria-hidden="true" title="Camera input, 256 × 256 RGB">
          <span class="pipe-tag">256² RGB</span>
          <span>━━➔</span>
        </div>

        <section class="card wm-panel" id="wm-panel" aria-labelledby="model-title">
          <div class="card-head">
            <strong id="model-title">2. Camera model</strong>
            <span class="flow-tag" id="wm-ring-fill">Ring 0/16</span>
          </div>
          <div class="wm-grid">
            <div class="wm-box">
              <span class="eyebrow" id="wm-feature-label">Image features</span>
              <canvas id="wm-patch-canvas" width="128" height="128" aria-labelledby="wm-feature-label"></canvas>
            </div>
            <div class="wm-box">
              <span class="eyebrow" id="wm-trajectory-label">Predicted paths</span>
              <canvas id="wm-traj-canvas" width="128" height="128" aria-labelledby="wm-trajectory-label"></canvas>
            </div>
          </div>
          <p id="wm-mode-detail" hidden></p>
          <canvas id="wm-spark-canvas" width="240" height="26" aria-label="Latent surprise Δz over time"></canvas>
          <div class="wm-stats">
            <div><span>Model risk</span><b id="wm-risk-pct">—</b></div>
            <div><span>Path heading</span><b id="wm-steer-bias">—</b></div>
            <div><span>Latent ||z||</span><b id="wm-latent-norm">—</b></div>
          </div>
        </section>

        <div class="pipe-link" aria-hidden="true" title="World model steering & speed residual warps SE(3) target frame">
          <span class="pipe-tag" id="pipe-steer-tag">Δδ · v*</span>
          <span>━━➔</span>
        </div>

        <section class="card telemetry" id="telemetry" aria-label="SE(3) Lie control and frankensim actuators">
          <div class="telemetry-head">
            <h2 id="focal-name">Focal robot</h2>
            <span class="flow-tag" id="focal-arch-meta">—</span>
          </div>
          <p id="mission" class="muted">Awaiting robot poses</p>
          <div class="telemetry-split">
            <div class="dual-canvas-row">
              <div class="lie-diagram-wrap">
                <span class="eyebrow">3. SE(3) gₑ / g_ref</span>
                <canvas id="lie-diagram-canvas" width="112" height="112" aria-label="SE(3) Lie algebra twist and BADAS-warped target frame"></canvas>
              </div>
              <div class="lie-diagram-wrap">
                <span class="eyebrow">Coulomb Cone</span>
                <canvas id="friction-cone-canvas" width="86" height="112" aria-label="Coulomb traction cone limit versus active force"></canvas>
              </div>
            </div>
            <div>
              <dl class="kpi-grid">
                <div><dt>Speed</dt><dd id="speed">—</dd></div>
                <div><dt>Shield</dt><dd id="risk">—</dd></div>
                <div><dt>Clearance</dt><dd id="clearance">—</dd></div>
                <div><dt>||log(gₑ)||</dt><dd id="pose-error">—</dd></div>
              </dl>
              <div class="meters">
                <div class="meter-row">
                  <span class="meter-label" title="FROB-REF-212 bounded Cayley step">Cayley ||ωh||²</span>
                  <div class="meter-track"><div class="meter-fill" id="cayley-bar-fill" style="width:0%"></div></div>
                  <span class="meter-val" id="cayley-val">—</span>
                </div>
                <div class="meter-row">
                  <span class="meter-label" title="fs-contact Coulomb friction cone utilization">4. Friction μFₙ</span>
                  <div class="meter-track"><div class="meter-fill" id="friction-bar-fill" style="width:0%"></div></div>
                  <span class="meter-val" id="friction-val">—</span>
                </div>
                <div class="meter-row">
                  <span class="meter-label">Body twist ξ</span>
                  <span class="mono" style="grid-column:2 / 4;text-align:right;color:var(--warm)" id="lie-twist-readout">—</span>
                </div>
              </div>
            </div>
          </div>
          <div class="actuators-grid" id="actuator-bars" role="group" aria-label="Simulated actuator-group torques" title="Simulated torque by actuator group"></div>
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
      </div>

      <p id="stage-message" role="status">Loading commissary assets…</p>
    </section>
  </main>
</body>
</html>`;
}
