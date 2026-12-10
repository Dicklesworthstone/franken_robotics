import {expect, test} from 'bun:test';
import {Euler, Object3D, PerspectiveCamera, Quaternion, Vector3} from 'three';
import {measureEyeCalibration} from './kitchen/eye_calibration';
import {WeightedCamera} from './kitchen/weighted_camera';
import type {RobotPacket} from './kitchen/lie_fleet';
import {figureEuler} from './kitchen/world_fleet';

function bodyPose(): RobotPacket['pose_blender_m'] {
  const angles = new Euler(-.31, .22, .7, 'ZYX');
  return {x: 2, y: -3, z: .4, roll: angles.x, pitch: angles.y, yaw: angles.z,
    quat_xyzw: new Quaternion().setFromEuler(angles).toArray()};
}

test('camera +x right, +y down and +z forward reproject onto the real off-centre Three viewport', () => {
  const rig = new Object3D();
  rig.position.set(4.3, 1.8, -1.5);
  rig.rotation.set(.12, -.71, .36);
  const eye = new PerspectiveCamera(66, 1.25, .04, 45);
  eye.setViewOffset(400, 320, 30, 14, 320, 256);
  eye.position.set(.09, .88, -.22);
  eye.rotation.set(-.2, -.1, .18);
  rig.add(eye);
  const pose = bodyPose();
  const result = measureEyeCalibration(eye, pose, 320, 256);
  expect(result.world_from_body).toEqual([pose.x, pose.y, pose.z, ...pose.quat_xyzw]);
  const eyeRotation = new Quaternion().fromArray(result.body_from_camera, 3);
  const eyeOrigin = new Vector3().fromArray(result.body_from_camera);
  const [fx, fy, cx, cy] = result.intrinsics as [number, number, number, number];
  for (const [right, down, forward] of [[0, 0, 2], [.21, -.32, 1.3], [-.4, .15, 1.7]] as const) {
    const p = new Vector3(right, down, forward).applyQuaternion(eyeRotation).add(eyeOrigin)
      .applyQuaternion(new Quaternion(...pose.quat_xyzw)).add(new Vector3(pose.x, pose.y, pose.z));
    // Independent scene convention: Blender (x,y,z) maps to Three (x,z,-y).
    const ndc = new Vector3(p.x, p.z, -p.y).project(eye);
    expect(fx * right / forward + cx).toBeCloseTo((1 + ndc.x) * 160 - .5, 9);
    expect(fy * down / forward + cy).toBeCloseTo((1 - ndc.y) * 128 - .5, 9);
  }
});

test('readback retains the old articulated head and accepted six-axis chassis if either moves', () => {
  const eye = new PerspectiveCamera(76, 1, .04, 45);
  const body = bodyPose();
  const first = measureEyeCalibration(eye, body, 256, 256);
  const saved = structuredClone(first);
  eye.rotateY(.2);
  eye.position.y += .03;
  body.x += .4;
  body.quat_xyzw[1] += .01;
  body.quat_xyzw = new Quaternion(...body.quat_xyzw).normalize().toArray();
  const next = measureEyeCalibration(eye, body, 256, 256);
  expect(first).toEqual(saved);
  expect(next.intrinsics).toEqual(first.intrinsics);
  expect(next.world_from_body).not.toEqual(first.world_from_body);
  expect(next.body_from_camera).not.toEqual(first.body_from_camera);
  expect(first.intrinsics[2]).toBe(127.5);
  expect(first.intrinsics[3]).toBe(127.5);
});

test('the model frame only receives its optical sample and measured speed when recording is enabled', () => {
  const stream = new WeightedCamera();
  stream.focus('optimus-01');
  const exposure = {tick: 4, timeS: .125, speedMps: .37, labels: {clearance_m: 2},
    calibration: measureEyeCalibration(new PerspectiveCamera(76, 1, .04, 45), bodyPose(), 256, 256)};
  expect(stream.frame('rgb', exposure)).toEqual({
    type: 'fpv', robot_id: 'optimus-01', generation: stream.generation, frame_seq: 1,
    exposure_tick: 4, capture_time_s: .125, sensor_speed_mps: .37, width: 256, height: 256, rgb_base64: 'rgb',
  });
});

test('world odometry uses the native tilted base link and height above the walking station', () => {
  const native = new Quaternion().setFromEuler(new Euler(-.32,.29,1.3,'ZYX'));
  const p = {...bodyPose(), ...figureEuler(native.toArray()), x: 4.5, y: 3, z: 0};
  const measured = measureEyeCalibration(new PerspectiveCamera(76,1,.04,45), p, 256,256, [.04,-.02,.87]).world_from_body;
  expect(measured.slice(0,3)).toEqual([4.54,2.98,.87]);
  expect(Math.abs(native.dot(new Quaternion().fromArray(measured, 3)))).toBeCloseTo(1, 12);
});
