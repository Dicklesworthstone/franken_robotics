import {describe, expect, test} from 'bun:test';
import {
  COOK_LEG_MASS_FRACTION,
  COOK_PELVIS_MASS_FRACTION,
  COOK_UPPER_BODY_MASS_FRACTION,
  KitchenStaffCrew,
  MAX_FOOT_SKATE_M,
  MAX_STANCE_FOOT_Z_ERR_M,
  MIN_CLAW_BLADE_OFFSET_M,
  HEAVY_DUAL_HAND_THRESHOLD_KG,
  STAFF_CAPSULE_IDS,
  STAFF_CHEST_CARRY_SHARE,
  STAFF_FACING_WALK_MAX_M,
  STAFF_FACING_WALK_MAX_SPEED_M_S,
  STAFF_GESTURES,
  STAFF_PRESETS,
  cookLocalToWorld,
  cookProjectedComLocalY,
  inSupportPolygon,
  parseStaffManifest,
  prepareStaffRig,
  verifyStaffGlb,
  worldToCookLocal,
  type StaffActivity,
  type StaffCarriedVolume,
  type StaffDispatch,
  type StaffFrame,
  type StaffGesture,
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
const lerp3 = (a: Vec3, b: Vec3, u: number): Vec3 => [a[0] + (b[0] - a[0]) * u, a[1] + (b[1] - a[1]) * u, a[2] + (b[2] - a[2]) * u];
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

  test('a CCD-shortened loaded step publishes the tested feet, fingers, momentum and time into the next proposal', () => {
    const crew = new KitchenStaffCrew(manifest), reference = new KitchenStaffCrew(manifest);
    const cmd = scenario('carry', 'p50');
    for (const c of [crew, reference]) {
      c.dispatch(cmd);
      for (let i = 0; i < 32; i++) c.step(DT);
    }
    let greatestBend = 0;
    for (let i = 0; i < 30; i++) {
      const f = [0, 0.2, 0.8, 1, 0.5][i % 5]!;
      const before = crew.frames()[0]!, pending = crew.propose(DT)[0]!;
      reference.propose(DT);
      const sample = crew.previewFraction(cmd.staff_id, f);
      for (const [k, v] of sample.volumes_to.entries()) {
        const a = pending.volumes_from[k]!.p0, b = pending.volumes_to[k]!.p0;
        greatestBend = Math.max(greatestBend, dist(v.p0, [a[0]+f*(b[0]-a[0]), a[1]+f*(b[1]-a[1]), a[2]+f*(b[2]-a[2])]));
      }
      expect(crew.frames()[0]).toEqual(before);
      crew.commitFraction(cmd.staff_id, f);
      reference.commit(cmd.staff_id, sample.to, f);
      const actual = crew.propose(DT)[0]!;
      expect(actual.from).toEqual(sample.to);
      expect(actual.volumes_from).toEqual(sample.volumes_to);
      expect(actual.hands!.from).toEqual(sample.hands!.to);
      expect(actual.sockets_from).toEqual(sample.sockets_to);
      expect(actual.carried_from).toEqual(sample.carried_to);
      expect(crew.frames()[0]!.time_s).toBeCloseTo(before.time_s + f * DT, 12);
      expect(actual).toEqual(reference.propose(DT)[0]!);
    }
    expect(greatestBend).toBeGreaterThan(0.0001);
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

describe('facing-held walks (service backstep)', () => {
  /** The walk-in cooler dock: the cook faces into the walk-in (-x); the doorway is behind the tray. */
  const DOCK = {x: 5.48, y: 2.77, yaw: Math.PI};
  const TRAY = {id: 'sheet-pan', mass_kg: 6, size_m: [0.33, 0.46, 0.06] as Vec3};
  const yawErr = (yaw: number, want: number) => Math.abs(Math.atan2(Math.sin(yaw - want), Math.cos(yaw - want)));
  /** A crew with one cook settled at the dock holding the tray (or empty-handed). */
  const atDock = (preset: StaffPreset, activity: 'carry' | 'walk' = 'carry') => {
    const crew = new KitchenStaffCrew(manifest);
    crew.dispatch({staff_id: 'cook', seq: 1, preset, at: DOCK, goal: DOCK, activity, ...(activity === 'carry' ? {load: TRAY} : {})});
    for (let k = 0; k < 90; k++) crew.step(DT);
    return crew;
  };
  const healthy = (f: StaffFrame, rateBound = JOINT_RATE_BOUND_RAD_S) => {
    expect(f.audit.rom_violations).toEqual([]);
    expect(f.audit.stance_skate_m).toBeLessThan(MAX_FOOT_SKATE_M);
    expect(f.audit.stance_z_err_m).toBeLessThan(MAX_STANCE_FOOT_Z_ERR_M);
    expect(f.audit.max_joint_omega_rad_s).toBeLessThan(rateBound);
    expect(f.audit.com_inside_support).toBe(true);
  };

  for (const preset of STAFF_PRESETS) {
    test(`${preset}: a loaded 0.45 m backstep keeps the dock yaw, steps the feet back and never moves the tray toward the door`, () => {
      const crew = atDock(preset);
      const start = crew.frames()[0]!;
      const goal = {x: DOCK.x + 0.45, y: DOCK.y};
      expect(crew.dispatch({staff_id: 'cook', seq: 2, goal, activity: 'carry', load: TRAY, walk_facing_rad: DOCK.yaw})).toBe(true);
      const plants: Record<'L' | 'R', number[]> = {L: [], R: []};
      let prev = start;
      let walked = false;
      for (let k = 0; k < 240; k++) {
        const f = crew.step(DT)[0]!;
        // Backward steps are shorter and land ball first; they stay well inside the suite's joint-rate bound.
        healthy(f, 12);
        expect(yawErr(f.root.yaw, DOCK.yaw)).toBeLessThan(1e-12);
        expect(f.speed_m_s).toBeGreaterThanOrEqual(0);
        expect(f.speed_m_s).toBeLessThanOrEqual(STAFF_FACING_WALK_MAX_SPEED_M_S + 1e-12);
        walked ||= f.phase === 'walking';
        // Straight out: never toward the door, never sideways; the tray goes with the body.
        expect(f.root.x).toBeGreaterThanOrEqual(prev.root.x - 1e-12);
        expect(Math.abs(f.root.y - DOCK.y)).toBeLessThan(1e-9);
        expect(f.carried!.center[0]).toBeGreaterThanOrEqual(start.carried!.center[0] - 1e-9);
        expect(f.audit.hand_error_m.left!).toBeLessThan(1e-4);
        expect(f.audit.hand_error_m.right!).toBeLessThan(1e-4);
        // The eyes stay ahead, on the tray side, rather than turning to the waypoint behind.
        expect(Math.abs(f.audit.joint_angles_deg.neck_yaw)).toBeLessThan(1);
        for (const side of ['L', 'R'] as const) {
          const ankle = f.bones[`foot_${side}`]!.head;
          // Each foot stays on its own side of the body.
          expect(Math.sign(worldToCookLocal(f.root, ankle)[0])).toBe(side === 'L' ? -1 : 1);
          const other = side === 'L' ? 'right' : 'left';
          if (prev.audit.stance === other && f.audit.stance !== other) plants[side].push(ankle[0]);
        }
        prev = f;
      }
      expect(walked).toBe(true);
      // Touchdowns alternate backward: every one lands behind the feet's start and behind that foot's last one.
      expect(plants.L.length + plants.R.length).toBeGreaterThanOrEqual(3);
      for (const side of ['L', 'R'] as const) {
        let last = start.bones[`foot_${side}`]!.head[0];
        for (const x of plants[side]) {
          expect(x).toBeGreaterThan(last);
          last = x;
        }
      }
      const end = prev;
      expect(Math.hypot(end.root.x - goal.x, end.root.y - goal.y)).toBeLessThan(0.05);
      expect(end.phase).toBe('holding');
      expect(end.audit.stance).toBe('both');
    });
  }

  test('a turn-around from standing (no facing held) peaks under 13 rad/s; it peaked at 28, then 15', () => {
    for (const preset of STAFF_PRESETS) {
      const crew = atDock(preset, 'walk');
      crew.dispatch({staff_id: 'cook', seq: 2, goal: {x: DOCK.x + 4, y: DOCK.y}, activity: 'walk'});
      let turned = false;
      for (let k = 0; k < 360; k++) {
        const f = crew.step(DT)[0]!;
        healthy(f, 13);
        turned ||= yawErr(f.root.yaw, 0) < 0.05;
      }
      // Without walk_facing_rad the cook turns to the direction of travel, as before.
      expect(turned).toBe(true);
    }
  });

  test('sidesteps hold the facing too; arrival faces goal.yaw when given, else the held facing', () => {
    const side = atDock('p50');
    side.dispatch({staff_id: 'cook', seq: 2, goal: {x: DOCK.x, y: DOCK.y + 0.3}, activity: 'carry', load: TRAY, walk_facing_rad: DOCK.yaw});
    for (let k = 0; k < 180; k++) {
      const f = side.step(DT)[0]!;
      healthy(f, 12);
      expect(yawErr(f.root.yaw, DOCK.yaw)).toBeLessThan(1e-12);
    }
    expect(side.frames()[0]!.root.y).toBeGreaterThan(DOCK.y + 0.25);
    const turn = atDock('p50', 'walk');
    turn.dispatch({staff_id: 'cook', seq: 2, goal: {x: DOCK.x + 0.45, y: DOCK.y, yaw: Math.PI / 2}, activity: 'walk', walk_facing_rad: DOCK.yaw});
    for (let k = 0; k < 240; k++) healthy(turn.step(DT)[0]!);
    expect(yawErr(turn.frames()[0]!.root.yaw, Math.PI / 2)).toBeLessThan(0.05);
  });

  for (const preset of STAFF_PRESETS) {
    test(`${preset}: 0.45 m pass sidesteps step out and together without crossing, and land without a jolt`, () => {
      // Sideways, the leading foot steps out first and the trailing foot never crosses it (they crossed, and the
      // COM left the support for 3 frames). The swing's floor check bends the toe flat as the toe bone does, so a
      // heel-raised swing foot ends where it is planted, not 36 mm above it (a 23.9 rad/s landing jolt).
      const right: [number, number] = [Math.sin(DOCK.yaw), -Math.cos(DOCK.yaw)];
      const fwd: [number, number] = [Math.cos(DOCK.yaw), Math.sin(DOCK.yaw)];
      for (const [dx, dy] of [right, [-right[0], -right[1]], [-fwd[0], -fwd[1]]] as [number, number][]) {
        for (const hand of [undefined, 'right'] as const) {
          const crew = atDock(preset, 'walk');
          const activity = hand ? 'carry' : 'walk';
          crew.dispatch({staff_id: 'cook', seq: 2, goal: {x: DOCK.x + 0.45 * dx, y: DOCK.y + 0.45 * dy}, activity, carry_hand: hand, walk_facing_rad: DOCK.yaw});
          const rgt: [number, number] = [Math.sin(DOCK.yaw), -Math.cos(DOCK.yaw)];
          for (let k = 0; k < 240; k++) {
            const f = crew.step(DT)[0]!;
            healthy(f, 12);
            // The left foot stays left of the right, a shoe width apart (centre lines).
            const across = (f.bones.foot_R!.head[0] - f.bones.foot_L!.head[0]) * rgt[0] + (f.bones.foot_R!.head[1] - f.bones.foot_L!.head[1]) * rgt[1];
            expect(across).toBeGreaterThan(manifest.rigs[preset].anthropometrics_si.shoe_width_m!);
          }
          const f = crew.frames()[0]!;
          expect(Math.hypot(f.root.x - DOCK.x - 0.45 * dx, f.root.y - DOCK.y - 0.45 * dy)).toBeLessThan(0.05);
        }
      }
    });
  }

  test('a facing-held walk is bounded and validated', () => {
    const crew = atDock('p50', 'walk');
    expect(() => crew.dispatch({staff_id: 'cook', seq: 2, goal: {x: DOCK.x + STAFF_FACING_WALK_MAX_M + 0.1, y: DOCK.y}, activity: 'walk', walk_facing_rad: DOCK.yaw})).toThrow('facing-held walk');
    // Via points count toward the length.
    expect(() => crew.dispatch({staff_id: 'cook', seq: 3, via: [{x: DOCK.x + 0.7, y: DOCK.y}], goal: {x: DOCK.x, y: DOCK.y + 0.6}, activity: 'walk', walk_facing_rad: DOCK.yaw})).toThrow('facing-held walk');
    expect(() => crew.dispatch({staff_id: 'cook', seq: 4, goal: {x: DOCK.x + 0.45, y: DOCK.y}, activity: 'walk', walk_facing_rad: Number.NaN})).toThrow('walk_facing_rad');
    expect(crew.dispatch({staff_id: 'cook', seq: 5, goal: {x: DOCK.x + STAFF_FACING_WALK_MAX_M, y: DOCK.y}, activity: 'walk', walk_facing_rad: DOCK.yaw})).toBe(true);
  });
});

describe('one-handed chest carry (carry_hand: right)', () => {
  const PAN = {id: 'base-tray', mass_kg: 2.5, size_m: [0.33, 0.46, 0.04] as Vec3};
  for (const preset of STAFF_PRESETS) {
    test(`${preset}: the loaded FK pinch holds both oven clearances and its accepted height survives stopped motion`, () => {
      const crew = new KitchenStaffCrew(manifest), at = {x: 2, y: 2, yaw: 0};
      const cmd: StaffDispatch = {staff_id: 'cook', seq: 1, at, goal: at, preset,
        activity: 'carry', carry_hand: 'right', load: PAN, walk_facing_rad: 0};
      crew.dispatch(cmd);
      for (let n = 0; n < 30; n++) crew.step(DT);
      let seq = 1;
      for (const [height, y] of [[1.163, 2.25], [1.362, 2.50]] as const) {
        crew.dispatch({...cmd, seq: ++seq, goal: {x: at.x, y, yaw: 0}, carry_pinch_height_m: height});
        const start = crew.frames()[0]!.sockets.pinch_grip_R;
        crew.propose(DT);
        crew.commitFraction('cook', 0);
        expect(crew.frames()[0]!.sockets.pinch_grip_R).toEqual(start);
        let movingAtHeight = 0;
        for (let n = 0; n < 150; n++) {
          const frame = crew.step(DT)[0]!;
          expect(frame.audit.rom_violations).toEqual([]);
          expect(frame.audit.com_inside_support).toBe(true);
          expect(frame.audit.max_joint_omega_rad_s).toBeLessThan(JOINT_RATE_BOUND_RAD_S);
          expect(frame.carried?.held_by).toEqual(['cook/hand_R']);
          if (frame.phase === 'walking' && Math.abs(frame.sockets.pinch_grip_R[2] - height) < 0.001) movingAtHeight++;
        }
        expect(movingAtHeight).toBeGreaterThan(3);
        expect(crew.frames()[0]!.sockets.pinch_grip_R[2]).toBeCloseTo(height, 4);
      }
    });
  }
  test('a shelf-specific pinch height requires an attainable loaded right-hand facing hold', () => {
    const crew = new KitchenStaffCrew(manifest), at = {x: 2, y: 2, yaw: 0};
    const cmd: StaffDispatch = {staff_id: 'cook', seq: 1, at, goal: at, preset: 'p50',
      activity: 'carry', carry_hand: 'right', load: PAN, walk_facing_rad: 0, carry_pinch_height_m: 1.198};
    for (const bad of [{carry_pinch_height_m: NaN}, {carry_pinch_height_m: 2.3}, {carry_pinch_height_m: 0.1},
        {load: undefined}, {walk_facing_rad: undefined}, {carry_hand: 'both' as const}, {keep_grip: true}]) {
      expect(() => crew.dispatch({...cmd, ...bad})).toThrow('carry_pinch_height_m');
    }
  });
  /** Cook-local [right, forward, up] of a kitchen point. */
  const localOf = (f: StaffFrame, p: Vec3) => worldToCookLocal(f.root, p);
  for (const preset of STAFF_PRESETS) {
    for (const load of [null, PAN]) {
      test(`${preset} ${load ? 'light pan' : 'utensil'}: the right pinch stays at chest height through the walk and turn, the left arm hangs still`, () => {
        const dispatch: StaffDispatch = {
          staff_id: 'cook', seq: 1, preset, at: {x: 0, y: 0, yaw: 0}, goal: {x: 4, y: 0, yaw: Math.PI / 2},
          activity: 'carry', carry_hand: 'right', ...(load ? {load} : {}),
        };
        const frames = run(dispatch);
        const a = manifest.rigs[preset].anthropometrics_si as Record<'elbow_height_m' | 'shoulder_height_m' | 'torso_capsule_radius_m' | 'shoulder_breadth_m', number>;
        const chestZ = a.elbow_height_m + STAFF_CHEST_CARRY_SHARE * (a.shoulder_height_m - a.elbow_height_m);
        if (preset === 'p50') expect(chestZ).toBeCloseTo(1.247, 3);
        const phases = new Set<string>();
        const leftY: number[] = [];
        for (const f of frames) {
          phases.add(f.phase);
          expect(f.audit.rom_violations).toEqual([]);
          expect(f.audit.stance_skate_m).toBeLessThan(MAX_FOOT_SKATE_M);
          expect(f.audit.stance_z_err_m).toBeLessThan(MAX_STANCE_FOOT_Z_ERR_M);
          expect(f.audit.max_joint_omega_rad_s).toBeLessThan(JOINT_RATE_BOUND_RAD_S);
          expect(f.audit.com_inside_support).toBe(true);
          expect(f.hand_sockets).toEqual({left: null, right: 'pinch_grip_R'});
          expect(f.hand_targets.left).toBeNull();
          expect(f.audit.hand_error_m.right!).toBeLessThan(1e-4);
          const pinch = localOf(f, f.sockets.pinch_grip_R);
          expect(Math.abs(f.sockets.pinch_grip_R[2] - chestZ)).toBeLessThan(1e-4);
          expect(pinch[0]).toBeGreaterThan(0.05); // right of the midline
          expect(pinch[1]).toBeGreaterThan(a.torso_capsule_radius_m + 0.05); // in front of the chest
          const left = localOf(f, f.sockets.grip_L);
          expect(left[0]).toBeLessThan(-0.5 * a.shoulder_breadth_m); // at the side, outside the shoulder line
          if (f.phase === 'walking') leftY.push(left[1]);
          if (!load) {
            expect(f.carried).toBeNull();
            continue;
          }
          const pan = f.carried!;
          expect(pan.held_by).toEqual(['cook/hand_R']);
          expect(pan.mass_kg).toBe(PAN.mass_kg);
          // Level, squared to the body, its near edge midpoint in the pinch and its rim at pinch height.
          expect(pan.axes[2]).toEqual([0, 0, 1]);
          expect(Math.abs(pan.yaw - (f.root.yaw - Math.PI / 2))).toBeLessThan(1e-9);
          const nearEdge: Vec3 = [pan.center[0] - pan.half_m[1] * pan.axes[1][0], pan.center[1] - pan.half_m[1] * pan.axes[1][1], pan.center[2] + pan.half_m[2]];
          expect(dist(nearEdge, f.sockets.pinch_grip_R)).toBeLessThan(1e-9);
          // Clear of the torso, the head and the hanging left arm.
          for (const v of f.volumes.filter(v => v.part === 'torso' || v.part === 'head' || v.capsule_id.endsWith('_L'))) {
            for (let i = 0; i <= 20; i++) {
              const s = i / 20;
              const p: Vec3 = [v.p0[0] + (v.p1[0] - v.p0[0]) * s, v.p0[1] + (v.p1[1] - v.p0[1]) * s, v.p0[2] + (v.p1[2] - v.p0[2]) * s];
              expect(pointToBox(p, pan)).toBeGreaterThan(v.radius_m);
            }
          }
        }
        // No arm swing: the left hand stays within 5 mm fore-aft while walking.
        expect(leftY.length).toBeGreaterThan(60);
        expect(Math.max(...leftY) - Math.min(...leftY)).toBeLessThan(0.005);
        expect(phases.has('walking')).toBe(true);
        const last = frames.at(-1)!;
        expect(last.phase).toBe('holding');
        expect(Math.hypot(last.root.x - 4, last.root.y)).toBeLessThan(0.05);
        expect(last.root.yaw).toBeCloseTo(Math.PI / 2, 2);
      });
    }
  }

  test('with a held facing (a short pass sidestep) the pinch keeps its height and the pan its yaw', () => {
    const crew = new KitchenStaffCrew(manifest);
    const at = {x: 2, y: 2, yaw: Math.PI};
    crew.dispatch({staff_id: 'cook', seq: 1, preset: 'p50', at, goal: at, activity: 'carry', carry_hand: 'right', load: PAN});
    for (let k = 0; k < 60; k++) crew.step(DT);
    crew.dispatch({staff_id: 'cook', seq: 2, goal: {x: 2, y: 2.45}, activity: 'carry', carry_hand: 'right', load: PAN, walk_facing_rad: Math.PI});
    let last: StaffFrame | null = null;
    for (let k = 0; k < 4 * 60; k++) {
      const f = crew.step(DT)[0]!;
      expect(Math.abs(f.root.yaw - Math.PI)).toBeLessThan(1e-9);
      expect(f.sockets.pinch_grip_R[2]).toBeCloseTo(1.247, 3);
      expect(Math.abs(f.carried!.yaw - Math.PI / 2)).toBeLessThan(1e-9);
      expect(f.audit.max_joint_omega_rad_s).toBeLessThan(JOINT_RATE_BOUND_RAD_S);
      expect(f.audit.com_inside_support).toBe(true);
      last = f;
    }
    expect(Math.hypot(last!.root.x - 2, last!.root.y - 2.45)).toBeLessThan(0.05);
  });

  test('switching between a two-handed carry, the chest carry and a ladle hands the pinch over smoothly', () => {
    const crew = new KitchenStaffCrew(manifest);
    const at = {x: 3, y: 3, yaw: 0};
    crew.dispatch({staff_id: 'cook', seq: 1, preset: 'p50', at, goal: at, activity: 'carry'});
    for (let k = 0; k < 60; k++) crew.step(DT);
    let prev = crew.step(DT)[0]!.sockets.pinch_grip_R;
    const steps: StaffDispatch[] = [
      {staff_id: 'cook', seq: 2, goal: at, activity: 'carry', carry_hand: 'right'},
      {staff_id: 'cook', seq: 3, goal: at, activity: 'prep', gesture: 'ladle', work_point: {x: 3.45, y: 2.9, z: 0.95}},
      {staff_id: 'cook', seq: 4, goal: at, activity: 'carry', carry_hand: 'right'},
      {staff_id: 'cook', seq: 5, goal: at, activity: 'carry', carry_hand: 'both'},
    ];
    for (const d of steps) {
      expect(crew.dispatch(d)).toBe(true);
      for (let k = 0; k < 90; k++) {
        const f = crew.step(DT)[0]!;
        // The hand target moves at most 2.5 m/s; the posed pinch follows within the solver's reach.
        expect(dist(f.sockets.pinch_grip_R, prev) / DT).toBeLessThan(2.6);
        expect(f.audit.max_joint_omega_rad_s).toBeLessThan(JOINT_RATE_BOUND_RAD_S);
        prev = f.sockets.pinch_grip_R;
      }
    }
  });

  test('a one-handed carry refuses a heavy load and an unknown hand', () => {
    const crew = new KitchenStaffCrew(manifest);
    const at = {x: 0, y: 0};
    const heavy = {id: 'stockpot', mass_kg: HEAVY_DUAL_HAND_THRESHOLD_KG, size_m: [0.36, 0.3, 0.25] as Vec3};
    expect(() => crew.dispatch({staff_id: 'cook', seq: 1, at, goal: at, activity: 'carry', carry_hand: 'right', load: heavy})).toThrow('one-handed');
    expect(() => crew.dispatch({staff_id: 'cook', seq: 2, at, goal: at, activity: 'carry', carry_hand: 'left' as never})).toThrow('carry_hand');
    expect(crew.dispatch({staff_id: 'cook', seq: 3, at, goal: at, activity: 'carry', carry_hand: 'right', load: {...heavy, mass_kg: 4.9}})).toBe(true);
    expect(crew.dispatch({staff_id: 'cook', seq: 4, at, goal: at, activity: 'carry', carry_hand: 'both', load: heavy})).toBe(true);
  });
});

test('a stopped P50 can increase the tray clearance with feet planted through a shortened contact step', () => {
  const id = 'chef-prep', crew = new KitchenStaffCrew(manifest);
  const root = {x: 12.795685677, y: 8.161800182, yaw: -.04638132};
  const load = {id:'produce',mass_kg:2.26,size_m:[.176,.325,.16] as Vec3,center_m:[13.14,8.23,1.14] as Vec3,
    side_grip:{pinch_ahead_m:.36,center_from_pinch_m:-.012}};
  crew.dispatch({staff_id:id,seq:1,preset:'p50',at:root,goal:root,activity:'carry',carry_hand:'right',load});
  for(let k=0;k<32;k++)crew.step(1/32);
  crew.dispatch({staff_id:id,seq:2,goal:{x:root.x+1,y:root.y,yaw:root.yaw},activity:'carry',carry_hand:'right',load});
  const normal=crew.propose(1/32)[0]!;
  expect(Math.hypot(normal.to.x-root.x,normal.to.y-root.y)).toBeGreaterThan(0);
  const before=worldToCookLocal(root,normal.sockets_from.pinch_grip_R)[1];
  const still=crew.extendFromStance(id,before+.04);
  expect(still.to).toEqual(root);
  const forward=worldToCookLocal(root,still.sockets_to.pinch_grip_R)[1];
  expect(forward).toBeGreaterThan(before);
  const shortened=crew.previewFraction(id,.25);
  const partial=worldToCookLocal(root,shortened.sockets_to.pinch_grip_R)[1];
  expect(shortened.to).toEqual(root);
  expect(partial).toBeGreaterThan(before);
  expect(partial).toBeLessThanOrEqual(forward);
  crew.commitFraction(id,.25);
  expect(crew.frames()[0]!.sockets.pinch_grip_R).toEqual(shortened.sockets_to.pinch_grip_R);
});

describe('keep_grip: a loaded backstep holding the accepted pinch', () => {
  test('a planted cook clears a side-held pan during the handover out of a held grip', () => {
    for (const hz of [30, 32]) {
      const dt = 1 / hz, crew = new KitchenStaffCrew(manifest);
      const root = {x: 2, y: 2, yaw: 0};
      const carry: StaffDispatch = {
        staff_id: 'cook', seq: 1, preset: 'p50', at: root, goal: root, activity: 'carry', carry_hand: 'right',
        load: {id: 'produce', mass_kg: 2.39, size_m: [.38, .205, .163],
          side_grip: {pinch_ahead_m: .375, center_from_pinch_m: -.007}},
      };
      crew.dispatch(carry);
      crew.step(dt);
      crew.dispatch({...carry, seq: 2, walk_facing_rad: 0, keep_grip: true});
      crew.step(dt);
      crew.dispatch({...carry, seq: 3, goal: {...root, x: 2.5}});
      for (let i = 0; i < 4; i++) crew.step(dt);

      const walking = crew.propose(dt)[0]!;
      const start = walking.sockets_from.pinch_grip_R;
      const ahead = worldToCookLocal(walking.from, start)[1];
      const planted = crew.extendFromStance('cook', ahead + .04);
      expect(planted.to).toEqual(walking.from);
      expect(worldToCookLocal(planted.to, planted.sockets_to.pinch_grip_R)[1] - ahead).toBeCloseTo(.04, 5);
      expect(dist(start, planted.sockets_to.pinch_grip_R)).toBeLessThanOrEqual(2.5 * dt + 1e-7);

      const part = crew.previewFraction('cook', .25);
      const advance = worldToCookLocal(part.to, part.sockets_to.pinch_grip_R)[1] - ahead;
      expect(advance).toBeGreaterThan(.01);
      expect(advance).toBeLessThan(.04);
      expect(dist(start, part.sockets_to.pinch_grip_R)).toBeLessThanOrEqual(2.5 * dt * .25 + 1e-7);
      crew.commitFraction('cook', .25);
      expect(crew.frames()[0]!.sockets.pinch_grip_R).toEqual(part.sockets_to.pinch_grip_R);
    }
  });

  const pan = {id: 'sink-pan', mass_kg: 1.8, size_m: [0.3, 0.22, 0.08] as [number, number, number]};
  // At a sink facing +x from (2, 2): grasp in the basin, lift, withdraw toward the body (touch, pinch_grip_R).
  const withdrawn = (preset: StaffPreset) => {
    const crew = new KitchenStaffCrew(manifest);
    const at = {x: 2, y: 2, yaw: 0};
    crew.dispatch({staff_id: 'cook', seq: 1, preset, at, goal: at, activity: 'walk'});
    for (let k = 0; k < 60; k++) crew.step(DT);
    let seq = 2;
    for (const [z, ahead, n] of [[0.95, 0.55, 90], [1.12, 0.55, 60], [1.12, 0.42, 60]] as const) {
      crew.dispatch({staff_id: 'cook', seq: seq++, goal: at, activity: 'prep', gesture: 'touch', work_point: {x: 2 + ahead, y: 1.85, z}});
      for (let k = 0; k < n; k++) crew.step(DT);
    }
    return {crew, seq};
  };
  const backstep = (keep: boolean, seq: number) => ({
    staff_id: 'cook', seq, goal: {x: 1.55, y: 2, yaw: 0}, activity: 'carry' as const, load: pan, carry_hand: 'right' as const,
    keep_grip: keep || undefined, walk_facing_rad: 0,
  });

  for (const preset of STAFF_PRESETS) {
    test(`${preset}: the pinch that withdrew the pan rides with the body through a 0.45 m backstep, the pan hanging from it`, () => {
      const {crew, seq} = withdrawn(preset);
      const f0 = crew.frames()[0]!;
      const p0 = worldToCookLocal(f0.root, f0.sockets.pinch_grip_R);
      crew.dispatch(backstep(true, seq));
      let arrived = false;
      for (let k = 0; k < 150; k++) {
        const f = crew.step(DT)[0]!;
        const p = worldToCookLocal(f.root, f.sockets.pinch_grip_R);
        expect(dist(p, p0)).toBeLessThan(0.005);
        expect(f.hand_sockets.right).toBe('pinch_grip_R');
        expect(Math.abs(f.root.yaw)).toBeLessThan(0.02);
        expect(f.audit.rom_violations).toEqual([]);
        expect(f.audit.max_joint_omega_rad_s).toBeLessThan(JOINT_RATE_BOUND_RAD_S);
        expect(f.audit.com_inside_support).toBe(true);
        // The pan: its mass, held by the right hand, near edge in the pinch, level, ahead of it.
        const c = f.carried!;
        expect(c.mass_kg).toBe(pan.mass_kg);
        expect(c.held_by).toEqual(['cook/hand_R']);
        const cl = worldToCookLocal(f.root, c.center);
        expect(cl[1] - p[1]).toBeCloseTo(0.5 * pan.size_m[1], 6);
        expect(p[2] - cl[2]).toBeCloseTo(0.5 * pan.size_m[2], 6);
        arrived ||= Math.hypot(f.root.x - 1.55, f.root.y - 2) < 0.03;
      }
      expect(arrived).toBe(true);
      // Then the ordinary carry: the pinch hands over to the chest hold without a jolt.
      crew.dispatch({...backstep(false, seq + 1), walk_facing_rad: undefined, goal: {x: 1.55, y: 2, yaw: 0}});
      for (let k = 0; k < 90; k++) expect(crew.step(DT)[0]!.audit.max_joint_omega_rad_s).toBeLessThan(JOINT_RATE_BOUND_RAD_S);
    });
  }

  test('without keep_grip the same backstep moves the pinch to the carry hold, out from where it withdrew', () => {
    const {crew, seq} = withdrawn('p50');
    const f0 = crew.frames()[0]!;
    const p0 = worldToCookLocal(f0.root, f0.sockets.pinch_grip_R);
    crew.dispatch(backstep(false, seq));
    let moved = 0;
    for (let k = 0; k < 150; k++) {
      const f = crew.step(DT)[0]!;
      moved = Math.max(moved, dist(worldToCookLocal(f.root, f.sockets.pinch_grip_R), p0));
    }
    expect(moved).toBeGreaterThan(0.1);
  });

  test('a re-sent keep_grip dispatch keeps the first capture; refusals', () => {
    const {crew, seq} = withdrawn('p50');
    crew.dispatch(backstep(true, seq));
    for (let k = 0; k < 30; k++) crew.step(DT);
    const f1 = crew.frames()[0]!;
    const p1 = worldToCookLocal(f1.root, f1.sockets.pinch_grip_R);
    crew.dispatch(backstep(true, seq + 1));
    for (let k = 0; k < 30; k++) {
      const f = crew.step(DT)[0]!;
      expect(dist(worldToCookLocal(f.root, f.sockets.pinch_grip_R), p1)).toBeLessThan(0.005);
    }
    const fresh = new KitchenStaffCrew(manifest);
    expect(() => fresh.dispatch({...backstep(true, 1), preset: 'p50', at: {x: 2, y: 2, yaw: 0}})).toThrow('already on the floor');
    expect(() => crew.dispatch({...backstep(true, seq + 2), walk_facing_rad: undefined})).toThrow('facing-held walk');
    expect(() => crew.dispatch({...backstep(true, seq + 2), activity: 'walk'})).toThrow('facing-held walk');
    expect(() => crew.dispatch({...backstep(true, seq + 2), keep_grip: 'yes' as never})).toThrow('keep_grip');
    // Only the right pinch is holding: a two-handed keep is refused.
    const {crew: other, seq: s2} = withdrawn('p50');
    expect(() => other.dispatch({...backstep(true, s2), carry_hand: 'both'})).toThrow('both hands');
  });
});

describe('prep gestures', () => {
  const WORK = {x: 2.5, y: 0.2, z: 0.91};
  const W: Vec3 = [WORK.x, WORK.y, WORK.z];
  const prep = (preset: StaffPreset, gesture?: StaffGesture): StaffDispatch => ({
    staff_id: 'chef-prep', seq: 1, preset, at: {x: 0, y: 0, yaw: 0}, goal: {x: 2, y: 0}, activity: 'prep', work_point: WORK,
    ...(gesture ? {gesture} : {}),
  });
  /** Frames of the gesture once its 0.6 s hand-over from the walk-in hang has finished. */
  const settled = (frames: StaffFrame[]) => {
    const first = frames.findIndex(f => f.gesture !== null);
    expect(first).toBeGreaterThan(0);
    const out = frames.slice(first + 40);
    expect(out.length).toBeGreaterThan(200);
    for (const f of out) expect(f.phase).toBe('working');
    return out;
  };
  /** Cook-local unit axes of the person at a frame. */
  const axes = (f: StaffFrame) => ({
    fwd: [Math.cos(f.root.yaw), Math.sin(f.root.yaw), 0] as Vec3,
    right: [Math.sin(f.root.yaw), -Math.cos(f.root.yaw), 0] as Vec3,
  });
  const dot = (a: Vec3, b: Vec3) => a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
  const minus = (a: Vec3, b: Vec3): Vec3 => [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
  const healthy = (f: StaffFrame) => {
    expect(f.audit.rom_violations).toEqual([]);
    expect(f.audit.stance_skate_m).toBeLessThan(MAX_FOOT_SKATE_M);
    expect(f.audit.max_joint_omega_rad_s).toBeLessThan(JOINT_RATE_BOUND_RAD_S);
    expect(f.audit.com_inside_support).toBe(true);
  };

  for (const preset of STAFF_PRESETS) {
    test(`${preset} touch: pinch_grip_R rests exactly on the work point and stays there`, () => {
      const frames = run(prep(preset, 'touch'), 8);
      let prev: Vec3 | null = null;
      for (const f of settled(frames)) {
        healthy(f);
        expect(f.gesture).toBe('touch');
        expect(f.hand_sockets).toEqual({left: null, right: 'pinch_grip_R'});
        expect(f.hand_targets).toEqual({left: null, right: W});
        expect(dist(f.sockets.pinch_grip_R, W)).toBeLessThan(1e-6);
        expect(f.audit.task_error_m.right!).toBeLessThan(1e-6);
        expect(f.audit.blade_claw_clearance_m).toBeNull();
        if (prev) expect(dist(f.sockets.pinch_grip_R, prev)).toBeLessThan(1e-9);
        prev = f.sockets.pinch_grip_R;
      }
    });
  }

  test('chop stays the default and unchanged: palm grips 7 cm either side, claw guarded, pinch off the point', () => {
    const plain = run(prep('p50'), 7);
    const chop = run(prep('p50', 'chop'), 7);
    expect(chop.map(f => f.sockets)).toEqual(plain.map(f => f.sockets));
    for (const f of settled(plain)) {
      healthy(f);
      expect(f.gesture).toBe('chop');
      expect(f.hand_sockets).toEqual({left: 'grip_L', right: 'grip_R'});
      const {right} = axes(f);
      // Left grip 7 cm left of the work point; the knife grip 7 cm right of it and 20 to 50 mm above.
      expect(dist(f.sockets.grip_L, [W[0] - 0.07 * right[0], W[1] - 0.07 * right[1], W[2]])).toBeLessThan(1e-6);
      const knife = minus(f.sockets.grip_R, W);
      expect(dot(knife, right)).toBeCloseTo(0.07, 6);
      expect(knife[2]).toBeGreaterThan(0.02 - 1e-6);
      expect(knife[2]).toBeLessThan(0.05 + 1e-6);
      expect(f.audit.blade_claw_clearance_m!).toBeGreaterThanOrEqual(MIN_CLAW_BLADE_OFFSET_M);
      // Why a grasp needs `touch`: under chop the pinch socket is 5 to 9 cm from the work point.
      expect(dist(f.sockets.pinch_grip_R, W)).toBeGreaterThan(0.05);
    }
  });

  test('stir circles pinch_grip_R 35 mm around the work point at its height', () => {
    const frames = settled(run(prep('p95', 'stir'), 8));
    const angles: number[] = [];
    for (const f of frames) {
      healthy(f);
      expect(f.audit.task_error_m.right!).toBeLessThan(1e-6);
      const d = minus(f.sockets.pinch_grip_R, W);
      expect(Math.hypot(d[0], d[1])).toBeCloseTo(0.035, 6);
      expect(Math.abs(d[2])).toBeLessThan(1e-6);
      angles.push(Math.atan2(d[1], d[0]));
    }
    // At 0.7 Hz the socket goes all the way round.
    const bins = new Set(angles.map(a => Math.floor(((a + Math.PI) / (2 * Math.PI)) * 12)));
    expect(bins.size).toBe(12);
  });

  test('wash scrubs both hands either side of the work point with the wrists rocking', () => {
    const frames = settled(run(prep('p05', 'wash'), 8));
    let wristMin = Infinity;
    let wristMax = -Infinity;
    for (const f of frames) {
      healthy(f);
      expect(f.hand_sockets).toEqual({left: 'grip_L', right: 'pinch_grip_R'});
      expect(f.audit.task_error_m.left!).toBeLessThan(1e-6);
      expect(f.audit.task_error_m.right!).toBeLessThan(1e-6);
      const {fwd, right} = axes(f);
      const l = minus(f.sockets.grip_L, W);
      const r = minus(f.sockets.pinch_grip_R, W);
      expect(dot(l, right)).toBeCloseTo(-0.06, 6);
      expect(dot(r, right)).toBeCloseTo(0.06, 6);
      expect(Math.abs(dot(r, fwd))).toBeLessThan(0.03 + 1e-6);
      expect(dot(l, fwd)).toBeCloseTo(-dot(r, fwd), 6);
      const a = f.audit.joint_angles_deg;
      expect(a.wrist_flex_l).toBeCloseTo(-a.wrist_flex_r, 6);
      wristMin = Math.min(wristMin, a.wrist_flex_r);
      wristMax = Math.max(wristMax, a.wrist_flex_r);
    }
    expect(wristMin).toBeLessThan(-9.5);
    expect(wristMax).toBeGreaterThan(9.5);
    expect(Math.max(-wristMin, wristMax)).toBeLessThan(10 + 1e-6);
  });

  test('ladle scoops pinch_grip_R from the work point towards the body and tilts the wrist with the lift', () => {
    const frames = settled(run(prep('p50', 'ladle'), 8));
    const pivot: Vec3 = [W[0], W[1], W[2] + 0.1];
    let lowest = Infinity;
    let highest = -Infinity;
    for (const f of frames) {
      healthy(f);
      expect(f.audit.task_error_m.right!).toBeLessThan(1e-6);
      const {fwd, right} = axes(f);
      const d = minus(f.sockets.pinch_grip_R, W);
      expect(dist(f.sockets.pinch_grip_R, pivot)).toBeCloseTo(0.1, 6);
      expect(Math.abs(dot(d, right))).toBeLessThan(1e-6);
      expect(dot(d, fwd)).toBeLessThan(1e-6);
      lowest = Math.min(lowest, d[2]);
      highest = Math.max(highest, d[2]);
      // The wrist tilts in step with the sweep: 25 degrees at the top of the 0.9 rad arc. The sweep angle is read
      // back from where the socket is on the arc.
      const sweep = Math.atan2(-dot(d, fwd), 0.1 - d[2]);
      expect(f.audit.joint_angles_deg.wrist_flex_r).toBeCloseTo((25 * sweep) / 0.9, 1);
    }
    expect(lowest).toBeLessThan(1e-4);
    expect(highest).toBeGreaterThan(0.1 * (1 - Math.cos(0.9)) - 1e-3);
  });

  for (const preset of STAFF_PRESETS) {
    test(`${preset}: free_hand tuck holds the free left hand at the chest on a one-handed reach, above a counter top, inside the shoulder line`, () => {
      // The P50 reaching right for a knife on a rack hit the underside of the prep table beside it with the hanging
      // left hand (lowest left-arm point 0.52 / 0.60 / 0.66 m for p05 / p50 / p95; now 0.88 / 1.01 / 1.11 m).
      const a = manifest.rigs[preset].anthropometrics_si as Record<'shoulder_breadth_m', number>;
      for (const gesture of ['touch', 'stir', 'ladle', 'chop'] as const) {
        for (const [ahead, right, z] of [[0.62, 0.18, 0.98], [0.7, 0, 1.05], [0.5, 0.25, 0.92]]) {
          const crew = new KitchenStaffCrew(manifest);
          const at = {x: 2, y: 2, yaw: 0};
          crew.dispatch({staff_id: 'cook', seq: 1, preset, at, goal: at, activity: 'walk'});
          for (let k = 0; k < 60; k++) crew.step(DT);
          crew.dispatch({staff_id: 'cook', seq: 2, goal: at, activity: 'prep', gesture, free_hand: 'tuck', work_point: {x: 2 + ahead!, y: 2 - right!, z: z!}});
          let lowest = Infinity;
          for (let k = 0; k < 180; k++) {
            const f = crew.step(DT)[0]!;
            expect(f.audit.rom_violations).toEqual([]);
            expect(f.audit.max_joint_omega_rad_s).toBeLessThan(JOINT_RATE_BOUND_RAD_S);
            expect(f.audit.com_inside_support).toBe(true);
            expect(f.hand_sockets.left).toBeNull();
            if (k < Math.ceil(0.6 / DT)) continue; // the hand-over
            for (const v of f.volumes.filter(v => v.capsule_id === 'hand_L' || v.capsule_id === 'forearm_L')) {
              lowest = Math.min(lowest, v.p0[2] - v.radius_m, v.p1[2] - v.radius_m);
            }
            const grip = worldToCookLocal(f.root, f.sockets.grip_L);
            expect(grip[0]).toBeLessThan(0);
            expect(grip[0]).toBeGreaterThan(-0.5 * a.shoulder_breadth_m);
          }
          expect(lowest).toBeGreaterThan(0.875);
          // Back to walking, the arm swings free again, handed over without a jolt.
          crew.dispatch({staff_id: 'cook', seq: 3, goal: {x: 3, y: 2}, activity: 'walk'});
          for (let k = 0; k < 120; k++) expect(crew.step(DT)[0]!.audit.max_joint_omega_rad_s).toBeLessThan(JOINT_RATE_BOUND_RAD_S);
        }
      }
    });
  }

  test('knife from the rack (svc-mech-46): the chop claw reaches into the prep table edge; free_hand tuck keeps the left arm clear', () => {
    // chef-prep at the board stance faces the prep table, its front face 0.322 m ahead, top 0.914 m; the knife
    // target is 0.382 m ahead, 0.132 m right, 1.034 m high. Laid out here facing +x from (2, 2).
    const table = {min: [2.322, -0.055, 0], max: [3.084, 2.383, 0.914]};
    const clearance = (q: Vec3, r: number) => Math.hypot(...[0, 1, 2].map(k => Math.max(table.min[k]! - q[k]!, 0, q[k]! - table.max[k]!))) - r;
    for (const preset of STAFF_PRESETS) {
      for (const free_hand of [undefined, 'tuck'] as const) {
        const crew = new KitchenStaffCrew(manifest);
        const at = {x: 2, y: 2, yaw: 0};
        crew.dispatch({staff_id: 'cook', seq: 1, preset, at, goal: at, activity: 'walk'});
        for (let k = 0; k < 60; k++) crew.step(DT);
        crew.dispatch({staff_id: 'cook', seq: 2, goal: at, activity: 'prep', gesture: 'chop', free_hand, work_point: {x: 2.382, y: 1.868, z: 1.034}});
        let least = Infinity;
        for (let k = 0; k < 240; k++) {
          const f = crew.step(DT)[0]!;
          expect(f.audit.rom_violations).toEqual([]);
          expect(f.audit.max_joint_omega_rad_s).toBeLessThan(JOINT_RATE_BOUND_RAD_S);
          expect(f.audit.com_inside_support).toBe(true);
          for (const v of f.volumes.filter(v => ['upper_arm_L', 'forearm_L', 'hand_L'].includes(v.capsule_id))) {
            for (let i = 0; i <= 10; i++) least = Math.min(least, clearance(lerp3(v.p0, v.p1, i / 10), v.radius_m));
          }
          if (free_hand === 'tuck' && k > 60) {
            expect(f.hand_sockets.left).toBeNull();
            expect(f.audit.blade_claw_clearance_m).toBeNull();
            expect(f.audit.hand_error_m.right!).toBeLessThan(0.005);
          }
        }
        if (free_hand === 'tuck') expect(least).toBeGreaterThan(0.07);
        else expect(least).toBeLessThan(0); // the reported contact, reproduced
      }
    }
  });

  test('without free_hand the free left hand still hangs at the side; an unknown free_hand is refused', () => {
    const crew = new KitchenStaffCrew(manifest);
    const at = {x: 2, y: 2, yaw: 0};
    crew.dispatch({staff_id: 'cook', seq: 1, preset: 'p50', at, goal: at, activity: 'walk'});
    for (let k = 0; k < 60; k++) crew.step(DT);
    crew.dispatch({staff_id: 'cook', seq: 2, goal: at, activity: 'prep', gesture: 'touch', work_point: {x: 2.62, y: 1.82, z: 0.98}});
    for (let k = 0; k < 120; k++) crew.step(DT);
    const grip = worldToCookLocal(crew.frames()[0]!.root, crew.frames()[0]!.sockets.grip_L);
    expect(grip[0]).toBeLessThan(-0.2);
    expect(grip[2]).toBeLessThan(0.8);
    expect(() => crew.dispatch({staff_id: 'cook', seq: 3, goal: at, activity: 'prep', gesture: 'touch', free_hand: 'pocket' as never})).toThrow('free_hand');
  });

  test('switching gestures in place hands the socket over smoothly', () => {
    const crew = new KitchenStaffCrew(manifest);
    const base = prep('p05');
    crew.dispatch(base);
    for (let k = 0; k < 300; k++) crew.step(DT);
    let seq = 1;
    for (const gesture of ['touch', 'stir', 'ladle', 'wash', 'chop', 'touch'] as const) {
      expect(crew.dispatch({...base, seq: ++seq, gesture})).toBe(true);
      let prev = crew.frames()[0]!.sockets.pinch_grip_R;
      for (let k = 0; k < 90; k++) {
        const f = crew.step(DT)[0]!;
        healthy(f);
        expect(f.phase).toBe('working');
        expect(dist(f.sockets.pinch_grip_R, prev) / DT).toBeLessThan(0.5);
        prev = f.sockets.pinch_grip_R;
      }
      const f = crew.frames()[0]!;
      expect(f.gesture).toBe(gesture);
      expect(f.audit.task_error_m.right!).toBeLessThan(1e-6);
    }
    expect(dist(crew.frames()[0]!.sockets.pinch_grip_R, W)).toBeLessThan(1e-6);
  });

  test('gestures are reported only while performed, and an unknown gesture is refused', () => {
    expect(STAFF_GESTURES).toEqual(['chop', 'touch', 'stir', 'wash', 'ladle']);
    const frames = run(prep('p50', 'touch'), 6);
    expect(frames[0]!.gesture).toBeNull();
    expect(frames[0]!.hand_sockets).toEqual({left: null, right: null});
    expect(frames.at(-1)!.gesture).toBe('touch');
    const walk = run(scenario('walk', 'p50'), 1);
    expect(walk.every(f => f.gesture === null)).toBe(true);
    const crew = new KitchenStaffCrew(manifest);
    expect(() => crew.dispatch({...prep('p50'), gesture: 'juggle' as StaffGesture})).toThrow('gesture');
  });
});

describe('cook segment mass moments and bipedal support balance (FD-KITCHEN-COM)', () => {
  test('bare 100 mm shift and zero-load mass-scaling invariance match fs-mbd analytically', () => {
    expect(COOK_LEG_MASS_FRACTION).toBe(0.32);
    expect(COOK_PELVIS_MASS_FRACTION).toBe(0.14);
    expect(COOK_UPPER_BODY_MASS_FRACTION).toBe(0.54);
    expect(COOK_LEG_MASS_FRACTION + COOK_PELVIS_MASS_FRACTION + COOK_UPPER_BODY_MASS_FRACTION).toBeCloseTo(1, 12);

    const p50 = prepareStaffRig(manifest, 'p50').profile;
    const p50Spine = p50.shoulder - p50.hip;

    // 74 kg P50 and 75 kg reference with 100 mm bare pelvis + upper shift -> 68.0 mm (NOT 0.919 mm / 0.907 mm).
    expect(cookProjectedComLocalY(0, 0.1, p50Spine, 74, 0, 0.24)).toBeCloseTo(0.068, 12);
    expect(cookProjectedComLocalY(0, 0.1, p50Spine, 75, 0, 0.24)).toBeCloseTo(0.068, 12);

    // Zero carried load is invariant to body mass across upright, leaned and rearward poses.
    const masses = [40, 52, 74, 75, 96, 180];
    for (const [tfDeg, shiftY] of [[0, 0.1], [28, -0.06], [-8, -0.09]] as const) {
      const s = Math.sin((tfDeg * Math.PI) / 180);
      const expected = COOK_PELVIS_MASS_FRACTION * shiftY + COOK_UPPER_BODY_MASS_FRACTION * (shiftY + 0.52 * p50Spine * s);
      const ref = cookProjectedComLocalY(tfDeg, shiftY, p50Spine, masses[0]!, 0, 0.24);
      expect(Math.abs(ref - expected)).toBeLessThan(1e-12);
      for (const m of masses.slice(1)) {
        expect(Math.abs(cookProjectedComLocalY(tfDeg, shiftY, p50Spine, m, 0, 0.24) - ref)).toBeLessThan(1e-12);
      }
    }
  });

  test('off-centre carried load moment and combined body + load projection agree with fs-mbd', () => {
    const p50 = prepareStaffRig(manifest, 'p50').profile;
    const p50Spine = p50.shoulder - p50.hip;

    // Upright zero-shift 74 kg cook + 6 kg load 0.24 m ahead -> 1.44 / 80 = 0.018 m.
    expect(cookProjectedComLocalY(0, 0, p50Spine, 74, 6, 0.24)).toBeCloseTo(0.018, 12);

    // Combined flex + pelvis shift + off-centre load (exact parity with fs-mbd::kitchen_human::ik).
    const tfDeg = 25;
    const shift = -0.04;
    const s = Math.sin((tfDeg * Math.PI) / 180);
    const c = Math.cos((tfDeg * Math.PI) / 180);
    const upperY = shift + 0.52 * p50Spine * s;
    const loadY = shift + 0.72 * p50Spine * s + 0.24 * c;
    const expected = (74 * (0.14 * shift + 0.54 * upperY) + 8 * loadY) / (74 + 8);
    expect(Math.abs(cookProjectedComLocalY(tfDeg, shift, p50Spine, 74, 8, 0.24) - expected)).toBeLessThan(1e-12);

    // Negative load clamps to zero; zero total mass returns 0.
    expect(cookProjectedComLocalY(0, 0.1, p50Spine, 74, -5, 0.24)).toBeCloseTo(0.068, 12);
    expect(cookProjectedComLocalY(15, 0.1, p50Spine, 0, 0, 0.24)).toBe(0);
  });

  test('zero-shift equilibrium lies inside support while shifted/leaned poses genuinely leave the measured polygon', () => {
    for (const preset of STAFF_PRESETS) {
      const p = prepareStaffRig(manifest, preset).profile;
      const spineLen = p.shoulder - p.hip;
      const hx = 0.215 * p.breadth;
      for (const yaw of [0, 0.45, -1.85]) {
        const root = {x: 2, y: 1.5, yaw};
        const left = cookLocalToWorld(root, [-hx, 0, 0]);
        const right = cookLocalToWorld(root, [hx, 0, 0]);
        const toXY = (localY: number): [number, number] => {
          const w = cookLocalToWorld(root, [0, localY, 0]);
          return [w[0], w[1]];
        };

        // Zero-shift equilibrium: CoM sits at root and strictly inside the support polygon.
        const eqY = cookProjectedComLocalY(0, 0, spineLen, p.mass, 0, 0.24);
        expect(eqY).toBe(0);
        expect(inSupportPolygon(toXY(eqY), left, right, yaw, p)).toBe(true);

        // Bare rearward shift (-0.16 m -> -0.1088 m < heel = -0.32 * shoeLength) must leave support.
        const rearY = cookProjectedComLocalY(0, -0.16, spineLen, p.mass, 0, 0.24);
        expect(rearY).toBeCloseTo(-0.1088, 12);
        expect(inSupportPolygon(toXY(rearY), left, right, yaw, p)).toBe(false);

        // Extreme unloaded forward lean + shift must exceed toe = +0.78 * shoeLength.
        const fwdY = cookProjectedComLocalY(55, 0.22, spineLen, p.mass, 0, 0.24);
        expect(inSupportPolygon(toXY(fwdY), left, right, yaw, p)).toBe(false);

        // Heavy off-centre forward load + lean must leave support.
        const loadedY = cookProjectedComLocalY(35, 0.12, spineLen, p.mass, 18, 0.48);
        expect(inSupportPolygon(toXY(loadedY), left, right, yaw, p)).toBe(false);
      }
    }
  });

  for (const hz of [30, 32] as const) {
    test(`real ${hz} Hz walking, loaded withdrawal and loaded reach keep CoM inside support across P05/P50/P95`, () => {
      const dt = 1 / hz;
      const tray = {id: 'sheet-pan', mass_kg: 6, size_m: [0.33, 0.46, 0.06] as Vec3};
      const dock = {x: 5.48, y: 2.77, yaw: Math.PI};
      for (const preset of STAFF_PRESETS) {
        // 1. Loaded carry walk
        const carryCrew = new KitchenStaffCrew(manifest);
        expect(carryCrew.dispatch(scenario('carry', preset))).toBe(true);
        for (let k = 0; k < Math.round(7 * hz); k++) {
          const f = carryCrew.step(dt)[0]!;
          expect(f.audit.rom_violations).toEqual([]);
          expect(f.audit.stance_skate_m).toBeLessThan(MAX_FOOT_SKATE_M);
          expect(f.audit.stance_z_err_m).toBeLessThan(MAX_STANCE_FOOT_Z_ERR_M);
          expect(f.audit.max_joint_omega_rad_s).toBeLessThan(JOINT_RATE_BOUND_RAD_S);
          expect(f.audit.com_inside_support).toBe(true);
          expect(f.audit.hand_error_m.left!).toBeLessThan(1e-4);
          expect(f.audit.hand_error_m.right!).toBeLessThan(1e-4);
        }

        // 2. Loaded facing-held withdrawal (service backstep)
        const withdrawCrew = new KitchenStaffCrew(manifest);
        expect(withdrawCrew.dispatch({staff_id: 'cook', seq: 1, preset, at: dock, goal: dock, activity: 'carry', load: tray})).toBe(true);
        for (let k = 0; k < Math.round(1.5 * hz); k++) withdrawCrew.step(dt);
        expect(
          withdrawCrew.dispatch({staff_id: 'cook', seq: 2, goal: {x: dock.x + 0.45, y: dock.y}, activity: 'carry', load: tray, walk_facing_rad: dock.yaw}),
        ).toBe(true);
        let withdrew = false;
        for (let k = 0; k < Math.round(4 * hz); k++) {
          const f = withdrawCrew.step(dt)[0]!;
          expect(f.audit.rom_violations).toEqual([]);
          expect(f.audit.stance_skate_m).toBeLessThan(MAX_FOOT_SKATE_M);
          expect(f.audit.stance_z_err_m).toBeLessThan(MAX_STANCE_FOOT_Z_ERR_M);
          expect(f.audit.max_joint_omega_rad_s).toBeLessThan(13);
          expect(f.audit.com_inside_support).toBe(true);
          expect(f.speed_m_s).toBeLessThanOrEqual(STAFF_FACING_WALK_MAX_SPEED_M_S + 1e-12);
          withdrew ||= f.phase === 'walking';
        }
        expect(withdrew).toBe(true);
        const end = withdrawCrew.frames()[0]!;
        expect(Math.hypot(end.root.x - (dock.x + 0.45), end.root.y - dock.y)).toBeLessThan(0.05);

        // 3. Prep reach lean over work point
        const prepCrew = new KitchenStaffCrew(manifest);
        expect(prepCrew.dispatch(scenario('prep', preset))).toBe(true);
        for (let k = 0; k < Math.round(6 * hz); k++) {
          const f = prepCrew.step(dt)[0]!;
          expect(f.audit.rom_violations).toEqual([]);
          expect(f.audit.stance_skate_m).toBeLessThan(MAX_FOOT_SKATE_M);
          expect(f.audit.stance_z_err_m).toBeLessThan(MAX_STANCE_FOOT_Z_ERR_M);
          expect(f.audit.max_joint_omega_rad_s).toBeLessThan(JOINT_RATE_BOUND_RAD_S);
          expect(f.audit.com_inside_support).toBe(true);
        }
      }
    });
  }

  test('a turn that leaves the feet sideways does not push the hips forward into a pan held in both hands (soup-pass stall)', () => {
    // The soup hotel's walk from the pasta station to the pass, with the grip points and the turn at (11.73, 9.46)
    // recorded from stalled planar shifts (cooks only, 1/32 s steps). On some gait phases the first step after the
    // turn puts both feet to one side of the centre of mass. The fore-aft fallback then slid the pelvis up to 0.08 m
    // forward, the lower torso met the pan, and every later step was refused until the shift stalled.
    const at = {x: 14.096, y: 7.18, yaw: 0};
    const point = ([x, y, z]: Vec3) => ({x, y, z});
    let sideways = 0;
    const hz = 32, dt = 1 / hz;
    for (const preset of STAFF_PRESETS) for (const k of [3, 4, 5]) {
      const crew = new KitchenStaffCrew(manifest);
      const left = cookLocalToWorld(at, [-0.124, 0.547, 1.052]), right = cookLocalToWorld(at, [0.125, 0.357, 1.052]);
      const pan = (root: {x: number; y: number; yaw: number}) =>
        ({id: 'soup-pan', mass_kg: 9.5, size_m: [0.33, 0.53, 0.15] as Vec3, center_m: cookLocalToWorld(root, [0, 0.452, 0.99])});
      const cook = {staff_id: 'line', preset} as const;
      const reach = {activity: 'prep', gesture: 'touch', work_point: point(right), left_work_point: point(left)} as const;
      crew.dispatch({...cook, ...reach, seq: 1, at, goal: at, load: pan(at)});
      for (let i = 0; i < 2 * hz; i++) crew.step(dt);
      // Back out of the range, ending at three places 50 mm apart so the turn meets three gait phases.
      crew.dispatch({...cook, seq: 2, goal: {x: 13.32 + 0.05 * k, y: 7.18, yaw: 0}, walk_facing_rad: 0, activity: 'carry', carry_hand: 'both',
        keep_grip: true, load: pan(crew.frames()[0]!.root)});
      for (let i = 0; i < 3 * hz; i++) crew.step(dt);
      crew.dispatch({...cook, ...reach, seq: 3, goal: {x: 5.299, y: 13.113, yaw: Math.PI / 2}, preserve_work_grip: true,
        via: [{x: 13.32, y: 7.25}, {x: 11.73, y: 9.46}, {x: 11.7, y: 11.3}, {x: 9.9, y: 12.9}], load: pan(crew.frames()[0]!.root)});
      let ahead = -Infinity;
      for (let i = 0; i < 11 * hz; i++) {
        const f = crew.step(dt)[0]!;
        const torso = f.volumes.find(v => v.capsule_id === 'torso_lower')!;
        ahead = Math.max(ahead, worldToCookLocal(f.root, torso.p0)[1], worldToCookLocal(f.root, torso.p1)[1]);
        if (!f.audit.com_inside_support) sideways++;
      }
      expect(ahead).toBeLessThan(0.005);
    }
    // The route does produce the sideways miss, and the audit still reports it.
    expect(sideways).toBeGreaterThan(0);
  }, 30_000);

  test('upright and forward reaches keep P05/P50/P95 vessel clearance, while an impossible forward load stays visibly out of support', () => {
    const dt = 1 / 30;
    const at = {x: 2, y: 2, yaw: 0};
    for (const preset of STAFF_PRESETS) {
      const p = prepareStaffRig(manifest, preset).profile;
      // Upright carry + forward-leaning counter reach both clear torso capsules and keep CoM inside support.
      const carry = new KitchenStaffCrew(manifest);
      expect(
        carry.dispatch({
          staff_id: 'cook',
          seq: 1,
          preset,
          at,
          goal: {x: 3.4, y: 2},
          activity: 'carry',
          load: {id: 'hotel-pan', mass_kg: 8, size_m: [0.32, 0.26, 0.15]},
        }),
      ).toBe(true);
      let minClearance = Infinity;
      for (let k = 0; k < 90; k++) {
        const f = carry.step(dt)[0]!;
        expect(f.audit.com_inside_support).toBe(true);
        expect(f.audit.rom_violations).toEqual([]);
        expect(f.audit.stance_skate_m).toBeLessThan(MAX_FOOT_SKATE_M);
        expect(f.audit.stance_z_err_m).toBeLessThan(MAX_STANCE_FOOT_Z_ERR_M);
        for (const torso of f.volumes.filter(v => v.part === 'torso')) {
          for (let i = 0; i <= 10; i++) {
            minClearance = Math.min(minClearance, pointToBox(lerp3(torso.p0, torso.p1, i / 10), f.carried!) - torso.radius_m);
          }
        }
      }
      expect(minClearance).toBeGreaterThan(0.01);

      // Upright vs deep forward reach work points
      for (const aheadM of [0.36, 0.68]) {
        const reach = new KitchenStaffCrew(manifest);
        expect(
          reach.dispatch({
            staff_id: 'cook',
            seq: 1,
            preset,
            at,
            goal: at,
            activity: 'prep',
            gesture: 'touch',
            work_point: {x: at.x + aheadM, y: at.y, z: p.elbow - 0.05},
          }),
        ).toBe(true);
        let sawFlex = false;
        for (let k = 0; k < 60; k++) {
          const f = reach.step(dt)[0]!;
          expect(f.audit.com_inside_support).toBe(true);
          expect(f.audit.rom_violations).toEqual([]);
          if (Math.abs(f.audit.joint_angles_deg.torso_flex) > 1) sawFlex = true;
        }
        if (aheadM > 0.6) expect(sawFlex).toBe(true);
      }

      // Extreme unsupported load held far ahead (0.65 m) with two hands must remain visibly out of support (never concealed).
      const impossible = new KitchenStaffCrew(manifest);
      expect(
        impossible.dispatch({
          staff_id: 'cook',
          seq: 1,
          preset,
          at,
          goal: at,
          activity: 'prep',
          gesture: 'touch',
          work_point: {x: at.x + 0.65, y: at.y - 0.16, z: p.elbow},
          left_work_point: {x: at.x + 0.65, y: at.y + 0.16, z: p.elbow},
          load: {id: 'overweight-kettle', mass_kg: 120, size_m: [0.3, 0.4, 0.25], center_m: [at.x + 0.65, at.y, p.elbow]},
        }),
      ).toBe(true);
      let sawOutOfSupport = false;
      for (let k = 0; k < 20; k++) {
        if (!impossible.step(dt)[0]!.audit.com_inside_support) sawOutOfSupport = true;
      }
      expect(sawOutOfSupport).toBe(true);
    }
  });

  test('a planted torso turn advances the short cook’s shoulder within the rig limits and respects a blocked step', () => {
    const crew = new KitchenStaffCrew(manifest);
    const at = {x: 14.042, y: 7.958, yaw: 0};
    const cmd = {
      staff_id: 'cook', seq: 1, preset: 'p05', at, goal: at, activity: 'prep', gesture: 'touch',
      free_hand: 'tuck', work_point: {x: 14.57, y: 7.9, z: 1.677},
    } as const;
    for (const angle of [NaN, -Math.PI / 4, Math.PI / 4]) {
      expect(() => crew.dispatch({...cmd, torso_yaw_rad: angle})).toThrow(/torso_yaw_rad/);
    }
    crew.dispatch(cmd);
    const dt = 1 / 30;
    for (let i = 0; i < 45; i++) crew.step(dt);
    const before = crew.frames()[0]!;
    expect(before.sockets.pinch_grip_R[0]).toBeLessThan(cmd.work_point.x - 0.02);
    crew.dispatch({...cmd, seq: 2, torso_yaw_rad: -35 * Math.PI / 180});
    crew.propose(dt);
    crew.commitFraction('cook', 0);
    expect(crew.frames()[0]!.audit.joint_angles_deg.torso_yaw).toBe(before.audit.joint_angles_deg.torso_yaw);
    let last = before;
    for (let i = 0; i < 45; i++) {
      const next = crew.step(dt)[0]!;
      expect(Math.abs(next.audit.joint_angles_deg.torso_yaw - last.audit.joint_angles_deg.torso_yaw))
        .toBeLessThanOrEqual(1.5 * dt * 180 / Math.PI + 1e-8);
      expect(next.audit.com_inside_support).toBe(true);
      last = next;
    }
    expect(last.audit.joint_angles_deg.torso_yaw).toBeCloseTo(-35, 7);
    expect(last.root).toEqual(at);
    const hand = last.sockets.pinch_grip_R, target = cmd.work_point;
    expect(Math.hypot(hand[0] - target.x, hand[1] - target.y, hand[2] - target.z)).toBeLessThan(0.005);
  });

  test('right_elbow_swivel_rad validates bounds, elevates forearm_R cleanly with hand socket fixed, and honors commitFraction', () => {
    const dt = 1 / 30;
    const at = {x: 14.1, y: 6.9, yaw: 0};
    for (const bad of [-0.01, 2.7, Number.NaN]) {
      const check = new KitchenStaffCrew(manifest);
      expect(() =>
        check.dispatch({
          staff_id: 'cook',
          seq: 1,
          preset: 'p50',
          at,
          goal: at,
          activity: 'prep',
          gesture: 'touch',
          work_point: {x: 14.62, y: 6.9, z: 1.52},
          right_elbow_swivel_rad: bad,
        }),
      ).toThrow(/right_elbow_swivel_rad/);
    }
    for (const preset of ['p50', 'p95'] as const) {
      const base = new KitchenStaffCrew(manifest);
      const lifted = new KitchenStaffCrew(manifest);
      const common = {
        staff_id: 'cook',
        seq: 1,
        preset,
        at,
        goal: at,
        activity: 'prep' as const,
        gesture: 'touch' as const,
        work_point: {x: 14.62, y: 6.92, z: 1.56},
        left_work_point: {x: 14.62, y: 7.12, z: 1.32},
      };
      base.dispatch(common);
      lifted.dispatch({...common, right_elbow_swivel_rad: 2.2});
      let fBase = base.frames()[0]!;
      let fLift = lifted.frames()[0]!;
      for (let k = 0; k < 45; k++) {
        fBase = base.step(dt)[0]!;
        fLift = lifted.step(dt)[0]!;
        expect(fLift.audit.rom_violations).toEqual([]);
        expect(fLift.audit.com_inside_support).toBe(true);
      }
      const handErr = Math.hypot(
        fLift.sockets.pinch_grip_R[0] - common.work_point.x,
        fLift.sockets.pinch_grip_R[1] - common.work_point.y,
        fLift.sockets.pinch_grip_R[2] - common.work_point.z,
      );
      expect(handErr).toBeLessThan(0.003);
      const baseFore = fBase.volumes.find(v => v.capsule_id === 'forearm_R')!;
      const liftFore = fLift.volumes.find(v => v.capsule_id === 'forearm_R')!;
      expect(liftFore.p0[2] - baseFore.p0[2]).toBeGreaterThan(0.08);
      // commitFraction(0) must roll back elbow swivel cleanly with zero drift.
      lifted.dispatch({...common, seq: 2, right_elbow_swivel_rad: 0});
      lifted.propose(dt);
      lifted.commitFraction('cook', 0);
      const afterZero = lifted.frames()[0]!.volumes.find(v => v.capsule_id === 'forearm_R')!;
      expect(afterZero.p0[2]).toBeCloseTo(liftFore.p0[2], 9);
    }
  });

  test('max_walk_speed_m_s rejects non-positive and non-finite bounds', () => {
    const at = {x: 14.1, y: 6.9, yaw: 0};
    for (const bad of [0, -0.5, Number.NaN, Number.POSITIVE_INFINITY, Number.NEGATIVE_INFINITY]) {
      const crew = new KitchenStaffCrew(manifest);
      expect(() =>
        crew.dispatch({
          staff_id: 'cook',
          seq: 1,
          preset: 'p50',
          at,
          goal: {x: 14.8, y: 6.9, yaw: 0},
          activity: 'walk',
          max_walk_speed_m_s: bad,
        }),
      ).toThrow(/max_walk_speed_m_s/);
    }
    const ok = new KitchenStaffCrew(manifest);
    expect(
      ok.dispatch({
        staff_id: 'cook',
        seq: 1,
        preset: 'p50',
        at,
        goal: {x: 14.8, y: 6.9, yaw: 0},
        activity: 'walk',
        max_walk_speed_m_s: 0.65,
      }),
    ).toBe(true);
  });

  test('grip_frame.held defaults to AXIS_X even for asymmetric spans and honors an explicit vessel tilt axis', () => {
    const relativeAxisAngle = (q0: readonly [number, number, number, number], q1: readonly [number, number, number, number]) => {
      const rx = q1[3] * -q0[0] + q1[0] * q0[3] + q1[1] * -q0[2] - q1[2] * -q0[1];
      const ry = q1[3] * -q0[1] - q1[0] * -q0[2] + q1[1] * q0[3] + q1[2] * -q0[0];
      const rz = q1[3] * -q0[2] + q1[0] * -q0[1] - q1[1] * -q0[0] + q1[2] * q0[3];
      const rw = q1[3] * q0[3] - q1[0] * -q0[0] - q1[1] * -q0[1] - q1[2] * -q0[2];
      const s = Math.hypot(rx, ry, rz);
      return { angle: 2 * Math.atan2(s, Math.abs(rw)), axis: [rx / s, ry / s, rz / s] as const };
    };

    // Case 1: explicit axis ([0, 1, 0]) rotates cleanly about +Y even when handles have an offset along Y.
    {
      const at = {x: 5, y: 5, yaw: Math.PI / 2};
      const crew = new KitchenStaffCrew(manifest);
      const span = 0.36;
      const mid = {x: 5, y: 5.42, z: 1.05};
      const rightRest = {x: mid.x + span / 2, y: mid.y, z: mid.z};
      const leftRest = {x: mid.x - span / 2, y: mid.y, z: mid.z};
      crew.dispatch({
        staff_id: 'cook', seq: 1, preset: 'p50', at, goal: at, activity: 'prep', gesture: 'touch',
        work_point: rightRest, left_work_point: leftRest, left_pinch: true,
      });
      let rest = crew.frames()[0]!;
      for (let k = 0; k < 45; k++) rest = crew.step(DT)[0]!;
      const qL0 = rest.bones['hand_L']!.q, qR0 = rest.bones['hand_R']!.q;
      const theta = Math.PI / 4;
      const rightTilt = {x: mid.x + (span / 2) * Math.cos(theta), y: mid.y, z: mid.z - (span / 2) * Math.sin(theta)};
      const leftTilt = {x: mid.x - (span / 2) * Math.cos(theta), y: mid.y, z: mid.z + (span / 2) * Math.sin(theta)};
      for (const [idx, priorSpan] of ([[-span, 0, 0], [-span, -0.04, 0]] as const).entries()) {
        crew.dispatch({
          staff_id: 'cook', seq: idx + 2, goal: at, activity: 'prep', gesture: 'touch',
          work_point: rightTilt, left_work_point: leftTilt, left_pinch: true,
          grip_frame: {held: {span: [...priorSpan], axis: [0, 1, 0], hand_L_q: [...qL0], hand_R_q: [...qR0]}},
        });
        let tilted = crew.frames()[0]!;
        for (let k = 0; k < 60; k++) tilted = crew.step(DT)[0]!;
        expect(tilted.audit.rom_violations).toEqual([]);
        for (const [name, q0] of [['hand_L', qL0], ['hand_R', qR0]] as const) {
          const { angle, axis } = relativeAxisAngle(q0, tilted.bones[name]!.q);
          expect(angle).toBeCloseTo(theta, 1);
          expect(Math.abs(axis[1])).toBeGreaterThan(0.98);
        }
      }
      expect(() => crew.dispatch({
        staff_id: 'cook', seq: 9, goal: at, activity: 'prep', gesture: 'touch',
        work_point: rightTilt, left_work_point: leftTilt, left_pinch: true,
        grip_frame: {held: {span: [-span, 0, 0], axis: [0, 0, 0], hand_L_q: [...qL0], hand_R_q: [...qR0]}},
      })).toThrow(/axis must be non-zero/);
    }

    // Case 2: default (omitted axis) preserves pure AXIS_X tilt even when the two accepted handles have a fore-aft X offset
    // (as with p95/p05 gripping the range kettle in stockpot_finish.ts).
    {
      const at = {x: 5, y: 5, yaw: 0};
      const crew = new KitchenStaffCrew(manifest);
      const span = 0.36;
      const mid = {x: 5.42, y: 5, z: 1.05};
      const rightRest = {x: mid.x - 0.04, y: mid.y - span / 2, z: mid.z};
      const leftRest = {x: mid.x + 0.04, y: mid.y + span / 2, z: mid.z};
      crew.dispatch({
        staff_id: 'cook', seq: 1, preset: 'p50', at, goal: at, activity: 'prep', gesture: 'touch',
        work_point: rightRest, left_work_point: leftRest, left_pinch: true,
      });
      let rest = crew.frames()[0]!;
      for (let k = 0; k < 45; k++) rest = crew.step(DT)[0]!;
      const qL0 = rest.bones['hand_L']!.q, qR0 = rest.bones['hand_R']!.q;
      const theta = Math.PI / 5;
      const rightTilt = {x: rightRest.x, y: mid.y - (span / 2) * Math.cos(theta), z: mid.z - (span / 2) * Math.sin(theta)};
      const leftTilt = {x: leftRest.x, y: mid.y + (span / 2) * Math.cos(theta), z: mid.z + (span / 2) * Math.sin(theta)};
      crew.dispatch({
        staff_id: 'cook', seq: 2, goal: at, activity: 'prep', gesture: 'touch',
        work_point: rightTilt, left_work_point: leftTilt, left_pinch: true,
        grip_frame: {held: {span: [0.08, span, 0], hand_L_q: [...qL0], hand_R_q: [...qR0]}},
      });
      let tilted = crew.frames()[0]!;
      for (let k = 0; k < 60; k++) tilted = crew.step(DT)[0]!;
      expect(tilted.audit.rom_violations).toEqual([]);
      for (const [name, q0] of [['hand_L', qL0], ['hand_R', qR0]] as const) {
        const { angle, axis } = relativeAxisAngle(q0, tilted.bones[name]!.q);
        expect(angle).toBeCloseTo(theta, 1);
        expect(Math.abs(axis[0])).toBeGreaterThan(0.99);
        expect(Math.abs(axis[1])).toBeLessThan(0.05);
      }
    }
  });

  test('stale seq dispatches return false even when state-dependent facing-walk or keep_grip preconditions no longer hold', () => {
    const crew = new KitchenStaffCrew(manifest);
    const facingCmd = {
      staff_id: 'cook', seq: 1, preset: 'p50' as const, activity: 'walk' as const,
      at: {x: 0, y: 0, yaw: 0}, goal: {x: 0.5, y: 0, yaw: 0}, walk_facing_rad: 0,
    };
    expect(crew.dispatch(facingCmd)).toBe(true);
    expect(crew.dispatch({staff_id: 'cook', seq: 2, activity: 'walk', goal: {x: 5, y: 0}})).toBe(true);
    for (let k = 0; k < 180; k++) crew.step(DT);
    expect(crew.frames()[0]!.root.x).toBeGreaterThan(2.0);
    // Replaying seq: 1 when the cook is now > 1.2 m from {x: 0.5, y: 0} must return false instead of throwing.
    expect(crew.dispatch(facingCmd)).toBe(false);

    // Replaying a stale keep_grip command after the cook has released its load must also return false.
    const heldCrew = new KitchenStaffCrew(manifest);
    const holdAt = {x: 2, y: 2, yaw: 0};
    expect(heldCrew.dispatch({
      staff_id: 'cook', seq: 1, preset: 'p50', activity: 'prep', gesture: 'touch',
      at: holdAt, goal: holdAt, work_point: {x: 2.38, y: 1.9, z: 1.05},
    })).toBe(true);
    for (let k = 0; k < 30; k++) heldCrew.step(DT);
    const keepCmd = {
      staff_id: 'cook', seq: 2, activity: 'carry' as const, carry_hand: 'right' as const,
      goal: {x: 1.8, y: 2, yaw: 0}, walk_facing_rad: 0, keep_grip: true,
      load: {id: 'pan', mass_kg: 1.5, size_m: [0.3, 0.2, 0.06] as Vec3},
    };
    expect(heldCrew.dispatch(keepCmd)).toBe(true);
    expect(heldCrew.dispatch({staff_id: 'cook', seq: 3, activity: 'walk', goal: {x: 1.8, y: 2, yaw: 0}})).toBe(true);
    for (let k = 0; k < 30; k++) heldCrew.step(DT);
    expect(heldCrew.dispatch(keepCmd)).toBe(false);
  });

  test('clipped brake_to_stop steps drop remaining waypoints so phase reaches holding and previewFraction stays continuous', () => {
    const runBraking = (fraction: number) => {
      const crew = new KitchenStaffCrew(manifest);
      const load = {id: 'tray', mass_kg: 2.0, size_m: [0.35, 0.25, 0.06] as Vec3};
      crew.dispatch({
        staff_id: 'cook', seq: 1, preset: 'p50', activity: 'carry',
        at: {x: 0, y: 0, yaw: 0}, goal: {x: 4, y: 0}, max_walk_accel_m_s2: 2.0, load,
      });
      for (let k = 0; k < 15; k++) crew.step(DT);
      crew.dispatch({
        staff_id: 'cook', seq: 2, activity: 'carry',
        goal: {x: 4, y: 0}, max_walk_accel_m_s2: 2.0, brake_to_stop: true, load,
      });
      // Verify previewFraction continuity as f -> 1 on the first braking tick.
      const fullProp = crew.propose(DT)[0]!;
      const nearProp = crew.previewFraction('cook', 0.999);
      const footDiff = Math.max(
        dist(fullProp.volumes_to.find(v => v.capsule_id === 'foot_L')!.p0, nearProp.volumes_to.find(v => v.capsule_id === 'foot_L')!.p0),
        dist(fullProp.volumes_to.find(v => v.capsule_id === 'foot_R')!.p0, nearProp.volumes_to.find(v => v.capsule_id === 'foot_R')!.p0),
      );
      crew.commitFraction('cook', fraction);
      const ticks = Math.ceil(60 / fraction);
      for (let k = 0; k < ticks; k++) {
        crew.propose(DT);
        crew.commitFraction('cook', fraction);
      }
      return {frame: crew.frames()[0]!, footDiff};
    };
    const full = runBraking(1.0);
    const clipped99 = runBraking(0.99);
    const clipped50 = runBraking(0.5);
    expect(full.frame.phase).toBe('holding');
    expect(clipped99.footDiff).toBeLessThan(0.005);
    expect(clipped99.frame.phase).toBe('holding');
    expect(clipped99.frame.speed_m_s).toBe(0);
    expect(clipped50.frame.phase).toBe('holding');
    expect(clipped50.frame.speed_m_s).toBe(0);
  });

  test('clipped and blocked coupled-hand steps scale or zero pairVel so a reversed target does not coast into contact', () => {
    const start = {x: 13.78, y: 8.14, yaw: 0};
    const makeCrew = () => {
      const crew = new KitchenStaffCrew(manifest);
      crew.dispatch({
        staff_id: 'cook', seq: 1, preset: 'p50', activity: 'prep', gesture: 'touch',
        carry_hand: 'both', left_pinch: true,
        at: start, goal: start,
        work_point: {x: 14.40, y: 7.99, z: 1.48},
        left_work_point: {x: 14.39, y: 8.40, z: 1.48},
        load: {id: 'produce', mass_kg: 3.3, size_m: [0.30, 0.22, 0.10]},
      });
      // Settle both pinches on the upper hold before starting the downward acceleration ramp.
      for (let i = 0; i < 40; i++) {
        crew.propose(DT);
        crew.commitFraction('cook', 1);
      }
      // Build downward coupled-hand velocity toward a lower target.
      crew.dispatch({
        staff_id: 'cook', seq: 2, preset: 'p50', activity: 'prep', gesture: 'touch',
        carry_hand: 'both', left_pinch: true, preserve_work_grip: true,
        goal: start,
        work_point: {x: 14.40, y: 7.99, z: 1.40},
        left_work_point: {x: 14.39, y: 8.40, z: 1.40},
        max_hand_accel_m_s2: 0.75,
        load: {id: 'produce', mass_kg: 3.3, size_m: [0.30, 0.22, 0.10]},
      });
      for (let i = 0; i < 12; i++) {
        crew.propose(DT);
        crew.commitFraction('cook', 1);
      }
      return crew;
    };

    // Case 1: complete block (fraction = 0) via commitFraction zeroes pairVel without advancing pose.
    const blocked = makeCrew();
    const beforeBlock = blocked.frames()[0]!;
    blocked.propose(DT);
    blocked.commitFraction('cook', 0);
    const afterBlock = blocked.frames()[0]!;
    expect(afterBlock.sockets.pinch_grip_R).toEqual(beforeBlock.sockets.pinch_grip_R);
    expect(afterBlock.sockets.pinch_grip_L).toEqual(beforeBlock.sockets.pinch_grip_L);
    // Reverse target upward+forward (simulating rear-pad seat transition): next proposal must NOT plunge down.
    blocked.dispatch({
      staff_id: 'cook', seq: 3, preset: 'p50', activity: 'prep', gesture: 'touch',
      carry_hand: 'both', left_pinch: true, preserve_work_grip: true,
      goal: start,
      work_point: {x: beforeBlock.sockets.pinch_grip_R[0] + 0.004, y: beforeBlock.sockets.pinch_grip_R[1], z: beforeBlock.sockets.pinch_grip_R[2] + 0.004},
      left_work_point: {x: beforeBlock.sockets.pinch_grip_L[0] + 0.004, y: beforeBlock.sockets.pinch_grip_L[1], z: beforeBlock.sockets.pinch_grip_L[2] + 0.004},
      max_hand_accel_m_s2: 0.75,
      load: {id: 'produce', mass_kg: 3.3, size_m: [0.30, 0.22, 0.10]},
    });
    const nextAfterBlock = blocked.propose(DT)[0]!;
    expect(nextAfterBlock.sockets_to.pinch_grip_R[2]).toBeGreaterThan(beforeBlock.sockets.pinch_grip_R[2]);
    expect(nextAfterBlock.sockets_to.pinch_grip_L[2]).toBeGreaterThan(beforeBlock.sockets.pinch_grip_L[2]);

    // Case 2: partial clip (fraction = 0.1) scales pairVel down so the next step brakes instead of plunging at full pre-impact speed.
    const clipped = makeCrew();
    const fullProp = clipped.propose(DT)[0]!;
    const fullDz = fullProp.sockets_to.pinch_grip_R[2] - fullProp.sockets_from.pinch_grip_R[2];
    expect(fullDz).toBeLessThan(-0.002);
    clipped.commitFraction('cook', 0.1);
    const afterClip = clipped.frames()[0]!;
    clipped.dispatch({
      staff_id: 'cook', seq: 3, preset: 'p50', activity: 'prep', gesture: 'touch',
      carry_hand: 'both', left_pinch: true, preserve_work_grip: true,
      goal: start,
      work_point: {x: afterClip.sockets.pinch_grip_R[0], y: afterClip.sockets.pinch_grip_R[1], z: afterClip.sockets.pinch_grip_R[2] + 0.004},
      left_work_point: {x: afterClip.sockets.pinch_grip_L[0], y: afterClip.sockets.pinch_grip_L[1], z: afterClip.sockets.pinch_grip_L[2] + 0.004},
      max_hand_accel_m_s2: 0.75,
      load: {id: 'produce', mass_kg: 3.3, size_m: [0.30, 0.22, 0.10]},
    });
    const nextAfterClip = clipped.propose(DT)[0]!;
    expect(nextAfterClip.sockets_to.pinch_grip_R[2] - afterClip.sockets.pinch_grip_R[2]).toBeGreaterThan(-0.0002);

    // Case 3: commit(..., 0) also zeroes pairVel cleanly.
    const blockedCommit = makeCrew();
    const beforeCommitBlock = blockedCommit.frames()[0]!;
    blockedCommit.propose(DT);
    blockedCommit.commit('cook', start, 0);
    blockedCommit.dispatch({
      staff_id: 'cook', seq: 3, preset: 'p50', activity: 'prep', gesture: 'touch',
      carry_hand: 'both', left_pinch: true, preserve_work_grip: true,
      goal: start,
      work_point: {x: beforeCommitBlock.sockets.pinch_grip_R[0], y: beforeCommitBlock.sockets.pinch_grip_R[1], z: beforeCommitBlock.sockets.pinch_grip_R[2] + 0.004},
      left_work_point: {x: beforeCommitBlock.sockets.pinch_grip_L[0], y: beforeCommitBlock.sockets.pinch_grip_L[1], z: beforeCommitBlock.sockets.pinch_grip_L[2] + 0.004},
      max_hand_accel_m_s2: 0.75,
      load: {id: 'produce', mass_kg: 3.3, size_m: [0.30, 0.22, 0.10]},
    });
    const nextAfterCommitBlock = blockedCommit.propose(DT)[0]!;
    expect(nextAfterCommitBlock.sockets_to.pinch_grip_R[2]).toBeGreaterThan(beforeCommitBlock.sockets.pinch_grip_R[2]);
  });
});
