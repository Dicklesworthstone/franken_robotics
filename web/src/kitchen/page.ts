import { escape, host, origin, repo } from "../layout";

export function kitchenPage(o: { appScript: string; share: { src: string; wide?: string; alt: string } }) {
  const path = "/kitchen/";
  const full = "Commissary Kitchen · FrankenRobotics";
  const description =
    "Interactive 3D commercial commissary catering kitchen rendered with FrankenThreeD, piping onboard RGB pseudo-video into closed-loop SE(3) Lie-group multi-robot navigation.";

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
      --dim: #829298;
      --surface: #131d23;
      --line: #2c3d44;
      --warm: #f2c37f;
      --mint: #81e3baa8;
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
      border-radius: 6px; min-height: 36px;
    }
    button { cursor: pointer; }
    button:hover:not(:disabled), select:hover:not(:disabled) { background: #273841; border-color: #52717a; }
    button:disabled, select:disabled { opacity: .53; cursor: default; }
    :focus-visible { outline: 2px solid var(--warm); outline-offset: 3px; }
    .mono { font-family: var(--mono); font-variant-numeric: tabular-nums; }
    .muted { color: var(--muted); }
    .eyebrow { margin: 0; color: var(--dim); font: 600 10px/1.2 var(--mono); text-transform: uppercase; letter-spacing: .14em; }
    .top {
      position: relative; z-index: 2; display: flex; align-items: center; justify-content: space-between;
      min-height: 73px; gap: 16px; padding: 10px 22px; border-bottom: 1px solid var(--line);
      background: #11191f;
    }
    .identity { display: flex; gap: 13px; align-items: center; }
    .mark {
      flex: none; display: grid; place-items: center; width: 42px; height: 42px; border: 1px solid #685437;
      border-radius: 10px; background: #2b261f; color: var(--warm); font: 700 15px var(--mono); text-decoration: none;
    }
    h1 { font-size: clamp(18px, 2.2vw, 25px); font-weight: 660; letter-spacing: -.035em; margin: 3px 0 0; }
    .site-links { display: flex; gap: 10px; align-items: center; margin-top: 2px; font-size: 11px; }
    .site-links a { color: var(--muted); text-decoration: none; }
    .site-links a:hover { color: var(--warm); text-decoration: underline; }
    .status-track { display: flex; flex-wrap: wrap; justify-content: end; gap: 7px; }
    .pill {
      display: inline-flex; align-items: center; gap: 7px; white-space: nowrap; padding: 6px 9px;
      min-height: 28px; border: 1px solid var(--line); border-radius: 5px; background: #182329;
      color: var(--muted); font: 500 10px var(--mono);
    }
    .lamp { display: inline-block; width: 6px; height: 6px; border-radius: 50%; background: #d5a85f; }
    [data-live="true"] .lamp { background: #8aeaac; box-shadow: 0 0 9px #8aeaac80; }
    .workspace { display: grid; grid-template-columns: 244px minmax(0, 1fr); height: calc(100dvh - 73px); min-height: 550px; }
    .rail { padding: 20px 15px; background: var(--surface); border-right: 1px solid var(--line); overflow: auto; }
    .rail section + section { padding-top: 17px; margin-top: 17px; border-top: 1px solid var(--line); }
    h2 { margin: 0 0 10px; font-size: 12px; font-weight: 660; }
    .section-title { display: flex; align-items: baseline; justify-content: space-between; }
    .fleet { display: grid; gap: 5px; }
    .robot {
      display: grid; grid-template-columns: 25px minmax(0, 1fr) auto; align-items: center; gap: 8px;
      width: 100%; text-align: left; padding: 8px; background: #172229; min-height: 49px;
    }
    .robot[aria-pressed="true"] { border-color: var(--robot); background: #253034; }
    .robot-icon {
      display: grid; place-items: center; width: 24px; height: 24px; border: 1px solid var(--robot);
      color: var(--robot); border-radius: 5px; font: 700 11px var(--mono);
    }
    .robot-name { display: block; font-size: 11px; font-weight: 690; line-height: 1.25; }
    .robot-drive { display: block; color: var(--muted); font-size: 10px; margin-top: 2px; }
    .robot-speed { font: 10px var(--mono); color: var(--muted); }
    .goals { display: grid; gap: 7px; }
    .goals select, .goals button { width: 100%; padding: 0 8px; font-size: 11px; }
    .goals button { background: #3c3023; border-color: #7e6341; color: #ffdbab; font-weight: 660; }
    .hazards { display: grid; gap: 5px; }
    .hazards button {
      display: flex; align-items: center; justify-content: space-between; width: 100%; gap: 5px;
      padding: 0 8px; font-size: 11px;
    }
    .hazards button[aria-pressed="true"] { background: #432a24; border-color: #a8634a; color: #ffd4bc; }
    .switch { width: 20px; height: 10px; border-radius: 20px; background: #46555b; padding: 2px; }
    .switch::before { content: ""; display: block; width: 6px; height: 6px; border-radius: 50%; background: #c9d3d4; }
    [aria-pressed="true"] .switch { background: #ac5137; }
    [aria-pressed="true"] .switch::before { transform: translateX(10px); background: #ffe5d5; }
    .stage { position: relative; isolation: isolate; overflow: hidden; min-height: 0; background: #19242c; }
    #viewport, #viewport canvas { position: absolute; inset: 0; width: 100%; height: 100%; display: block; }
    #viewport canvas { touch-action: none; }
    .stage-bar {
      position: absolute; top: 15px; left: 15px; right: 15px; display: flex; justify-content: space-between;
      align-items: flex-start; gap: 8px; pointer-events: none;
    }
    .view-controls { display: flex; flex-wrap: wrap; justify-content: end; gap: 5px; }
    .view-controls button {
      pointer-events: auto; padding: 0 9px; min-height: 31px; font: 500 10px var(--mono);
      background: #111b22f2; border-color: #3c4e56;
    }
    .view-controls button[aria-pressed="true"] { color: var(--warm); border-color: #8e734c; }
    .view-info { background: #111b22e8; padding: 7px 9px; border-radius: 5px; border: 1px solid var(--line); }
    .view-info strong { font-size: 12px; }
    .view-info .eyebrow { margin-top: 4px; }
    .overlay[hidden] { display: none; }
    .monitor {
      --monitor-size: clamp(150px, 19vw, 256px);
      position: absolute; right: 15px; bottom: 15px; width: calc(var(--monitor-size) + 16px);
      padding: 7px; border: 1px solid #4a6269; border-radius: 9px; background: #10191ff5;
      box-shadow: 0 12px 34px #0008;
    }
    .monitor-header, .monitor-footer { display: flex; justify-content: space-between; gap: 5px; align-items: center; }
    .monitor-header { padding: 3px 1px 8px; }
    .monitor-header strong { font-size: 11px; }
    .monitor-header .eyebrow { font-size: 9px; }
    .screen {
      position: relative; display: grid; aspect-ratio: 1; border: 1px solid #30424b; border-radius: 4px;
      overflow: hidden; background: #0e171a;
    }
    #fpv-canvas { display: block; width: 100%; height: 100%; }
    .screen-id { position: absolute; bottom: 7px; left: 7px; background: #10191fd9; padding: 4px 5px; font-size: 9px; border-radius: 3px; }
    .reticle { pointer-events: none; position: absolute; inset: 42% 42%; display: grid; place-items: center; }
    .reticle::before, .reticle::after { content: ""; grid-area: 1 / 1; background: #fff9; box-shadow: 0 0 4px #111b; }
    .reticle::before { width: 13px; height: 1px; }
    .reticle::after { width: 1px; height: 13px; }
    .monitor-footer { margin: 8px 1px 2px; color: var(--muted); font: 500 9px var(--mono); }
    #fpv-status { display: flex; align-items: center; gap: 5px; }
    .telemetry {
      position: absolute; bottom: 15px; left: 15px; min-width: 245px; max-width: calc(100% - 195px);
      padding: 11px 12px 9px; border: 1px solid #3b535a; border-radius: 8px; background: #10191fee;
      pointer-events: none;
    }
    .telemetry h2 { margin: 0 0 2px; }
    #mission { margin: 0; font-size: 10px; min-height: 1.2em; }
    .telemetry dl { display: flex; flex-wrap: wrap; gap: 9px 17px; margin: 11px 0 7px; }
    .telemetry dt { color: var(--muted); font: 10px var(--mono); }
    .telemetry dd { margin: 3px 0 0; font: 600 15px var(--mono); }
    .telemetry-footer { display: flex; flex-wrap: wrap; gap: 5px 13px; padding-top: 7px; border-top: 1px solid var(--line); color: var(--muted); font: 9px var(--mono); }
    .telemetry-footer strong { color: var(--ink); font-weight: 500; }
    #route-key { position: absolute; top: 75px; left: 16px; padding: 5px 7px; border-radius: 4px; background: #111b22d6; font: 9px var(--mono); color: #d8e6e4; }
    #route-key i { font-style: normal; margin-left: 5px; }
    #focal-pin {
      position: absolute; pointer-events: none; transform: translate(-50%, -100%);
      background: #121d23ed; border: 1px solid var(--pin, var(--warm));
      border-radius: 4px; padding: 3px 6px; font: 650 10px var(--mono); color: var(--pin, var(--warm));
    }
    #focal-pin::after { content: ""; position: absolute; top: 100%; left: 50%; height: 8px; width: 1px; background: var(--pin, var(--warm)); }
    #stage-message {
      position: absolute; top: 50%; left: 50%; transform: translate(-50%, -50%);
      max-width: min(75%, 450px); margin: 0; padding: 12px 16px; background: #121d23f2;
      border: 1px solid #526771; border-radius: 7px; color: var(--ink); font-size: 13px; text-align: center;
    }
    #notice { margin: 10px 0 0; color: var(--warm); font-size: 11px; line-height: 1.4; overflow-wrap: anywhere; }
    @media (max-width: 960px) {
      .workspace { grid-template-columns: 205px minmax(0, 1fr); }
      .rail { padding: 15px 12px; }
      .top { padding-inline: 15px; }
    }
    @media (max-width: 700px) {
      .top { align-items: flex-start; flex-direction: column; gap: 7px; }
      .status-track { justify-content: start; }
      .workspace { display: flex; flex-direction: column-reverse; height: auto; min-height: 0; }
      .stage { height: max(460px, 64dvh); flex: none; }
      .rail { border-right: 0; border-top: 1px solid var(--line); display: grid; grid-template-columns: 1fr 1fr; gap: 14px; }
      .rail section + section { margin: 0; padding: 0; border: 0; }
      .rail section:first-child { grid-column: 1 / -1; }
      .fleet { grid-template-columns: 1fr 1fr; }
      .monitor { --monitor-size: 125px; right: 8px; bottom: 8px; padding: 5px; width: calc(var(--monitor-size) + 12px); }
      .monitor-header .eyebrow { display: none; }
      .telemetry { bottom: 8px; left: 8px; padding: 7px 8px; min-width: 0; max-width: calc(100% - 155px); }
      .telemetry dl { gap: 6px 9px; margin: 6px 0; }
      .telemetry dd { font-size: 12px; }
      .telemetry-footer { gap: 4px; }
      .stage-bar { top: 8px; left: 8px; right: 8px; }
      .view-controls button { padding-inline: 5px; }
      .view-info { padding-inline: 5px; }
      #route-key { top: 64px; left: 8px; }
    }
    @media (max-width: 380px) {
      .view-info .eyebrow { display: none; }
      .view-info strong { font-size: 10px; }
      .telemetry-footer { display: none; }
      .robot-speed { display: none; }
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
        <div class="section-title"><h2>Robot fleet</h2><span class="eyebrow" id="fleet-count">0 / 4</span></div>
        <div class="fleet" id="fleet" aria-label="Select focal robot"></div>
      </section>
      <section>
        <h2>Send to waypoint</h2>
        <form class="goals" id="goal-form">
          <select id="waypoint" aria-label="Destination waypoint" disabled></select>
          <button id="send-goal" type="submit" disabled>Dispatch robot</button>
        </form>
      </section>
      <section>
        <h2>Hazards</h2>
        <div class="hazards">
          <button type="button" data-hazard="speedrack_aisle" aria-pressed="false" disabled>Speed rack in aisle <i class="switch" aria-hidden="true"></i></button>
          <button type="button" data-hazard="combi_door" aria-pressed="false" disabled>Combi oven door <i class="switch" aria-hidden="true"></i></button>
          <button type="button" data-hazard="walkin_door" aria-pressed="false" disabled>Walk-in cooler door <i class="switch" aria-hidden="true"></i></button>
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
          <button id="overview" type="button" aria-pressed="true">Overview</button>
          <button id="track" type="button" aria-pressed="false" disabled>Track robot</button>
          <button id="guides" type="button" aria-pressed="true">Guides</button>
          <button id="hide-hud" type="button" aria-pressed="false">Hide HUD</button>
        </div>
      </div>
      <div class="overlay" id="route-key">
        <span id="route-label">Waypoints · corridor edges</span>
        <i style="color:#ff8f86">X</i><i style="color:#a6f3a8">Y</i><i style="color:#a9c9ff">Z</i>
      </div>
      <div class="overlay" id="focal-pin" hidden></div>
      <section class="telemetry overlay" id="telemetry" aria-label="Focal robot telemetry">
        <h2 id="focal-name">Focal robot</h2>
        <p id="mission" class="muted">Awaiting robot poses</p>
        <dl>
          <div><dt>Speed</dt><dd id="speed">—</dd></div>
          <div><dt>Risk</dt><dd id="risk">—</dd></div>
          <div><dt>Clearance</dt><dd id="clearance">—</dd></div>
          <div><dt>SE(3) error</dt><dd id="pose-error">—</dd></div>
        </dl>
        <div class="telemetry-footer">
          <span>World model <strong id="world-model">—</strong></span>
          <span>Latency <strong id="latency">—</strong></span>
          <span>Tick <strong id="tick">—</strong></span>
        </div>
      </section>
      <section class="monitor overlay" id="monitor" aria-label="Onboard first-person video">
        <div class="monitor-header"><strong>Onboard FPV</strong><span class="eyebrow">Pseudo-video</span></div>
        <div class="screen">
          <canvas id="fpv-canvas" width="256" height="256" aria-label="First-person camera from the focal robot"></canvas>
          <span class="reticle" aria-hidden="true"></span><span class="screen-id mono" id="fpv-robot">No camera</span>
        </div>
        <div class="monitor-footer">
          <span id="fpv-status" data-live="false"><i class="lamp" aria-hidden="true"></i><span id="fpv-status-text">Awaiting pose</span></span>
          <span>256 × 256 RGB</span>
        </div>
      </section>
      <p id="stage-message" role="status">Loading commissary assets…</p>
    </section>
  </main>
</body>
</html>`;
}
