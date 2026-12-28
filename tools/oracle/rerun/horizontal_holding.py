"""Horizontal point-load capacity with unilateral frictional supports at one pose."""

import numpy as np
from scipy.optimize import linprog

from static_support import resting_model


def holding_capacity(mj, model, data, stance, caps, positions, bodies, jacobian, site_name, xy, coefficients):
    """Bracket the circular Coulomb result with an attainable load and a dual bound."""
    site = mj.mj_name2id(model, mj.mjtObj.mjOBJ_SITE, site_name)
    if site < 0 or model.site_bodyid[site] == 0:
        raise ValueError(f"holding site {site_name!r} must belong to a robot body")
    xy = np.asarray(xy, dtype=float)
    if xy.shape != (2,) or not np.isfinite(xy).all() or not np.any(xy):
        raise ValueError("holding direction requires a finite nonzero world XY vector")
    unit = xy / np.max(np.abs(xy))
    direction = np.r_[unit / np.linalg.norm(unit), 0.0]
    mu = np.array([coefficients[name] for name in stance], dtype=float)
    ratings = np.array([caps[name] for name in stance], dtype=float)
    transmission, limits, target = resting_model(mj, model, data)
    site_jac = np.empty((3, model.nv))
    mj.mj_jacSite(model, data, site_jac, None, site)
    external = site_jac.T @ direction
    # Variables are (Fx,Fy,Fz) at each point, motor forces, and applied load.
    matrix = np.column_stack((jacobian.T, transmission, external))
    bounds = []
    for cap in ratings:
        bounds.extend([(None, None), (None, None), (0, cap)])
    bounds.extend(zip(limits[:, 0], limits[:, 1]))
    sides = 32
    angles = (np.arange(sides) + .5) * (2*np.pi/sides)
    face = np.column_stack((np.cos(angles), np.sin(angles)))

    def optimize(apothem, baseline):
        # Tangents parallel to the probing direction tighten the outer cone in
        # the specific direction being queried, including oblique pushes.
        normals = np.vstack((face, direction[:2], -direction[:2])) if apothem == 1 else face
        count = len(normals)
        rows = np.zeros((count*len(stance), matrix.shape[1]))
        for i, friction in enumerate(mu):
            block = rows[count*i:count*(i+1), 3*i:3*(i+1)]
            block[:, :2] = normals
            block[:, 2] = -friction*apothem
        objective = np.zeros(matrix.shape[1])
        objective[-1] = -1
        return linprog(objective, A_eq=matrix, b_eq=target, A_ub=rows, b_ub=np.zeros(len(rows)),
                       bounds=[*bounds, (0, 0) if baseline else (0, None)], method="highs")

    def witness(solution):
        contacts = solution.x[:3*len(stance)].reshape(-1, 3)
        forces = solution.x[3*len(stance):-1]
        magnitude = solution.x[-1]
        tol = 1e-8
        normal = contacts[:, 2]
        if (magnitude < -tol or np.any(normal < -tol) or np.any(normal > ratings + tol)
                or np.any(np.linalg.norm(contacts[:, :2], axis=1) > mu*normal + tol)
                or np.any(forces < limits[:, 0] - tol) or np.any(forces > limits[:, 1] + tol)):
            raise ValueError("holding witness violates contact or motor limits")
        data.ctrl[:] = forces / model.actuator_gainprm[:, 0]
        mj.mj_fwdActuation(model, data)
        applied = data.qfrc_actuator.copy()
        for contact, point, body in zip(contacts, positions, bodies):
            mj.mj_applyFT(model, data, contact, np.zeros(3), point, body, applied)
        mj.mj_applyFT(model, data, magnitude*direction, np.zeros(3), data.site_xpos[site],
                      model.site_bodyid[site], applied)
        if (not np.allclose(applied, target, rtol=1e-9, atol=tol)
                or not np.allclose(data.actuator_force, forces, rtol=1e-9, atol=tol)):
            raise ValueError("holding witness failed engine replay")
        return {"contact_forces_world_N": dict(zip(stance, contacts.tolist())),
                "motor_controls": data.ctrl.tolist(), "motor_forces": forces.tolist(),
                "generalized_balance_residual": (applied - target).tolist()}

    report = {"model": "horizontal-pads-circular-coulomb", "site": site_name,
              "point_world_m": data.site_xpos[site].tolist(), "direction_world": direction.tolist(),
              "friction_coefficients": dict(zip(stance, mu.tolist())),
              "normal_caps_N": dict(zip(stance, ratings.tolist())),
              "motor_names": [model.actuator(i).name for i in range(model.nu)],
              "motor_force_limits": limits.tolist(),
              "inner_polygon_sides": sides}
    inner = np.cos(np.pi/sides)
    baseline = optimize(inner, baseline=True)
    if baseline.status == 2:
        # The circumscribed cone contains every physically allowed reaction.
        outer = optimize(1.0, baseline=True)
        if outer.status == 2:
            return dict(report, status="baseline-infeasible")
        if outer.success:
            return dict(report, status="baseline-unresolved")
        raise ValueError(f"holding outer baseline solve failed: {outer.message}")
    if not baseline.success:
        raise ValueError(f"holding baseline solve failed: {baseline.message}")
    report["unloaded_witness"] = witness(baseline)
    if not np.any(external):
        return dict(report, status="unbounded")
    attained = optimize(inner, baseline=False)
    relaxed = optimize(1.0, baseline=False)
    if not attained.success or not relaxed.success:
        raise ValueError(f"holding load solve failed: inner {attained.message}, outer {relaxed.message}")
    report["loaded_witness"] = witness(attained)
    # With y*A*f + y*d*load = y*b, any y*d > 0 gives an upper bound.
    # Minimize y*A*f analytically over the true circular cones and motor box:
    # per foot the lowest tangential contribution is -mu*n*norm(weight_xy).
    y = -relaxed.eqlin.marginals
    projected = y @ external
    if not projected > 0:
        raise ValueError("no dual upper bound for the applied holding load")
    weights = (jacobian @ y).reshape(-1, 3)
    normal_weight = weights[:, 2] - mu*np.linalg.norm(weights[:, :2], axis=1)
    minimum = np.minimum(0, normal_weight*ratings).sum()
    motor_weights = y @ transmission
    minimum += np.minimum(motor_weights*limits[:, 0], motor_weights*limits[:, 1]).sum()
    upper = float((y @ target - minimum) / projected)
    lower_raw = float(attained.x[-1])
    if not np.isfinite(upper) or upper < lower_raw - 1e-7*max(1.0, abs(lower_raw)):
        raise ValueError("Coulomb upper bound disagrees with the holding witness")
    lower = max(0.0, lower_raw)
    return dict(report, status="bracketed", attainable_load_N=lower, upper_bound_N=max(lower, upper),
                upper_bound_generalized_multiplier=(y / projected).tolist())
