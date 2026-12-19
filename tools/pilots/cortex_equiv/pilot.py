"""One metered incumbent run. Training and control arms use the same plant."""

import copy
import hashlib
import json
import math
import os
from pathlib import Path
import pwd
import subprocess
import sys
import time
import tomllib

import numpy as np

# The launcher invokes the pinned interpreter with -I -B. Import only the
# committed siblings, never a caller's PYTHONPATH or current directory.
HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]
sys.path.insert(0, str(HERE))
from policy import ACTIONS, FLIP, MIRROR, STD, Policy, distance, forward
from robot import DT, HALF, HORIZON, SUBSTEPS, TICKS, Quadruped, teacher, world

SEEDS = (40217, 57139, 68351, 78433, 91463)
ARMS = ("raw", "augment", "equivariant", "oversized")
LOOKS = (1, 2, 4, 8, 16, 32, 64)
COUNT = 64
TARGET = .60
ALPHA = .05 / (len(ARMS) * len(SEEDS) * len(LOOKS))
SPLITS = {"train": 1, "look": 2, "final": 3, "patch": 4, "shift": 5}
PROTOCOL = "docs/pilots/PILOT-EQUIV-01.md"
REGISTRY = "crates/frob-conformance/registry/pilots.toml"
SCRIPT = "tools/pilots/cortex_equiv/"
PINNED = ("pilot.py", "robot.py", "policy.py", "analysis.py", "run.sh")
NS_LIMIT = 1200 * 10**9


def schedule():
    # Rotate the real comparison arms. A control never replaces a missing arm.
    return [(a, seed) for i, seed in enumerate(SEEDS)
            for a in ARMS[i % 4:] + ARMS[:i % 4]] + [("potency", SEEDS[0]), ("nulls", SEEDS[0])]


def reached(count):
    """One-sided exact binomial test with simultaneous control across all looks."""
    if type(count) is not int or not 0 <= count <= COUNT:
        raise ValueError("invalid trial count")
    tail = sum(math.comb(COUNT, k) * TARGET**k * (1 - TARGET)**(COUNT-k)
               for k in range(count, COUNT+1))
    return tail <= ALPHA


def pin(*, first_run=True):
    if first_run and not os.path.samefile(os.environ["HOME"], pwd.getpwuid(os.getuid()).pw_dir):
        raise ValueError("R15 requires the owner's existing home and cumulative meter")
    entries = tomllib.loads((ROOT / REGISTRY).read_text())["pilot"]
    rows = [p for p in entries if p["id"] == "PILOT-EQUIV-01"]
    if len(rows) != 1 or rows[0]["status"] != "registered" or (first_run and rows[0].get("result")):
        raise ValueError("pilot is not registered for a first run")
    protocol = rows[0]["protocol"]
    path = ROOT / PROTOCOL
    actual = subprocess.check_output(["b3sum", "--no-names", str(path)], text=True).strip()
    if protocol["path"] != PROTOCOL or protocol["blake3"] != "blake3:" + actual:
        raise ValueError("protocol changed")
    text = path.read_text()
    for name in PINNED:
        h = hashlib.sha256((HERE / name).read_bytes()).hexdigest()
        if text.splitlines().count(f"{h}  {name}") != 1:
            raise ValueError("source changed: " + name)
    paths = [PROTOCOL, REGISTRY, "registries/compute_envelope.toml"] + [SCRIPT+s for s in PINNED]
    for rel in paths:
        committed = subprocess.check_output(["git", "-C", str(ROOT), "show", "HEAD:" + rel])
        if committed != (ROOT / rel).read_bytes():
            raise ValueError("uncommitted protocol dependency: " + rel)
    return actual


def digest(*blocks):
    h = hashlib.sha256()
    for x in blocks:
        a = np.asarray(x, dtype="<f8")
        if not np.isfinite(a).all():
            raise FloatingPointError("invalid trace")
        h.update(str(a.shape).encode())
        h.update(a.tobytes())
    return h.hexdigest()


def streams(seed, split, batch, index):
    key = [seed, SPLITS[split], batch, index]
    return np.random.default_rng(key + [0]), np.random.default_rng(key + [1])


def episode(robot, spec, act):
    """Measurements used to score success are never fed back as teaching labels."""
    obs = robot.reset(spec)
    transitions, actions, outcomes = [], [], []
    fallen = False
    slips = overloads = patches = 0
    for _ in range(HORIZON):
        before = robot.d.qpos[:2].copy()
        frame = robot.d.xmat[robot.torso]
        heading = math.atan2(frame[3], frame[0])
        action = act(obs)
        actions.append(action)
        transitions.append(obs)
        obs, _, fall, slip, overloaded, left = robot.step(action)
        # Independent base displacement and wrapped yaw, in the interval's
        # initial frame. Neither commanded speed nor wheel motion is a score.
        # The top-left 2x2 block of a tilted torso is not an SO(2) map.
        x, y = robot.d.qpos[:2] - before
        c, s = math.cos(heading), math.sin(heading)
        dx, dy = c*x + s*y, -s*x + c*y
        end = robot.d.xmat[robot.torso]
        angle = math.atan2(end[3], end[0]) - heading
        outcomes.append(np.array([dx, dy, math.atan2(math.sin(angle), math.cos(angle))]) / HALF)
        fallen |= fall
        slips += slip
        overloads += overloaded
        patches += left
    if abs(robot.d.time - (120*DT + HORIZON*HALF)) > 1e-8:
        raise ValueError("lost MuJoCo substep")
    error = np.mean(outcomes[2:], axis=0) - robot.goal
    residual = error / [.12, .10, .30]
    passed = not fallen and bool(np.max(np.abs(residual)) <= 1.)
    score = 0. if fallen else math.exp(-.5*float(np.mean(residual**2)))
    return (np.array(transitions), np.array(actions), np.array(outcomes),
            (int(passed), score, int(fallen), slips, overloads, patches))


def evaluate(robot, net, seed, split, batch=0, zero=False):
    started, cpu = time.perf_counter_ns(), time.process_time_ns()
    hashes, results, errors = [], [], []
    inference = 0
    for i in range(COUNT):
        physical, noise = streams(seed, split, batch, i)
        spec = world(physical, split)
        def decide(obs):
            nonlocal inference
            begin = time.perf_counter_ns()
            command = np.zeros(ACTIONS) if zero else net.decide(obs, noise)
            inference += time.perf_counter_ns() - begin
            return command
        state, action, outcome, result = episode(robot, spec, decide)
        hashes.append(digest(state, action, outcome, result))
        results.append(result)
        errors.append(np.abs(np.mean(outcome[2:], axis=0) - robot.goal))
    passes, scores, falls, slides, saturated, contacts = zip(*results, strict=True)
    return dict(split=split, batch=batch, n=COUNT, passes=sum(passes),
                returns=list(scores), mean_return=math.fsum(scores)/COUNT, falls=sum(falls),
                slides=sum(slides), saturations=sum(saturated), left_contacts=sum(contacts),
                trace=hashlib.sha256("".join(hashes).encode()).hexdigest(),
                commands=COUNT*HORIZON, inference_ns=inference,
                mean_absolute_error=np.mean(errors, axis=0).tolist(), cpu_ns=time.process_time_ns()-cpu,
                wall_ns=time.perf_counter_ns()-started)


def demonstration(robot, seed, index):
    physical, _ = streams(seed, "train", 0, index)
    return episode(robot, world(physical, "train"), teacher)


def learn(arm, seed):
    begin, work = time.perf_counter_ns(), time.process_time_ns()
    robot = Quadruped()
    net = Policy(seed, arm)
    initial_error = net.equivariance()
    initial_id = digest(*net.weights)
    setup_ns = time.perf_counter_ns() - begin
    xs, ys, outcomes, rows, models = [], [], [], [], []
    cumulative = 0
    snapshots_ns = 0
    for look in LOOKS:
        start = time.perf_counter_ns()
        for i in range(len(xs), look):
            x, y, physical, result = demonstration(robot, seed, i)
            if result[2]:
                raise ValueError("source demonstrator fell")
            xs.append(x)
            ys.append(y)
            outcomes.append(physical)
        collection = time.perf_counter_ns() - start
        started = time.perf_counter_ns()
        states, actions = np.concatenate(xs), np.concatenate(ys)
        net.update(states, actions)
        training = time.perf_counter_ns() - started
        check = time.perf_counter_ns()
        err = net.equivariance()
        model = digest(*net.weights)
        models.append(copy.deepcopy(net))
        source = digest(states, actions, outcomes)
        snapshots_ns += time.perf_counter_ns() - check
        validation = evaluate(robot, net, seed, "look", look)
        cumulative += validation["wall_ns"]
        rows.append(dict(episodes=look, steps=look*HORIZON, source=source, model=model, defect=err,
                         train_views=net.views, backwards=net.views, synthetic=net.synthetic,
                         virtual_unique=look*HORIZON if arm == "augment" else 0,
                         collection_ns=collection, training_ns=training, audit_ns=snapshots_ns,
                         validation_ns=cumulative, look=validation, attained=reached(validation["passes"]),
                         cpu_ns=time.process_time_ns()-work, wall_ns=time.perf_counter_ns()-begin))
    # All seven models and all selection costs are sealed before these
    # disjoint tests. No model is refit or chosen from the scored returns.
    for row, frozen in zip(rows, models, strict=True):
        if digest(*frozen.weights) != row["model"]:
            raise ValueError("snapshot mutated")
        row["test"] = evaluate(robot, frozen, seed, "final")
    return dict(initial=initial_id, initial_defect=initial_error, setup_ns=setup_ns,
                curve=rows, patch=evaluate(robot, net, seed, "patch"),
                shift=evaluate(robot, net, seed, "shift"))


def potency(seed):
    """Two independent optimizers see the same deliberately duplicated data.

    The long file counts both copies. Only the half arm reconstructs its
    missing views, including the measured state transition and the action.
    This is a metered harness control, never a real sample-efficiency claim.
    """
    robot = Quadruped()
    xs, ys = [], []
    for i in range(32):
        x, y, _, _ = demonstration(robot, seed, i)
        xs.append(x)
        ys.append(y)
    x, y = np.concatenate(xs), np.concatenate(ys)
    half, full = Policy(seed, "raw"), Policy(seed, "raw")
    # Build the complete file with the leg mapping written independently
    # of the augmentation operator used by the compressed file.
    twins = x.copy()
    twins[:, [1, 2, 4, 5, 7, 10]] *= -1
    twins[:, [8, 9]] = twins[:, [9, 8]]
    commands = y.reshape(-1, 4, 2)[:, [1, 0, 3, 2], :].copy()
    commands[..., 1] *= -1
    full.update(np.vstack((x, twins)), np.vstack((y, commands.reshape(-1, 8))))
    half.update(np.vstack((x, MIRROR(x))), np.vstack((y, FLIP(y))))
    first = evaluate(robot, half, seed, "final")
    second = evaluate(robot, full, seed, "final")
    return dict(originals=len(x), virtual=len(x), full_rows=2*len(x),
                defect=distance(half.weights, full.weights), half=first, full=second)


def nulls(seed):
    robot = Quadruped()
    trials = []
    for arm in ARMS[:3]:
        net = Policy(seed, arm)
        trials.append(dict(arm=arm, random=evaluate(robot, net, seed, "final"),
                           zero=evaluate(robot, net, seed, "final", zero=True)))
    # One scalar reading is fixed by the flip. Two mirrored latches need
    # unequal efforts. Independent draws give an exchangeable action law.
    net = Policy(seed, "equivariant")
    fixed = np.zeros(11)
    mu = forward(net.weights, fixed)[1]
    rng = np.random.default_rng([seed, 85])
    samples = np.array([net.decide(fixed, rng) for _ in range(1024)])
    differences = (samples[:, 0] - samples[:, 2]) / STD
    return dict(trials=trials, fixed_defect=float(np.max(np.abs(mu-FLIP(mu)))),
                deterministic=bool(abs(mu[0]-mu[2]) > STD),
                left=int(np.sum(differences > 1)), right=int(np.sum(differences < -1)))


def main():
    if len(sys.argv) != 4 or sys.argv[1] != "run":
        raise SystemExit("expected run ARM SEED")
    arm, seed = sys.argv[2], int(sys.argv[3])
    token = os.environ.get("FROB_ENVELOPE_TOKEN")
    if not token or (arm, seed) not in schedule():
        raise SystemExit("R15 launcher token and declared arm/seed required")
    protocol = pin()
    np.seterr(invalid="raise", over="raise", divide="raise")
    start = time.perf_counter_ns()
    if arm == "potency":
        result = potency(seed)
    elif arm == "nulls":
        result = nulls(seed)
    else:
        result = learn(arm, seed)
    print(json.dumps(dict(schema="frob.equiv-run/1", pilot="PILOT-EQUIV-01", protocol=protocol,
                          token=token, arm=arm, seed=seed, device=0,
                          physical_steps_per_episode=HORIZON*TICKS*SUBSTEPS+120,
                          total_ns=time.perf_counter_ns()-start, result=result),
                     allow_nan=False, separators=(",", ":")))


if __name__ == "__main__":
    main()
