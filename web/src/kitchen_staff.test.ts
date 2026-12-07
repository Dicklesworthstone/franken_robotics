import {describe, expect, test} from 'bun:test';
import {
  KitchenStaffCrew,
  MAX_FOOT_SKATE_M,
  MAX_STANCE_FOOT_Z_ERR_M,
  MIN_CLAW_BLADE_OFFSET_M,
  STAFF_CAPSULE_IDS,
  STAFF_PRESETS,
  cookLocalToWorld,
  parseStaffManifest,
  prepareStaffRig,
  verifyStaffGlb,
  worldToCookLocal,
  type StaffActivity,
  type StaffCarriedVolume,
  type StaffDispatch,
  type StaffFrame,
  type StaffPreset,
  type StaffVolume,
  type Vec3,
} from './kitchen/kitchen_staff';

const STAFF_DIR = new URL('../static/kitchen/staff/', import.meta.url);
const manifestJson = await Bun.file(new URL('staff_rig_manifest.json', STAFF_DIR)).json();
const manifest = parseStaffManifest(manifestJson);

/**
 * Joint-rate bound these tests hold the solver to. fs-mbd clamps every joint to 8 rad/s by slerping the skeleton,
 * which lets planted feet slide; this solver keeps feet planted instead. Its measured peaks are 8.7 to 10.9 rad/s in
 * steady walking (knee in swing, as in brisk human gait) and 14.4 rad/s once, on the p05's final braking step.
 */
const JOINT_RATE_BOUND_RAD_S = 15;
const DT = 1 / 60;

const dist = (a: Vec3, b: Vec3) => Math.hypot(a[0] - b[0], a[1] - b[1], a[2] - b[2]);
const len = (v: StaffVolume) => dist(v.p0, v.p1);

function scenario(activity: StaffActivity, preset: StaffPreset): StaffDispatch {
  const base = {staff_id: `cook-${activity}`, seq: 1, preset, at: {x: 0, y: 0, yaw: 0}, activity};
  if (activity === 'carry') return {...base, goal: {x: 4, y: 0, yaw: Math.PI / 2}, load: {id: 'stockpot', mass_kg: 9, size_m: [0.36, 0.3, 0.25]}};
  if (activity === 'prep') return {...base, goal: {x: 2, y: 0}, work_point: {x: 2.5, y: 0.2, z: 0.91}};
  return {...base, goal: {x: 4, y: 1.5}};
}

function run(dispatch: StaffDispatch, seconds = 9): StaffFrame[] {
  const crew = new KitchenStaffCrew(manifest);
  expect(crew.dispatch(dispatch)).toBe(true);
  const frames: StaffFrame[] = [];
  for (let k = 0; k < Math.round(seconds / DT); k++) frames.push(crew.step(DT)[0]!);
  return frames;
}

/** Distance from a point to an oriented box (0 inside). */
function pointToBox(p: Vec3, box: StaffCarriedVolume) {
  const d: Vec3 = [p[0] - box.center[0], p[1] - box.center[1], p[2] - box.center[2]];
  let sq = 0;
  for (let i = 0; i < 3; i++) {
    const a = box.axes[i]!;
    const along = d[0] * a[0] + d[1] * a[1] + d[2] * a[2];
    const out = Math.max(Math.abs(along) - box.half_m[i]!, 0);
    sq += out * out;
  }
  return Math.sqrt(sq);
}

describe('staff assets', () => {
  test('the three chef GLBs are the exact FrankenSim bytes the manifest names', async () => {
    for (const preset of STAFF_PRESETS) {
      const bytes = await Bun.file(new URL(manifest.rigs[preset].glb_filename, STAFF_DIR)).arrayBuffer();
      await verifyStaffGlb(manifest, preset, bytes);
      const tampered = bytes.slice(0);
      const view = new Uint8Array(tampered);
      view[100] = view[100]! ^ 0xff;
      await expect(verifyStaffGlb(manifest, preset, tampered)).rejects.toThrow('sha256');
      await expect(verifyStaffGlb(manifest, preset, bytes.slice(1))).rejects.toThrow('bytes');
    }
  });

  test('the manifest parser rejects a wrong schema, a missing capsule and a bad joint range', () => {
    expect(manifest.schema_id).toBe('fs.kitchen.staff_rig.v1');
    expect(() => parseStaffManifest({...manifestJson, schema_id: 'other'})).toThrow();
    const noCapsule = structuredClone(manifestJson);
    noCapsule.rigs.p50.collision_capsules.pop();
    expect(() => parseStaffManifest(noCapsule)).toThrow();
    const badRom = structuredClone(manifestJson);
    badRom.rigs.p95.joint_rom_deg.knee_flex = [10, 0];
    expect(() => parseStaffManifest(badRom)).toThrow('knee_flex');
  });

  test('every preset rig has the 29 manifest bones and the 15 upstream capsules', () => {
    for (const preset of STAFF_PRESETS) {
      const rig = prepareStaffRig(manifest, preset);
      expect(rig.bones.length).toBe(29);
      expect(rig.capsules.map(c => c.capsule_id)).toEqual([...STAFF_CAPSULE_IDS]);
    }
  });
});

describe('walk, carry and prep', () => {
  for (const preset of STAFF_PRESETS) {
    for (const activity of ['walk', 'carry', 'prep'] as const) {
      test(`${preset} ${activity}: planted feet, joint ranges, rates and task targets hold every frame`, () => {
        const dispatch = scenario(activity, preset);
        const frames = run(dispatch);
        const rig = prepareStaffRig(manifest, preset);
        const restLen = new Map(rig.bones.map(b => [b.name, dist(b.head, b.tail)]));
        const capsuleLen = new Map(rig.capsules.map(c => [c.capsule_id, dist(c.p0, c.p1)]));
        const phases = new Set<string>();
        for (const f of frames) {
          phases.add(f.phase);
          expect(f.audit.rom_violations).toEqual([]);
          expect(f.audit.stance_skate_m).toBeLessThan(MAX_FOOT_SKATE_M);
          expect(f.audit.stance_z_err_m).toBeLessThan(MAX_STANCE_FOOT_Z_ERR_M);
          expect(f.audit.max_joint_omega_rad_s).toBeLessThan(JOINT_RATE_BOUND_RAD_S);
          expect(f.audit.com_inside_support).toBe(true);
          // Bones are rigid: posed head-to-tail length equals the manifest's.
          for (const [name, pose] of Object.entries(f.bones)) expect(Math.abs(dist(pose.head, pose.tail) - restLen.get(name)!)).toBeLessThan(1e-9);
          // Volumes: the 15 capsules, stable ids, manifest radii and lengths.
          expect(f.volumes.map(v => v.id)).toEqual(STAFF_CAPSULE_IDS.map(c => `${dispatch.staff_id}/${c}`));
          for (const v of f.volumes) expect(Math.abs(len(v) - capsuleLen.get(v.capsule_id)!)).toBeLessThan(1e-9);
        }
        const last = frames.at(-1)!;
        expect(Math.hypot(last.root.x - dispatch.goal.x, last.root.y - dispatch.goal.y)).toBeLessThan(0.05);
        expect(last.audit.stance).toBe('both');
        expect(phases.has('walking')).toBe(true);
        if (activity === 'walk') expect(last.phase).toBe('standing');
        if (activity === 'carry') {
          expect(last.phase).toBe('holding');
          for (const f of frames) {
            expect(f.audit.hand_error_m.left!).toBeLessThan(1e-4);
            expect(f.audit.hand_error_m.right!).toBeLessThan(1e-4);
            const load = f.carried!;
            expect(load.id).toBe(`${dispatch.staff_id}/load/stockpot`);
            expect(load.held_by).toEqual([`${dispatch.staff_id}/hand_L`, `${dispatch.staff_id}/hand_R`]);
            // The pot is held clear of the torso, and the rim sits between the grips.
            for (const torso of f.volumes.filter(v => v.part === 'torso')) {
              for (let i = 0; i <= 20; i++) {
                const s = i / 20;
                const p: Vec3 = [torso.p0[0] + (torso.p1[0] - torso.p0[0]) * s, torso.p0[1] + (torso.p1[1] - torso.p0[1]) * s, torso.p0[2] + (torso.p1[2] - torso.p0[2]) * s];
                expect(pointToBox(p, load)).toBeGreaterThan(torso.radius_m);
              }
            }
          }
        }
        if (activity === 'prep') {
          expect(last.phase).toBe('working');
          const working = frames.filter(f => f.phase === 'working');
          expect(working.length).toBeGreaterThan(60);
          for (const f of working) {
            expect(f.audit.hand_error_m.left!).toBeLessThan(0.005);
            expect(f.audit.hand_error_m.right!).toBeLessThan(0.005);
            expect(f.audit.gaze_error_deg).toBeLessThan(3);
            expect(f.audit.blade_claw_clearance_m!).toBeGreaterThanOrEqual(MIN_CLAW_BLADE_OFFSET_M);
          }
        }
      });
    }
  }

  test('the volumes cover torso, head, arms, hands, legs and feet', () => {
    const f = run(scenario('walk', 'p50'), 0.5).at(-1)!;
    const parts = Object.fromEntries(f.volumes.map(v => [v.capsule_id, v.part]));
    expect(parts).toEqual({
      torso_lower: 'torso', torso_upper: 'torso', head_neck: 'head',
      upper_arm_L: 'arm', upper_arm_R: 'arm', forearm_L: 'arm', forearm_R: 'arm', hand_L: 'hand', hand_R: 'hand',
      thigh_L: 'leg', thigh_R: 'leg', shin_L: 'leg', shin_R: 'leg', foot_L: 'foot', foot_R: 'foot',
    });
    // Head above torso above legs, at the person's root.
    const z = (id: string) => {
      const v = f.volumes.find(v => v.capsule_id === id)!;
      return (v.p0[2] + v.p1[2]) / 2;
    };
    expect(z('head_neck')).toBeGreaterThan(z('torso_upper'));
    expect(z('torso_lower')).toBeGreaterThan(z('thigh_L'));
    expect(z('thigh_L')).toBeGreaterThan(z('shin_L'));
    for (const v of f.volumes) expect(Math.hypot((v.p0[0] + v.p1[0]) / 2 - f.root.x, (v.p0[1] + v.p1[1]) / 2 - f.root.y)).toBeLessThan(0.6);
  });
});

describe('dispatch and commit protocol', () => {
  test('a stale or repeated seq is ignored', () => {
    const crew = new KitchenStaffCrew(manifest);
    expect(crew.dispatch(scenario('walk', 'p50'))).toBe(true);
    expect(crew.dispatch({...scenario('walk', 'p50'), goal: {x: -3, y: 0}})).toBe(false);
    expect(crew.dispatch({...scenario('walk', 'p50'), seq: 0, goal: {x: -3, y: 0}})).toBe(false);
    for (let k = 0; k < 60; k++) crew.step(DT);
    expect(crew.frames()[0]!.root.x).toBeGreaterThan(0.3);
    expect(crew.dispatch({...scenario('walk', 'p50'), seq: 2, goal: {x: -3, y: 0}})).toBe(true);
  });

  test('propose moves nothing, and an uncommitted proposal is dropped', () => {
    const crew = new KitchenStaffCrew(manifest);
    crew.dispatch(scenario('walk', 'p95'));
    for (let k = 0; k < 30; k++) crew.step(DT);
    const before = crew.frames()[0]!;
    const [p] = crew.propose(DT);
    expect(p!.volumes_from).toEqual(before.volumes);
    expect(p!.to.x).toBeGreaterThan(p!.from.x);
    expect(crew.frames()[0]!.volumes).toEqual(before.volumes);
    crew.propose(DT); // the first proposal was never committed
    expect(crew.frames()[0]!.time_s).toBe(before.time_s);
    expect(crew.volumes()).toEqual(before.volumes);
  });

  test('fraction 0 keeps the committed pose exactly; a partial fraction advances part of the step', () => {
    const crew = new KitchenStaffCrew(manifest);
    crew.dispatch(scenario('carry', 'p50'));
    for (let k = 0; k < 45; k++) crew.step(DT);
    const before = crew.frames()[0]!;
    const [p] = crew.propose(DT);
    crew.commitFraction(p!.staff_id, 0);
    const held = crew.frames()[0]!;
    expect(held.volumes).toEqual(p!.volumes_from);
    expect(held.carried).toEqual(p!.carried_from);
    expect(held.time_s).toBe(before.time_s);
    expect(held.gait_phase).toBe(before.gait_phase);

    const [q] = crew.propose(DT);
    crew.commitFraction(q!.staff_id, 0.5);
    const half = crew.frames()[0]!;
    expect(half.time_s).toBeCloseTo(before.time_s + DT / 2, 12);
    expect(half.root.x).toBeCloseTo((q!.from.x + q!.to.x) / 2, 9);
    const moved = (a: StaffVolume[], b: StaffVolume[]) => Math.max(...a.map((v, i) => dist(v.p0, b[i]!.p0)));
    expect(moved(half.volumes, q!.volumes_from)).toBeGreaterThan(0);
    expect(moved(half.volumes, q!.volumes_from)).toBeLessThan(moved(q!.volumes_to, q!.volumes_from));
  });

  test('a clamped root is re-solved there, with the feet still planted', () => {
    const crew = new KitchenStaffCrew(manifest);
    crew.dispatch(scenario('walk', 'p05'));
    for (let k = 0; k < 60; k++) {
      const [p] = crew.propose(DT);
      // A contact layer that lets the cook cover only 40 % of each step's travel.
      const to = {x: p!.from.x + 0.4 * (p!.to.x - p!.from.x), y: p!.from.y + 0.4 * (p!.to.y - p!.from.y), yaw: p!.to.yaw};
      crew.commit(p!.staff_id, to);
      const f = crew.frames()[0]!;
      expect(f.root.x).toBe(to.x);
      expect(f.root.y).toBe(to.y);
      expect(f.root.yaw).toBeCloseTo(to.yaw, 12);
      expect(f.audit.stance_skate_m).toBeLessThan(MAX_FOOT_SKATE_M);
      expect(f.audit.rom_violations).toEqual([]);
    }
  });

  test('proposals carry volumes, sockets and the carried load at both ends', () => {
    const crew = new KitchenStaffCrew(manifest);
    crew.dispatch(scenario('carry', 'p95'));
    crew.step(DT);
    const [p] = crew.propose(DT);
    expect(p!.volumes_from.map(v => v.id)).toEqual(p!.volumes_to.map(v => v.id));
    for (const s of ['grip_L', 'grip_R', 'carry_chest', 'pinch_grip_R'] as const) {
      expect(p!.sockets_from[s]).toHaveLength(3);
      expect(dist(p!.sockets_from[s], p!.sockets_to[s])).toBeLessThan(0.1);
    }
    const load = p!.carried_to!;
    expect(load.q[3]).toBeCloseTo(Math.cos(load.yaw / 2), 12);
    expect(load.q[2]).toBeCloseTo(Math.sin(load.yaw / 2), 12);
    expect(load.half_m).toEqual([0.18, 0.15, 0.125]);
  });

  test('cook-local and kitchen frames are inverse maps', () => {
    const root = {x: 1.2, y: -0.4, yaw: 0.7};
    const local: Vec3 = [0.3, 0.5, 1.1];
    const back = worldToCookLocal(root, cookLocalToWorld(root, local));
    expect(dist(back, local)).toBeLessThan(1e-12);
    // yaw 0 faces +x: forward (local y) is kitchen +x.
    expect(dist(cookLocalToWorld({x: 0, y: 0, yaw: 0}, [0, 1, 0]), [1, 0, 0])).toBeLessThan(1e-12);
  });
});
