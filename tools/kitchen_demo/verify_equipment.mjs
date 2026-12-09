// bun tools/kitchen_demo/verify_equipment.mjs [--renderer webgl2|webgl|webgpu] [--out directory] [--bake-contacts] [--crew-shadows]
import assert from 'node:assert/strict';
import {mkdir, writeFile} from 'node:fs/promises';
import {createRequire} from 'node:module';
import {resolve, sep} from 'node:path';
import {parseArgs} from 'node:util';
import {kitchenPage} from '../../web/src/kitchen/page.ts';

const {values} = parseArgs({options: {renderer: {type: 'string', default: 'webgl2'}, out: {type: 'string'},
  'bake-contacts': {type: 'boolean'}, 'crew-shadows': {type: 'boolean'}}});
assert(['webgl2', 'webgl', 'webgpu'].includes(values.renderer), 'Choose webgl2, webgl or webgpu');
if (values['crew-shadows']) assert(values.renderer === 'webgl' && !values['bake-contacts'], 'The four-camera comparison uses FrankenThreeD webgl');
const web = resolve(import.meta.dir, '../../web'), root = resolve(web, 'static');
const require = createRequire(new URL('../../web/package.json', import.meta.url));
const {chromium} = require('playwright-core');
const contactPack = '/kitchen/fixtures/equipment_contacts.glb';
const bundle = await Bun.build({
  entrypoints: ['meal_contacts', 'body_mesh', 'lie_fleet', 'meal_thermal', 'fixture_materials',
    'badas_edge', 'appliances', 'meal_side', 'meal_side_props', 'meal_combi', 'meal_service',
    'kitchen_staff', 'staff_rig', 'meal_props', 'meal_workcell', 'spatial_contacts'].map(
    name => resolve(web, 'src/kitchen', name + '.ts')).concat(values['crew-shadows']
      ? [resolve(web, 'src/kitchen/static_meshes.ts'), resolve(web, 'src/figures/three-kit.ts')] : []),
  target: 'browser', format: 'esm', splitting: true, naming: {entry: '[name].[ext]'}, external: ['three', 'three/*'],
});
if (!bundle.success) throw new AggregateError(bundle.logs, 'Equipment browser test build failed');
const modules = new Map(bundle.outputs.map(output => [output.path.replace(/^\./, ''), output]));
const imports = {
  three: '/kitchen/vendor/three/build/three.module.js',
  'three/addons/': '/kitchen/vendor/three/examples/jsm/',
  'three/examples/jsm/': '/kitchen/vendor/three/examples/jsm/',
  'three/webgpu': '/kitchen/vendor/three/build/three.webgpu.js',
  'three/tsl': '/kitchen/vendor/three/build/three.tsl.js',
};
const html = `<link rel="icon" href="data:,"><style>*{margin:0}#view{width:100vw;height:100vh}</style><main id="view"></main><script type="importmap">${JSON.stringify({imports})}</script>`;
const server = Bun.serve({hostname: '127.0.0.1', port: 0, async fetch(req) {
  const p = new URL(req.url).pathname;
  if (p === '/') return new Response(html, {headers: {'content-type': 'text/html'}});
  if (p === '/service-page') return new Response(kitchenPage({appScript: '', share: {src: '', alt: ''}}), {headers: {'content-type': 'text/html'}});
  if (p === '/verify_crew_shadows.mjs') return new Response(Bun.file(resolve(import.meta.dir, 'verify_crew_shadows.mjs')), {headers: {'content-type': 'text/javascript'}});
  if (p === '/GLTFExporter.js') return new Response(Bun.file(require.resolve('three/examples/jsm/exporters/GLTFExporter.js')), {headers: {'content-type': 'text/javascript'}});
  if (modules.has(p)) return new Response(modules.get(p), {headers: {'content-type': 'text/javascript'}});
  const path = resolve(root, '.' + p), file = Bun.file(path);
  if (!path.startsWith(root + sep) || !await file.exists()) return new Response(null, {status: 404});
  return new Response(file);
}});

let browser;
try {
  if (values.out) await mkdir(values.out, {recursive: true});
  browser = await chromium.launch({
    channel: 'chrome', headless: true,
    args: values['bake-contacts'] ? ['--disable-gpu'] : ['--enable-gpu', '--enable-unsafe-webgpu', '--ignore-gpu-blocklist'],
  });
  const page = await browser.newPage({viewport: {width: 1000, height: 680}});
  const errors = [];
  page.on('pageerror', e => errors.push(e.message));
  page.on('console', m => { if (m.type() === 'error') errors.push(m.text()); });
  await page.goto(server.url.href);
  const result = await page.evaluate(async ({route, bake, packUrl, crewShadows}) => {
    const T = await import('three');
    const {loadKitchen, finishPbrMaterials} = await import('/kitchen/kitchen_scene.mjs');
    const {createKitchenRenderer} = await import('/kitchen/f3d_renderer.mjs');
    const {fixtureMaterialSetup} = await import('/fixture_materials.js');
    const {ServiceContacts} = await import('/meal_contacts.js');
    const {KitchenCadFleet} = await import('/body_mesh.js');
    const {CommissaryFleetController, manifestFromKitchenFiles} = await import('/lie_fleet.js');
    const {loadKitchenMeasurements, Stockpot} = await import('/meal_thermal.js');
    const k = await loadKitchen();
    if (crewShadows) return (await import('/verify_crew_shadows.mjs')).verifyCrewShadows(k);
    const e = k.equipment, fixtures = [];
    const check = (ok, message) => { if (!ok) throw new Error(message); };
    const {equipmentHardware, installEquipmentContacts, drawnOverSurvey} = await import('/kitchen/equipment.mjs');
    const source = equipmentHardware(k.model, k.manifest);
    const facets = [...source.values()].reduce((n, mesh) => n + mesh.geometry.getAttribute('position').count / 3, 0);
    const tableParts = [...source.keys()].filter(key => key.endsWith('__table'));
    const wireShelves = [...source.keys()].filter(key => key.endsWith('__shelves'));
    const rackParts = [...source.keys()].filter(key => key.startsWith('speedrack-'));
    const canopyParts = [...source.keys()].filter(key => key.endsWith('__canopy'));
    const griddleParts = ['griddle-48-1__chassis', 'griddle-48-1__drawer'];
    check(tableParts.length === 9 && wireShelves.length === 4 && rackParts.length === 8 * 9 && canopyParts.length === 3 && griddleParts.every(key => source.has(key)) &&
      source.has('veg-sink-prep-1__sink') && source.size - tableParts.length - wireShelves.length - rackParts.length - canopyParts.length - griddleParts.length - 1 === 12 &&
      facets === [...e.fixtures.values()].reduce((n, f) => n + f.contactTriangles, 0),
      'The replay must receive the overhead canopies, sink, worktables, door pulls and burner controls');
    if (bake) {
      const {GLTFExporter} = await import('/GLTFExporter.js');
      const material = new T.MeshStandardMaterial();
      const positions = new Map();
      const meshes = [...source].map(([name, mesh]) => {
        if (!positions.has(mesh.geometry)) positions.set(mesh.geometry,
          new T.BufferGeometry().setAttribute('position', mesh.geometry.attributes.position));
        const part = new T.Mesh(positions.get(mesh.geometry), material);
        part.name = name;
        return part;
      });
      const bytes = await new GLTFExporter().parseAsync(meshes, {binary: true});
      const pack = new FileReader();
      const data = new Promise((resolve, reject) => {
        pack.onload = () => resolve(pack.result.split(',')[1]);
        pack.onerror = () => reject(pack.error);
      });
      pack.readAsDataURL(new Blob([bytes]));
      return {data: await data, facets, parts: meshes.length};
    }
    const {GLTFLoader} = await import('three/addons/loaders/GLTFLoader.js');
    const packet = (await new GLTFLoader().loadAsync(packUrl)).scene;
    const replay = installEquipmentContacts(k.model.clone(true), k.manifest, packet);
    for (const [name, mesh] of source) {
      const actual = replay.get(name).geometry.getAttribute('position').array;
      const expected = mesh.geometry.getAttribute('position').array;
      check(actual.length === expected.length && expected.every((v, i) => v === actual[i]), 'Stale contact geometry on ' + name);
    }
    const contacts = new ServiceContacts(k.model, k, k.scene.getObjectByName('commissary_rich_props'), k.manifest.fixtures);
    e.prepareContacts();
    for (const [id, item] of e.fixtures) {
      const frameError = item.built.group.matrixWorld.elements.reduce((n, x, i) =>
        Math.max(n, Math.abs(x - item.physical.matrixWorld.elements[i])), 0);
      if (drawnOverSurvey.has(item.family)) {
        // The detailed drawing is the only visible surface; the surveyed solid stays the contact body unchanged.
        let legacy = 0, drawn = 0;
        item.physical.traverse(n => { if (n.isMesh && n.layers.isEnabled(0)) legacy++; });
        item.built.group.traverse(n => { if (n.isMesh && n.layers.isEnabled(0)) drawn++; });
        check(frameError < 1e-6 && legacy === 0 && drawn > 0 && item.contactTriangles === 0,
          'Incomplete drawn-over fixture: ' + id);
        fixtures.push({id, triangles: item.built.tris, hardwareFacets: 0, frameError});
        continue;
      }
      check(frameError < 1e-6 && item.contactTriangles > 0, 'Incomplete fixture fit: ' + id);
      if (item.family === 'canopy') {
        let legacy = 0;
        item.physical.traverseVisible(n => { if (n.isMesh && n.layers.isEnabled(0)) legacy++; });
        check(legacy === 0 && item.moving.length === 0 && item.contactTriangles > 500, 'Missing overhead canopy on ' + id);
        fixtures.push({id, triangles: item.built.tris, hardwareFacets: item.contactTriangles, frameError});
        continue;
      }
      if (item.family === 'speed-rack') {
        check(item.built.group === item.physical && item.physical.layers.isEnabled(0) &&
          item.physical.geometry.groups.length > 0 && item.contactTriangles > 1000,
          'The visible steel and colliding rack must share their physical nodes: ' + id);
        fixtures.push({id, triangles: item.built.tris, hardwareFacets: item.contactTriangles, frameError});
        continue;
      }
      if (item.family === 'worktable' || item.family === 'wire-shelf' || item.family === 'prep-sink') {
        check(item.moving.length === 0 && !item.physical.layers.isEnabled(0), 'Unexpected moving or duplicate fixture: ' + id);
        fixtures.push({id, triangles: item.built.tris, hardwareFacets: item.contactTriangles, frameError});
        continue;
      }
      check(item.moving.length === 1, 'Missing moving joint on ' + id);
      // The accepted GLB leaf stays in contact queries but only the linked detailed surface is drawn.
      const joint = item.moving[0];
      let legacy = 0, drawing = 0;
      joint.physical.traverseVisible(n => { if (n.isMesh && n.layers.isEnabled(0)) legacy++; });
      joint.drawing.traverseVisible(n => { if (n.isMesh && n.layers.isEnabled(0)) drawing++; });
      check(legacy === 0 && drawing > 0, 'Double or missing leaf at ' + id + ': ' + legacy + '/' + drawing);
      fixtures.push({id, triangles: item.built.tris, hardwareFacets: item.contactTriangles, frameError});
    }
    // Sweep at the height where the arm-dog's suspended GN arrested on rack 8.
    // Its left post is solid and the air between the two banks of pan runners is clear.
    const rack = e.fixtures.get('speedrack-8').physical;
    function fixtureSweep(fixture, start, end, radius = .012) {
      const id = 'fixture-clearance-probe', pos = new T.Vector3();
      const at = (point) => {
        fixture.localToWorld(pos.fromArray(point));
        return {p: [pos.x, -pos.z, pos.y], q: [0, 0, 0, 1]};
      };
      const motion = {from: at(start), to: at(end)};
      contacts.world.registerAgent({id, kind: 'vessel', planar: false,
        links: [{id: 'probe', shapes: [{kind: 'sphere', c: [0, 0, 0], r: radius}]}]});
      const result = contacts.world.resolve([{id, root: motion, links: {probe: motion}}]).agents.get(id);
      contacts.world.removeAgent(id);
      return result;
    }
    const rackSweep = (from, to, radius) => fixtureSweep(rack, from, to, radius);
    const griddle = e.fixtures.get('griddle-48-1').physical;
    const griddleSpec = k.manifest.fixtures.find(f => f.fixture_id === 'griddle-48-1');
    const [gx, gz, platenHeight] = griddleSpec.sockets.find(s => s.socket_id === 'pan_seat_platen').local_pos_m;
    const radius = .008, above = platenHeight + .09, below = platenHeight - .04;
    const platen = fixtureSweep(griddle, [gx, above, -gz], [gx, below, -gz], radius);
    const space = fixtureSweep(griddle, [gx, .045, .055], [gx, .045, -.31], radius);
    const pull = fixtureSweep(griddle, [.178, .139, .055], [.178, .139, -.075], .004);
    check(platen.contacts.some(c => c.b.fixture === griddle.name && c.normal[2] > .99) &&
      Math.abs(above + (below - above) * platen.fraction - radius - platenHeight) < .003 &&
      space.fraction === 1 && pull.contacts.some(c => c.b.node === griddle.name + '_grease_drawer'),
      'The seated plate, open leg space and grease drawer must match their surveyed solids: ' +
      JSON.stringify([platen.fraction, space.fraction, pull.contacts]));
    for (const spec of k.manifest.fixtures.filter(f => canopyParts.includes(f.fixture_id + '__canopy'))) {
      const item = e.fixtures.get(spec.fixture_id), z = -spec.local_extents_m[1] * .46;
      const skirt = fixtureSweep(item.physical, [-.08, .16, z], [.09, .16, z], .008);
      const below = fixtureSweep(item.physical, [-.08, -.075, z], [.09, -.075, z], .008);
      check(skirt.fraction < .6 && skirt.contacts.some(c => c.b.fixture === item.physical.name) && below.fraction === 1,
        'The overhead skirt must stop the elevated wrist and admit the same sweep below it on ' + spec.fixture_id);
    }
    const striking = rackSweep([.012,1.2968,.10], [.012,1.2968,-.74]);
    const clearing = rackSweep([.2605,1.2968,.10], [.2605,1.2968,-.74]);
    const slide = rackSweep([-.09,1.2785,-.33], [.10,1.2785,-.33], .006);
    const betweenSlides = rackSweep([-.09,1.3165,-.33], [.10,1.3165,-.33], .006);
    check(striking.fraction < .20 && striking.contacts.some(c => c.b.fixture === rack.name) &&
      clearing.fraction === 1 && slide.fraction < .7 && slide.contacts.some(c => c.b.fixture === rack.name) &&
      betweenSlides.fraction === 1, 'The post and folded runners must arrest only sweeps through their steel');
    const rolling = k.rack.getObjectByName('fx_speedrack_1');
    k.updateHazards({hazards: {speedrack_aisle: true}}, .2);
    check(k.rack.visible && k.rack.scale.equals(new T.Vector3(1, 1, 1)) &&
      rolling.geometry === e.fixtures.get('speedrack-1').physical.geometry &&
      rolling.children.filter(c => c.name.includes('_caster_')).every(c =>
        Math.abs(c.rotation.y - Math.PI / 2) < 1e-6 && c.rotation.z === 0),
      'The rolling cart must keep the fitted frame and all upright caster pivots');
    for (let i = 0; i < 40; i++) k.updateHazards({hazards: {}}, .1);
    // Trace the robot's dressing entry through the actual, locally adapted fascia. The neighbouring
    // stock cabinet has no such receiving bay. Both retain their separate physical doors.
    const working = e.fixtures.get('combi-rollin-1'), stock = e.fixtures.get('combi-rollin-2');
    const opening = working.aperture;
    const ray = new T.Raycaster(), direction = new T.Vector3();
    function frontHits(item, x, y) {
      ray.set(item.physical.localToWorld(new T.Vector3(x, y, 0.10)), direction.set(0, 0, -1).transformDirection(item.physical.matrixWorld));
      ray.far = 0.45;
      const solids = [];
      item.built.group.traverseVisible(n => { if (n.isMesh && n.layers.isEnabled(0)) solids.push(n); });
      return ray.intersectObjects(solids, false).length;
    }
    let clearPortalRays = 0, closedFasciaRays = 0;
    for (const dx of [0.025, 0.055, 0.082]) for (const dy of [0.045, 0.115, 0.175]) {
      const x = opening.max.x - dx, y = opening.min.y + dy;
      if (frontHits(working, x, y) === 0) clearPortalRays++;
      if (frontHits(stock, x, y) > 0) closedFasciaRays++;
    }
    check(clearPortalRays === 9 && closedFasciaRays === 9,
      'Dressing receiver or stock fascia blocked wrong ray: ' + clearPortalRays + '/' + closedFasciaRays);
    const dial = working.built.joints.get('dial'), originalDial = stock.built.joints.get('dial');
    check(dial.position.y + 0.04 < opening.min.y && originalDial.position.y - dial.position.y > 0.25,
      'Encoder or its ring cut by the receiving bay');
    const shelf = working.physical.getObjectByName('combi dressing landing shelf');
    ray.set(working.physical.localToWorld(new T.Vector3(opening.max.x - 0.07, opening.min.y + 0.065, -0.25)),
      new T.Vector3(0, -1, 0));
    ray.far = 0.070;
    check(Math.abs(ray.intersectObject(shelf)[0]?.distance - 0.065) < 0.0001, 'Dressing shelf missing below opening');
    // Explicit instrument stimulus tests only the screen binding; no additional oven is measured.
    function screenOf(item) {
      let screen;
      item.built.group.traverse(n => { if (n.material?.name === 'combi-ui') screen = n; });
      return screen;
    }
    const screen = screenOf(working), idle = screenOf(stock);
    check(!screen.visible && !idle.visible, 'Dormant oven shows the showroom sample');
    const stimulus = {fixture: 'combi-rollin-1', airC: 23, setpointC: 98, electricW: 0, capacityW: 22000};
    e.update({combi: stimulus}, 0);
    const standby = screen.material.map.image.toDataURL();
    e.update({combi: {...stimulus, airC: 64, electricW: 21900}}, 0);
    check(screen.visible && !idle.visible && screen.material.map.image.toDataURL() !== standby, 'Wrong live cavity display');
    e.update(null, 0);
    check(!screen.visible, 'Stale cavity reading after reset');
    const ctrl = new CommissaryFleetController(manifestFromKitchenFiles(k.metadata, k.manifest), 'service');
    ctrl.startServiceShift('human');
    let frame = ctrl.snapshot();
    const cad = new KitchenCadFleet();
    const gate = k.doors.find(h => h.hazard === 'walkin_door'), cooler = e.fixtures.get('walkin-cooler-14x16');
    const pair = cooler.moving[0], rod = cooler.built.joints.get('closer_rod');
    const clevis = new T.Vector3(-0.35, 0, 0), pin = pair.drawing.worldToLocal(rod.localToWorld(clevis.clone()));
    const corner = new T.Vector3(0.71, 1.82, -0.03);
    const restCorner = pair.physical.worldToLocal(pair.drawing.localToWorld(corner.clone()));
    let leafError = 0, closerError = 0;
    function step(open, props = []) {
      contacts.resolve(cad, frame, frame, [], () => {}, props, new Map(), 1 / 30, open);
      e.update(null, 1 / 30);
      leafError = Math.max(leafError, pair.drawing.localToWorld(corner.clone())
        .distanceTo(pair.physical.localToWorld(restCorner.clone())));
      closerError = Math.max(closerError, pair.drawing.localToWorld(pin.clone()).distanceTo(rod.localToWorld(clevis.clone())));
    }
    ctrl.toggleHazard('speedrack_aisle', true);
    frame = ctrl.snapshot();
    step([]);
    const rollingStart = k.rack.position.x;
    check(!contacts.last.agents.get(k.rack.name)?.contacts.some(c => c.penetrating),
      'The rolling cart must start clear of the surveyed insulated carriers');
    const overhead = new T.Mesh(new T.BoxGeometry(.055, .065, .04));
    overhead.position.copy(rolling.localToWorld(new T.Vector3(.012,1.2968,-.012)));
    overhead.position.x -= .24;
    k.scene.add(overhead);
    overhead.updateMatrixWorld();
    const obstacle = [{id: 'case-ahead-of-rack-post', holder: null, mesh: overhead}];
    for (let i = 0; i < 38; i++) step([], obstacle);
    const arrested = k.rack.position.x;
    check(arrested < rollingStart - .10 && contacts.last.agents.get(k.rack.name)?.contacts.some(
      c => c.b.fixture === 'vessel:case-ahead-of-rack-post'), 'Moving rack missed the case suspended in front of its post: ' +
      JSON.stringify({rollingStart, arrested, at: overhead.position.toArray(), hits: contacts.last.agents.get(k.rack.name)?.contacts.slice(0, 3)}));
    for (let i = 0; i < 10; i++) step([], obstacle);
    check(Math.abs(arrested - k.rack.position.x) < .001, 'Rack advanced through the suspended case');
    overhead.removeFromParent();
    for (let i = 0; i < 40; i++) step([]);
    const rollingEnd = k.rack.position.x;
    check(arrested - rollingEnd > .10 && Math.abs(rollingEnd - (6.95 + 7.65) / 2) < .002,
      'Releasing the obstruction did not free the cart to reach the aisle');
    ctrl.toggleHazard('speedrack_aisle', false);
    frame = ctrl.snapshot();
    for (let i = 0; i < 45; i++) step([]);
    let halfway;
    const all = k.doors.map(h => h.hazard);
    for (let i = 0; i < 60; i++) {
      step(all);
      if (!halfway && gate.angle > 0.85) halfway = new T.Box3().setFromObject(gate.door, true).getCenter(new T.Vector3());
    }
    const travel = Object.fromEntries(k.doors.map(h => [h.hazard, h.angle]));
    for (const h of k.doors) {
      const hits = contacts.last.agents.get(h.door.name).contacts;
      if (h.hazard === 'warmer_door') {
        // The adjacent cabinet's projecting pull arrests this 175-degree leaf before its stop.
        check(h.angle > 2.75 && h.angle < 2.90 && hits.some(c => c.b.fixture === 'fx_holding_cab_2' &&
          c.b.node === e.fixtures.get('holding-cab-2').moving[0].handle.name), 'Warmer missed the neighbouring pull: ' + JSON.stringify(hits));
      } else {
        check(h.angle >= h.joint.angle_max_rad * 0.99, h.hazard + ' jammed: ' + JSON.stringify(hits));
      }
    }
    for (let i = 0; i < 70; i++) step([]);
    check(gate.angle < 0.001 && halfway?.y > 0.5, 'Missing closed or partially-open physical reference');
    const caseMesh = new T.Mesh(new T.BoxGeometry(0.14, 0.16, 0.12));
    caseMesh.position.copy(halfway);
    k.scene.add(caseMesh);
    caseMesh.updateMatrixWorld();
    const props = [{id: 'test-suspended-case', holder: null, mesh: caseMesh}];
    for (let i = 0; i < 45; i++) step(['walkin_door'], props);
    const blocked = gate.angle;
    check(blocked > 0.1 && blocked < 1.4 && contacts.last.agents.get(gate.door.name).contacts.some(
      c => c.b.fixture === 'vessel:test-suspended-case'), 'Missing elevated case impact: ' + blocked);
    for (let i = 0; i < 25; i++) step(['walkin_door'], props);
    check(Math.abs(gate.angle - blocked) < 1e-5, 'Leaf moved through the suspended case');
    caseMesh.removeFromParent();
    for (let i = 0; i < 60; i++) step(['walkin_door']);
    check(gate.angle > 1.85 && leafError < 1e-6 && closerError < 1e-6,
      'Released door failed to follow its physical pin: ' + JSON.stringify({released: gate.angle, leafError, closerError}));
    const released = gate.angle;

    const lab = await loadKitchenMeasurements(), soup = new Stockpot(lab, 3), pasta = new Stockpot(lab, 2);
    const {initKitchenWasm} = await import('/badas_edge.js');
    const {KitchenAppliances} = await import('/appliances.js');
    const {LemonBroccoliSide} = await import('/meal_side.js');
    const {broccoliCargoMesh, setBroccoliIceFraction} = await import('/meal_side_props.js');
    const {combiSeat} = await import('/meal_combi.js');
    const {KitchenMealService, mealStations} = await import('/meal_service.js');
    const stations = mealStations(k.manifest.fixtures);
    check(await initKitchenWasm(), 'The appliance test needs the native door exchange');
    const plant = new KitchenAppliances(lab, () => contacts.applianceDoors());
    const frozen = new LemonBroccoliSide(lab), kettles = {soupKettle: soup, pastaKettle: pasta};
    const pan = broccoliCargoMesh('broccoli-stock');
    k.scene.add(pan);
    combiSeat(pan, stations.combi, false);
    pan.updateWorldMatrix(true, true);
    const panOnRack = [{id: 'broccoli-stock', mesh: pan, holder: null}];
    const wisps = item => {
      let group;
      item.built.group.traverse(n => {
        if (n.children.length && n.children.every(c => c.isSprite)) group = n;
      });
      check(group?.children.length === 50, 'Missing upstream steam sprites on ' + item.built.id);
      return group;
    };
    const steam = wisps(working);
    const idleSteam = [...e.fixtures.values()].filter(item => item.family === 'combi' && item !== working).map(wisps);
    check(idleSteam.length === 2, 'The two spare combis must be installed');
    check(frozen.pickup('broccoli-stock') && frozen.complete('broccoli-stock'), 'Frozen pan missing');
    function expose(dt) {
      plant.advance(dt, frozen, 0);
      setBroccoliIceFraction(pan, frozen.iceFraction);
      const reading = plant.snapshot(kettles);
      e.update(reading, dt);
      return reading;
    }
    for (let i = 0; i < 75; i++) step([], panOnRack);
    const cold = expose(.25).combi;
    check(cold.doorRad <= .005 && cold.electricW > 0 && cold.steamCondensationW === 0 && !steam.visible,
      'A sealed oven preheating from cold showed steam');
    for (let i = 0; i < 55; i++) expose(2.5);
    const steamed = expose(.25);
    check(steamed.combi.steamCondensationW > 0 && steam.visible && idleSteam.every(group => !group.visible) &&
      steam.children.every(s => s.material.opacity > 0), 'Measured condensation did not illuminate the working cavity');
    e.update(null, 0);
    check(!steam.visible, 'Steam persisted after the cooking state was reset');
    for (let i = 0; i < 35; i++) step(['combi_door'], panOnRack);
    e.update(steamed, 0);
    check(!steam.visible, 'A previous heat reading overrode the open physical leaf');
    const opened = expose(.25).combi;
    check(opened.doorRad > .5 && opened.steamCondensationW === 0 && opened.electricW === 0 &&
      !steam.visible && idleSteam.every(group => !group.visible), 'The open oven continued showing active steam');
    for (let i = 0; i < 75; i++) step([], panOnRack);
    for (let i = 0; i < 40; i++) expose(2.5);
    const closed = expose(.25);
    check(closed.combi.doorRad <= .005 && closed.combi.steamCondensationW > 0 && steam.visible,
      'No steam after the accepted oven door resealed');
    soup.add(1, 4, 4);
    const heat = () => e.update({range: {'range-6b-1': soup.burner(), 'range-6b-2': pasta.burner()}}, 0);
    const jets = id => e.fixtures.get(id).built.group.getObjectByName('Gas jets at the burner ports');
    heat();
    check(jets('range-6b-1').count === 0 && jets('range-6b-2').count === 0, 'Uncommanded burner');
    soup.advance(1, 'boil');
    heat();
    const ports = jets('range-6b-1'), measured = soup.burner();
    check(measured.gasW > measured.panW && measured.panW > 0 && ports.count > 0 &&
      jets('range-6b-2').count === 0, 'Gas allocation does not reach the selected head');
    const portBounds = new T.Box3(), transform = new T.Matrix4(), centre = new T.Vector3();
    for (let i = 0; i < ports.count; i++) {
      ports.getMatrixAt(i, transform);
      portBounds.expandByPoint(centre.setFromMatrixPosition(transform));
    }
    check(portBounds.getSize(new T.Vector3()).length() < 0.24, 'Uncommanded second gas ring lit');
    soup.advance(1, 'off');
    heat();
    check(!ports.visible && ports.count === 0, 'Shut gas valve left a lit ring');
    soup.advance(1, 'boil');
    heat();
    const camera = new T.PerspectiveCamera(58, 1, 0.025, 70);
    camera.position.set(13.23, 1.5, -8.00);
    camera.lookAt(14.50, 0.84, -8.36);
    const view = await createKitchenRenderer(document.getElementById('view'), k.scene, camera, route, [], fixtureMaterialSetup([k.scene]));
    check(view.route === route, 'Renderer route refused: ' + JSON.stringify(view.attempts));
    if (view.route === 'webgl2') {
      // This is the same room and exposure used by the normal browser player.
      const {RoomEnvironment} = await import('three/addons/environments/RoomEnvironment.js');
      const pmrem = new T.PMREMGenerator(view.renderer), room = new RoomEnvironment();
      k.scene.environment = pmrem.fromScene(room, 0.04).texture;
      k.scene.environmentIntensity = 0.55;
      room.dispose();
      pmrem.dispose();
    }
    // Two FPV readbacks from the same camera isolate pixels contributed by the dressed fixture.
    async function pixels() { const {readback} = await view.renderFpv(camera); return new Uint8Array(await readback); }
    const range = e.fixtures.get('range-6b-1').built.group;
    const withRange = await pixels();
    range.visible = false;
    const withoutRange = await pixels();
    range.visible = true;
    // The crew reuses one posed camera. Queuing the next eye while an earlier
    // copy maps must preserve three distinct images from the same physical tick.
    const poses = [
      [[13.23, 1.50, -8.00], [14.50, .84, -8.36]],
      [[13.37, 1.44, -9.63], [14.54, 1.0, -10.43]],
      [[7.65, 1.72, -1.85], [4.85, 1.10, -2.71]],
    ];
    const sensors = poses.map(() => ({}));
    async function crewPixels(overlap, tick) {
      const captured = [], started = performance.now();
      for (const [i, [eye, aim]] of poses.entries()) {
        camera.position.fromArray(eye);
        camera.lookAt(...aim);
        const {readback} = await view.renderFpv(camera, tick, sensors[i]);
        captured.push(overlap ? readback : await readback);
      }
      const frames = await Promise.all(captured);
      return {ms: performance.now() - started, frames};
    }
    const reference = (await crewPixels(false, 1)).frames.map(bytes => bytes.slice());
    const same = (a, b) => a.length === b.length && a.every((v, i) => b[i] === v);
    check(reference.every((bytes, i) => reference.slice(i + 1).every(other => !same(bytes, other))),
      'The three camera poses must see different views');
    const eyeCopiesMs = {sequential: [], overlapping: []};
    for (const [i, overlap] of [true, false, false, true, true, false].entries()) {
      const result = await crewPixels(overlap, i + 2);
      check(new Set(result.frames.map(bytes => bytes.buffer)).size === sensors.length &&
        result.frames.every((bytes, k) => same(bytes, reference[k])), 'A crew read changed pixels or shared its destination');
      eyeCopiesMs[overlap ? 'overlapping' : 'sequential'].push(result.ms);
    }
    let drawn = 0;
    for (let i = 0; i < withRange.length; i += 4) {
      if (Math.abs(withRange[i] - withoutRange[i]) + Math.abs(withRange[i + 1] - withoutRange[i + 1]) +
          Math.abs(withRange[i + 2] - withoutRange[i + 2]) > 16) drawn++;
    }
    check(drawn > 1000 && withRange.length === 256 * 256 * 4, 'Equipment did not reach the eye camera: ' + drawn);
    e.update(plant.snapshot(kettles), 1 / 30);
    camera.position.set(13.37, 1.44, -9.63);
    camera.lookAt(14.54, 1.0, -10.43);
    const wet = await pixels();
    steam.visible = false;
    const dry = await pixels();
    const unchanged = await pixels();
    steam.visible = true;
    let steamPixels = 0, unchangedPixels = 0;
    const changed = (a, b, i) => Math.abs(a[i] - b[i]) > 2 ||
      Math.abs(a[i + 1] - b[i + 1]) > 2 || Math.abs(a[i + 2] - b[i + 2]) > 2;
    for (let i = 0; i < wet.length; i += 4) {
      if (changed(wet, dry, i)) steamPixels++;
      if (changed(dry, unchanged, i)) unchangedPixels++;
    }
    check(unchangedPixels === 0 && steamPixels > 50, 'Unexpected eye-camera delta: ' + JSON.stringify({steamPixels, unchangedPixels}));
    globalThis.aimEquipment = async (eye, target) => {
      camera.position.fromArray(eye);
      camera.lookAt(...target);
      await view.render();
    };
    // Starting a shift resets the appliances. Capture the powered drawings first, then the actual staffed pass.
    globalThis.measureWorktables = async () => {
      const {MealProps} = await import('/meal_props.js'), {MealWorkcell} = await import('/meal_workcell.js');
      const {parseStaffManifest} = await import('/kitchen_staff.js'), {KitchenStaffView} = await import('/staff_rig.js');
      const rigs = parseStaffManifest(await (await fetch('/kitchen/staff/staff_rig_manifest.json')).json());
      const pageText = await (await fetch('/service-page')).text();
      const panel = new DOMParser().parseFromString(pageText, 'text/html').getElementById('meal-service');
      panel.hidden = true;
      document.body.append(panel);
      const staff = await KitchenStaffView.load(rigs, ['p50', 'p95']);
      const meal = await MealProps.load(stations);
      const cell = new MealWorkcell({scene: k.scene, controller: ctrl, cadFleet: cad, contacts, manifest: k.manifest},
        stations, rigs, lab, meal, staff);
      cell.start('human', 'soup-and-broccoli', new KitchenMealService(stations, lab, 'human', 'soup-and-broccoli', 'pass'));
      const noPrediction = {source:'idle', frame_seq:0, latency_ms:0, collision_risk:0, steering_rad:0, accel_mps2:0, speed_mps:0};
      let live = ctrl.snapshot();
      for (let tick = 0; tick < 90; tick++) {
        cell.beforeStep(1 / 30, live);
        live = ctrl.step(1 / 30, noPrediction);
        cell.afterStep(live);
      }
      cell.syncVisuals();
      check(staff.group.children.length === 2 && meal.cargo.get('pasta-pan').visible, 'Serving crew and GN missing at the pass');
      const baseline = (await new GLTFLoader().loadAsync('/kitchen/assets/commissary_catering_3200.glb')).scene;
      finishPbrMaterials(baseline);
      const tables = [...e.fixtures.values()].filter(item => item.family === 'worktable').map(item => {
        const original = item.physical.clone(false);
        original.geometry = baseline.getObjectByName(item.physical.name).geometry;
        original.castShadow = true;
        original.receiveShadow = true;
        original.layers.set(0);
        original.visible = false;
        item.physical.parent.add(original);
        return {original, drawing: item.built.group};
      });
      function tableMode(fitted) {
        for (const t of tables) {t.original.visible = !fitted; t.drawing.visible = fitted;}
        camera.position.set(6.94, 1.48, -12.76);
        camera.lookAt(5.16, .79, -14.10);
      }
      tableMode(false);
      const coarse = await pixels();
      tableMode(true);
      const formed = await pixels(), repeat = await pixels();
      let worktablePixels = 0, movingPixels = 0;
      for (let i = 0; i < coarse.length; i += 4) {
        if (changed(coarse, formed, i)) worktablePixels++;
        if (changed(formed, repeat, i)) movingPixels++;
      }
      check(worktablePixels > 500 && movingPixels === 0,
        'Unexpected worktable camera difference: ' + JSON.stringify({worktablePixels, movingPixels}));
      globalThis.showPassTable = async fitted => {tableMode(fitted); await view.render();};
      globalThis.showRawRinse = async () => {
        const raw = new KitchenMealService(stations, lab, 'human', 'minestrone', 'storage');
        cell.start('human', 'minestrone', raw);
        live = ctrl.snapshot();
        for (let tick = 0; tick < 30 * 300 && !raw.washingProduce; tick++) {
          cell.beforeStep(1 / 30, live);
          live = ctrl.step(1 / 30, noPrediction);
          cell.afterStep(live);
        }
        cell.syncVisuals();
        const water = meal.rinse.spray, fraction = meal.rinseCoverage();
        check(raw.completed.has('produce') && raw.rinseValveOpen && raw.washingProduce && water.visible && fraction > 0,
          'No raw produce and open spray at the measured sink: ' + JSON.stringify([...raw.completed]));
        camera.position.set(.73, 1.72, -18.57);
        camera.lookAt(1.97, 1.00, -19.04);
        const wet = await pixels();
        water.visible = false;
        const dry = await pixels(), repeated = await pixels();
        water.visible = true;
        let sprayPixels = 0, drift = 0;
        for (let i = 0; i < wet.length; i += 4) {
          if (changed(wet, dry, i)) sprayPixels++;
          if (changed(dry, repeated, i)) drift++;
        }
        check(sprayPixels > 10 && drift === 0, 'Unexpected sink spray camera change: ' + JSON.stringify({sprayPixels, drift}));
        await view.render();
        globalThis.displaceRinseTray = async () => {
          const {kitchenLocalPoseFromThreeMatrix} = await import('/spatial_contacts.js');
          const sink = e.fixtures.get('veg-sink-prep-1').physical, tray = meal.cargo.get('produce');
          const pose = kitchenLocalPoseFromThreeMatrix(tray.matrixWorld);
          const at = sink.worldToLocal(tray.getWorldPosition(new T.Vector3())), dx = 1.091 - at.x;
          const moved = {p: [pose.p[0] + dx, pose.p[1], pose.p[2] + dx * .015 / .579], q: pose.q};
          const support = contacts.world.restingSupport('produce', moved, sink.name, .002, .88);
          check(support && support.gap_m >= -.002, 'Displaced tray lacks real drainboard support: ' + JSON.stringify({at, moved}));
          const washing = [...raw.assignments.values()].find(a => a.id === 'wash'), progress = washing.progress;
          const airOnly = new KitchenAppliances(lab, () => contacts.applianceDoors()), kg = raw.lots.produce.kg;
          const beforeC = raw.appliances.produceC;
          airOnly.produceC = beforeC;
          airOnly.advanceSinkTray(3 / 30, kg, 0);
          const expectedDryC = airOnly.produceC;
          airOnly.produceC = beforeC;
          airOnly.advanceSinkTray(3 / 30, kg, 3 / 30);
          const expectedWetC = airOnly.produceC;
          meal.accept('produce', moved);
          for (let tick = 0; tick < 3; tick++) {
            cell.beforeStep(1 / 30, live);
            live = ctrl.step(1 / 30, noPrediction);
            cell.afterStep(live);
          }
          const fraction = meal.rinseCoverage(), elapsed = washing.progress - progress;
          check(raw.rinseValveOpen && !raw.washingProduce && fraction === 0 && elapsed === 0,
            'Off-target flow washed the original tray: ' + JSON.stringify({fraction, elapsed, dx, open:raw.rinseValveOpen}));
          const acceptedC = raw.appliances.produceC;
          check(Math.abs(acceptedC - expectedDryC) < 1e-8 && Math.abs(acceptedC - expectedWetC) > 1e-5,
            'Open-water heat reached a dry tray: ' + JSON.stringify({acceptedC, expectedDryC, expectedWetC}));
          return {displacedM: dx, supportGapM: support.gap_m, fraction, creditedS: elapsed, acceptedC, expectedDryC, expectedWetC};
        };
        return {elapsedS: raw.elapsedS, fraction, sprayPixels};
      };
      return worktablePixels;
    };
    return {route: view.route, fixtures, clearPortalRays, closedFasciaRays, travel, blocked, released, leafError, closerError,
      rackSweeps: {post: striking.fraction, channel: clearing.fraction, runner: slide.fraction, between: betweenSlides.fraction},
      rollingRack: {start: rollingStart, arrested, end: rollingEnd, obstructionHeightM: overhead.position.y},
      gasW: measured.gasW, panW: measured.panW, litPorts: ports.count, eyePixels: drawn, eyeCopiesMs,
      steamCondensationW: closed.combi.steamCondensationW, steamPixels};
  }, {route: values.renderer, bake: values['bake-contacts'], packUrl: contactPack, crewShadows: values['crew-shadows']});
  assert.deepEqual(errors, []);
  if (values['crew-shadows']) {
    console.log(JSON.stringify(result));
    assert(result.sharedMedianMs < result.baselineMedianMs, 'Sharing the overview shadow did not improve median four-camera time');
  } else if (values['bake-contacts']) {
    await writeFile(resolve(root, '.' + contactPack), Buffer.from(result.data, 'base64'));
    console.log(JSON.stringify({parts: result.parts, facets: result.facets, file: contactPack}));
  } else {
    assert.equal(result.fixtures.length, 50);
    if (values.out) {
      const views = [
        ['range', [13.23, 1.50, -8.00], [14.50, 0.84, -8.36]],
        ['four-zone-griddle', [13.38, 1.40, -6.63], [14.74, .82, -7.10]],
        ['dry-pantry-shelving', [10.05, 1.42, -.91], [11.19, .94, -2.70]],
        ['combi', [13.37, 1.44, -9.63], [14.54, 1.00, -10.43]],
        ['walkin', [7.65, 1.72, -1.85], [4.85, 1.10, -2.71]],
        ['speed-rack', [11.74, 1.59, -11.82], [10.76, .96, -10.34]],
        ['extraction-canopy', [12.72, 1.69, -9.22], [14.58, 2.44, -7.95]],
        ['blast-chiller-and-ice', [6.95, 1.55, -8.35], [5.05, 0.95, -9.55]],
        ['kettle-and-tilt-skillet', [12.55, 1.62, -3.55], [14.65, 0.82, -4.75]],
        ['prep-slicer-processor', [2.35, 1.5, -13.15], [1.75, 0.96, -11.95]],
        ['dish-line', [11.05, 1.75, -16.4], [11.1, 1.0, -19.0]],
      ];
      for (const [name, eye, target] of views) {
        await page.evaluate(([eye, target]) => globalThis.aimEquipment(eye, target), [eye, target]);
        await page.screenshot({path: resolve(values.out, name + '.png')});
      }
    }
    result.worktablePixels = await page.evaluate(() => globalThis.measureWorktables());
    if (values.out) {
      for (const [name, fitted] of [['before', false], ['after', true]]) {
        await page.evaluate(fitted => globalThis.showPassTable(fitted), fitted);
        await page.screenshot({path: resolve(values.out, 'serving-table-' + name + '.png')});
      }
    }
    result.rinse = await page.evaluate(() => globalThis.showRawRinse());
    if (values.out) await page.screenshot({path: resolve(values.out, 'vegetable-rinse.png')});
    result.displacedRinse = await page.evaluate(() => globalThis.displaceRinseTray());
    assert.deepEqual(errors, []);
    console.log(JSON.stringify(result));
  }
} finally {
  await browser?.close();
  server.stop(true);
}
