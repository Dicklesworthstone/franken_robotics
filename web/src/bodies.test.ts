import { expect, test } from "bun:test";
import { Matrix4, Vector3 } from "three";
import { roster } from "./figures/archetypes";
import { along, beltLength, drive, makers, type Solid } from "./figures/bodies";
import { envelope, frames, ownPlace, placed, treads } from "./figures/envelope";
import { shapeOf } from "./figures/three-kit";

test("every archetype and named robot is drawn with the actuated coordinates its row states", () => {
  expect(Object.keys(makers)).toEqual(roster.map((a) => a.id));
  for (const a of roster) {
    const { links } = makers[a.id]!();
    const active = links.filter((l) => l.joint !== "free" && l.joint !== "fixed" && !l.passive);
    expect({ id: a.id, dof: active.length }).toEqual({ id: a.id, dof: a.dof });
  }
});

test("links come after their parents and never produce a number that is not finite", () => {
  for (const make of Object.values(makers)) {
    const { links } = make();
    for (const [i, l] of links.entries()) {
      expect(l.parent).toBeLessThan(i);
      for (const t of [0, 0.13, 0.5, 0.77, 4.2]) expect(Number.isFinite(l.turn?.(t) ?? 0)).toBe(true);
    }
  }
});

test("what is drawn only close up lies inside the size the door test measures", () => {
  for (const a of roster) {
    const body = makers[a.id]!();
    const plain = envelope(body);
    const close = envelope(body, true);
    // Close up may stop short of the crowd's stand-in for a part, as a lens stops short of its glass ball or a
    // gripper's fingers close inside the still ones that stand open far off, but never reaches past it, nor falls
    // more than a few centimetres short.
    for (const k of ["width", "height", "circle"] as const) {
      const over = close[k] - plain[k];
      expect({ id: a.id, k, over: over <= 1e-9 && over > -0.05 }).toEqual({ id: a.id, k, over: true });
    }
  }
});

test("every moving part is somewhere finite at every moment", () => {
  const out = new Matrix4();
  for (const make of Object.values(makers))
    for (const l of make().links)
      for (const p of l.parts.filter((p) => p.spin || p.span))
        for (const t of [0, 0.13, 0.5, 0.77, 4.2, 11.9]) {
          const len = placed(p, ownPlace(p), t, out);
          expect(Number.isFinite(len) && len > 0 && out.elements.every(Number.isFinite)).toBe(true);
        }
});

test("gears in mesh meet tooth to gap at every moment, which also holds them to the ratio of their teeth", () => {
  const part = new Matrix4();
  const w = new Matrix4();
  // Every train, and how many pairs mesh in it: a pair that drifted apart would drop out of the count.
  const trains: Record<string, number> = { "swerve-4": 4, "tri-wheel-stair": 12, "snake-crawler": 8 };
  const pairs: Record<string, number[]> = {};
  for (const a of roster) {
    const body = makers[a.id]!();
    const { pose } = frames(body);
    const gears = body.links.flatMap((l, i) => l.parts.filter((p) => p.s === "gear").map((p) => ({ p, i, own: ownPlace(p) })));
    for (const t of [0, 0.37, 1.1, 2.9, 6.3]) {
      let count = 0;
      const world = pose(t, new Matrix4());
      const at = gears.map(({ p, i, own }) => {
        placed(p, own, t, part);
        w.multiplyMatrices(world[i]!, part);
        return {
          p,
          c: new Vector3().setFromMatrixPosition(w),
          axis: new Vector3().setFromMatrixColumn(w, 1).normalize(),
          x0: new Vector3().setFromMatrixColumn(w, 0).normalize(),
        };
      });
      for (let i = 0; i < at.length; i++)
        for (let j = i + 1; j < at.length; j++) {
          const [g1, g2] = [at[i]!, at[j]!];
          const sgn = g1.axis.dot(g2.axis);
          if (Math.abs(sgn) < 0.9999) continue;
          const d = g2.c.clone().sub(g1.c);
          const axial = d.dot(g1.axis);
          if (Math.abs(axial) > (g1.p.d[1] + g2.p.d[1]) / 2) continue;
          const across = d.addScaledVector(g1.axis, -axial);
          if (Math.abs(across.length() - g1.p.d[0] - g2.p.d[0]) > 5e-4) continue;
          const u = across.normalize();
          const phase = (g: typeof g1, dir: Vector3) =>
            (g.p.d[2] * Math.atan2(g.x0.clone().cross(dir).dot(g.axis), g.x0.dot(dir))) / (2 * Math.PI);
          const miss = (((phase(g1, u) + Math.sign(sgn) * phase(g2, u.clone().negate()) - 0.5) % 1) + 1) % 1;
          expect({ body: a.id, t, miss: Math.min(miss, 1 - miss) < 0.02 }).toEqual({ body: a.id, t, miss: true });
          count++;
        }
      if (count) (pairs[a.id] ??= []).push(count);
    }
  }
  expect(pairs).toEqual(Object.fromEntries(Object.entries(trains).map(([id, n]) => [id, [n, n, n, n, n]])));
});

test("every belt runs round its loop at one speed, without a jump, its shoes facing out", () => {
  const ds = 1e-6;
  for (const make of Object.values(makers))
    for (const l of make().links.filter((l) => l.belt)) {
      const b = l.belt!;
      const total = beltLength(b);
      let [speed, square] = [0, 0];
      for (let s = 0; s < total; s += total / 997) {
        const [x0, y0, t0] = along(b, s);
        const [x1, y1] = along(b, s + ds);
        // Moving at one metre per metre, along the shoe's own x: the outward normal is square to the path.
        speed = Math.max(speed, Math.abs(Math.hypot(x1 - x0, y1 - y0) / ds - 1));
        square = Math.max(square, Math.abs((x1 - x0) * -Math.sin(t0) + (y1 - y0) * Math.cos(t0)) / ds);
      }
      expect({ link: l.name, speed: speed < 1e-4, square: square < 1e-4 }).toEqual({ link: l.name, speed: true, square: true });
    }
});

test("a flipper's sprocket holds every shoe it wraps between two of its teeth, at every moment", () => {
  for (const idle of [false, true]) {
    const body = makers["tracked-flipper"]!(idle);
    const { pose } = frames(body);
    let count = 0;
    for (const belt of body.links.filter((l) => /\.(front|rear)\.belt$/.test(l.name))) {
      const bi = body.links.indexOf(belt);
      const di = body.links.findIndex((l) => l.name === belt.name.replace(/belt$/, "drive"));
      const gear = body.links[di]!.parts.find((p) => p.s === "gear")!;
      const [phase, n] = [gear.r![1], gear.d[2]];
      const tread = treads(belt);
      for (const t of [0, 0.37, 1.3, 2.9, 5.5, 8.8]) {
        const world = pose(t, new Matrix4());
        const back = world[di]!.clone().invert();
        const shoe = new Matrix4();
        for (let k = 0; k < tread.count; k++) {
          tread.place(t, k, shoe);
          const p = new Vector3().setFromMatrixPosition(shoe.premultiply(world[bi]!)).applyMatrix4(back);
          if (Math.abs(Math.hypot(p.x, p.y) - belt.belt!.r) > 1e-6) continue;
          const pitch = (2 * Math.PI) / n;
          const off = (((Math.atan2(p.y, p.x) - phase - Math.PI / n) % pitch) + pitch) % pitch;
          expect({ belt: belt.name, t, gap: Math.min(off, pitch - off) < 1e-6 }).toEqual({ belt: belt.name, t, gap: true });
          count++;
        }
      }
    }
    expect(count).toBeGreaterThan(200);
  }
});

test("every solid has finite geometry at every level of detail", () => {
  const sizes: Record<Solid, [number, number, number]> = {
    box: [0.1, 0.05, 0.02],
    cyl: [0.03, 0.1, 0.03],
    ball: [0.02, 0.02, 0.02],
    cap: [0.02, 0.08, 0.02],
    tire: [0.1, 0.05, 0.064],
    ring: [0.05, 0.004, 0.05],
    barrel: [0.02, 0.06, 0.01],
    gear: [0.04, 0.01, 36],
    hex: [0.006, 0.004, 0.006],
    coil: [0.02, 0.08, 7],
    arc: [0.05, 0.004, 2],
    fender: [0.135, 0.085, 1.44],
    web: [0.07, 0.008, 6],
    pulley: [0.03, 0.02, 0.004],
    bellows: [0.02, 0.06, 6],
    fins: [0.03, 0.06, 18],
    bolts: [0.03, 0.003, 8],
    ovoid: [0.05, 0.08, 0.04],
    egg: [0.098, 0.1125, 0.076],
    pod: [0.047, 0.17, 0.042],
    pillow: [0.06, 0.02, 0.09],
    panel: [0.22, 0.15, 0.29],
    hull: [0.228, 0.31, 0.33],
    "optimus-chest": [0.228, 0.31, 0.324],
    "optimus-strap-left": [.119, .034, .060],
    "optimus-strap-right": [.119, .034, .060],
    "optimus-flank-left": [.12, .20, .03],
    "optimus-flank-right": [.12, .20, .03],
    "optimus-shoe": [0.19, 0.105, 0.094],
    "optimus-toe": [0.071, 0.052, 0.09],
  };
  for (const [s, d] of Object.entries(sizes))
    for (const q of [0, 1, 2] as const) {
      const pos = shapeOf(s as Solid, d, q).getAttribute("position");
      expect({ s, q, ok: pos.count > 0 && Array.from(pos.array).every(Number.isFinite) }).toEqual({ s, q, ok: true });
    }
});

test("drive sums whole periods cleanly when per-period yaw is a nonzero multiple of 2pi", () => {
  const twist = (t: number) => (t < 0.5 ? [2, 0, 0] : [0, 0, 4 * Math.PI]);
  for (const n of [4, 1440]) {
    const pose = drive(1, twist, n);
    const p = pose(100);
    expect(Math.abs(p.x - 100)).toBeLessThan(1e-6);
    expect(Math.abs(p.z)).toBeLessThan(1e-6);
    expect(Math.abs(p.yaw - 200 * Math.PI)).toBeLessThan(1e-6);
  }
});

test("idle snake passive wheels roll on the floor without longitudinal slip", () => {
  const body = makers["snake-crawler"]!(true);
  const { pose } = frames(body);
  const root = new Matrix4();
  const dt = 1e-4;
  const r = body.height;
  for (const t of [0.5, 1.3, 2.7]) {
    const w0 = pose(t - dt, root).map((m) => m.clone());
    const wMid = pose(t, root).map((m) => m.clone());
    const w1 = pose(t + dt, root).map((m) => m.clone());
    for (const [i, link] of body.links.entries()) {
      if (!link.name.includes(".wheel.")) continue;
      const p0 = new Vector3().setFromMatrixPosition(w0[i]!);
      const p1 = new Vector3().setFromMatrixPosition(w1[i]!);
      const vel = p1.sub(p0).divideScalar(2 * dt);
      const fwd = new Vector3().setFromMatrixColumn(wMid[link.parent]!, 0).normalize();
      const omega = (link.turn!(t + dt) - link.turn!(t - dt)) / (2 * dt);
      expect(Math.abs(vel.dot(fwd) + r * omega)).toBeLessThan(1e-3);
    }
  }
});

test("mecanum flank seams and vents sit flush on the 0.29 m shell rather than floating outside it", () => {
  const body = makers["mecanum"]!(false);
  const parts = body.links[0]!.parts;
  const shell = parts.find((p) => p.s === "box" && p.m === "shell")!;
  const halfZ = shell.d[2] / 2;
  expect(halfZ).toBeCloseTo(0.145, 6);
  const flankTrim = parts.filter((p) => p.fine && p.s === "box" && Math.abs(p.p[2]) > 0.14);
  expect(flankTrim.length).toBeGreaterThanOrEqual(18);
  for (const part of flankTrim) {
    const gap = Math.abs(part.p[2]) - halfZ;
    expect(gap).toBeGreaterThan(0);
    expect(gap).toBeLessThan(0.001);
  }
});

test("humanoid ankle rams and hexapod knee rams follow live motor angle overrides", () => {
  const out = new Matrix4();
  const humanoid = makers["humanoid"]!(true);
  const shin = humanoid.links.find((l) => l.name === "left.knee")!;
  const balls = shin.parts.filter((p) => p.s === "ball" && p.span);
  expect(balls).toHaveLength(2);
  const motors = { "left.ankle.pitch": 0.42, "left.ankle.roll": -0.25 };
  for (const [idx, e] of [-1, 1].entries()) {
    placed(balls[idx]!, ownPlace(balls[idx]!), 0, out, motors);
    const eye = new Vector3().setFromMatrixPosition(out);
    // Expected clevis pin in shin frame: [0, -0.4, 0] + Rz(pitch) * Rx(roll) * [-0.042, 0, e * 0.024]
    const expected = new Vector3(-0.042, 0, e * 0.024)
      .applyAxisAngle(new Vector3(1, 0, 0), motors["left.ankle.roll"])
      .applyAxisAngle(new Vector3(0, 0, 1), motors["left.ankle.pitch"])
      .add(new Vector3(0, -0.4, 0));
    expect(eye.distanceTo(expected)).toBeLessThan(1e-6);
  }
  const sprawlBody = makers["quad-sprawl"]!(true);
  const femur = sprawlBody.links.find((l) => l.name === "fore.left.femur")!;
  const kneeEye = femur.parts.find((p) => p.s === "ball" && p.span)!;
  placed(kneeEye, ownPlace(kneeEye), 0, out);
  const gaitEye = new Vector3().setFromMatrixPosition(out);
  placed(kneeEye, ownPlace(kneeEye), 0, out, { "fore.left.tibia": 0.6 });
  const liveEye = new Vector3().setFromMatrixPosition(out);
  expect(liveEye.distanceTo(gaitEye)).toBeGreaterThan(0.01);
});

test("disposeStageBody disposes tracked-flipper belt InstancedMeshes and merged geometries without disposing shared solid cache", async () => {
  const { BufferGeometry, InstancedMesh, MeshStandardMaterial } = await import("three");
  const { disposeStageBody } = await import("./figures/stage");
  const { solid } = await import("./figures/three-kit");
  const { treads } = await import("./figures/envelope");

  const body = makers["tracked-flipper"]!(true);
  const beltLinks = body.links.filter((l) => l.belt);
  expect(beltLinks.length).toBeGreaterThan(0);

  const mat = new MeshStandardMaterial();
  const posed: Array<{ belt?: { meshes: InstanceType<typeof InstancedMesh>[] } }> = [];
  const sharedGeos: InstanceType<typeof BufferGeometry>[] = [];
  let expectedMeshes = 0;
  for (const link of beltLinks) {
    const t = treads(link);
    const meshes: InstanceType<typeof InstancedMesh>[] = [];
    for (const part of link.parts) {
      const geo = solid(part.s, part.d);
      sharedGeos.push(geo);
      meshes.push(new InstancedMesh(geo, mat, t.count));
      expectedMeshes++;
    }
    posed.push({ belt: { meshes } });
  }
  const ownedMerged = new BufferGeometry();
  const made = [ownedMerged];

  let meshDisposes = 0;
  let sharedGeoDisposes = 0;
  let ownedGeoDisposes = 0;
  for (const entry of posed) {
    for (const m of entry.belt!.meshes) {
      const orig = m.dispose.bind(m);
      m.dispose = () => { meshDisposes++; return orig(); };
    }
  }
  for (const g of new Set(sharedGeos)) {
    const orig = g.dispose.bind(g);
    g.dispose = () => { sharedGeoDisposes++; orig(); };
  }
  const origOwned = ownedMerged.dispose.bind(ownedMerged);
  ownedMerged.dispose = () => { ownedGeoDisposes++; origOwned(); };

  disposeStageBody(posed, made);
  expect(meshDisposes).toBe(expectedMeshes);
  expect(ownedGeoDisposes).toBe(1);
  expect(sharedGeoDisposes).toBe(0);
  expect(made).toHaveLength(0);
  mat.dispose();
});

test("region intro IntersectionObserver timer is cancelled by Reset and never doubles up under Auto", async () => {
  const { default: mountRegion } = await import("./figures/region");
  const listeners = new Map<string, Map<string, Array<() => void>>>();
  const makeEl = (tag: string, extra: Record<string, unknown> = {}) => {
    const map = new Map<string, Array<() => void>>();
    listeners.set(tag, map);
    return {
      ...extra,
      style: { setProperty: () => {} },
      textContent: "",
      disabled: false,
      hidden: true,
      setAttribute: () => {},
      getBoundingClientRect: () => ({ left: 0, top: 0, width: 400, height: 300 }),
      addEventListener: (ev: string, fn: () => void) => {
        const arr = map.get(ev) ?? [];
        arr.push(fn);
        map.set(ev, arr);
      },
    };
  };
  const canvas = makeEl("canvas", {
    width: 400,
    height: 300,
    clientWidth: 400,
    clientHeight: 300,
    getContext: () => ({}),
  });
  const info = makeEl("[data-info]");
  const tip = makeEl("[data-tip]");
  const refine = makeEl("[data-refine]");
  const resetBtn = makeEl("[data-reset]");
  const autoBtn = makeEl("[data-auto]");
  const dataIn = makeEl("[data-in]");
  const dataOut = makeEl("[data-out]");
  const dataOpen = makeEl("[data-open]");
  const makeRange = (val: string) => {
    const input = makeEl(`input-${val}`, { min: "0", max: "100", value: val });
    const output = makeEl(`output-${val}`);
    return {
      querySelector: (s: string) => (s === "input" ? input : s === "output" ? output : null),
    };
  };
  const ranges: Record<string, ReturnType<typeof makeRange>> = {
    '[data-range="c"]': makeRange("160"),
    '[data-range="w"]': makeRange("400"),
  };
  const bySelector: Record<string, unknown> = {
    canvas,
    "[data-info]": info,
    "[data-tip]": tip,
    "[data-refine]": refine,
    "[data-reset]": resetBtn,
    "[data-auto]": autoBtn,
    "[data-in]": dataIn,
    "[data-out]": dataOut,
    "[data-open]": dataOpen,
    ...ranges,
  };
  const root = { querySelector: (s: string) => bySelector[s] ?? null } as unknown as HTMLElement;

  let nextTimerId = 1;
  const activeTimers = new Map<number, () => void>();
  const observers: Array<{ cb: (entries: Array<{ isIntersecting: boolean }>, io: { disconnect(): void }) => void; target?: unknown }> = [];
  const origWindow = globalThis.window;
  const origDoc = globalThis.document;
  const origIO = globalThis.IntersectionObserver;
  const origRO = globalThis.ResizeObserver;
  const origDPR = globalThis.devicePixelRatio;
  const origClear = globalThis.clearInterval;
  try {
    (globalThis as Record<string, unknown>).window = {
      setInterval: (fn: () => void) => {
        const id = nextTimerId++;
        activeTimers.set(id, fn);
        return id;
      },
      clearInterval: (id: number) => { activeTimers.delete(id); },
    };
    (globalThis as Record<string, unknown>).clearInterval = (id: number) => { activeTimers.delete(id); };
    (globalThis as Record<string, unknown>).document = { hidden: true, addEventListener: () => {} };
    (globalThis as Record<string, unknown>).devicePixelRatio = 1;
    (globalThis as Record<string, unknown>).ResizeObserver = class { observe() {} disconnect() {} };
    (globalThis as Record<string, unknown>).IntersectionObserver = class {
      cb: (entries: Array<{ isIntersecting: boolean }>, io: { disconnect(): void }) => void;
      constructor(cb: (entries: Array<{ isIntersecting: boolean }>, io: { disconnect(): void }) => void) { this.cb = cb; }
      observe(target: unknown) { observers.push({ cb: this.cb, target }); }
      disconnect() {}
    };

    mountRegion(root);
    // `loop(canvas, ...)` registers the first observer; the intro timer observer is the second (last) one on `canvas`.
    const intro = observers.filter((o) => o.target === canvas).at(-1)!;
    expect(intro).toBeDefined();
    intro.cb([{ isIntersecting: true }], { disconnect() {} });
    expect(activeTimers.size).toBe(1);
    const openAtDepth1 = dataOpen.textContent;
    // Advance one intro tick so depth rises from 1 -> 2 and open area shrinks or stays bounded.
    [...activeTimers.values()][0]!();
    expect(activeTimers.size).toBe(1);
    const openAtDepth2 = dataOpen.textContent;
    expect(openAtDepth2).not.toBe("100.0%");

    // Clicking Reset must clear the intro interval so zero timers remain active and depth resets to 0 (100.0% open).
    for (const fn of listeners.get("[data-reset]")!.get("click")!) fn();
    expect(activeTimers.size).toBe(0);
    expect(dataOpen.textContent).toBe("100.0%");
    expect(openAtDepth1).not.toBe("");

    // Re-trigger intro, then click Auto: only ONE interval may be active (no concurrent intro + auto race).
    intro.cb([{ isIntersecting: true }], { disconnect() {} });
    expect(activeTimers.size).toBe(1);
    for (const fn of listeners.get("[data-auto]")!.get("click")!) fn();
    expect(activeTimers.size).toBe(1);
  } finally {
    (globalThis as Record<string, unknown>).window = origWindow;
    (globalThis as Record<string, unknown>).document = origDoc;
    (globalThis as Record<string, unknown>).IntersectionObserver = origIO;
    (globalThis as Record<string, unknown>).ResizeObserver = origRO;
    (globalThis as Record<string, unknown>).devicePixelRatio = origDPR;
    (globalThis as Record<string, unknown>).clearInterval = origClear;
  }
});
