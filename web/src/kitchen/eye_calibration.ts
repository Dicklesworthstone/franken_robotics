import {Euler, PerspectiveCamera, Quaternion, Vector3} from 'three';
import type {RobotPacket} from './lie_fleet';

const threeToBlender = new Quaternion().setFromAxisAngle(new Vector3(1, 0, 0), Math.PI / 2);
const blenderToThree = threeToBlender.clone().invert();
const opticalToThreeEye = new Quaternion(1, 0, 0, 0);

/** Snapshot the rendered lens and accepted chassis before the asynchronous pixel readback. */
export function measureEyeCalibration(camera: PerspectiveCamera, pose: RobotPacket['pose_blender_m'], width: number, height: number,
  worldRoot?: RobotPacket['joints']['world_root']) {
  const position = camera.getWorldPosition(new Vector3()).applyQuaternion(threeToBlender);
  const rotation = camera.getWorldQuaternion(new Quaternion()).premultiply(threeToBlender).multiply(opticalToThreeEye);
  const origin = new Vector3(pose.x, pose.y, pose.z), worldFromBody = new Quaternion(...pose.quat_xyzw);
  if (worldRoot) {
    // The accepted world packet places its walking station on the floor. Its actual base link is hung from
    // that station with the same offset and YXZ figure rotation that the rendered root uses in body_mesh.
    origin.set(pose.x + worldRoot[0], pose.y + worldRoot[1], worldRoot[2]);
    worldFromBody.setFromEuler(new Euler(pose.roll, pose.yaw, pose.pitch, 'YXZ')).premultiply(threeToBlender).multiply(blenderToThree);
  }
  const bodyFromWorld = worldFromBody.clone().invert();
  const eyeOffset = position.sub(origin).applyQuaternion(bodyFromWorld);
  const eyeRotation = rotation.premultiply(bodyFromWorld);
  const p = camera.projectionMatrix.elements;
  return {
    // Rectified RGB uses integer pixel centres, with y increasing down the top-down image.
    intrinsics: [width * p[0] / 2, height * p[5] / 2, width * (1 - p[8]) / 2 - .5, height * (1 + p[9]) / 2 - .5],
    world_from_body: [...origin.toArray(), ...worldFromBody.toArray()],
    body_from_camera: [...eyeOffset.toArray(), ...eyeRotation.toArray()],
  };
}
