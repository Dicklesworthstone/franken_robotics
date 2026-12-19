"""Regular hidden channels, exact signed Reynolds means and the ordinary arms."""

from dataclasses import dataclass

import numpy as np

WIDTH = 24
INPUTS = 11
ACTIONS = 8
STD = .035  # independent dimensionless Gaussian coordinates before actuator clipping
RATE = .012
UPDATES = 24
SYMMETRY = .25
OBS = (0, 1)
MECH = (0, 1, 2, 3)


@dataclass(frozen=True)
class Signed:
    index: np.ndarray
    sign: np.ndarray

    def __call__(self, x):
        return x[..., self.index] * self.sign


def representations(g):
    """Bit 0 swaps left/right, bit 1 swaps fore/aft. Every element is its own inverse."""
    if g not in MECH:
        raise ValueError("unknown reflection")
    x = -1 if g & 2 else 1
    y = -1 if g & 1 else 1
    # Forcing the beam to be a scalar under fore/aft is intentionally
    # wrong. This only occurs in the oversized negative control.
    p = np.arange(INPUTS)
    if y < 0:
        p[[8, 9]] = p[[9, 8]]
    obs = Signed(p, np.array([1, y, x*y, x, y, x*y, x, y, 1, 1, x*y]))
    hidden = Signed(np.arange(WIDTH) ^ g, np.ones(WIDTH))
    feet = np.arange(ACTIONS).reshape(4, 2)[np.arange(4) ^ g].flatten()
    output = Signed(feet, np.tile([x, y], 4))
    return obs, hidden, output


RHO = tuple(representations(g) for g in MECH)
MIRROR, _, FLIP = RHO[1]


def transform(weights, g):
    """Conjugate both affine maps, including their bias coordinates."""
    o, h, u = RHO[g]
    w, b, v, c = weights
    return [h(w.T).T[:, o.index] * o.sign, h(b),
            u(v.T).T[:, h.index] * h.sign, u(c)]


def reynolds(weights, group):
    if group not in (OBS, MECH):
        raise ValueError("unsupported projection")
    views = [transform(weights, g) for g in group]
    return [np.mean(block, axis=0) for block in zip(*views, strict=True)]


def distance(one, two):
    result = np.array([np.max(np.abs(x - y)) for x, y in zip(one, two, strict=True)])
    if not np.isfinite(result).all():
        raise FloatingPointError("invalid policy")
    return float(np.max(result))


def forward(weights, x):
    w, b, v, c = weights
    hidden = np.tanh(np.einsum("...i,hi->...h", x, w) + b)
    return hidden, np.einsum("...h,oh->...o", hidden, v) + c


def objective(weights, x, y, augment=False):
    """Exact gradient of MSE + mean squared two-view inconsistency."""
    if x.ndim != 2 or not len(x) or x.shape[1] != INPUTS or y.shape != (len(x), ACTIONS):
        raise ValueError("expected paired observations and actions")
    n = len(x)
    if augment:
        x = np.vstack((x, MIRROR(x)))
        y = np.vstack((y, FLIP(y)))
    h, pred = forward(weights, x)
    delta = pred - y
    loss = np.mean(delta**2)
    if augment:
        residual = pred[:n] - FLIP(pred[n:])
        loss += SYMMETRY * np.mean(residual**2)
        delta[:n] += 2 * SYMMETRY * residual
        delta[n:] -= 2 * SYMMETRY * FLIP(residual)
    delta *= 2 / delta.size
    hidden_delta = np.einsum("bo,oh->bh", delta, weights[2]) * (1 - h*h)
    gradient = [np.einsum("bh,bi->hi", hidden_delta, x), hidden_delta.sum(axis=0),
                np.einsum("bo,bh->oh", delta, h), delta.sum(axis=0)]
    if not np.isfinite(loss) or not all(np.isfinite(t).all() for t in gradient):
        raise FloatingPointError("nonfinite training step")
    return float(loss), gradient


class Policy:
    def __init__(self, seed, arm):
        if arm not in ("raw", "augment", "equivariant", "oversized"):
            raise ValueError("unknown arm")
        rng = np.random.default_rng([seed, 90])
        weights = [rng.normal(0, .65 / np.sqrt(INPUTS), (WIDTH, INPUTS)), np.zeros(WIDTH),
                   rng.normal(0, .48 / np.sqrt(WIDTH), (ACTIONS, WIDTH)), np.zeros(ACTIONS)]
        self.arm = arm
        self.group = {"equivariant": OBS, "oversized": MECH}.get(arm)
        self.weights = reynolds(weights, self.group) if self.group else weights
        self.first = [np.zeros_like(w) for w in weights]
        self.second = [np.zeros_like(w) for w in weights]
        self.t = self.views = self.synthetic = 0

    def equivariance(self):
        """Check each affine layer and the full distribution on unseen inputs."""
        group = self.group or OBS
        x = np.random.default_rng(131).normal(size=(31, INPUTS))
        h, mu = forward(self.weights, x)
        max_error = 0.
        for g in group:
            o, hidden, action = RHO[g]
            hg, mean = forward(self.weights, o(x))
            # The covariance transforms by the unsigned permutation.
            var = np.full(ACTIONS, STD**2)
            max_error = max(max_error, distance(transform(self.weights, g), self.weights),
                            distance((hg, mean, var), (hidden(h), action(mu), var[action.index])))
        if self.group and max_error > 2e-12:
            raise ValueError("policy violates its declared action")
        return max_error

    def decide(self, obs, rng):
        _, mu = forward(self.weights, obs)
        return mu + rng.normal(0., STD, ACTIONS)

    def update(self, x, y):
        augment = self.arm == "augment"
        for _ in range(UPDATES):
            _, grad = objective(self.weights, x, y, augment)
            if self.group:
                grad = reynolds(grad, self.group)
            self.t += 1
            self.synthetic += int(augment) * len(x)
            self.views += (1 + int(augment)) * len(x)
            for w, m, v, g in zip(self.weights, self.first, self.second, grad, strict=True):
                m *= .9
                m += .1*g
                v *= .999
                v += .001*g*g
                w -= RATE * (m / (1 - .9**self.t)) / (np.sqrt(v / (1 - .999**self.t)) + 1e-8)
            if self.group:
                self.weights = reynolds(self.weights, self.group)
