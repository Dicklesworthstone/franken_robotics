// Check a preplanned, constant-velocity point crossing before pairing its rendered clips.
import { isDeepStrictEqual as equal } from "node:util";

function requireMatch(condition, reason) {
  if (!condition) throw new Error("Invalid TTC pair: " + reason);
}

function near(a, b) {
  return Number.isFinite(a) && Number.isFinite(b) && Math.abs(a - b) <= 1e-8 + 1e-12 * Math.max(Math.abs(a), Math.abs(b));
}

// Apply relative tolerance to distances, never to the world origin. Keep
// the type checks before subtraction so strings cannot become coordinates.
function displacementMatches(start, end, distance) {
  return Number.isFinite(start) && Number.isFinite(end) && near(end - start, distance);
}

function crossingMotion(clip) {
  const frames = clip.frames;
  requireMatch(clip.family === "hazard" && frames?.length >= 2 && Number.isFinite(clip.factors?.ttc) &&
    clip.factors.ttc > 0, "expected a multi-frame hazard with a positive initial TTC in seconds");
  const first = frames[0], last = frames.at(-1);
  requireMatch(first.timestamp_ms === 0 && frames.every(f => f.actors?.length === 1), "one crossing actor at time zero");
  // Use the plan's exact time when supplied. Integer millisecond stamps are the transport clock.
  const time = f => Object.hasOwn(f, "time_s")
    ? (typeof f.time_s === "number" ? f.time_s : NaN)
    : (Number.isSafeInteger(f.timestamp_ms) ? f.timestamp_ms / 1000 : NaN);
  const duration = time(last);
  requireMatch(time(first) === 0 && Number.isFinite(duration) && duration > 0, "invalid sampling interval");
  const velocity = (start, end) => [(end.x_m - start.x_m) / duration, (end.y_m - start.y_m) / duration];
  const ego = velocity(first.pose, last.pose), actor = velocity(first.actors[0].pose, last.actors[0].pose);
  const speed = Math.hypot(...ego), actorSpeed = Math.hypot(...actor);
  requireMatch(speed > 0 && actorSpeed > 0 &&
    Math.abs(ego[0] * actor[1] - ego[1] * actor[0]) > 1e-8 * speed * actorSpeed, "paths must cross");
  const actor0 = first.actors[0];
  const axes = ["x_m", "y_m"];
  for (const [j, coord] of axes.entries()) {
    const closingDistance = (ego[j] - actor[j]) * clip.factors.ttc;
    requireMatch(displacementMatches(first.pose[coord], actor0.pose[coord], closingDistance),
      "ego and actor do not meet at declared TTC");
  }
  let previousTime = -1, previousMs = -1;
  for (const [k, f] of frames.entries()) {
    const t = time(f), remaining = clip.factors.ttc - t;
    requireMatch(Number.isSafeInteger(f.timestamp_ms) && f.timestamp_ms > previousMs &&
      Number.isFinite(t) && t > previousTime && f.frame_index === k &&
      Math.abs(1000 * t - f.timestamp_ms) <= 0.500001, "frame time");
    previousTime = t;
    previousMs = f.timestamp_ms;
    const validTtc = remaining < 0 ? f.ttc_s === null
      : remaining === 0 ? f.ttc_s === 0 : f.ttc_s > 0 && near(f.ttc_s, remaining);
    requireMatch(near(f.speed_mps, speed) && validTtc, "per-frame speed or TTC label");
    requireMatch(f.actors[0].id === actor0.id && f.actors[0].kind === actor0.kind &&
      near(f.pose.yaw_rad, first.pose.yaw_rad) && near(f.actors[0].pose.yaw_rad, actor0.pose.yaw_rad), "actor or heading");
    for (const [j, coord] of axes.entries()) {
      requireMatch(displacementMatches(first.pose[coord], f.pose[coord], ego[j] * t) &&
        displacementMatches(actor0.pose[coord], f.actors[0].pose[coord], actor[j] * t), "nonlinear motion");
    }
  }
  return { ego, actor };
}

export function verifyTtcPair(base, variant) {
  const first = crossingMotion(base), second = crossingMotion(variant);
  const frozen = ({ frames: _frames, factors: { ttc: _ttc, ...factors }, ...other }) => ({ ...other, factors });
  requireMatch(equal(frozen(base), frozen(variant)) && base.factors.ttc !== variant.factors.ttc &&
    base.frames.length === variant.frames.length, "exactly one frozen factor must change");
  const fixedFrame = ({ ttc_s: _remaining, actors, ...other }) => ({
    ...other, actors: actors.map(({ pose: { x_m: _x, y_m: _y, ...pose }, ...actor }) => ({ ...actor, pose })),
  });
  requireMatch(base.frames.every((f, i) => equal(fixedFrame(f), fixedFrame(variant.frames[i]))), "unrelated frame label changed");
  requireMatch(["ego", "actor"].every(key => first[key].every((v, j) => near(v, second[key][j]))), "velocity changed");
}
