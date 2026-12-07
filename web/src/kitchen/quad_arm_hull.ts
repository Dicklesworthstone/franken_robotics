import { Box3, Euler, Matrix4, Quaternion, Vector3 } from "three";
import { makers } from "../figures/bodies";
import { ownPlace } from "../figures/envelope";
import { quadArmLinkAngle } from "../figures/quad-arm";
import { solid } from "../figures/three-kit";

function makeGeometry() {
  const body = makers["quad-arm"]!();
  const links = body.links.map((link) => {
    if (!link.name.startsWith("arm.")) return null;
    const box = new Box3();
    for (const part of link.parts) {
      if (part.coarse) continue;
      const geom = solid(part.s, part.d);
      if (!geom.boundingBox) geom.computeBoundingBox();
      box.union(geom.boundingBox!.clone().applyMatrix4(ownPlace(part)));
    }
    return { link, box, at: new Vector3(...link.at), world: new Matrix4() };
  });
  return { links, height: body.height };
}

let geometry: ReturnType<typeof makeGeometry> | undefined;
const unit = new Vector3(1, 1, 1);
const local = new Matrix4(), base = new Matrix4(), q = new Quaternion(), euler = new Euler(), tmp = new Box3();
const axes = {x: new Vector3(1, 0, 0), y: new Vector3(0, 1, 0), z: new Vector3(0, 0, 1)};

/** Conservative current arm bounds from the actual link geometry, relative to the contact solver's chassis frame. */
export function quadArmHull(angles: readonly number[], opening: number, roll = 0, pitch = 0) {
  geometry ??= makeGeometry();
  base.makeRotationFromEuler(euler.set(roll, 0, pitch));
  base.setPosition(0, geometry.height, 0);
  let halfLen = 0, halfWid = 0, height = 0;
  for (const row of geometry.links) {
    if (!row) continue;
    const { link, box, at, world } = row;
    q.identity();
    if (link.joint === "x" || link.joint === "y" || link.joint === "z") {
      q.setFromAxisAngle(axes[link.joint], quadArmLinkAngle(link.name, angles, opening) ?? 0);
    }
    world.multiplyMatrices(geometry.links[link.parent]?.world ?? base, local.compose(at, q, unit));
    tmp.copy(box).applyMatrix4(world);
    halfLen = Math.max(halfLen, -tmp.min.x, tmp.max.x);
    halfWid = Math.max(halfWid, -tmp.min.z, tmp.max.z);
    height = Math.max(height, tmp.max.y);
  }
  return { halfLen: halfLen + 0.025, halfWid: halfWid + 0.025, height: height + 0.025 };
}
