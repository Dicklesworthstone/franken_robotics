import {PerspectiveCamera, Quaternion, Vector3} from 'three';
import type {RobotPacket} from './lie_fleet';

const threeToBlender = new Quaternion().setFromAxisAngle(new Vector3(1, 0, 0), Math.PI / 2);
const opticalToThreeEye = new Quaternion(1, 0, 0, 0);

/** Snapshot the rendered lens and accepted chassis before the asynchronous pixel readback. */
export function measureEyeCalibration(camera: PerspectiveCamera, pose: RobotPacket['pose_blender_m'], width: number, height: number) {
  const position = camera.getWorldPosition(new Vector3()).applyQuaternion(threeToBlender);
  const rotation = camera.getWorldQuaternion(new Quaternion()).premultiply(threeToBlender).multiply(opticalToThreeEye);
  const bodyFromWorld = new Quaternion(...pose.quat_xyzw).invert();
  const eyeOffset = position.sub(new Vector3(pose.x, pose.y, pose.z)).applyQuaternion(bodyFromWorld);
  const eyeRotation = rotation.premultiply(bodyFromWorld);
  const p = camera.projectionMatrix.elements;
  return {
    // Rectified RGB uses integer pixel centres, with y increasing down the top-down image.
    intrinsics: [width * p[0] / 2, height * p[5] / 2, width * (1 - p[8]) / 2 - .5, height * (1 + p[9]) / 2 - .5],
    world_from_body: [pose.x, pose.y, pose.z, ...pose.quat_xyzw],
    body_from_camera: [...eyeOffset.toArray(), ...eyeRotation.toArray()],
  };
}
