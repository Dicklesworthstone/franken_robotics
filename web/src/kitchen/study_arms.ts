import type {FleetPacket} from './lie_fleet';

export type MotionAcceptance = (start: FleetPacket, proposed: FleetPacket) => ReadonlyMap<string, number>;

/**
 * The paired study's world arm (frob-kitchen-closed-loop-world-physics-arm-zs0bc, `worldAcceptance=off`): the focal
 * robot standing in FrankenSim's world is left out of the scene's motion acceptance, so `stepWorld` commands its full
 * twist and only its feet and the world's contacts decide where it goes. Every other robot keeps the scene's cut,
 * and a focal robot not standing in the world keeps it too.
 */
export function uncutFocalWorldRobot(accept: MotionAcceptance, focal: () => string,
  inWorld: (id: string) => boolean): MotionAcceptance {
  return (start, proposed) => {
    const fractions = accept(start, proposed), id = focal();
    if (!inWorld(id) || !fractions.has(id)) return fractions;
    const out = new Map(fractions);
    out.delete(id);
    return out;
  };
}
