import {expect, test} from 'bun:test';
import {
  BRACKET_ACKERMANN_MAX_STEER_RAD,
  BRACKET_ACKERMANN_MAX_STEER_RATE_RPS,
  compileBracketShift,
  defaultBracketConstraints,
  deriveBracketCurvature,
  integrateConstantTwistChord,
  validateBracketSamples,
  vehicleGeometryFromArchetype,
  wrapAngleRad,
  type BracketMotionConstraints,
  type BracketPose2D,
  type BracketSample,
  type BracketShiftPlan,
  type BracketVehicleGeometry,
  type BracketWheelbaseKind,
} from '../../web/src/kitchen/bracket_shift';
import {
  BRACKET_EVIDENCE_BOUNDARY,
  BRACKET_FINAL_TWIST_TOL,
  BRACKET_HEADING_TOL_RAD,
  BRACKET_TRANSLATION_TOL_M,
  runBracketShiftStudy,
  summarizeBracketStudy,
} from './bracket_shift_study';

/**
 * Independent exact SE(2) circular-arc integrator written separately from the
 * compiler so unit tests do not rely on the planner's closed-form endpoint.
 */
function independentExactSe2Rollout(start: BracketPose2D, samples: readonly BracketSample[], dt: number) {
  let x = start.x;
  let y = start.y;
  let yaw = start.yawRad;
  for (const s of samples) {
    const v = s.vxMps;
    const w = s.omegaRps;
    if (Math.abs(w * dt) < 1e-7) {
      const th = w * dt;
      const ds = v * dt;
      const c = ds * (1 - (th * th) / 24 + (th * th * th * th) / 1920);
      const mid = yaw + 0.5 * th;
      x += c * Math.cos(mid);
      y += c * Math.sin(mid);
      yaw += th;
    } else {
      const r = v / w;
      const nextYaw = yaw + w * dt;
      x += r * (Math.sin(nextYaw) - Math.sin(yaw));
      y += r * (Math.cos(yaw) - Math.cos(nextYaw));
      yaw = nextYaw;
    }
  }
  return {x, y, yawRad: wrapAngleRad(yaw), unwrappedYawRad: yaw};
}

function compileDefault(
  body: BracketWheelbaseKind,
  displacementM: number,
  startPose: BracketPose2D = {x: 0, y: 0, yawRad: 0},
  order: 'commutator' | 'inverse-pairs' = 'commutator',
  constraintOverrides: Partial<BracketMotionConstraints> = {},
  vehicleOverrides: Partial<BracketVehicleGeometry> = {},
): BracketShiftPlan {
  const vehicle = {...vehicleGeometryFromArchetype(body), ...vehicleOverrides};
  const constraints = {...defaultBracketConstraints(body), ...constraintOverrides};
  const env = deriveBracketCurvature(vehicle, constraints);
  if (!env.ok) throw new Error(`unexpected envelope refusal: ${env.reason} (${env.detail})`);
  const res = compileBracketShift({
    displacementM,
    startPose,
    vehicle,
    curvatureMInv: env.envelope.kappaMaxMInv,
    constraints,
    allowReverse: true,
    order,
  });
  if (!res.ok) throw new Error(`unexpected compile refusal: ${res.reason} (${res.detail})`);
  return res.plan;
}

test('independent constant-twist chord rollout matches closed-form shift on both wheelbases including a=pi boundary', () => {
  for (const body of ['ackermann', 'diff-drive'] as const) {
    const vehicle = vehicleGeometryFromArchetype(body);
    const constraints = defaultBracketConstraints(body);
    const env = deriveBracketCurvature(vehicle, constraints);
    expect(env.ok).toBe(true);
    if (!env.ok) return;
    const kappa = env.envelope.kappaMaxMInv;

    for (const d of [0.005, -0.02, 0.08, -0.32, 7.5 / kappa, -8 / kappa]) {
      const start: BracketPose2D = {x: 3.25, y: -1.75, yawRad: 0.63};
      const res = compileBracketShift({
        displacementM: d,
        startPose: start,
        vehicle,
        curvatureMInv: kappa,
        constraints,
        allowReverse: true,
      });
      expect(res.ok).toBe(true);
      if (!res.ok) continue;
      const plan = res.plan;

      const independent = independentExactSe2Rollout(start, plan.samples, plan.dtS);
      let chordPose: BracketPose2D = {...start};
      for (const s of plan.samples) {
        chordPose = integrateConstantTwistChord(chordPose, s.vxMps, s.omegaRps, plan.dtS);
      }

      const targetX = start.x - Math.sin(start.yawRad) * d;
      const targetY = start.y + Math.cos(start.yawRad) * d;

      expect(Math.hypot(independent.x - targetX, independent.y - targetY)).toBeLessThan(1e-11);
      expect(Math.abs(wrapAngleRad(independent.yawRad - start.yawRad))).toBeLessThan(1e-11);
      expect(Math.hypot(chordPose.x - independent.x, chordPose.y - independent.y)).toBeLessThan(1e-12);
      expect(Math.hypot(plan.expectedEndPose.x - targetX, plan.expectedEndPose.y - targetY)).toBeLessThan(1e-11);
      expect(plan.availability).toBe('compiled');
      expect(plan.pathClearVerdict).toBe('unchecked');
      expect(plan.footprint.availability).toBe('compiled');
      expect(plan.footprint.pathClearVerdict).toBe('unchecked');
    }
  }
});

test('cancellation near zero: exact stationary case for +-0 and cancellation-free small shifts down to 1e-9 m', () => {
  for (const body of ['ackermann', 'diff-drive'] as const) {
    for (const zero of [0, -0]) {
      const plan = compileDefault(body, zero, {x: 4, y: 5, yawRad: 1.1});
      expect(plan.stationary).toBe(true);
      expect(plan.displacementM).toBe(0);
      expect(plan.arcAngleRad).toBe(0);
      expect(plan.arcLengthM).toBe(0);
      expect(plan.totalArcTravelM).toBe(0);
      expect(plan.segments).toHaveLength(1);
      expect(plan.segments[0]!.kind).toBe('stop');
      expect(plan.segments[0]!.label).toBe('stationary');
      expect(plan.samples.every(s => s.vxMps === 0 && s.vyMps === 0 && s.omegaRps === 0)).toBe(true);
      expect(plan.expectedEndPose.x).toBe(4);
      expect(plan.expectedEndPose.y).toBe(5);
      expect(plan.footprint.rects).toHaveLength(1);
    }

    for (const tiny of [1e-9, -1e-9, 1e-6, -1e-6]) {
      const plan = compileDefault(body, tiny);
      expect(plan.stationary).toBe(false);
      // Compare against cancellation-free 8*sin^2(a/2)/kappa identity.
      const reconstructedD = (8 * Math.sin(plan.arcAngleRad / 2) ** 2) / plan.curvatureMInv;
      expect(Math.abs(reconstructedD - Math.abs(tiny)) / Math.abs(tiny)).toBeLessThan(1e-11);
      const rolled = independentExactSe2Rollout({x: 0, y: 0, yawRad: 0}, plan.samples, plan.dtS);
      expect(Math.abs(rolled.x)).toBeLessThan(1e-13);
      expect(Math.abs(rolled.y - tiny)).toBeLessThan(1e-14);
      expect(Math.abs(rolled.yawRad)).toBeLessThan(1e-14);
    }
  }
});

test('mirrored signs negate curvature, steering, launch lateral coordinates and swap left/right wheels', () => {
  for (const body of ['ackermann', 'diff-drive'] as const) {
    const pos = compileDefault(body, 0.12);
    const neg = compileDefault(body, -0.12);

    expect(pos.samples.length).toBe(neg.samples.length);
    expect(pos.totalArcTravelM).toBeCloseTo(neg.totalArcTravelM, 14);
    expect(pos.totalDurationS).toBeCloseTo(neg.totalDurationS, 14);
    expect(pos.maxForwardExcursionCenterM).toBeCloseTo(neg.maxForwardExcursionCenterM, 12);

    for (let i = 0; i < pos.samples.length; i++) {
      const a = pos.samples[i]!;
      const b = neg.samples[i]!;
      expect(a.vxMps).toBeCloseTo(b.vxMps, 14);
      expect(a.vyMps).toBe(0);
      expect(b.vyMps).toBe(0);
      expect(a.omegaRps).toBeCloseTo(-b.omegaRps, 14);
      expect(a.curvatureMInv).toBeCloseTo(-b.curvatureMInv, 14);
      expect(a.reconstructedSteerRad).toBeCloseTo(-b.reconstructedSteerRad, 14);
      expect(a.reconstructedLeftWheelMps).toBeCloseTo(b.reconstructedRightWheelMps, 14);
      expect(a.reconstructedRightWheelMps).toBeCloseTo(b.reconstructedLeftWheelMps, 14);
      expect(a.pose.launchX).toBeCloseTo(b.pose.launchX, 12);
      expect(a.pose.launchY).toBeCloseTo(-b.pose.launchY, 12);
      expect(a.pose.launchYawRad).toBeCloseTo(-b.pose.launchYawRad, 12);
    }
  }
});

test('rotations through +-pi maintain continuous unwrapped yaw and exact wrapped endpoints', () => {
  const headings = [Math.PI - 0.05, -Math.PI + 0.05, Math.PI, -Math.PI, 2.92, -3.12];
  for (const body of ['ackermann', 'diff-drive'] as const) {
    for (const yaw0 of headings) {
      for (const d of [0.32, -0.32]) {
        const start: BracketPose2D = {x: 15, y: 15, yawRad: yaw0};
        const plan = compileDefault(body, d, start);
        let prevUnwrapped = plan.startPose.unwrappedYawRad;
        let crossedCut = false;
        for (const s of plan.samples) {
          expect(Math.abs(s.pose.unwrappedYawRad - prevUnwrapped)).toBeLessThan(0.1);
          if (Math.abs(s.pose.unwrappedYawRad) > Math.PI) crossedCut = true;
          expect(Math.abs(s.pose.yawRad)).toBeLessThanOrEqual(Math.PI + 1e-12);
          prevUnwrapped = s.pose.unwrappedYawRad;
        }
        // Headings very close to +-pi with 0.32 m shift must actually cross the cut on one sign.
        if (Math.abs(Math.abs(yaw0) - Math.PI) < 0.06) {
          expect(crossedCut || Math.abs(plan.arcAngleRad) > 0.3).toBe(true);
        }
        const targetX = start.x - Math.sin(yaw0) * d;
        const targetY = start.y + Math.cos(yaw0) * d;
        expect(Math.hypot(plan.expectedEndPose.x - targetX, plan.expectedEndPose.y - targetY)).toBeLessThan(1e-11);
        expect(Math.abs(wrapAngleRad(plan.expectedEndPose.yawRad - yaw0))).toBeLessThan(1e-11);
        expect(plan.expectedEndPose.unwrappedYawRad).toBeCloseTo(yaw0, 11);
      }
    }
  }
});

test('SE(2) origin changes preserve launch geometry and transform world pose/bounds rigidly', () => {
  const base = compileDefault('ackermann', 0.16, {x: 0, y: 0, yawRad: 0});
  const shiftedStart: BracketPose2D = {x: -42.5, y: 118.25, yawRad: -1.84};
  const shifted = compileDefault('ackermann', 0.16, shiftedStart);

  expect(shifted.samples.length).toBe(base.samples.length);
  expect(shifted.footprint.launchBounds.minX).toBeCloseTo(base.footprint.launchBounds.minX, 12);
  expect(shifted.footprint.launchBounds.maxX).toBeCloseTo(base.footprint.launchBounds.maxX, 12);
  expect(shifted.footprint.launchBounds.minY).toBeCloseTo(base.footprint.launchBounds.minY, 12);
  expect(shifted.footprint.launchBounds.maxY).toBeCloseTo(base.footprint.launchBounds.maxY, 12);

  const c = Math.cos(shiftedStart.yawRad);
  const s = Math.sin(shiftedStart.yawRad);
  for (let i = 0; i < base.samples.length; i++) {
    const a = base.samples[i]!;
    const b = shifted.samples[i]!;
    expect(b.vxMps).toBe(a.vxMps);
    expect(b.omegaRps).toBe(a.omegaRps);
    expect(b.reconstructedSteerRad).toBe(a.reconstructedSteerRad);
    const ex = shiftedStart.x + c * a.pose.x - s * a.pose.y;
    const ey = shiftedStart.y + s * a.pose.x + c * a.pose.y;
    expect(b.pose.x).toBeCloseTo(ex, 11);
    expect(b.pose.y).toBeCloseTo(ey, 11);
    expect(Math.abs(wrapAngleRad(b.pose.yawRad - (a.pose.yawRad + shiftedStart.yawRad)))).toBeLessThan(1e-11);
  }
});

test('inverse pairs cancel back to start despite using identical total arc and wheel travel', () => {
  for (const body of ['ackermann', 'diff-drive'] as const) {
    for (const d of [0.02, -0.08, 0.32]) {
      const start: BracketPose2D = {x: 10, y: -4, yawRad: 0.86};
      const comm = compileDefault(body, d, start, 'commutator');
      const inv = compileDefault(body, d, start, 'inverse-pairs');

      expect(inv.totalArcTravelM).toBeCloseTo(comm.totalArcTravelM, 14);
      expect(inv.reconstructedWheelTravelM.leftM).toBeCloseTo(comm.reconstructedWheelTravelM.leftM, 12);
      expect(inv.reconstructedWheelTravelM.rightM).toBeCloseTo(comm.reconstructedWheelTravelM.rightM, 12);
      expect(inv.totalArcTravelM).toBeGreaterThan(0);

      const rolled = independentExactSe2Rollout(start, inv.samples, inv.dtS);
      expect(Math.hypot(rolled.x - start.x, rolled.y - start.y)).toBeLessThan(1e-11);
      expect(Math.abs(wrapAngleRad(rolled.yawRad - start.yawRad))).toBeLessThan(1e-11);
      expect(Math.hypot(comm.expectedEndPose.x - start.x, comm.expectedEndPose.y - start.y)).toBeCloseTo(Math.abs(d), 11);
    }
  }
});

test('explicit reverse permission, impossible radius, overflow before sqrt, and out-of-range refusals', () => {
  for (const body of ['ackermann', 'diff-drive'] as const) {
    const vehicle = vehicleGeometryFromArchetype(body);
    const constraints = defaultBracketConstraints(body);
    const env = deriveBracketCurvature(vehicle, constraints);
    expect(env.ok).toBe(true);
    if (!env.ok) return;
    const kappa = env.envelope.kappaMaxMInv;

    // Reverse refusal (both nonzero and zero displacement).
    for (const d of [0.08, 0]) {
      const res = compileBracketShift({
        displacementM: d,
        startPose: {x: 0, y: 0, yawRad: 0},
        vehicle,
        curvatureMInv: kappa,
        constraints,
        allowReverse: false,
      });
      expect(res.ok).toBe(false);
      if (!res.ok) expect(res.reason).toBe('reverse-not-permitted');
    }

    // Impossible radius: curvature above intersected envelope.
    const tooTight = compileBracketShift({
      displacementM: 0.08,
      startPose: {x: 0, y: 0, yawRad: 0},
      vehicle,
      curvatureMInv: kappa * 1.05,
      constraints,
      allowReverse: true,
    });
    expect(tooTight.ok).toBe(false);
    if (!tooTight.ok) expect(tooTight.reason).toBe('impossible-radius');

    // Out of short-branch range: kappa * |d| > 8.
    const tooFar = compileBracketShift({
      displacementM: 8.01 / kappa,
      startPose: {x: 0, y: 0, yawRad: 0},
      vehicle,
      curvatureMInv: kappa,
      constraints,
      allowReverse: true,
    });
    expect(tooFar.ok).toBe(false);
    if (!tooFar.ok) expect(tooFar.reason).toBe('displacement-out-of-range');

    // Overflow in kappa * |d| rejected before taking sqrt.
    const overflow = compileBracketShift({
      displacementM: 1e308,
      startPose: {x: 0, y: 0, yawRad: 0},
      vehicle,
      curvatureMInv: kappa,
      constraints,
      allowReverse: true,
    });
    expect(overflow.ok).toBe(false);
    if (!overflow.ok) {
      expect(['curvature-displacement-overflow', 'displacement-out-of-range']).toContain(overflow.reason);
    }

    // Explicit overflow trigger where kappa * |d| === Infinity.
    const hugeKd = compileBracketShift({
      displacementM: 1e308,
      startPose: {x: 0, y: 0, yawRad: 0},
      vehicle: {...vehicle, trackWidthM: 1e-3, wheelbaseM: 1e-3, maxYawRateRps: 1e6, maxWheelSpeedMps: 1e6, maxBodySpeedMps: 1e6},
      curvatureMInv: 100,
      constraints: {...constraints, maxSpeedMps: 1e6, maxYawRateRps: 1e6, minCruiseSpeedMps: 0},
      allowReverse: true,
    });
    expect(hugeKd.ok).toBe(false);
    if (!hugeKd.ok) expect(hugeKd.reason).toBe('curvature-displacement-overflow');

    // Non-positive curvature refused.
    for (const badK of [0, -0.5, Number.NaN, Number.POSITIVE_INFINITY]) {
      const badRes = compileBracketShift({
        displacementM: 0.08,
        startPose: {x: 0, y: 0, yawRad: 0},
        vehicle,
        curvatureMInv: badK,
        constraints,
        allowReverse: true,
      });
      expect(badRes.ok).toBe(false);
      if (!badRes.ok) expect(badRes.reason).toBe('invalid-curvature');
    }
  }
});

test('nonfinite inputs, invalid track width, invalid stop dwell, and invalid steering angle/rate are refused', () => {
  const ack = vehicleGeometryFromArchetype('ackermann');
  const diff = vehicleGeometryFromArchetype('diff-drive');
  const ackC = defaultBracketConstraints('ackermann');
  const diffC = defaultBracketConstraints('diff-drive');
  const baseReq = (vehicle: BracketVehicleGeometry, constraints: BracketMotionConstraints, kappa = 0.5) => ({
    displacementM: 0.08,
    startPose: {x: 1, y: 2, yawRad: 0.3},
    vehicle,
    curvatureMInv: kappa,
    constraints,
    allowReverse: true,
  });

  // Non-finite displacement & startPose fields.
  for (const bad of [Number.NaN, Number.POSITIVE_INFINITY, Number.NEGATIVE_INFINITY]) {
    expect(compileBracketShift({...baseReq(ack, ackC), displacementM: bad}).ok).toBe(false);
    expect(compileBracketShift({...baseReq(ack, ackC), startPose: {x: bad, y: 0, yawRad: 0}}).ok).toBe(false);
    expect(compileBracketShift({...baseReq(ack, ackC), startPose: {x: 0, y: bad, yawRad: 0}}).ok).toBe(false);
    expect(compileBracketShift({...baseReq(ack, ackC), startPose: {x: 0, y: 0, yawRad: bad}}).ok).toBe(false);
  }

  // Invalid track width on both Ackermann and diff-drive.
  for (const badTrack of [0, -0.35, Number.NaN, Number.POSITIVE_INFINITY]) {
    const rAck = compileBracketShift(baseReq({...ack, trackWidthM: badTrack}, ackC));
    const rDiff = compileBracketShift(baseReq({...diff, trackWidthM: badTrack}, diffC));
    expect(rAck.ok).toBe(false);
    expect(rDiff.ok).toBe(false);
    if (!rAck.ok) expect(rAck.reason).toBe('invalid-track-width');
    if (!rDiff.ok) expect(rDiff.reason).toBe('invalid-track-width');
  }

  // Invalid wheelbase and hull dimensions.
  for (const badVal of [0, -1, Number.NaN]) {
    const rWb = compileBracketShift(baseReq({...ack, wheelbaseM: badVal}, ackC));
    expect(rWb.ok).toBe(false);
    if (!rWb.ok) expect(rWb.reason).toBe('invalid-wheelbase');
    const rHull = compileBracketShift(baseReq({...diff, hullHalfWidthM: badVal}, diffC));
    expect(rHull.ok).toBe(false);
    if (!rHull.ok) expect(rHull.reason).toBe('invalid-hull');
  }

  // Invalid stop dwell.
  for (const badDwell of [0, -0.1, Number.NaN, Number.POSITIVE_INFINITY]) {
    const r = compileBracketShift(baseReq(ack, {...ackC, stopDwellS: badDwell}));
    expect(r.ok).toBe(false);
    if (!r.ok) expect(r.reason).toBe('invalid-stop-dwell');
  }

  // Invalid steering angle and steering slew rate on Ackermann.
  for (const badSteer of [0, -0.3, Math.PI / 2, Math.PI, Number.NaN, Number.POSITIVE_INFINITY]) {
    const r = compileBracketShift(baseReq({...ack, maxSteerRad: badSteer}, ackC));
    expect(r.ok).toBe(false);
    if (!r.ok) expect(r.reason).toBe('invalid-steer-angle');
  }
  for (const badRate of [0, -2, Number.NaN, Number.POSITIVE_INFINITY]) {
    const r = compileBracketShift(baseReq({...ack, maxSteerRateRps: badRate}, ackC));
    expect(r.ok).toBe(false);
    if (!r.ok) expect(r.reason).toBe('invalid-steer-rate');
  }
});

test('intersected steering & wheel-speed envelopes, speed/slew limits, stop dwells, and post-discretization validator', () => {
  // 1. Ackermann binds on steering-angle by default and switches to wheel-speed-envelope when minCruiseSpeedMps rises.
  const ack = vehicleGeometryFromArchetype('ackermann');
  const ackDefaultEnv = deriveBracketCurvature(ack, defaultBracketConstraints('ackermann'));
  expect(ackDefaultEnv.ok).toBe(true);
  if (ackDefaultEnv.ok) {
    expect(ackDefaultEnv.envelope.limitingFactor).toBe('steering-angle');
    expect(ackDefaultEnv.envelope.kappaMaxMInv).toBeCloseTo(Math.tan(BRACKET_ACKERMANN_MAX_STEER_RAD) / ack.wheelbaseM, 12);
  }
  const ackWheelTightEnv = deriveBracketCurvature(ack, {
    ...defaultBracketConstraints('ackermann'),
    maxSpeedMps: ack.maxBodySpeedMps,
    maxLateralAccelMps2: 10,
    minCruiseSpeedMps: 1.05,
  });
  expect(ackWheelTightEnv.ok).toBe(true);
  if (ackWheelTightEnv.ok) {
    expect(ackWheelTightEnv.envelope.limitingFactor).toBe('wheel-speed-envelope');
    expect(ackWheelTightEnv.envelope.kappaMaxMInv).toBeCloseTo((2 / ack.trackWidthM) * (ack.maxWheelSpeedMps / 1.05 - 1), 12);
  }
  const cruiseAboveMaxSpeed = deriveBracketCurvature(ack, {...defaultBracketConstraints('ackermann'), minCruiseSpeedMps: 1.05});
  expect(cruiseAboveMaxSpeed.ok).toBe(false);
  if (!cruiseAboveMaxSpeed.ok) expect(cruiseAboveMaxSpeed.reason).toBe('speed-envelope-empty');
  const emptySpeedEnv = deriveBracketCurvature(ack, {
    ...defaultBracketConstraints('ackermann'),
    maxSpeedMps: ack.maxBodySpeedMps,
    minCruiseSpeedMps: ack.maxWheelSpeedMps,
  });
  expect(emptySpeedEnv.ok).toBe(false);
  if (!emptySpeedEnv.ok) expect(emptySpeedEnv.reason).toBe('speed-envelope-empty');

  // 2. Speed limits & steering slew rate limits are strictly respected by every emitted sample.
  const slowAck = compileDefault('ackermann', 0.16, {x: 0, y: 0, yawRad: 0}, 'commutator', {
    maxSpeedMps: 0.25,
    minCruiseSpeedMps: 0.2,
    maxAccelMps2: 0.6,
    maxSteerRateRps: 0.5,
    stopDwellS: 0.2,
    maxJerkMps3: 6.0,
  });
  const fastAck = compileDefault('ackermann', 0.16);
  expect(slowAck.peakBodySpeedMps).toBeLessThanOrEqual(0.25 + 1e-9);
  expect(slowAck.peakAccelMps2).toBeLessThanOrEqual(0.6 + 1e-6);
  expect(slowAck.peakSteerRad).toBeLessThanOrEqual(BRACKET_ACKERMANN_MAX_STEER_RAD + 1e-9);
  expect(slowAck.peakSteerRateRps).toBeLessThanOrEqual(0.5 + 1e-6);
  expect(fastAck.peakSteerRateRps).toBeLessThanOrEqual(BRACKET_ACKERMANN_MAX_STEER_RATE_RPS + 1e-6);
  // Slower steering rate lengthens the stationary slew dwell segments between opposite-sign arcs.
  const slowDwell12 = slowAck.segments.find(s => s.label === 'dwell-1-2')!;
  const fastDwell12 = fastAck.segments.find(s => s.label === 'dwell-1-2')!;
  expect(slowDwell12.durationS).toBeGreaterThan(fastDwell12.durationS);
  expect(slowDwell12.durationS).toBeGreaterThanOrEqual((2 * Math.atan(ack.wheelbaseM * slowAck.curvatureMInv)) / 0.5 - 1e-9);

  // Differential drive wheel-speed formula v_left/right = v*(1 -/+ kappa*b/2).
  const diff = vehicleGeometryFromArchetype('diff-drive');
  const diffPlan = compileDefault('diff-drive', 0.16, {x: 0, y: 0, yawRad: 0}, 'commutator', {
    maxSpeedMps: 0.4,
    minCruiseSpeedMps: 0.3,
    stopDwellS: 0.15,
  });
  expect(diffPlan.peakWheelSpeedMps).toBeLessThanOrEqual(diff.maxWheelSpeedMps + 1e-9);
  for (const s of diffPlan.samples) {
    expect(s.vyMps).toBe(0);
    expect(s.reconstructedSteerRad).toBe(0);
    expect(s.reconstructedLeftWheelMps).toBeCloseTo(s.vxMps * (1 - 0.5 * s.curvatureMInv * diff.trackWidthM), 12);
    expect(s.reconstructedRightWheelMps).toBeCloseTo(s.vxMps * (1 + 0.5 * s.curvatureMInv * diff.trackWidthM), 12);
    if (s.segmentKind === 'stop') {
      expect(s.vxMps).toBe(0);
      expect(s.omegaRps).toBe(0);
    }
  }
  for (const seg of diffPlan.segments) {
    if (seg.kind === 'stop') expect(seg.durationS).toBeGreaterThanOrEqual(0.15 - 1e-9);
  }

  // 3. Post-discretization sample validator rejects tampered samples (vy != 0, pivot from rest, speed/steer/rate violations).
  const ackC = defaultBracketConstraints('ackermann');
  const firstArcIdx = fastAck.samples.findIndex(s => s.segmentKind === 'arc');
  const firstStopIdx = fastAck.samples.findIndex(s => s.segmentKind === 'stop');

  const withVy = fastAck.samples.map((s, idx) => idx === firstArcIdx ? {...s, vyMps: 0.01 as unknown as 0} : s);
  expect(validateBracketSamples(withVy, fastAck.segments, ack, ackC, fastAck.curvatureMInv).ok).toBe(false);

  const withPivot = fastAck.samples.map((s, idx) => idx === firstStopIdx ? {...s, vxMps: 0, omegaRps: 0.1} : s);
  expect(validateBracketSamples(withPivot, fastAck.segments, ack, ackC, fastAck.curvatureMInv).ok).toBe(false);

  const withOverSpeed = fastAck.samples.map((s, idx) => idx === firstArcIdx ? {...s, vxMps: 5.0, omegaRps: 5.0 * s.curvatureMInv} : s);
  expect(validateBracketSamples(withOverSpeed, fastAck.segments, ack, ackC, fastAck.curvatureMInv).ok).toBe(false);

  const withOverSteer = fastAck.samples.map((s, idx) => idx === firstStopIdx ? {...s, reconstructedSteerRad: 1.2} : s);
  expect(validateBracketSamples(withOverSteer, fastAck.segments, ack, ackC, fastAck.curvatureMInv).ok).toBe(false);

  const withOverSteerRate = fastAck.samples.map((s, idx) => idx === firstStopIdx ? {...s, reconstructedSteerRad: 0.25} : s);
  expect(validateBracketSamples(withOverSteerRate, fastAck.segments, ack, ackC, fastAck.curvatureMInv).ok).toBe(false);
});

test('sample clock, segment ownership and signed steering slew must agree with the issued commands', () => {
  for (const body of ['ackermann', 'diff-drive'] as const) {
    const vehicle = vehicleGeometryFromArchetype(body);
    const constraints = defaultBracketConstraints(body);
    for (const distance of [0, -.08, .08]) {
      const {samples, segments, curvatureMInv} = compileDefault(body, distance);
      const check = (rows = samples, parts = segments, k = curvatureMInv) =>
        validateBracketSamples(rows, parts, vehicle, constraints, k).ok;
      expect(check()).toBe(true);
      for (const k of [NaN, Infinity, -1, 0]) expect(check(samples, segments, k)).toBe(false);
      const changedRadius = {...constraints, minTurnRadiusM: 2 / curvatureMInv};
      expect(validateBracketSamples(samples, segments, vehicle, changedRadius, curvatureMInv))
        .toMatchObject({ok: false, reason: 'impossible-radius'});
      const mutate = (step: number, change: Partial<BracketSample>) => {
        const changed = samples.slice();
        changed[step] = {...samples[step]!, ...change};
        expect(check(changed)).toBe(false);
      };
      mutate(1, {timeS: 0});
      mutate(1, {timeS: samples[0]!.timeS});
      mutate(1, {segmentIndex: 999});
      mutate(1, {segmentKind: 'arc'});
      mutate(1, {reconstructedSteerRateRps: 1e20});
      for (const change of [{durationS: NaN}, {durationS: 2}, {stepCount: .5}, {curvatureMInv: 1}]) {
        expect(check(samples, [{...segments[0]!, ...change}, ...segments.slice(1)])).toBe(false);
      }
      if (distance === 0) continue;
      const arc = segments[1]!;
      mutate(arc.startStep, {segmentKind: 'stop'});
      mutate(arc.startStep, {segmentIndex: 3});
      mutate(arc.startStep, {segmentIndex: 1.5});
      expect(check(samples, segments.map(part => part.index === 1
        ? {...part, direction: -1 as const} : part))).toBe(false);
      if (body === 'ackermann') {
        const preSteer = samples[0]!;
        expect(Math.abs(preSteer.reconstructedSteerRateRps)).toBeGreaterThan(0);
        mutate(0, {reconstructedSteerRateRps: -preSteer.reconstructedSteerRateRps});
      }
    }
  }
});

test('malformed geometry and outsized sample budgets return typed refusals before allocation', () => {
  const request = {
    vehicle: vehicleGeometryFromArchetype('ackermann'),
    constraints: defaultBracketConstraints('ackermann'),
    allowReverse: true, curvatureMInv: .7, displacementM: .08, startPose: {x: 0, y: 0, yawRad: 0},
  };
  for (const key of ['vehicle', 'constraints']) {
    expect(compileBracketShift({...request, [key]: null})).toMatchObject({ok: false, reason: 'non-finite-input'});
  }
  for (const maxStepsPerArc of [60_001, Number.MAX_VALUE, Number.MAX_SAFE_INTEGER + 1, Infinity, NaN]) {
    const constraints = {...request.constraints, maxStepsPerArc};
    expect(compileBracketShift({...request, constraints})).toMatchObject({
      ok: false, reason: 'discretization-budget-exceeded',
    });
  }
});

test('shipped WasmKitchenPhysics.step_fleet 128-case E2E + inverse-pairs & fixed-80mm controls + cold determinism', async () => {
  const first = await runBracketShiftStudy();
  const {summary, trials} = first;

  expect(summary.passed).toBe(true);
  expect(summary.failures).toEqual([]);
  expect(summary.cases_per_arm).toBe(128);
  expect(summary.total_trials).toBe(384);
  expect(summary.evidence_boundary).toBe(BRACKET_EVIDENCE_BOUNDARY);

  // Intended arm: 128/128 within 1 mm & 0.001 rad, final twist < 1e-8, zero force/slip/cmd_vy.
  expect(summary.arms.intended.matched_requested_shift).toBe(128);
  expect(summary.arms.intended.by_body.ackermann.matched_requested_shift).toBe(64);
  expect(summary.arms.intended.by_body['diff-drive'].matched_requested_shift).toBe(64);
  expect(summary.arms.intended.max_translation_error_m).toBeLessThanOrEqual(BRACKET_TRANSLATION_TOL_M);
  expect(summary.arms.intended.max_heading_error_rad).toBeLessThanOrEqual(BRACKET_HEADING_TOL_RAD);
  expect(summary.arms.intended.max_final_twist_norm).toBeLessThan(BRACKET_FINAL_TWIST_TOL);
  expect(summary.arms.intended.total_contacts).toBe(0);
  expect(summary.arms.intended.max_bumper_force_n).toBe(0);
  expect(summary.arms.intended.max_slip_ratio).toBe(0);
  expect(summary.arms.intended.max_cmd_vy_mps).toBe(0);
  expect(summary.arms.intended.min_commanded_travel_m).toBeGreaterThan(0);
  expect(summary.arms.intended.min_measured_travel_m).toBeGreaterThan(0);

  // Reordered adjacent inverse pairs: 0/128 shift matches, 128/128 return to start with nonzero travel.
  expect(summary.arms['inverse-pairs'].matched_requested_shift).toBe(0);
  expect(summary.arms['inverse-pairs'].matched_start_return).toBe(128);
  expect(summary.arms['inverse-pairs'].max_start_return_error_m).toBeLessThanOrEqual(BRACKET_TRANSLATION_TOL_M);
  expect(summary.arms['inverse-pairs'].max_start_return_heading_error_rad).toBeLessThanOrEqual(BRACKET_HEADING_TOL_RAD);
  expect(summary.arms['inverse-pairs'].min_commanded_travel_m).toBeGreaterThan(0);
  expect(summary.arms['inverse-pairs'].min_measured_travel_m).toBeGreaterThan(0);
  expect(summary.arms['inverse-pairs'].max_final_twist_norm).toBeLessThan(BRACKET_FINAL_TWIST_TOL);
  expect(summary.arms['inverse-pairs'].total_contacts).toBe(0);
  expect(summary.arms['inverse-pairs'].max_slip_ratio).toBe(0);
  expect(summary.arms['inverse-pairs'].max_cmd_vy_mps).toBe(0);

  // Fixed unscaled 80 mm copy: ONLY 32/128 match requested shift, 128/128 actually move +-80 mm.
  expect(summary.arms['fixed-80mm'].matched_requested_shift).toBe(32);
  expect(summary.arms['fixed-80mm'].by_body.ackermann.matched_requested_shift).toBe(16);
  expect(summary.arms['fixed-80mm'].by_body['diff-drive'].matched_requested_shift).toBe(16);
  expect(summary.arms['fixed-80mm'].matched_fixed_80mm).toBe(128);
  expect(summary.arms['fixed-80mm'].max_fixed_80mm_error_m).toBeLessThanOrEqual(BRACKET_TRANSLATION_TOL_M);
  expect(summary.arms['fixed-80mm'].max_fixed_80mm_heading_error_rad).toBeLessThanOrEqual(BRACKET_HEADING_TOL_RAD);
  expect(summary.arms['fixed-80mm'].min_commanded_travel_m).toBeGreaterThan(0);
  expect(summary.arms['fixed-80mm'].min_measured_travel_m).toBeGreaterThan(0);
  expect(summary.arms['fixed-80mm'].max_final_twist_norm).toBeLessThan(BRACKET_FINAL_TWIST_TOL);
  expect(summary.arms['fixed-80mm'].total_contacts).toBe(0);
  expect(summary.arms['fixed-80mm'].max_slip_ratio).toBe(0);
  expect(summary.arms['fixed-80mm'].max_cmd_vy_mps).toBe(0);

  // Verify required record provenance separation and completeness on every trial.
  for (const row of trials) {
    expect(row.arc_endpoints).toHaveLength(4);
    expect(row.reconstructed_plan_commands.source).toBe('reconstructed-from-kinematic-plan');
    expect(row.observed_wasm_readback.source).toBe('wasm-body-twist-plant-readback');
    expect(row.observed_wasm_readback.evidence_boundary).toBe(BRACKET_EVIDENCE_BOUNDARY);
    expect(row.observed_wasm_readback.elapsed_s).toBeGreaterThan(0);
    expect(row.observed_wasm_readback.forward_excursion_m).toBeGreaterThan(0);
    expect(row.digest.length).toBe(64);
    expect(row.reason.startsWith('ok-')).toBe(true);
  }

  // Exact replay determinism across a second fresh plant run.
  const second = await runBracketShiftStudy();
  expect(second.summary.trials_blake3).toBe(summary.trials_blake3);

  // Negative check on summarizer: dropped travel on inverse-pairs must fail even if start_return is true.
  const droppedTravel = trials.map((r, idx) => idx === 128
    ? {
        ...r,
        observed_wasm_readback: {...r.observed_wasm_readback, measured_path_travel_m: 0},
        checks: {...r.checks, nonzero_travel_ok: false},
      }
    : r);
  const badSummary = summarizeBracketStudy(droppedTravel, 'tampered');
  expect(badSummary.passed).toBe(false);
  expect(badSummary.failures.some(f => f.includes('inverse-pairs'))).toBe(true);
}, 30_000);
