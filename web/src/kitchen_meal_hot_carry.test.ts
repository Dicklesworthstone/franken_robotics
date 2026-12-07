import { expect, test } from "bun:test";
import { Box3, Group, Matrix4, Quaternion, Raycaster, Vector3 } from "three";
import { GLTFLoader } from "three/addons/loaders/GLTFLoader.js";
import { HotPanCarry } from "./kitchen/meal_hot_carry";
import { ServingPan } from "./kitchen/serving_pan";

const bytes = await Bun.file(new URL("../static/kitchen/meal/NSF-HOTEL-PAN-HALF-4IN.glb", import.meta.url))
  .arrayBuffer();
const source = (await new GLTFLoader().parseAsync(bytes, "")).scene;
const kitchen = (v: Vector3): [number, number, number] => [v.x, -v.z, v.y];
function fixture() {
  const shell = source.clone(true), box = new Box3().setFromObject(shell);
  shell.position.copy(box.getCenter(new Vector3()).negate());
  shell.position.y = -box.min.y;
  const pan = new Group();
  pan.add(shell);
  const carry = new HotPanCarry(pan);
  pan.position.set(14.72, 0.8344, -7.45);
  const g = carry.grips();
  return { pan, carry, g, sockets: { grip_L: kitchen(g.left), pinch_grip_R: kitchen(g.right) } };
}

test("two original GN rim grips carry the hot pan through a translation and quarter turn", () => {
  const { pan, carry, g, sockets } = fixture();
  expect(g.right.distanceTo(g.left)).toBeCloseTo(0.309, 8);
  expect(g.left.y - pan.position.y).toBeCloseTo(0.098, 8);
  expect(carry.atGrip({ sockets })).toBe(true);
  const rotation = new Quaternion().setFromAxisAngle(new Vector3(0, 1, 0), Math.PI / 2);
  const destination = new Vector3(10.7, 1.18, -9.03);
  const move = (at: Vector3) => at.clone().sub(pan.position).applyQuaternion(rotation).add(destination);
  const placement = carry.motion({
    sockets_from: sockets,
    sockets_to: { grip_L: kitchen(move(g.left)), pinch_grip_R: kitchen(move(g.right)) },
  });
  const [x, y, z] = placement.to.p, [qx, qy, qz, qw] = placement.to.q;
  const q = new Quaternion(qx, qz, -qy, qw);
  expect(new Vector3(x, z, -y).distanceTo(destination)).toBeLessThan(1e-8);
  expect(q.angleTo(rotation)).toBeLessThan(1e-7);
  const rigid = new Matrix4().compose(destination, q, new Vector3(1, 1, 1));
  for (const rim of [g.left, g.right]) {
    expect(pan.worldToLocal(rim.clone()).applyMatrix4(rigid).distanceTo(move(rim))).toBeLessThan(1e-8);
  }
});

test("the soup hotel stays on its support when a hand misses or tries to stretch the steel", () => {
  const { carry, g, sockets } = fixture();
  const miss = { ...sockets, grip_L: kitchen(g.left.clone().add(new Vector3(0, 0.045, 0))) };
  const proposed = {
    grip_L: kitchen(g.left.clone().add(new Vector3(0, 0.07, 0))),
    pinch_grip_R: kitchen(g.right.clone().add(new Vector3(0, 0.07, 0))),
  };
  expect(carry.atGrip({ sockets: miss })).toBe(false);
  const refused = carry.motion({ sockets_from: miss, sockets_to: proposed });
  expect(refused.to).toEqual(refused.from);
  const stretched = carry.motion({
    sockets_from: sockets,
    sockets_to: { ...sockets, pinch_grip_R: kitchen(g.right.clone().add(new Vector3(0.05, 0, 0))) },
  });
  expect(stretched.to).toEqual(stretched.from);
});

test("the catalog hotel retains its measured upright capacity and the low corner drains by gravity", () => {
  const {pan}=fixture(), liquid=new ServingPan(pan), axis=new Vector3(1,0,-1).normalize();
  const lean=(angle:number)=>new Quaternion().setFromAxisAngle(axis,angle);
  const capacity=liquid.retainedAt(lean(0));
  expect(capacity).toBeCloseTo(liquid.mouth.capacityKg,9);
  expect(capacity).toBeGreaterThan(5);
  expect(liquid.discharge(0.70,1/30)).toHaveLength(0);
  const partial=liquid.retainedAt(lean(0.8)),steep=liquid.retainedAt(lean(1.35));
  expect(partial).toBeGreaterThan(steep);expect(steep).toBeGreaterThanOrEqual(0);
  pan.quaternion.copy(lean(1.35));
  const jets=liquid.discharge(0.70,1/30),released=jets.reduce((s,j)=>s+j.kg,0);
  expect(released).toBeGreaterThan(0);expect(released).toBeLessThanOrEqual(0.70-steep);
  expect(jets.every(j=>Number.isFinite(j.at.length()+j.velocity.length())&&j.kg>0)).toBe(true);
  expect(liquid.discharge(steep,1/30)).toHaveLength(0);
});

test("both staggered serving grips lie on the rolled steel of the real half GN", () => {
  const {pan}=fixture(), carry=new HotPanCarry(pan,"serve"), g=carry.grips();
  const vertical=new Vector3(0,1,0),steel=pan.getObjectByName("asset_nsf_hotel_pan_half_4in")!;
  for(const grip of [g.left,g.right]){
    const hit=new Raycaster(grip.clone().addScaledVector(vertical,0.04),vertical.clone().negate()).intersectObject(steel)[0];
    expect(hit).toBeDefined();expect(hit!.point.distanceTo(grip)).toBeLessThan(0.0041);
  }
});
