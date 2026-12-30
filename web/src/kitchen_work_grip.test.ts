import { expect, test } from "bun:test";
import { Quaternion, Vector3 } from "three";
import { MeshoptDecoder } from "three/examples/jsm/libs/meshopt_decoder.module.js";
import { addPack, solid } from "./figures/three-kit";
import { KitchenCadFleet } from "./kitchen/body_mesh";
import { CommissaryFleetController } from "./kitchen/lie_fleet";
import { HANDLE_TOLERANCE_M } from "./kitchen/work_grip";
import { bodyLinkShapes, poseFromThreeMatrix, solidGap, type ContactPoint } from "./kitchen/spatial_contacts";

function fixture(kind: string) {
  const fleet = new CommissaryFleetController(), id = fleet.robots[0]!.id;
  fleet.setRobotArchetype(id, kind);
  const robot = fleet.snapshot().robots.find(r => r.id === id)!;
  robot.pose_blender_m = { ...robot.pose_blender_m, x: 3.8, y: 2.9, yaw: 0.81, roll: 0.055, pitch: -0.04 };
  const cad = new KitchenCadFleet();
  const sync = () => cad.sync([robot], id, null, false);
  sync();
  const vis = cad.visuals.get(id)!;
  const posed = (name: string) => vis.posed.find(p => p.link.name === name)!;
  const shoulderTarget = (side: string, forward: number, up: number) =>
    posed(side + ".shoulder.pitch").node.getWorldPosition(new Vector3()).add(
      new Vector3(forward, up, side === "right" ? 0.06 : -0.06).applyQuaternion(vis.container.quaternion));
  const position = new Vector3(), rotation = new Quaternion();
  const reach = (target: Vector3, width: number) => {
    let accepted = false;
    for (let i = 0; i < 65; i++) {
      sync();
      accepted = cad.setWorkTarget(id, target, width, 0.04);
      if (accepted) break;
    }
    expect(accepted).toBe(true);
    expect(cad.workContactReached(id, target, width)).toBe(true);
    expect(cad.readToolFrame(id, position, rotation)).toBe(true);
    expect(position.distanceTo(target)).toBeLessThanOrEqual(HANDLE_TOLERANCE_M);
  };
  return { id, robot, cad, sync, vis, posed, position, rotation, shoulderTarget, reach };
}

test("an Optimus precision pinch leaves the three resting proximal phalanges outside the palm on either hand", () => {
  const { id, cad, sync, posed, shoulderTarget } = fixture("optimus");
  for (const side of ["right", "left"]) {
    cad.setWorkTarget(id, null);
    const target = shoulderTarget(side, 0.34, -0.16);
    for (let i = 0; i < 50; ++i) {
      sync();
      cad.setWorkTarget(id, target, 0.024, 0.04, undefined, {precision: "approach"});
    }
    expect(cad.workContactReached(id, target, 0.024)).toBe(true);
    const palm = posed(side + ".wrist.yaw"), palmShape = bodyLinkShapes(palm.link)[0]!;
    const sign = side === "left" ? -1 : 1;
    for (const name of ["middle", "ring", "little"]) {
      const finger = posed(side + ".hand." + name + ".mcp"), shell = bodyLinkShapes(finger.link)[1]!;
      const gap = () => {
        finger.node.updateWorldMatrix(true, false);
        return solidGap(shell, poseFromThreeMatrix(finger.node.matrixWorld), palmShape, poseFromThreeMatrix(palm.node.matrixWorld)).gap;
      };
      expect(gap()).toBeGreaterThan(0.001);
      const saved = finger.node.quaternion.clone();
      finger.node.quaternion.copy(finger.set).multiply(new Quaternion().setFromAxisAngle(new Vector3(1, 0, 0), sign * 1.42));
      expect(gap()).toBeLessThan(-0.003);
      finger.node.quaternion.copy(saved);
    }
  }
});

test("Optimus reaches with either hand, maintains coupled fingers, and opposes real fingertips against the handle", () => {
  const { id,cad,vis,sync,posed,position,rotation,shoulderTarget,reach } = fixture("optimus");
  expect(cad.workToolKind(id)).toBe("pinch");
  const gait = vis.posed.map(p => p.node.quaternion.clone());
  const origins = vis.posed.map(p => p.node.position.clone());
  for (const side of ["right", "left"]) {
    const target = shoulderTarget(side, 0.34, -0.16);
    expect(cad.setWorkTarget(id, target, 0.024, 0.01)).toBe(false);
    for (const [i, row] of vis.posed.entries()) expect(row.node.quaternion.angleTo(gait[i]!)).toBeLessThan(0.05);
    for (const width of [0.050, 0.024, 0.015]) {
      reach(target, width);
      const finger = posed(side + ".hand.index.pip"), thumb = posed(side + ".hand.thumb.ip");
      const centres = [finger,thumb].map(f => f.node.localToWorld(new Vector3(...f.link.parts.find(p => p.m === "knit")!.p)));
      const rays = [centres[1]!.clone().sub(centres[0]!).normalize(), centres[0]!.clone().sub(centres[1]!).normalize()];
      const faces = [finger,thumb].map((f,i) => {
        const pad = f.link.parts.find(p => p.m === "knit")!;
        const vertices = solid(pad.s, pad.d).getAttribute("position");
        const localNormal = rays[i]!.clone().applyQuaternion(f.node.getWorldQuaternion(new Quaternion()).invert());
        const vertex = new Vector3(), farthest = new Vector3();
        let support = -Infinity;
        for (let j = 0; j < vertices.count; j++) {
          const projection = vertex.fromBufferAttribute(vertices, j).dot(localNormal);
          if (projection > support) { support = projection; farthest.copy(vertex); }
        }
        return f.node.localToWorld(farthest.add(new Vector3(...pad.p)));
      });
      const measuredGap = faces[1]!.clone().sub(faces[0]!).dot(rays[0]!);
      expect(Math.abs(measuredGap - width)).toBeLessThan(0.003);
      // The analytic tangent point can fall between vertices of the rendered 48 × 32 fingertip mesh.
      expect(position.distanceTo(faces[0]!.lerp(faces[1]!, 0.5))).toBeLessThan(0.00065);
      const mcp = posed(side + ".hand.index.mcp").node.rotation.x;
      expect(finger.node.rotation.x).toBeCloseTo(1.15 * mcp, 9);
      for (const [i,row] of vis.posed.entries()) expect(row.node.position.distanceTo(origins[i]!)).toBe(0);
    }
    const before = position.clone();
    expect(cad.setWorkTarget(id, new Vector3(300,3,20), 0.024, 0.1)).toBe(false);
    cad.readToolFrame(id, position, rotation);
    expect(position.distanceTo(before)).toBeLessThan(1e-8);
    cad.setWorkTarget(id, null);
    sync();
    for (const [i,row] of vis.posed.entries()) expect(row.node.quaternion.angleTo(gait[i]!)).toBeLessThan(1e-7);
  }
  cad.sync([], id, null, false);
});

test("Optimus measures the diameter across an oblique handling bar at either pair of real fingertips", () => {
  const { id, cad, posed, shoulderTarget, reach } = fixture("optimus");
  for (const side of ["right", "left"]) {
    cad.setWorkTarget(id, null);
    reach(shoulderTarget(side, 0.34, -0.16), 0.036);
    const digits = [posed(side + ".hand.index.pip"), posed(side + ".hand.thumb.ip")];
    const pads = digits.map(d => d.link.parts.find(p => p.m === "knit")!);
    const centres = digits.map((d, i) => d.node.localToWorld(new Vector3(...pads[i]!.p)));
    const across = centres[1]!.clone().sub(centres[0]!).normalize();
    const tangent = new Vector3(1, 0, 0).projectOnPlane(across).normalize();
    const axis = tangent.clone().addScaledVector(across, 0.8).normalize();
    const normal = across.clone().projectOnPlane(axis).normalize();
    const faces = digits.map((digit, i) => {
      const pad = pads[i]!, vertices = solid(pad.s, pad.d).getAttribute("position");
      const point = new Vector3(), face = new Vector3(), offset = new Vector3(...pad.p);
      let furthest = -Infinity;
      for (let j = 0; j < vertices.count; ++j) {
        point.fromBufferAttribute(vertices, j).add(offset);
        digit.node.localToWorld(point);
        const projection = point.dot(normal) * (i ? -1 : 1);
        if (projection > furthest) { furthest = projection; face.copy(point); }
      }
      return face;
    });
    const diameter = faces[1]!.clone().sub(faces[0]!).dot(normal);
    const centre = faces[0]!.clone().lerp(faces[1]!, 0.5);
    expect(diameter).toBeGreaterThan(0.012);
    expect(diameter).toBeLessThan(0.032);
    expect(cad.workContactReached(id, centre, diameter, undefined, axis)).toBe(true);
    expect(cad.workContactReached(id, centre, diameter)).toBe(false);
    expect(cad.workContactReached(id, centre, diameter + 0.008, undefined, axis)).toBe(false);
    expect(cad.workContactReached(id, centre.clone().addScaledVector(normal, 0.025), diameter, undefined, axis)).toBe(false);
  }
});

test("Unitree's fixed rubber palm supports a target at a vertex of its decoded OEM hand", async () => {
  // The regular G1 loader tests also verify the unpopulated geometry cache; isolate this real pack load.
  if (process.env.FROB_G1_HAND_TEST !== "1") {
    const child = Bun.spawnSync([process.execPath, "test", import.meta.path, "-t", "decoded OEM hand"], {
      env: { ...process.env, FROB_G1_HAND_TEST: "1" },
    });
    if (child.exitCode !== 0) throw new Error(child.stdout.toString() + child.stderr.toString());
    return;
  }
  await MeshoptDecoder.ready;
  addPack("g1", new Uint8Array(await Bun.file(new URL("../static/figures/g1.bin", import.meta.url)).arrayBuffer()), MeshoptDecoder);
  const { id,cad,posed,shoulderTarget,position,reach } = fixture("g1");
  expect(cad.workToolKind(id)).toBe("palm-support");
  for (const side of ["right", "left"]) {
    cad.setWorkTarget(id,null);
    reach(shoulderTarget(side, 0.30, -0.16), 0.024);
    const hand = posed(side + ".hand"), part = hand.link.parts.find(p => p.m === "rubber")!;
    expect(hand.link.joint).toBe("fixed");
    const local = hand.node.worldToLocal(position.clone()).sub(new Vector3(...part.p));
    const vertices = solid(part.s, part.d).getAttribute("position");
    expect(vertices.count).toBeGreaterThan(400);
    let closest = Infinity;
    for (let i = 0; i < vertices.count; i++) closest = Math.min(closest, new Vector3().fromBufferAttribute(vertices,i).distanceTo(local));
    expect(closest).toBeLessThan(1e-8);
  }
  cad.sync([], id, null, false);
});

test("the arm dog approaches the target at finite speed and clears a target or rejects an oversized handle", () => {
  const { id,cad,vis,posed,position,reach } = fixture("quad-arm");
  expect(cad.workToolKind(id)).toBe("pinch");
  const target = vis.modelRoot.localToWorld(new Vector3(0.62, 0.31, -0.08));
  expect(cad.setWorkTarget(id,target,0.024,0.012)).toBe(false);
  expect(cad.workContactReached(id,target,0.024)).toBe(false);
  reach(target, 0.024);
  expect(cad.workContactReached(id,target,0.080)).toBe(false);
  const a = posed("arm.pad.fixed").node.getWorldPosition(new Vector3()), b = posed("arm.pad.moving").node.getWorldPosition(new Vector3());
  expect(Math.abs(a.distanceTo(b) - 0.024)).toBeLessThan(0.003);
  expect(a.lerp(b,0.5).distanceTo(position)).toBeLessThan(1e-9);
  for (let t = 0; t < 20; t++) expect(cad.setWorkTarget(id,target,0.25,0.05)).toBe(false);
  expect(cad.setWorkTarget(id, null)).toBe(false);
  expect(cad.setWorkTarget("unknown", target)).toBe(false);
  cad.sync([], id, null, false);
});

test("a G1 metering command advances and withdraws the decoded palm through a 1.2 mm stroke", async () => {
  if (process.env.FROB_G1_HAND_TEST !== "1") {
    const child = Bun.spawnSync([process.execPath, "test", import.meta.path, "-t", "G1 metering command"], {
      env: { ...process.env, FROB_G1_HAND_TEST: "1" },
    });
    if (child.exitCode !== 0) throw new Error(child.stdout.toString() + child.stderr.toString());
    return;
  }
  await MeshoptDecoder.ready;
  addPack("g1", new Uint8Array(await Bun.file(new URL("../static/figures/g1.bin", import.meta.url)).arrayBuffer()), MeshoptDecoder);
  const {id, cad, vis, position, rotation, shoulderTarget, reach, sync} = fixture("g1");
  for (const side of ["right", "left"]) {
    cad.setWorkTarget(id, null);
    reach(shoulderTarget(side, 0.30, -0.16), 0.024);
    const before = position.clone();
    const pressed = before.clone().add(new Vector3(0.0012, 0, 0).applyQuaternion(vis.container.quaternion));
    for (const target of [pressed, before]) {
      for (let tick = 0; tick < 8; tick++) {
        sync();
        cad.setWorkTarget(id, target, 0.024, 1 / 32, undefined, {positionToleranceM: 0.0001});
      }
      expect(cad.readToolFrame(id, position, rotation)).toBe(true);
      expect(position.distanceTo(target)).toBeLessThan(0.00012);
    }
  }
  cad.sync([], id, null, false);
});

test("a grip asked to open wider first opens about what it holds, every pad leaving it, and only then moves away", () => {
  for (const kind of ["quad-arm", "optimus"]) {
    const { id, cad, vis, sync, posed, position, rotation, shoulderTarget, reach } = fixture(kind);
    const target = kind === "quad-arm" ? vis.modelRoot.localToWorld(new Vector3(0.62, 0.30, 0.08)) : shoulderTarget("left", 0.33, -0.18);
    reach(target, 0.024);
    const side = cad.saveWorkGrip(id)!.hand === 1 ? "left" : "right";
    const pads = () => kind === "quad-arm"
      ? ["arm.pad.fixed", "arm.pad.moving"].map((n) => posed(n).node.getWorldPosition(new Vector3()))
      : [side + ".hand.index.pip", side + ".hand.thumb.ip"].map((n) => {
        const f = posed(n);
        return f.node.localToWorld(new Vector3(...f.link.parts.find((p) => p.m === "knit")!.p));
      });
    const [a0, b0] = pads() as [Vector3, Vector3];
    const across = b0.clone().sub(a0).normalize();
    cad.readToolFrame(id, position, rotation);
    const held = position.clone();
    const away = held.clone().add(new Vector3(-0.08, 0.05, 0.03));
    // Opening: the centre keeps its place across the pads, each pad moves off its side, and the hand goes nowhere.
    let opening = 0, width = 0.024;
    for (; opening < 60; opening++) {
      sync();
      if (cad.setWorkTarget(id, away, 0.055, 1 / 30)) break;
      cad.readToolFrame(id, position, rotation);
      if (cad.workContactReached(id, position, 0.055)) break;
      expect(Math.abs(position.clone().sub(held).dot(across))).toBeLessThan(kind === "quad-arm" ? 1e-6 : 0.001);
      expect(position.distanceTo(away)).toBeGreaterThan(held.distanceTo(away) - 0.01);
      const [a, b] = pads() as [Vector3, Vector3];
      expect(a.clone().sub(held).dot(across)).toBeLessThan(a0.clone().sub(held).dot(across) + 1e-6);
      expect(b.clone().sub(held).dot(across)).toBeGreaterThan(b0.clone().sub(held).dot(across) - 1e-6);
      const now = a.distanceTo(b);
      expect(now).toBeGreaterThan(width - 1e-6);
      width = now;
    }
    expect(opening).toBeGreaterThan(1);
    expect(opening).toBeLessThan(20);
    // Open, it moves to the target at that opening.
    let reached = false;
    for (let t = 0; t < 90 && !reached; t++) {
      sync();
      reached = cad.setWorkTarget(id, away, 0.055, 0.04);
    }
    expect(reached).toBe(true);
    cad.readToolFrame(id, position, rotation);
    expect(position.distanceTo(away)).toBeLessThanOrEqual(HANDLE_TOLERANCE_M);
    cad.sync([], id, null, false);
  }
});

test("Optimus leans over the board on its waist motor with planted ankles and a reversible swept pose", () => {
  const {id,cad,posed,position,rotation,sync,shoulderTarget} = fixture("optimus");
  const target = shoulderTarget("right", 0.46, -0.24);
  const ankles = ["left", "right"].map(side => posed(side + ".ankle.roll").node);
  const feet = ankles.map(n => n.getWorldPosition(new Vector3()));
  const before = cad.saveWorkGrip(id)!;
  cad.setWorkTarget(id, target, 0.024, 1/30, -0.32);
  const proposed = cad.saveWorkGrip(id)!;
  expect(before.waistPitch! - proposed.waistPitch!).toBeCloseTo(0.55/30, 8);
  expect(cad.restoreWorkGrip(id, before, 0.5, proposed)).toBe(true);
  expect(cad.saveWorkGrip(id)!.waistPitch).toBeCloseTo((before.waistPitch! + proposed.waistPitch!)/2, 10);
  for (let i=0;i<75;i++) {
    sync();
    cad.setWorkTarget(id,target,0.024,1/30,-0.32);
  }
  expect(cad.saveWorkGrip(id)!.waistPitch).toBeCloseTo(-0.32,7);
  expect(cad.readToolFrame(id,position,rotation)).toBe(true);
  expect(position.distanceTo(target)).toBeLessThanOrEqual(HANDLE_TOLERANCE_M);
  for (const [i,node] of ankles.entries()) expect(node.getWorldPosition(new Vector3()).distanceTo(feet[i]!)).toBeLessThan(1e-9);
  cad.setWorkTarget(id,null);
  sync();
  expect(cad.saveWorkGrip(id)!.waistPitch).toBeCloseTo(before.waistPitch!,9);
});

test("the loaded Optimus waist levels its captured grip through an aisle turn at its motor rate", () => {
  const {id, robot, cad, sync, position, rotation, shoulderTarget, reach} = fixture("optimus");
  const dt = 1/32, up = new Vector3(0, 1, 0);
  robot.pose_blender_m.roll = 0;
  robot.pose_blender_m.pitch = 0;
  sync();
  reach(shoulderTarget("left", .33, -.18), .024);
  const before = cad.saveWorkGrip(id)!;
  const inWrist = up.clone().applyQuaternion(rotation.clone().invert());
  const tilt = () => {
    cad.readToolFrame(id, position, rotation);
    return up.angleTo(inWrist.clone().applyQuaternion(rotation));
  };
  // The native aisle turn peaked at 5.92 degrees of chassis pitch. A fixed
  // arm tips its load through the same angle even after the commanded yaw.
  robot.pose_blender_m.yaw += .62;
  robot.pose_blender_m.pitch = -.104;
  sync();
  const uncorrected = tilt();
  expect(uncorrected).toBeGreaterThan(5 * Math.PI / 180);
  cad.levelWorkLoad(id, inWrist, dt);
  const command = cad.saveWorkGrip(id)!;
  expect(command.waistPitch! - before.waistPitch!).toBeCloseTo(.55 * dt, 9);
  expect(tilt()).toBeLessThan(uncorrected);
  cad.restoreWorkGrip(id, before, 0, command);
  expect(tilt()).toBeCloseTo(uncorrected, 8);
  for (const pitch of [-.104, .08, 0]) {
    robot.pose_blender_m.pitch = pitch;
    for (let tick = 0; tick < 18; tick++) {
      sync();
      cad.levelWorkLoad(id, inWrist, dt);
      expect(cad.saveWorkGrip(id)!.angles).toEqual(before.angles);
    }
    expect(tilt()).toBeLessThan(.002);
  }
});

test("a loaded shoulder can swing away from the tap without rolling the bar or changing the pinch", () => {
  for (const side of ["right", "left"]) {
    const {id, cad, posed, position, rotation, shoulderTarget, reach} = fixture("optimus");
    reach(shoulderTarget(side, .38, -.19), .024);
    const vertical = new Vector3(0, 1, 0);
    const up = vertical.clone().applyQuaternion(rotation.clone().invert());
    const origin = posed(side + ".shoulder.pitch").node.getWorldPosition(new Vector3());
    const left = vertical.clone().cross(position.clone().sub(origin)).normalize();
    const start = position.clone(), before = cad.saveWorkGrip(id)!;
    cad.levelWorkLoad(id, up, 1/32, 0, NaN);
    expect(cad.saveWorkGrip(id)!.angles).toEqual(before.angles);
    cad.levelWorkLoad(id, up, 1/32, 0, .05);
    const after = cad.saveWorkGrip(id)!;
    expect(after.angles[before.hand]!.slice(3)).toEqual(before.angles[before.hand]!.slice(3));
    expect(cad.readToolFrame(id, position, rotation)).toBe(true);
    const travel = position.clone().sub(start);
    expect(travel.dot(left)).toBeGreaterThan(.004);
    expect(travel.length()).toBeLessThan(.006);
    expect(Math.abs(travel.y)).toBeLessThan(.0001);
    expect(up.applyQuaternion(rotation).angleTo(vertical)).toBeLessThan(.001);
    expect(cad.restoreWorkGrip(id, before, 0, after)).toBe(true);
    expect(cad.readToolFrame(id, position, rotation)).toBe(true);
    expect(position.distanceTo(start)).toBeLessThan(1e-8);
  }
});

test("a loaded step raises the bar on opposed pitch hinges without opening either hand", () => {
  for (const side of ["left", "right"] as const) {
    const {id, robot, cad, sync, position, rotation, shoulderTarget, reach} = fixture("optimus");
    robot.pose_blender_m.pitch = robot.pose_blender_m.roll = 0;
    sync();
    reach(shoulderTarget(side, .38, -.19), .024);
    const up = new Vector3(0, 1, 0).applyQuaternion(rotation.clone().invert());
    const before = cad.saveWorkGrip(id)!, y = position.y;
    const arm = before.angles[before.hand]!;
    cad.levelWorkLoad(id, up, 1/32, NaN);
    expect(cad.saveWorkGrip(id)!.angles).toEqual(before.angles);
    cad.levelWorkLoad(id, up, 1/32, .05);
    const after = cad.saveWorkGrip(id)!.angles[before.hand]!;
    const bend = after[0]! - arm[0]!;
    expect(bend).toBeGreaterThan(0);
    expect(bend).toBeLessThanOrEqual(.35 / 32 + 1e-12);
    expect(arm[3]! - after[3]!).toBeCloseTo(bend, 12);
    expect(after.slice(4)).toEqual(arm.slice(4));
    cad.readToolFrame(id, position, rotation);
    expect(position.y).toBeGreaterThan(y);
    expect(up.clone().applyQuaternion(rotation).angleTo(new Vector3(0, 1, 0))).toBeLessThan(.01);
    const raisedY = position.y;
    cad.levelWorkLoad(id, up, 1/32, -.05);
    expect(cad.readToolFrame(id, position, rotation)).toBe(true);
    expect(position.y).toBeLessThan(raisedY);
    const lowered = cad.saveWorkGrip(id)!.angles[before.hand]!;
    expect(lowered[0]!).toBeCloseTo(arm[0]!, 12);
    expect(lowered[3]!).toBeCloseTo(arm[3]!, 12);
    expect(lowered.slice(4)).toEqual(arm.slice(4));
  }
});

test("Optimus carries a rigid pinch at its accepted finger angles and can align its wrist to a cabinet", () => {
  const { id, cad, shoulderTarget, position, rotation, sync } = fixture("optimus");
  const bar = shoulderTarget("left", 0.33, -0.18);
  for (let i = 0; i < 65; i++) {
    sync();
    cad.setWorkTarget(id, bar, 0.024, 0.04, undefined, { precision: "approach" });
  }
  expect(cad.workContactReached(id, bar, 0.024)).toBe(true);
  const prior = cad.saveWorkGrip(id)!;
  const fingerAngles = prior.angles[prior.hand]!.slice(7);
  cad.readToolFrame(id, position, rotation);
  const lifted = position.clone().add(new Vector3(0.012, 0.035, 0.008));
  const attitude = rotation.clone().premultiply(new Quaternion().setFromAxisAngle(new Vector3(0, 1, 0), 0.11));
  expect(cad.workContactReached(id, bar, 0.024, attitude)).toBe(false);
  let reached = false;
  for (let i = 0; i < 100 && !reached; i++) {
    sync();
    reached = cad.setWorkTarget(id, lifted, 0.024, 0.04, undefined, { precision: "carry", attitude });
    expect(cad.saveWorkGrip(id)!.angles[prior.hand]!.slice(7)).toEqual(fingerAngles);
  }
  expect(reached).toBe(true);
  expect(cad.workContactReached(id, lifted, 0.024, attitude)).toBe(true);
  cad.readToolFrame(id, position, rotation);
  expect(rotation.angleTo(attitude)).toBeLessThan(0.035);
  const loaded = cad.saveWorkGrip(id)!;
  expect(loaded.carryAttitude).toBeDefined();
  expect(cad.restoreWorkGrip(id, prior, 0, loaded)).toBe(true);
  expect(cad.saveWorkGrip(id)!.carryAttitude).toBeUndefined();
  expect(cad.restoreWorkGrip(id, prior, 1, loaded)).toBe(true);
  expect(cad.saveWorkGrip(id)!.carryAttitude).toEqual(loaded.carryAttitude);
  // The vessel rests on the shelf. Keep the accepted wrist angle as the
  // digits open on opposite sides of the steel, then retract the empty hand.
  cad.readToolFrame(id, position, rotation);
  const seatedAttitude = rotation.clone();
  const away = position.clone().add(new Vector3(-0.045, 0.022, 0.015));
  let open = false;
  for (let i = 0; i < 100 && !open; i++) {
    sync();
    open = cad.setWorkTarget(id, away, 0.055, 1 / 30, undefined,
      { precision: "approach", attitude: seatedAttitude });
    cad.readToolFrame(id, position, rotation);
    expect(rotation.angleTo(seatedAttitude)).toBeLessThan(0.035);
  }
  expect(open).toBe(true);
  expect(cad.workContactReached(id, away, 0.055, seatedAttitude)).toBe(true);
});

test("a short step takes a nearly stretched arm straight where it is told, without a turn, and can keep the shoulder's roll", () => {
  const { id, robot, vis, cad, sync, position, rotation } = fixture("optimus");
  // The arm as it stood beside the washed tray in a shift, its elbow almost straight. From there the joints turned one after
  // another take the hand more than a millimetre off the line in a single tick.
  robot.pose_blender_m = {...robot.pose_blender_m, roll: 0, pitch: 0};
  sync();
  const hand = 1, prior = cad.saveWorkGrip(id)!, attitude = new Quaternion();
  const beside = [1.1557037, -.1167307, -.1255052, .2620142, .445437, -.4301699, .4763915, -.6123169, -.7041644, -.9, -1.035, -.9, -1.035,
    -.9, -1.035, -.5393604, -.4325134, -.5190161];
  const back = new Vector3(-1, 0, 0).applyQuaternion(vis.container.quaternion);
  for (const keepRoll of [false, true]) {
    let went = 0;
    expect(cad.restoreWorkGrip(id, {...prior, hand, activeMask: 2, waistPitch: -.22, waistYaw: 0, angles: [prior.angles[0]!, beside]})).toBe(true);
    const roll = cad.saveWorkGrip(id)!.angles[hand]![1]!, turned = attitude.clone();
    for (let tick = 0; tick < 6; tick++) {
      sync();
      const from = new Vector3();
      cad.readToolFrame(id, from, turned);
      cad.setWorkTarget(id, from.clone().addScaledVector(back, .0093), .055, 1 / 30, undefined,
        {precision: "carry", attitude: turned.clone(), shortStep: true, keepRoll});
      cad.readToolFrame(id, position, rotation);
      const moved = position.clone().sub(from), along = moved.dot(back);
      expect(along).toBeGreaterThan(.002);
      expect(moved.addScaledVector(back, -along).length()).toBeLessThan(.001);
      expect(rotation.angleTo(turned)).toBeLessThan(.004);
      went += along;
    }
    expect(went).toBeGreaterThan(.02);
    if (keepRoll) expect(cad.saveWorkGrip(id)!.angles[hand]![1]).toBeCloseTo(roll, 9);
  }
});

test("swept work restores the original grasp, accepts only the admitted joint fraction and redraws without drift", () => {
  for (const kind of ["quad-arm", "optimus"]) {
    const { id, cad, vis, sync, position, rotation, shoulderTarget } = fixture(kind);
    cad.readToolFrame(id, position, rotation);
    const startPosition = position.clone();
    const prior = cad.saveWorkGrip(id)!;
    const target = kind === "quad-arm" ? vis.modelRoot.localToWorld(new Vector3(0.62, 0.30, 0.08)) : shoulderTarget("left", 0.33, -0.18);
    cad.setWorkTarget(id, target, 0.024, 0.13);
    const proposal = cad.saveWorkGrip(id)!;
    const moved = proposal.angles.some((hand,i) => hand.some((a,j) => Math.abs(a - prior.angles[i]![j]!) > 0.02));
    expect(moved).toBe(true);
    if (kind === "optimus") expect(proposal.hand).not.toBe(prior.hand);
    for (const f of [0.25, 0.75, 1, 0]) {
      expect(cad.restoreWorkGrip(id, prior, f, proposal)).toBe(true);
      const accepted = cad.saveWorkGrip(id)!;
      for (const [i,hand] of accepted.angles.entries()) for (const [j,a] of hand.entries()) {
        expect(a).toBeCloseTo(prior.angles[i]![j]! * (1-f) + proposal.angles[i]![j]! * f, 12);
      }
      cad.readToolFrame(id, position, rotation);
      const held = position.clone(), heldRotation = rotation.clone();
      for (let redraw = 0; redraw < 3; redraw++) { sync(); cad.applyWorkPose(id); }
      cad.readToolFrame(id, position, rotation);
      expect(position.distanceTo(held)).toBeLessThan(1e-8);
      expect(rotation.angleTo(heldRotation)).toBeLessThan(1e-7);
      if (kind === "quad-arm") expect(cad.readWorkArmCommand(id)!.angles).toEqual(accepted.angles[0]!.slice(0,6));
    }
    expect(cad.saveWorkGrip(id)!.hand).toBe(prior.hand);
    expect(position.distanceTo(startPosition)).toBeLessThan(1e-8);
    expect(cad.restoreWorkGrip(id, prior, 1.2)).toBe(false);
    expect(cad.restoreWorkGrip(id, { ...prior, rig: Symbol() }, 0)).toBe(false);
    cad.sync([], id, null, false);
  }
});

test("rolling back an open-first release step clears the lazy letGo anchor so base motion never drags the hand back", () => {
  const runCase = (rollbackFirst: boolean) => {
    const { id, robot, cad, sync, position, rotation, shoulderTarget, reach } = fixture("optimus");
    reach(shoulderTarget("right", 0.35, -0.18), 0.015);
    const snap = cad.saveWorkGrip(id)!;
    expect(snap.letGo).toBeUndefined();
    if (rollbackFirst) {
      cad.readToolFrame(id, position, rotation);
      cad.setWorkTarget(id, position.clone().add(new Vector3(-0.08, 0.05, 0)), 0.055, 0.02);
      expect(cad.saveWorkGrip(id)!.letGo).toBeDefined();
      expect(cad.restoreWorkGrip(id, snap, 0)).toBe(true);
      expect(cad.saveWorkGrip(id)!.letGo).toBeUndefined();
    }
    robot.pose_blender_m.x += 0.5;
    sync();
    cad.readToolFrame(id, position, rotation);
    cad.setWorkTarget(id, position.clone().add(new Vector3(-0.08, 0.05, 0)), 0.055, 0.02);
    cad.readToolFrame(id, position, rotation);
    const out = position.clone();
    cad.sync([], id, null, false);
    return out;
  };
  const clean = runCase(false);
  const afterRollback = runCase(true);
  expect(afterRollback.distanceTo(clean)).toBeLessThan(1e-6);
});

test("restoring a chest-held work grip honors both rollback to gait and accepted release", () => {
  const { id, cad, sync, shoulderTarget } = fixture("optimus");
  const target = shoulderTarget("left", 0.34, -0.16);
  const before = cad.saveWorkGrip(id)!;
  expect(before.waistYaw).toBeUndefined();

  // Rolling back a holdChest proposal to a non-held snapshot must drop chestHeld and restore gait waist yaw.
  cad.setWorkTarget(id, target, 0.024, 1 / 30, undefined, { holdChest: true, chestTurn: 0.15 });
  const held = cad.saveWorkGrip(id)!;
  expect(held.waistYaw).toBeDefined();
  expect(cad.restoreWorkGrip(id, before, 0, held)).toBe(true);
  expect(cad.saveWorkGrip(id)!.waistYaw).toBeUndefined();
  // A subsequent non-holdChest step must not inherit a leaked chestHeld = true.
  sync();
  cad.setWorkTarget(id, target, 0.024, 1 / 30);
  expect(cad.saveWorkGrip(id)!.waistYaw).toBeUndefined();

  // Accepting a release (fraction = 1, proposed.waistYaw === undefined) must clear chestHeld.
  cad.setWorkTarget(id, null);
  sync();
  cad.setWorkTarget(id, target, 0.024, 1 / 30, undefined, { holdChest: true, chestTurn: 0.15 });
  const carrying = cad.saveWorkGrip(id)!;
  expect(carrying.waistYaw).toBeDefined();
  cad.setWorkTarget(id, null);
  const released = cad.saveWorkGrip(id)!;
  expect(released.waistYaw).toBeUndefined();
  expect(cad.restoreWorkGrip(id, carrying, 0, released)).toBe(true);
  expect(cad.saveWorkGrip(id)!.waistYaw).toBeDefined();
  expect(cad.restoreWorkGrip(id, carrying, 1, released)).toBe(true);
  expect(cad.saveWorkGrip(id)!.waistYaw).toBeUndefined();
  sync();
  cad.setWorkTarget(id, target, 0.024, 1 / 30);
  expect(cad.saveWorkGrip(id)!.waistYaw).toBeUndefined();
  cad.sync([], id, null, false);
});

test("contact refit preserves freeClearMask so a clearing non-working hand returns to gait instead of pinning activeMask", () => {
  const { id, cad, sync, posed, shoulderTarget, reach } = fixture("optimus");
  const leftTarget = shoulderTarget("left", 0.34, -0.16);
  reach(leftTarget, 0.024);
  const before = cad.saveWorkGrip(id)!;
  expect(before.hand).toBe(1);
  expect(before.activeMask).toBe(2);
  expect(before.freeClearMask).toBe(0);

  // Synthesize a rigid fixture touch on the non-working right forearm so clearFreeHandContacts pulls it clear.
  const rightPos = posed("right.forearm.roll").node.getWorldPosition(new Vector3());
  const rightHit: ContactPoint = {
    a: { agent: id, link: "right.forearm.roll", shape: 0 },
    b: { fixture: "fx_counter_1", shape: 0 },
    toi: 0,
    pass: 0,
    point: [rightPos.x, -rightPos.z, rightPos.y],
    normal: [0, 0, 1],
    gap_m: 0.001,
  };
  cad.clearFreeHandContacts(id, [rightHit], 1 / 30);
  const cleared = cad.saveWorkGrip(id)!;
  expect(cleared.activeMask).toBe(3);
  expect(cleared.freeClearMask).toBe(1);
  expect(cleared.angles[0]).not.toEqual(before.angles[0]);

  // Contact refit replays restore(prior, 0, proposed) followed by restore(prior, 1, proposed).
  expect(cad.restoreWorkGrip(id, before, 0, cleared)).toBe(true);
  expect(cad.saveWorkGrip(id)!.activeMask).toBe(2);
  expect(cad.saveWorkGrip(id)!.freeClearMask).toBe(0);
  expect(cad.restoreWorkGrip(id, before, 1, cleared)).toBe(true);
  expect(cad.saveWorkGrip(id)!.activeMask).toBe(3);
  expect(cad.saveWorkGrip(id)!.freeClearMask).toBe(1);

  // Once the fixture contact is gone, the free right arm returns to gait and drops back out of activeMask.
  for (let i = 0; i < 40; i++) cad.clearFreeHandContacts(id, undefined, 0.15);
  expect(cad.saveWorkGrip(id)!.activeMask).toBe(2);
  expect(cad.saveWorkGrip(id)!.freeClearMask).toBe(0);

  // Rolling back from a new working target to a free-only snapshot must not promote the free hand into workingMask.
  cad.setWorkTarget(id, null);
  sync();
  cad.observeWorkContacts(id, [rightHit]);
  cad.setWorkTarget(id, null, 0.024, 1 / 30, undefined, { returnToGait: true });
  const freeOnly = cad.saveWorkGrip(id)!;
  expect(freeOnly.activeMask).toBe(1);
  expect(freeOnly.freeClearMask).toBe(1);
  cad.observeWorkContacts(id, []);
  cad.setWorkTarget(id, leftTarget, 0.024, 1 / 30);
  const proposed = cad.saveWorkGrip(id)!;
  expect(cad.restoreWorkGrip(id, freeOnly, 0, proposed)).toBe(true);
  expect(cad.saveWorkGrip(id)!.activeMask).toBe(1);
  expect(cad.saveWorkGrip(id)!.freeClearMask).toBe(1);
  for (let i = 0; i < 40; i++) cad.clearFreeHandContacts(id, undefined, 0.15);
  expect(cad.saveWorkGrip(id)!.activeMask).toBe(0);
  expect(cad.saveWorkGrip(id)!.freeClearMask).toBe(0);
  cad.sync([], id, null, false);
});

test("levelLoad clamps inverted joint-stop bounds to motor rate limits and honors the 0.15 s stepS cap", () => {
  const { id, robot, cad, sync, rotation, shoulderTarget, reach } = fixture("optimus");
  robot.pose_blender_m.pitch = robot.pose_blender_m.roll = 0;
  sync();
  const target = shoulderTarget("right", 0.38, -0.19);
  reach(target, 0.024);

  const baseSnap = cad.saveWorkGrip(id)!;
  const baseMargins = cad.workJointMargins(id)!;
  const shoulderMeta = baseMargins.joints.find(j => j.name === "right.shoulder.pitch")!;
  const elbowMeta = baseMargins.joints.find(j => j.name === "right.elbow")!;
  expect(shoulderMeta).toBeDefined();
  expect(elbowMeta).toBeDefined();

  const upInWrist = new Vector3(0, 1, 0).applyQuaternion(rotation.clone().invert());
  const dtSmall = 0.02;

  // 1) Elbow starting 0.08 rad above its high stop: lifting (+liftM) decreases elbow back toward valid range,
  // but must stay within 0.35 rad/s * dt instead of inverting MathUtils.clamp(min > max) and jumping +0.08 rad.
  const highElbow = elbowMeta.highRad + 0.08;
  const elbowAboveSnap = {
    ...baseSnap,
    angles: baseSnap.angles.map((a, i) => i === baseSnap.hand ? a.map((v, j) => j === 3 ? highElbow : v) : a),
  };
  expect(cad.restoreWorkGrip(id, elbowAboveSnap, 0)).toBe(true);
  const beforeSh = cad.workJointMargins(id)!.joints.find(j => j.name === "right.shoulder.pitch")!.angleRad;
  cad.levelWorkLoad(id, upInWrist, dtSmall, 0.5, 0);
  const afterHigh = cad.workJointMargins(id)!.joints;
  const afterSh = afterHigh.find(j => j.name === "right.shoulder.pitch")!.angleRad;
  const afterEl = afterHigh.find(j => j.name === "right.elbow")!.angleRad;
  expect(afterSh).toBeGreaterThan(beforeSh);
  expect(afterSh - beforeSh).toBeLessThanOrEqual(0.35 * dtSmall + 1e-9);
  expect(highElbow - afterEl).toBeCloseTo(afterSh - beforeSh, 9);

  // 2) Elbow starting 0.08 rad below its low stop: lifting (+liftM) would reduce elbow angle further,
  // so upRoom must clamp to 0 and refuse to drive the elbow deeper past its stop.
  const lowElbow = elbowMeta.lowRad - 0.08;
  const elbowBelowSnap = {
    ...baseSnap,
    angles: baseSnap.angles.map((a, i) => i === baseSnap.hand ? a.map((v, j) => j === 3 ? lowElbow : v) : a),
  };
  expect(cad.restoreWorkGrip(id, elbowBelowSnap, 0)).toBe(true);
  cad.levelWorkLoad(id, upInWrist, dtSmall, 0.5, 0);
  const afterElbowLow = cad.workJointMargins(id)!.joints.find(j => j.name === "right.elbow")!.angleRad;
  expect(afterElbowLow).toBeCloseTo(lowElbow, 9);

  // 3) Oversized dt (1.0 s) must still honor the 0.15 s stepS cap in both lift and yaw slews.
  expect(cad.restoreWorkGrip(id, baseSnap, 0)).toBe(true);
  const beforeLarge = cad.workJointMargins(id)!.joints;
  const beforeShPitch = beforeLarge.find(j => j.name === "right.shoulder.pitch")!.angleRad;
  const beforeElbow = beforeLarge.find(j => j.name === "right.elbow")!.angleRad;
  cad.levelWorkLoad(id, upInWrist, 1.0, 0.5, 0);
  const afterLarge = cad.workJointMargins(id)!.joints;
  const afterShPitch = afterLarge.find(j => j.name === "right.shoulder.pitch")!.angleRad;
  const afterElbow = afterLarge.find(j => j.name === "right.elbow")!.angleRad;
  expect(afterShPitch - beforeShPitch).toBeGreaterThan(0);
  expect(Math.abs(afterShPitch - beforeShPitch)).toBeLessThanOrEqual(0.35 * 0.15 + 1e-9);
  expect(Math.abs(afterElbow - beforeElbow)).toBeLessThanOrEqual(0.35 * 0.15 + 1e-9);

  cad.sync([], id, null, false);
});
