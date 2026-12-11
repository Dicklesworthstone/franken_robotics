/** Five seeded, four-second trained patrols. The repeat and the refused start are controls. */
import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import {createRequire} from 'node:module';
import {parseArgs} from 'node:util';
import {observeCheckpointWorker} from './observe_checkpoint_worker.mjs';

const {values} = parseArgs({options: {url: {type: 'string', default: 'http://127.0.0.1:18795/kitchen/'}}});
const {chromium} = createRequire(new URL('../../web/package.json', import.meta.url))('playwright-core');
const browser = await chromium.launch({channel: 'chrome', headless: true, args: [
  '--enable-gpu', '--enable-unsafe-webgpu', '--ignore-gpu-blocklist', ...(process.platform === 'darwin' ? ['--use-angle=metal'] : []),
]});
try {
  const context = await browser.newContext({viewport:{width:1280,height:800}});
  const records = new Map();
  for (const [seed,hazard] of [[2,'none'],[1,'door'],[3,'wet_floor'],[0,'speedrack_aisle'],[7,'speedrack_aisle'],[8,'door'],[0,'speedrack_aisle']]) {
    const url = new URL(values.url);
    for (const [key,value] of Object.entries({seed:String(seed),robot:'optimus',hazard,
      cameras:'selected',evaluation:'lockstep',renderer:'webgl'})) url.searchParams.set(key,value);
    if (seed === 0 && !records.has(seed)) url.searchParams.delete('scenario');
    else url.searchParams.set('scenario','patrol');
    const page = await context.newPage();
    console.log(JSON.stringify({seed,hazard,event:'opening'}));
    const errors = [];
    page.on('pageerror', error => { errors.push(error.message); console.error(error.message); });
    let firstSha, frames = 0, predictions = 0;
    try {
      await observeCheckpointWorker(page,{sent(frame) {
        frames++;
        if (frame.frame_seq === 1) firstSha = createHash('sha256').update(frame.rgb_base64,'base64').digest('hex');
      },received(reply) { if(reply.prediction.model_source === 'badas3-webgpu') predictions++; }});
      await page.addInitScript(() => {
        window.__KITCHEN_RGB_EXPOSURE__ = ({robot_id,exposure_tick,x_m,y_m,yaw_rad,capture_time_s,source}) => {
          if (exposure_tick === 0) {
            const api = window.__KITCHEN_DEMO__, s = api.getStats();
            const body = api.getLatestState().robots.find(r => r.id === robot_id);
            window.__firstPatrol = {robot:robot_id,start:[x_m,y_m,yaw_rad],goal:body.goal_waypoint,
              source:source.patrol_world,geometry:s.patrolGeometry,hazards:s.hazards};
          }
          window.__patrolTime = capture_time_s;
        };
      });
      await page.goto(url.href,{waitUntil:'domcontentloaded'});
      if (seed === 2) {
        await page.waitForFunction(() => window.__KITCHEN_DEMO__?.getStats().error?.includes('Excluded patrol seed 2'));
        assert.equal(frames,0);
        console.log(JSON.stringify({seed,excluded:true,frames})); continue;
      }
      await page.waitForFunction(() => {
        const s = window.__KITCHEN_DEMO__?.getStats();
        if (s?.error || s?.checkpointError) throw Error(s.error || s.checkpointError);
        return window.__patrolTime >= 4 && s.crewCameras[0]?.applied?.source === 'badas3-webgpu';
      },undefined,{timeout:300000});
      const initial = await page.evaluate(() => window.__firstPatrol);
      assert.equal(initial.source.seed,seed);
      assert.deepEqual(initial.source.active_hazards,[hazard==='door' ? initial.source.door : hazard]);
      assert.match(initial.source.family_sha256,/^[a-f0-9]{64}$/);
      assert.match(firstSha,/^[a-f0-9]{64}$/);
      assert(frames >= 33 && predictions >= 2);
      const geom = initial.geometry;
      if(hazard === 'speedrack_aisle') {
        assert(geom.rack.visible);
        for (let i=0;i<2;i++) assert(Math.abs(geom.rack.centerM[i]-initial.source.rackCenterM[i])<1e-6);
      } else if(hazard === 'door') assert(geom.door.angleRad > 0.6 && geom.door.hazard === initial.source.door);
      else if(hazard === 'wet_floor') {
        assert(geom.wet.visible);
        for(let i=0;i<2;i++) assert(Math.abs(geom.wet.centerM[i]-initial.source.wetCenterM[i])<1e-6);
      }
      const record = {seed,hazard,firstSha256:firstSha,...initial};
      if(records.has(seed)) assert.deepEqual(record,records.get(seed));
      else records.set(seed,record);
      // Read the synchronous reset before the next animation frame can integrate a step.
      const reset = await page.evaluate(id => {
        document.querySelector('#reset-sim').click();
        const api = window.__KITCHEN_DEMO__, s = api.getStats(), state = api.getLatestState();
        const body = state.robots.find(r => r.id === id);
        const {x,y,yaw} = body.pose_blender_m;
        return {tick:state.tick,start:[x,y,yaw],goal:body.goal_waypoint,geometry:s.patrolGeometry,
          hazards:s.hazards,source:s.patrolWorld,robot:id};
      }, initial.robot);
      assert.deepEqual(reset,{tick:0,...initial});
      assert.deepEqual(errors,[]);
      console.log(JSON.stringify({...record,frames,predictions,resetTick:reset.tick}));
    } finally { await page.close(); }
  }
  assert.equal(records.size,5);
  assert.equal(new Set([...records.values()].map(r => r.firstSha256)).size,5);
} finally { await browser.close(); }
