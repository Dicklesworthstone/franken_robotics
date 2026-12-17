/** Opt-in sole moment limit for single-robot kitchen steering trials.
 * Use the floor rows that actually reach the world, before issuing the
 * base command. Neither the policy nor its symmetry guard sees this map. */
import {floorZoneRows, type FloorZone} from '../../web/src/kitchen/floor_zones';
import {readControllerState, type KitchenWorldBindings} from '../../web/src/kitchen/frankensim_world';
import {digest} from './steering_policy';
import type {Walker} from './steering_support';
import {verify, walk, type Trial} from './steering_walk';

export type Grip = 'stock' | 'mapped' | 'always';
export const limits = {mu:.30, enter:.40, leave:.65} as const;
type Rect = {left:number; right:number; bottom:number; top:number};
export type Command = {
  station: [number, number]; on:boolean; vx:number; vy:number; omega:number;
};

// FloorZone.bounds is the nominal rectangle. Include the transition
// band on every side, even before friction reaches its minimum.
export function wetRegions(rows: Float64Array): Rect[] {
  if (rows.length%8 || !rows.every(Number.isFinite)) throw new Error('invalid native floor rows');
  const out = [];
  for (let i = 0; i < rows.length; i += 8) {
    const x0 = rows[i]!, y0 = rows[i+1]!, x1 = rows[i+2]!, y1 = rows[i+3]!;
    const mu = rows[i+4]!, outer = rows[i+5]!, width = rows[i+6]!, smooth = rows[i+7]!;
    if (x0>=x1 || y0>=y1 || mu<0 || outer<0 || width<0 || (smooth!==0 && smooth!==1)) {
      throw new Error('invalid native floor region');
    }
    if (mu <= limits.mu) {
      const rect = {left:x0-outer, right:x1+outer, bottom:y0-outer, top:y1+outer};
      if (!Object.values(rect).every(Number.isFinite)) throw new Error('unbounded floor region');
      out.push(rect);
    }
  }
  return out;
}

export function limited(mode: Grip, body: Walker, regions: readonly Rect[],
  [x,y]: readonly [number,number], wasOn: boolean): boolean {
  if (!Number.isFinite(x) || !Number.isFinite(y)) throw new Error('invalid controller station');
  if (mode!=='stock' && mode!=='mapped' && mode!=='always') throw new Error('invalid grip mode');
  if (body!=='g1') {
    if (body!=='optimus' || mode==='always') throw new Error('unsupported twist control');
    return false;
  }
  if (mode!=='mapped') return mode==='always';
  const radius = wasOn ? limits.leave : limits.enter;
  return regions.some(r => Math.hypot(Math.max(0,r.left-x,x-r.right),
    Math.max(0,r.bottom-y,y-r.top)) <= radius);
}

/** One binding per trial. The normal WorldFleet controller setup and
 * settle are identical for all three cases. Only change the native QP
 * switch on a transition, starting with the first real planner command.
 * No replacement world, foot forces, clipping or command overrides. */
export function gripBindings(native: KitchenWorldBindings, body: Walker, mode: Grip) {
  if (typeof native.KitchenWorld.prototype.set_twist_box!=='function' ||
      typeof native.KitchenWorld.prototype.set_floor_zones!=='function') {
    throw new Error('world lacks sole twist or floor support');
  }
  const commands: Command[] = [];
  let floor = new Float64Array(0), regions: Rect[] = [];
  let active: boolean | undefined;
  const bindings: KitchenWorldBindings = {
    KitchenWorld: class extends native.KitchenWorld {
      override set_floor_zones(rows: Float64Array) {
        if (commands.length) throw new Error('changed steering floor');
        const accepted = wetRegions(rows);
        super.set_floor_zones!(rows);
        floor = rows.slice();
        regions = accepted;
      }
      override set_twist_box(id: string, on: boolean) {
        if (id!==body || active!==undefined || on!==false) throw new Error('unexpected twist initialization');
        super.set_twist_box!(id,on);
        active = on;
      }
      override set_base_command(id: string, vx: number, vy: number, omega: number) {
        if (id!==body || active===undefined) throw new Error('unbound steering controller');
        const {station} = readControllerState(this,id);
        const on = limited(mode,body,regions,station,active);
        if (on!==active) {
          super.set_twist_box!(id,on);
          active = on;
        }
        super.set_base_command(id,vx,vy,omega);
        commands.push({station,on,vx,vy,omega});
      }
    },
  };
  return {bindings, commands, floor: () => floor.slice()};
}

type Heads = Map<string,Float64Array>;
const hash = (x: unknown) => digest(JSON.stringify(x));
export function crossing(b: KitchenWorldBindings, t: Trial, heads: Heads, mode: Grip, ticks = 480) {
  if (t.frame!=='support' || t.arm!=='tied') throw new Error('expected the frozen guarded walker');
  const gate = gripBindings(b,t.body,mode);
  const run = walk(gate.bindings,t,heads,ticks);
  const record = {mode, floor:[...gate.floor()], commands:gate.commands};
  return {run, ...record, id:hash([run.digest,record])};
}

// Verify against the recorded pre-step state, independently of the
// binding's local state. walk.verify also recomputes every raw fallback.
export function replay(row: ReturnType<typeof crossing>, t: Trial, heads: Heads, mode: Grip,
  wet: FloorZone, ticks = 480) {
  const {run,commands,floor} = row;
  const {outcome:o,digest:trace} = verify(run,t,heads,ticks);
  const expected = floorZoneRows(t.condition==='wet' ? [wet] : []);
  if (t.frame!=='support' || t.arm!=='tied' || row.mode!==mode || commands.length!==ticks ||
      hash([...expected])!==hash(floor) || hash([trace,{mode,floor,commands}])!==row.id) {
    throw new Error('mismatched grip trial');
  }
  let active = false, boxed = 0;
  const switches: number[] = [];
  const regions = wetRegions(expected);
  for (const [k,s] of run.trace.entries()) {
    const c = commands[k]!, a = s.issued!;
    const here: [number,number] = [s.before[0]!,s.before[1]!];
    const on = limited(mode,t.body,regions,here,active);
    if (c.station.length!==2 || c.station[0]!==here[0] || c.station[1]!==here[1] ||
        c.vx!==a.vx || c.vy!==a.vy || c.omega!==a.omega || c.on!==on) {
      throw new Error('unverified motor command at '+k);
    }
    if (active!==on) switches.push(k);
    active = on;
    if (on) boxed++;
  }
  if (t.condition==='wet' && (o.firstFallback!==0 || o.fallback!==ticks)) throw new Error('missing wet fallback');
  const first = run.trace[0]!;
  return {trial:t,mode,id:row.id,trace,first:hash([first.before,first.action,first.issued]),
    firstFall:run.trace.find(s => s.fallen)?.k ?? null,
    touched:o.slip.minMu!==null && o.slip.minMu<=limits.mu,
    firstOn:switches[0] ?? null,firstOff:switches[1] ?? null,boxed,switches,outcome:o};
}
