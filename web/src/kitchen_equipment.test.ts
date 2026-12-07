import { expect, test } from "bun:test";
import { Box3, Group, Matrix4, Mesh, Quaternion, Vector3 } from "three";
import { GLTFLoader } from "three/examples/jsm/loaders/GLTFLoader.js";

const glb = Bun.file(new URL("../static/kitchen/assets/commissary_catering_3200.glb", import.meta.url));
const room = (await new GLTFLoader().parseAsync(await glb.arrayBuffer(), "")).scene;
room.updateMatrixWorld(true);
const { followPhysicalJoint, fitContactHardware } = await import(
  new URL("../static/kitchen/equipment.mjs", import.meta.url).href
);

test("a fitted fixture drawing transports every point about the accepted GLB hinge, including cam lift", () => {
  const reference = room.getObjectByName("fx_walkin_cooler_14x16_cam_door")!;
  const parent = new Group(), visualParent = new Group();
  const physical = reference.clone(false), skin = reference.clone(false);
  parent.position.setFromMatrixPosition(reference.parent!.matrixWorld);
  parent.quaternion.setFromRotationMatrix(reference.parent!.matrixWorld);
  parent.add(physical);
  visualParent.position.set(-3, 2, 1);
  visualParent.rotation.y = -0.38;
  visualParent.add(skin);
  parent.updateMatrixWorld(true);
  visualParent.updateMatrixWorld(true);
  const bind = new Matrix4().makeTranslation(0.079, 0, -0.036);
  visualParent.matrixWorld.clone().invert().multiply(physical.matrixWorld).multiply(bind)
    .decompose(skin.position, skin.quaternion, skin.scale);
  skin.updateMatrixWorld();
  const follow = followPhysicalJoint(physical, skin), rest = physical.quaternion.clone();
  const corner = new Vector3(0.88, 1.85, 0.03);
  for (const accepted of [0.24, 0.84, 0.84, 1.82, 0.04, 0]) {
    physical.quaternion.copy(rest).premultiply(new Quaternion().setFromAxisAngle(new Vector3(0, 1, 0), -accepted));
    physical.position.y = reference.position.y + accepted * 0.024 / Math.PI;
    follow();
    const expected = physical.localToWorld(corner.clone().applyMatrix4(bind));
    expect(skin.localToWorld(corner.clone()).distanceTo(expected)).toBeLessThan(1e-8);
  }
});

test("contact facets are fitted in the mechanical part's frame and invisible to the rendering camera", () => {
  const knob = room.getObjectByName("fx_range_6b_1_burner_knobs") as Mesh;
  expect(knob.isMesh).toBe(true);
  const owner = knob.clone(false), parent = knob.parent!;
  parent.add(owner);
  owner.position.set(0.14, 0.03, -0.02);
  owner.rotation.y = 0.12;
  owner.updateWorldMatrix(true, true);
  const xyz = knob.geometry.getAttribute("position"), point = new Vector3();
  const transform = owner.matrixWorld.clone().invert().multiply(knob.matrixWorld), bounds = new Box3();
  for (let i = 0; i < xyz.count; i++) bounds.expandByPoint(point.fromBufferAttribute(xyz, i).applyMatrix4(transform));
  const region = bounds.clone().expandByScalar(1e-6);
  region.max.x = bounds.getCenter(new Vector3()).x;
  const added = fitContactHardware(owner, [knob], region);
  expect(added).toBeGreaterThan(0);
  expect(added).toBeLessThan((knob.geometry.index?.count ?? xyz.count) / 3);
  expect(owner.layers.isEnabled(0)).toBe(false);
  expect(owner.layers.isEnabled(31)).toBe(true);
  const facets = owner.geometry.getAttribute("position");
  expect(facets.count).toBe(added * 3);
  for (let i = 0; i < facets.count; i++) {
    expect(region.clone().expandByScalar(1e-6).containsPoint(point.fromBufferAttribute(facets, i))).toBe(true);
  }
  expect(fitContactHardware(owner, [knob], region.translate(new Vector3(0, 5, 0)))).toBe(0);
  expect(owner.geometry.getAttribute("position")).toBe(facets);
  expect(owner.children).toHaveLength(0);
  owner.removeFromParent();
});
