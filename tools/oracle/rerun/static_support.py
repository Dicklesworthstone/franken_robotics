"""Static balance on prescribed, independently rated, world-vertical point supports."""

import numpy as np
from scipy.optimize import linprog


def motor_authority(mj, model, data):
    """Return the force-to-generalized-force map and available motor force intervals."""
    if (model.neq or model.nplugin or np.any(model.jnt_actfrclimited)
            or np.any(model.jnt_actgravcomp)):
        raise ValueError("static support requires independent motors without equality constraints, "
                         "plugins, joint force clamps or actuator-side gravity compensation")
    if (model.opt.disableactuator or model.opt.disableflags & mj.mjtDisableBit.mjDSBL_ACTUATION
            or (model.nu and model.opt.disableflags & mj.mjtDisableBit.mjDSBL_CLAMPCTRL)):
        raise ValueError("static support requires enabled motors and control limits")
    if (np.any(model.actuator_dyntype != mj.mjtDyn.mjDYN_NONE)
            or np.any(model.actuator_gaintype != mj.mjtGain.mjGAIN_FIXED)
            or np.any(model.actuator_biastype != mj.mjtBias.mjBIAS_NONE)):
        raise ValueError("static support handles stateless fixed-gain motors with zero bias")
    gain = model.actuator_gainprm[:, 0]
    if not np.isfinite(gain).all() or np.any(gain == 0):
        raise ValueError("motor gain must be finite and nonzero")
    limits = np.empty((model.nu, 2))
    transmission = np.zeros((model.nv, model.nu))
    for i in range(model.nu):
        lo, hi = -np.inf, np.inf
        if model.actuator_ctrllimited[i]:
            lo, hi = sorted(gain[i] * model.actuator_ctrlrange[i])
        if model.actuator_forcelimited[i]:
            lo = max(lo, model.actuator_forcerange[i, 0])
            hi = min(hi, model.actuator_forcerange[i, 1])
        if not np.isfinite([lo, hi]).all() or not lo <= 0 <= hi:
            raise ValueError(f"motor {i} needs a finite force interval containing zero")
        limits[i] = lo, hi
        start = data.moment_rowadr[i]
        row = slice(start, start + data.moment_rownnz[i])
        transmission[data.moment_colind[row], i] = data.actuator_moment[row]
    return transmission, limits


def resting_model(mj, model, data):
    """Evaluate motor authority and required generalized force at zero velocity."""
    for j in range(model.njnt):
        if model.jnt_limited[j] and model.jnt_type[j] in (mj.mjtJoint.mjJNT_SLIDE, mj.mjtJoint.mjJNT_HINGE):
            q = data.qpos[model.jnt_qposadr[j]]
            lo, hi = model.jnt_range[j]
            if not lo <= q <= hi:
                raise ValueError(f"joint {j} is outside its position limits")
        elif model.jnt_limited[j]:
            raise ValueError("static support handles only scalar bounded joints")
    # A named keyframe may carry nonzero velocities, control and applied forces.
    # Evaluate the resting configuration without the keyframe's motion or inputs.
    data.qvel[:] = 0
    data.ctrl[:] = 0
    mj.mj_fwdVelocity(model, data)
    transmission, limits = motor_authority(mj, model, data)
    return transmission, limits, data.qfrc_bias - data.qfrc_passive


def solve_static_support(mj, model, data, stance, caps, positions, bodies, jacobian, payload_site=None):
    """Minimize the peak fraction of any foot or motor rating at zero velocity."""
    ratings = np.array([caps[name] for name in stance], dtype=float)
    transmission, limits, target = resting_model(mj, model, data)
    if payload_site is not None:
        site = mj.mj_name2id(model, mj.mjtObj.mjOBJ_SITE, payload_site)
        if site < 0:
            raise ValueError(f"unknown payload site {payload_site!r}")
        if model.site_bodyid[site] == 0:
            raise ValueError("payload site must belong to a robot body")
        if model.opt.disableflags & mj.mjtDisableBit.mjDSBL_GRAVITY or not np.any(model.opt.gravity):
            raise ValueError("payload capacity requires nonzero enabled gravity")
    # z contains foot loads, actuator forces, then peak utilization t. Constrain
    # each effort to [t*lo, t*hi], and t to [0,1] for physical feasibility.
    effort_map = np.column_stack((jacobian[2::3].T, transmission))
    lower = np.r_[np.zeros(len(stance)), limits[:, 0]]
    upper = np.r_[ratings, limits[:, 1]]
    count = len(lower)
    identity = np.eye(count)
    inequalities = np.vstack((np.column_stack((identity, -upper)),
                              np.column_stack((-identity, lower))))
    solution = linprog(np.r_[np.zeros(count), 1], A_ub=inequalities, b_ub=np.zeros(2*count),
                       A_eq=np.column_stack((effort_map, np.zeros(model.nv))), b_eq=target,
                       bounds=[(None, None)] * count + [(0, 1)], method="highs")
    report = {"model": "prescribed-vertical-reactions", "vertical_force_caps_N": dict(zip(stance, ratings))}
    if solution.status == 2:
        if payload_site is not None:
            report["payload_capacity"] = {"site": payload_site, "status": "baseline-infeasible"}
        return dict(report, status="infeasible")
    if not solution.success:
        raise ValueError(f"static support solver failed: {solution.message}")
    # Replay the witness through the engine's actuator model and point-force
    # application. Neither uses the assembled LP matrix for this check.
    def replay(efforts, peak, mass=0.0):
        loads, forces = efforts[:len(stance)], efforts[len(stance):]
        data.ctrl[:] = forces / model.actuator_gainprm[:, 0]
        mj.mj_fwdActuation(model, data)
        applied = data.qfrc_actuator.copy()
        for load, point, body in zip(loads, positions, bodies):
            mj.mj_applyFT(model, data, np.array([0., 0., load]), np.zeros(3), point, body, applied)
        if mass:
            mj.mj_applyFT(model, data, model.opt.gravity * mass, np.zeros(3),
                          data.site_xpos[site], model.site_bodyid[site], applied)
        if (not np.allclose(applied, target, rtol=1e-9, atol=1e-8)
                or not np.allclose(data.actuator_force, forces, rtol=1e-9, atol=1e-8)
                or np.any(efforts < lower*peak - 1e-8) or np.any(efforts > upper*peak + 1e-8)):
            raise ValueError("static support witness failed engine replay or capacity checks")
        motors = [{"id": i, "name": model.actuator(i).name, "ctrl": data.ctrl[i],
                   "force": forces[i], "force_limits": limits[i].tolist()} for i in range(model.nu)]
        return dict(normal_load_N=dict(zip(stance, loads)), motors=motors,
                    generalized_balance_residual=(applied-target).tolist())

    peak = float(solution.x[-1])
    report.update(status="feasible", peak_utilization=peak, **replay(solution.x[:-1], peak))
    if payload_site is None:
        return report
    payload = {"site": payload_site, "point_world_m": data.site_xpos[site].tolist(),
               "gravity_m_s2": model.opt.gravity.tolist()}
    report["payload_capacity"] = payload
    translation = np.empty((3, model.nv))
    mj.mj_jacSite(model, data, translation, None, site)
    gravity_per_kg = translation.T @ model.opt.gravity
    # Every effort is bounded, so only an identically zero generalized payload
    # load can be unbounded (e.g. a load at the pivot of a fixed-base arm).
    if not np.any(gravity_per_kg):
        payload["status"] = "unbounded"
        return report
    maximum = linprog(np.r_[np.zeros(count), -1],
                      A_eq=np.column_stack((effort_map, gravity_per_kg)), b_eq=target,
                      bounds=[*zip(lower, upper), (0, None)], method="highs")
    if not maximum.success:
        raise ValueError(f"payload capacity solve failed: {maximum.message}")
    mass = float(maximum.x[-1])
    # A force allocation proves only the lower bound. Multiplying the balance
    # equation by y and minimizing y*A*f over the effort box bounds m above.
    y = -maximum.eqlin.marginals
    weights = y @ effort_map
    projected = y @ gravity_per_kg
    if projected <= 0:
        raise ValueError("payload solver returned no upper bound")
    upper_mass = float((y @ target - np.minimum(weights*lower, weights*upper).sum()) / projected)
    if not np.isclose(upper_mass, mass, rtol=1e-8, atol=1e-7) or mass < -1e-8:
        raise ValueError("payload witness and dual upper bound disagree")
    mass = max(0.0, mass)
    upper_mass = max(mass, upper_mass)
    payload.update(status="bounded", max_additional_mass_kg=mass, dual_upper_bound_kg=upper_mass,
                   **replay(maximum.x[:-1], 1, mass))
    return report
