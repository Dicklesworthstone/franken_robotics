// Keep this entry independent of the 3D viewer, workers and WebAssembly.
import metadata from "../../static/kitchen/assets/commissary_catering_3200.site_metadata.json";
import scene from "../../static/kitchen/assets/commissary_catering_3200.scene3d.v1.json";
import { CommissaryFleetController, manifestFromKitchenFiles, type FleetPacket } from "./lie_fleet";
import { cameraCommand } from "./weighted_camera";

const map = manifestFromKitchenFiles(metadata, scene);
const fleet = new CommissaryFleetController(map, "patrol", undefined, false);
fleet.routePatrolTraffic();
const floor = document.querySelector<SVGSVGElement>("#floor")!;
const follow = document.querySelector<HTMLSelectElement>("#follow")!;
const telemetry = document.getElementById("telemetry")!;
const pause = document.getElementById("pause")!;
const rack = document.getElementById("rack")!;
const { room_width_m: width, room_depth_m: depth } = map;
floor.setAttribute("viewBox", `-0.5 -0.5 ${width + 1} ${depth + 1}`);

function shape(tag: string, attributes: Record<string, number | string>, parent: SVGElement = floor) {
  const node = document.createElementNS("http://www.w3.org/2000/svg", tag);
  for (const [key, value] of Object.entries(attributes)) node.setAttribute(key, String(value));
  parent.append(node);
  return node;
}

shape("rect", { width, height: depth, fill: "#132832", stroke: "#668794", "stroke-width": 0.06 });
const fixtures = shape("g", {});
const route = shape("polyline", { fill: "none", "stroke-width": 0.09, "stroke-dasharray": "0.24 0.14" });
const markers = fleet.snapshot().robots.map(robot => {
  follow.add(new Option(robot.label, robot.id));
  const marker = shape("g", { fill: robot.color });
  const ring = shape("circle", { r: 0.58, fill: "none", stroke: "#fff", "stroke-width": 0.07 }, marker);
  const arrow = shape("path", { d: "M .48 0 L -.32 -.32 L -.20 0 L -.32 .32 Z" }, marker);
  const label = shape("text", { y: -0.75, "text-anchor": "middle", "font-size": 0.56, "font-weight": 700,
    "paint-order": "stroke", stroke: "#10202a", "stroke-width": 0.14 }, marker);
  label.textContent = robot.short;
  return { marker, ring, arrow };
});

function draw(state: FleetPacket) {
  state.robots.forEach((robot, i) => {
    const { x, y, yaw } = robot.pose_blender_m;
    const { marker, ring, arrow } = markers[i]!;
    const selected = robot.id === state.focal_robot;
    marker.setAttribute("transform", `translate(${x} ${depth - y})`);
    arrow.setAttribute("transform", `rotate(${-yaw * 180 / Math.PI})`);
    ring.setAttribute("opacity", selected ? "1" : "0");
    if (selected) {
      route.setAttribute("stroke", robot.color);
      route.setAttribute("points", [`${x},${depth - y}`, ...robot.planned_path_m.map(([a, b]) => `${a},${depth - b}`)].join(" "));
      telemetry.textContent = `${robot.short} · ${robot.velocity.speed_mps.toFixed(2)} m/s · ${state.sim_time_s.toFixed(1)} s`;
    }
  });
}

function refresh() {
  const state = fleet.snapshot();
  follow.value = state.focal_robot;
  rack.setAttribute("aria-pressed", String(state.hazards.speedrack_aisle));
  fixtures.replaceChildren();
  for (const { id, min_m: lo, max_m: hi } of state.obstacles_active) {
    shape("rect", { x: lo[0], y: depth - hi[1], width: hi[0] - lo[0], height: hi[1] - lo[1], rx: 0.07,
      fill: id.startsWith("hazard-") ? "#f2a663" : "#304e5e", stroke: "#77919d", "stroke-width": 0.04 }, fixtures);
  }
  draw(state);
}

let paused = false;
follow.onchange = () => { fleet.selectFocal(follow.value); refresh(); };
rack.onclick = () => { fleet.toggleHazard("speedrack_aisle", !fleet.hazards.speedrack_aisle); refresh(); };
pause.onclick = () => { paused = !paused; pause.textContent = paused ? "Resume" : "Pause"; };
document.getElementById("reset")!.onclick = () => { fleet.reset(); refresh(); };
refresh();

// Keep the controller's fixed step and drop time spent in background tabs.
const step = 1 / 30;
let last = performance.now();
let remainder = 0;
function frame(now: number) {
  remainder = paused ? 0 : remainder + Math.min(0.1, Math.max(0, now - last) / 1000);
  last = now;
  let packet: FleetPacket | undefined;
  while (remainder >= step) {
    packet = fleet.step(step, cameraCommand(null, fleet.sim_time_s));
    remainder -= step;
  }
  if (packet) draw(packet);
  requestAnimationFrame(frame);
}
requestAnimationFrame(frame);
