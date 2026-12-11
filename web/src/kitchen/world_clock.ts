import {WORLD_SUBSTEP_S} from './world_fleet';

export const WORLD_CLOCK = 'rounded-4ms' as const;

// The solver consumes whole 4 ms periods. Round the endpoints so the rounding
// errors cancel across adjacent calls, even when the control rate changes.
// At half periods, take the later boundary. Allow 1e-10 s of clock roundoff.
function periods(s: number) {
  return Math.floor(s / WORLD_SUBSTEP_S + .5 + 1e-10 / WORLD_SUBSTEP_S);
}

export function worldElapsed(fromS: number, toS: number) {
  return (periods(toS) - periods(fromS)) * WORLD_SUBSTEP_S;
}
