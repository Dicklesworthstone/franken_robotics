/**
 * Log every world robot joint's configuration, velocity and delivered torque at each world step of a headless meal
 * shift, for the offline actuator duty and thermal audit (frob-kitchen-world-actuator-duty-audit-yhefu; the replay is
 * apps/kitchen_world_wasm/tests/actuator_duty.rs).
 *
 * Use it as the runner of tools/kitchen_demo/world_shift.sh, with DUTY_LOG_DIR set:
 *   DUTY_LOG_DIR=<dir> RUNNER=web/src/kitchen_actuator_duty_log.ts tools/kitchen_demo/world_shift.sh ... world ...
 * It turns on the world's torque readback, which moves nothing: the readback on and off are bit-identical
 * (tests/torque_readback.rs, reading_the_torques_back_changes_nothing). Then it runs the ordinary runner,
 * kitchen_service_mechanics.ts, with the same arguments.
 *
 * For each robot it writes `<id>.<n>.json`: archetype, joints in readback order, rated efforts, the column layout and
 * the row count. It also writes `<id>.<n>.f32`, rows of float32:
 * [world time, step span, then per joint q, qd, τ_last, |τ|_peak, energy].
 * Here τ_last is the torque of the step's last substep, |τ|_peak is the largest |τ| over its substeps, and energy is
 * Σ|τ·v′|·h over them. `<n>` counts the world builds the robot appears in: a rebuilt world starts a new file.
 */
import { argv, env } from "node:process";

const dir = env.DUTY_LOG_DIR;
if (!dir) throw new Error("DUTY_LOG_DIR is required");
// Keep the original RUNNER entry point. The fleet reads each physical step once for both consumers.
argv.push("--duty-log-dir", dir);
await import("./kitchen_service_mechanics");
