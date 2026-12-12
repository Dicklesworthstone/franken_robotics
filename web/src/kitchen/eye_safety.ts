import {ARCHETYPE_CATALOG} from './frankensim_physics';
import type {FleetPacket, RobotPacket} from './lie_fleet';
import type {StaffFrame} from './kitchen_staff';
import {includeMovingFixtures, movingClearance, physicalFixtures} from './moving_fixtures';
import {posedClearanceAndTtc, type PosedSolid} from './posed_clearance';
import {BADAS_STEPS, BADAS_STEP_S, BADAS_WINDOW_S, SafetyTrack, gapToBox, peerDiscs, sampleFromWorld, type FloorBox, type FloorDisc, type SafetyLabel, type SafetySample} from './safety_labels';
import {FRAME_PERIOD_S, OPTICAL_STEP_S} from './weighted_camera';
import {WORLD_SUBSTEP_S, type WorldFleet, type WorldRobotReading} from './world_fleet';
import {WORLD_CLOCK, worldElapsed} from './world_clock';

interface Exposure {
  robot_id: string; generation: number; exposure_tick: number; capture_time_s: number;
  x_m: number; y_m: number; yaw_rad: number;
}
type WorldSource = {world_clock?: typeof WORLD_CLOCK; moving_box_support?: boolean};
type EyeSample = SafetySample & WorldSource;
export type EyeSafetyLabel = SafetyLabel & WorldSource & {
  robot_id: string; generation: number; exposure_tick: number; world_build: number;
  capture_time_s: number; through_tick: number; through_s: number; through_world_s: number; reading_dt_s: number;
};
const horizon = BADAS_STEPS * BADAS_STEP_S;

/** Keep just the original eye frames waiting for their future, and every intervening outer world reading. */
export class EyeSafetyHistory<F extends Exposure> {
  private track = new SafetyTrack();
  private pending: {frame: F; worldS: number}[] = [];
  private last?: {tick: number; cameraS: number; generation: number; build: number; sample: EyeSample; worldDt?: number};

  constructor(readonly robot: string) {}

  reset() {
    this.track = new SafetyTrack();
    this.pending = [];
    this.last = undefined;
  }

  expose(frame: F) {
    const at = this.last;
    if (!at || frame.robot_id !== this.robot || frame.generation !== at.generation ||
        frame.exposure_tick !== at.tick || frame.capture_time_s !== at.cameraS ||
        frame.x_m !== at.sample.x || frame.y_m !== at.sample.y || Math.abs(frame.yaw_rad - at.sample.yaw) > 1e-9) return;
    const previous = this.pending.at(-1);
    if (previous && frame.capture_time_s - previous.frame.capture_time_s < FRAME_PERIOD_S - 1e-9) return;
    this.pending.push({frame, worldS: at.sample.t});
  }

  observe(tick: number, cameraS: number, generation: number, build: number, sample: EyeSample, emit: (frame: F, label: EyeSafetyLabel) => void) {
    const last = this.last;
    const worldDt = last ? sample.t - last.sample.t : undefined;
    if (last && (generation !== last.generation || build !== last.build || tick !== last.tick + 1 ||
        Math.abs(cameraS - last.cameraS - OPTICAL_STEP_S) > 1e-9 ||
        last.sample.world_clock !== sample.world_clock ||
        last.sample.moving_box_support !== sample.moving_box_support ||
        last.sample.body_model !== sample.body_model ||
        (sample.world_clock === WORLD_CLOCK
          ? Math.abs(worldDt! - worldElapsed(last.cameraS, cameraS)) > 1e-9
          : Math.abs(worldDt! - OPTICAL_STEP_S) > WORLD_SUBSTEP_S / 2 + 1e-9 ||
            (last.worldDt !== undefined && Math.abs(worldDt! - last.worldDt) > 1e-9)))) this.reset();
    this.last = {tick, cameraS, generation, build, sample, worldDt: this.last ? worldDt : undefined};
    this.track.push(sample);
    while (this.pending.length && this.pending[0]!.worldS + horizon <= sample.t + 1e-9) {
      const {frame, worldS} = this.pending.shift()!;
      const label = this.track.label(worldS);
      if (label && label.t === worldS) emit(frame, {...label, robot_id: frame.robot_id, generation,
        capture_time_s: frame.capture_time_s, exposure_tick: frame.exposure_tick, world_build: build,
        through_tick: tick, through_s: cameraS, through_world_s: sample.t, reading_dt_s: worldDt!});
    }
    // Keep BADAS's window and the 0.1 s before it for the oldest exposure still waiting (its risk target and v0).
    this.track.discardBefore((this.pending[0]?.worldS ?? sample.t) - BADAS_WINDOW_S - BADAS_STEP_S);
  }
}

type Room = {room_width_m: number; room_depth_m: number};

function roomBoxes(packet: FleetPacket, room: Room, height: number) {
  const w = room.room_width_m, d = room.room_depth_m;
  const stationary = physicalFixtures(packet.obstacles_active, packet.moving_fixtures !== undefined);
  const boxes: FloorBox[] = stationary.filter(b => b.max_m[2] > .002 && b.min_m[2] < height).map(b => ({
    id: b.id, min: [b.min_m[0], b.min_m[1]], max: [b.max_m[0], b.max_m[1]],
  }));
  boxes.push({id: 'wall-south', min: [0, 0], max: [w, 0]}, {id: 'wall-north', min: [0, d], max: [w, d]},
    {id: 'wall-west', min: [0, 0], max: [0, d]}, {id: 'wall-east', min: [w, 0], max: [w, d]});
  return boxes;
}

/** The rendered patrol packet already contains the accepted foot stations. Do not read ahead
 * from the worker or require a full mechanical history just to label a single image. */
export function patrolWorldClearance(packet: FleetPacket, robot: RobotPacket, room: Room) {
  const {x, y} = robot.pose_blender_m;
  const {collision_radius_m: r, height_m: height} = ARCHETYPE_CATALOG[robot.archetype_id]!;
  let gap = Infinity;
  for (const b of roomBoxes(packet, room, height)) gap = Math.min(gap, gapToBox(x, y, r, b));
  for (const peer of packet.robots) {
    if (peer.id === robot.id) continue;
    const p = peer.pose_blender_m;
    gap = Math.min(gap, Math.hypot(x - p.x, y - p.y) - r - ARCHETYPE_CATALOG[peer.archetype_id]!.collision_radius_m);
  }
  return movingClearance({x, y, r}, height, packet.moving_fixtures, gap);
}

/** The world reports foot station, signed body velocity and its largest non-floor bumper reading at this tick.
 * `posedBody` gives the selected robot's link solids (and anything it carries) at its station and heading: clearance and
 * time to contact are then the label spec's, with the catalog disc's beside them. Without it they are the disc's. */
export function eyeWorldSample(packet: FleetPacket, world: WorldFleet, selected: string,
  room: Room, staff: readonly StaffFrame[], previousStaff: Map<string, [number, number, number]>,
  stepS = worldElapsed(packet.sim_time_s - OPTICAL_STEP_S, packet.sim_time_s),
  posedBody?: (at: {x: number; y: number; yaw: number}) => readonly PosedSolid[]) {
  const worldS = world.timeS;
  if (worldS === null) return null;
  const readings = new Map<string, WorldRobotReading>(), radii = new Map<string, number>(), discs: FloorDisc[] = [];
  for (const robot of packet.robots) {
    const r = ARCHETYPE_CATALOG[robot.archetype_id]!.collision_radius_m;
    radii.set(robot.id, r);
    const reading = world.read(robot.id);
    if (reading) {
      readings.set(robot.id, reading);
    } else {
      const p = robot.pose_blender_m, [vx, vy] = robot.velocity.linear_mps, c = Math.cos(p.yaw), s = Math.sin(p.yaw);
      discs.push({id: robot.id, x: p.x, y: p.y, r, vx: c * vx - s * vy, vy: s * vx + c * vy});
    }
  }
  let staffReady = true;
  for (const person of staff) {
    const {x, y} = person.root, old = previousStaff.get(person.staff_id);
    previousStaff.set(person.staff_id, [x, y, worldS]);
    if (!old || Math.abs(worldS - old[2] - stepS) > 1e-9) { staffReady = false; continue; }
    // Enclose the horizontal projection of the accepted human capsules in a disc at the root.
    let r = 0;
    for (const volume of person.volumes) for (const p of [volume.p0, volume.p1]) {
      r = Math.max(r, Math.hypot(p[0] - x, p[1] - y) + volume.radius_m);
    }
    const dt = worldS - old[2];
    discs.push({id: person.staff_id, x, y, r, vx: (x - old[0]) / dt, vy: (y - old[1]) / dt});
  }
  for (const id of previousStaff.keys()) if (!staff.some(person => person.staff_id === id)) previousStaff.delete(id);
  if (!readings.has(selected) || !staffReady) return null;
  const robot = packet.robots.find(r => r.id === selected)!;
  const spec = ARCHETYPE_CATALOG[robot.archetype_id]!;
  const boxes = roomBoxes(packet, room, spec.height_m);
  const radius = (id: string) => radii.get(id)!;
  const disc = includeMovingFixtures(sampleFromWorld(worldS, selected, readings, radius, boxes, discs),
    spec.collision_radius_m, spec.height_m, packet.moving_fixtures, stepS);
  const support = {world_clock: WORLD_CLOCK, moving_box_support: world.movingBoxSupport} as const;
  const body = posedBody?.({x: disc.x, y: disc.y, yaw: disc.yaw});
  if (!body?.length) return {...disc, body_model: 'catalog-disc' as const, ...support};
  const c = Math.cos(disc.yaw), s = Math.sin(disc.yaw), vx = c * disc.vx - s * disc.vy, vy = s * disc.vx + c * disc.vy;
  const {link, ...near} = posedClearanceAndTtc(body, vx, vy, boxes, peerDiscs(selected, readings, radius, discs), horizon,
    {fixtures: packet.moving_fixtures, heightM: spec.height_m, dt: stepS});
  return {...disc, ...near, body_model: 'posed-solids' as const, clearance_link: link,
    disc_clearance_m: disc.clearance_m, disc_ttc_s: disc.ttc_s, ...support};
}
