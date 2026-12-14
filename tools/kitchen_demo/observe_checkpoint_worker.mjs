import assert from 'node:assert/strict';

/** Observe actual structured messages across the browser's BADAS worker boundary in Playwright. */
export async function observeCheckpointWorker(page, {sent, received}) {
  await page.exposeBinding('__kitchenWorkerObservation', (_source, direction, packet) => {
    if (direction === 'sent') sent?.(packet);
    else received?.(packet);
  });
  await page.addInitScript(({outgoing, incoming}) => {
    const workers = new WeakSet();
    const post = Worker.prototype.postMessage;
    Worker.prototype.postMessage = function (packet, ...rest) {
      if (packet?.type === 'init' && packet.manifest_sha256 && !workers.has(this)) {
        workers.add(this);
        if (incoming) this.addEventListener('message', event => {
          if (event.data?.type === 'crew_prediction') void window.__kitchenWorkerObservation('received', event.data);
        });
      }
      const result = Reflect.apply(post, this, [packet, ...rest]);
      if (outgoing && workers.has(this) && packet?.type === 'crew_fpv') {
        void window.__kitchenWorkerObservation('sent', packet);
      }
      return result;
    };
  }, {outgoing: !!sent, incoming: !!received});
}

// Playwright runs this function in the page. Observe continuously while the verifier
// independently waits for two complete clips, including when the first turn is brief.
export function watchTravel(demo = globalThis.__KITCHEN_DEMO__, schedule = callback => requestAnimationFrame(callback)) {
  const result = {sample: null};
  function observe() {
    const packet = demo.getLatestState();
    for (const r of packet.robots) {
      const fusion = r.wm_fusion, steer = fusion.proposal?.steering_rad;
      if (!fusion.used_wm || fusion.station_frame_held || !Number.isFinite(steer) || Math.abs(steer) < 1e-6) continue;
      const stats = demo.getStats();
      const eye = stats.crewCameras?.find(c => c.robot === r.id);
      const focalOnly = !stats.crewCameras?.length && r.id === stats.focalRobot;
      const applied = focalOnly ? stats.lastAppliedPrediction : eye?.applied;
      const generation = focalOnly ? stats.cameraGeneration : eye?.generation;
      const frames = focalOnly ? stats.submittedFrames : eye?.frames;
      if (!Number.isSafeInteger(packet.tick) || stats.tick !== packet.tick ||
          applied?.source !== 'badas3-webgpu' || applied.robot_id !== r.id ||
          !Number.isSafeInteger(generation) || applied.generation !== generation ||
          !Number.isSafeInteger(applied.frame_seq) || applied.frame_seq < 16 || applied.frame_seq !== fusion.frame_seq ||
          !Number.isSafeInteger(frames) || frames < applied.frame_seq || frames - applied.frame_seq > 32 ||
          !Number.isSafeInteger(applied.received_tick) || applied.tick !== applied.received_tick + 1 ||
          applied.tick > packet.tick || !Number.isSafeInteger(applied.exposure_tick) ||
          applied.exposure_tick < 0 || applied.exposure_tick > applied.received_tick) continue;
      result.sample = structuredClone({robot: r.id, tick: packet.tick, applied, steer, fusion,
        raw: r.raw_subgoal_blender_m, target: r.desired_pose_blender_m});
      return;
    }
    schedule(observe);
  }
  observe();
  return result;
}

export function checkLieReference({ raw, target, fusion, steer }, room) {
  const steering = Math.max(-0.6, Math.min(0.6, steer));
  const requested = 0.55 * steering;
  const dyaw = target.yaw - raw.yaw;
  const turn = Math.atan2(Math.sin(dyaw), Math.cos(dyaw));
  if (fusion.station_frame_held) {
    assert.deepEqual(target, raw, 'Camera steering must preserve the hand target at a precision station');
    assert.equal(fusion.evasion_offset_m, 0);
    return;
  }
  assert(Math.abs(turn - 0.42 * steering) < 1e-8, 'The steering proposal must rotate the actual Lie reference');
  // A wall can absorb part of the requested translation. In the room interior the entire offset must arrive.
  const offset = fusion.evasion_offset_m;
  assert(Number.isFinite(offset) && offset >= Math.min(0, requested) - 1e-8 && offset <= Math.max(0, requested) + 1e-8);
  const margin = 0.45 + Math.abs(requested);
  if (target.x > margin && target.x < room.width_m - margin && target.y > margin && target.y < room.depth_m - margin) {
    assert(Math.abs(offset - requested) < 1e-8, 'Interior steering must reach the lateral reference in full');
  }
}
