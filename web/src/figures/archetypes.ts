/** The eighteen archetypes of §14.10. Motors and symmetry are the plan's; the words are the site's. */
export interface Archetype {
  id: string;
  name: string;
  dof: number;
  symmetry: string;
  layout: string;
  tests: string;
  /** For a named robot, the archetype it is one of: its gait, its controller and its physics class are that kind's. */
  of?: string;
}

export const archetypes: Archetype[] = [
  {
    id: "quad-mammal",
    name: "Robot dog",
    dof: 12,
    symmetry: "C₂ × C₂",
    layout: "Four legs, three joints each.",
    tests: "Trots, paces and bounds. On stairs its knees run hot, and the studio sees it coming.",
  },
  {
    id: "quad-sprawl",
    name: "Crawler",
    dof: 12,
    symmetry: "C₂ × C₂",
    layout: "Four legs in a wide sprawl.",
    tests: "Very hard to tip over. It pays for that in holding torque, all day.",
  },
  {
    id: "hexapod-radial",
    name: "Hexapod",
    dof: 18,
    symmetry: "D₆",
    layout: "Six legs around a hub.",
    tests: "Walks on three feet at a time, in any direction, without turning.",
  },
  {
    id: "octopod",
    name: "Octopod",
    dof: 24,
    symmetry: "D₈",
    layout: "Eight legs around a hub.",
    tests: "Spreads its weight over eight feet and can spare a leg.",
  },
  {
    id: "biped-point",
    name: "Point-foot biped",
    dof: 6,
    symmetry: "C₂",
    layout: "Two legs that end in points.",
    tests: "Falls the moment it stands still. The hardest body here to control.",
  },
  {
    id: "humanoid",
    name: "Humanoid",
    dof: 29,
    symmetry: "C₂",
    layout: "Arms, waist and 29 motors.",
    tests: "Fits stairs, doors and counters that were built for people.",
  },
  {
    id: "diff-drive",
    name: "Two-wheel drive",
    dof: 2,
    symmetry: "C₂",
    layout: "Two driven wheels and a caster.",
    tests: "Cheap and simple. A tall threshold stops it, and the studio says how tall.",
  },
  {
    id: "ackermann",
    name: "Car steering",
    dof: 3,
    symmetry: "C₂",
    layout: "A front axle steered through a linkage.",
    tests: "Quick in the open. Needs room to turn.",
  },
  {
    id: "mecanum",
    name: "Mecanum base",
    dof: 4,
    symmetry: "C₂ × C₂",
    layout: "Four wheels ringed with rollers.",
    tests: "Slides sideways into tight spots.",
  },
  {
    id: "omni-3",
    name: "Omni triangle",
    dof: 3,
    symmetry: "D₃",
    layout: "Three omni wheels at 120°.",
    tests: "Drives in any direction without turning.",
  },
  {
    id: "swerve-4",
    name: "Swerve drive",
    dof: 8,
    symmetry: "D₄",
    layout: "Four modules that steer and drive.",
    tests: "Moves in any direction with full grip, for eight motors.",
  },
  {
    id: "tracked-flipper",
    name: "Tracked climber",
    dof: 6,
    symmetry: "C₂ × C₂",
    layout: "Two tracks, with flippers front and rear.",
    tests: "Climbs stairs and rubble. Turning in place costs it energy.",
  },
  {
    id: "wheel-leg",
    name: "Wheel-leg hybrid",
    dof: 16,
    symmetry: "C₂ × C₂",
    layout: "A robot dog with driven wheels for feet.",
    tests: "Rolls on the flat and steps over what it can’t roll across.",
  },
  {
    id: "tri-wheel-stair",
    name: "Stair roller",
    dof: 4,
    symmetry: "C₂",
    layout: "Two clusters of three wheels.",
    tests: "Tumbles its wheel clusters up a staircase.",
  },
  {
    id: "rocker-bogie",
    name: "Rover",
    dof: 6,
    symmetry: "C₂",
    layout: "Six wheels on a rocker-bogie suspension.",
    tests: "Climbs rocks with no motors in its suspension.",
  },
  {
    id: "mobile-manipulator",
    name: "Mobile arm",
    dof: 9,
    symmetry: "Trivial",
    layout: "A seven-joint arm on a wheeled base.",
    tests: "Reaches trays and shelves. The arm’s weight changes how it drives.",
  },
  {
    id: "snake-crawler",
    name: "Snake",
    dof: 8,
    symmetry: "C₂",
    layout: "A chain of links on passive wheels.",
    tests: "Moves by changing shape: one loop of wriggles, one step forward.",
  },
  {
    id: "balancer-2w",
    name: "Balancer",
    dof: 2,
    symmetry: "C₂",
    layout: "Two wheels and an upright body.",
    tests: "Has to balance from its very first step.",
  },
];

/**
 * Named configurations of the eighteen kinds. `dof` counts actuated coordinates, as for the kinds; joints a
 * linkage drives from another are passive.
 */
export const named: Archetype[] = [
  {
    id: "optimus",
    of: "humanoid",
    name: "Optimus Gen 2",
    dof: 42,
    symmetry: "C₂",
    layout: "Tesla’s humanoid: 28 body actuators, a two-axis neck, and hands of 11 joints driven by 6 motors each.",
    tests: "Walks heel to toe on roller-screw knees and ankles, and sees through cameras behind its visor.",
  },
  {
    id: "quad-arm",
    of: "quad-mammal",
    name: "Robot dog with arm",
    dof: 19,
    symmetry: "C₂",
    layout: "The four-legged trotter carries a six-axis arm sized from Boston Dynamics’ Spot Arm drawings.",
    tests: "Opens its powered jaw to grasp a tote handle, then folds the load toward its shoulders for transport.",
  },
  {
    id: "g1",
    of: "humanoid",
    name: "Unitree G1",
    dof: 29,
    symmetry: "C₂",
    layout: "Unitree’s humanoid, drawn from Unitree’s own CAD: six joints in each leg, three at the waist and seven in each arm.",
    tests: "Walks on bent knees, and sees the floor ahead through a depth camera and a lidar in its head.",
  },
];

/** Every body the stage shows and the kitchen can field: the eighteen kinds, then the named robots. */
export const roster: Archetype[] = [...archetypes, ...named];
