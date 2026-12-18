import { answer, renderAnswer } from "./chapters/answer";
import { body, renderBody } from "./chapters/body";
import { evidence, renderEvidence } from "./chapters/evidence";
import { question, renderQuestion } from "./chapters/question";
import { renderTest, test } from "./chapters/test";
import { renderWorld, world } from "./chapters/world";
import { repo } from "./layout";
import { icon, range, seg, title, type Refs } from "./parts";

export const chapters = [question, body, world, answer, evidence, test];

interface Gate {
  kind: string;
  controls: string[];
  part?: { milestone: string; status: string; controls_caught?: number }[];
}

/** Match the README register. Later parts win ties at the highest milestone. */
export function gateProgress(gates: Gate[]) {
  let passed = 0;
  for (const gate of gates) {
    if (gate.kind === "kill") continue;
    let latest: NonNullable<Gate["part"]>[number] | undefined;
    for (const part of gate.part ?? []) {
      if (!latest || Number(part.milestone.slice(1)) >= Number(latest.milestone.slice(1))) latest = part;
    }
    if (latest?.status !== "pass") continue;
    const total = gate.controls.length;
    if (!total || (latest.controls_caught ?? total) !== total) throw Error("Gate pass without complete control coverage");
    passed++;
  }
  return `${passed} gate${passed === 1 ? "" : "s"} passed`;
}

export const homeNav = chapters
  .map(
    (c) =>
      `<a href="#${c.id}" data-spy="${c.id}" style="--chapter:${c.colour}"><span class="joint" aria-hidden="true"></span>${c.short}</a>`,
  )
  .join("");
/** The spec, as the plan sets it. Each opens the part of the page that shows it. */
const stats: [n: string, label: string, note: string, to: string][] = [
  ["18", "kinds of body", "Dogs, humanoids, rovers, tracks, snakes and wheel-leg hybrids.", "#bodies"],
  ["7", "kinds of building", "From apartments to factories and commercial kitchens.", "#rooms"],
  ["256", "batch target", "Different robots stepping together on one GPU.", "#batch"],
  ["2 s", "design check target", "Time budget for the first six checks.", "#preflight"],
  ["10×", "the goal", "Ten times faster from a mission to a robot that passes.", "#roadmap"],
];

const hero = (progress: string) => `
<section class="hero" aria-labelledby="hero-title" id="fig-lineup" data-fig="lineup">
<div class="lineup"><picture><source media="(max-width: 999px)" srcset="/media/lineup-tall.webp" width="1080" height="1180"><img src="/media/lineup.webp" width="1920" height="1100" alt="Robot shapes lined up at a doorway" fetchpriority="high"></picture><canvas aria-label="Robot size comparison" aria-describedby="fit-note"></canvas><p class="tip" data-tip hidden></p></div>
<div class="wrap hero-copy"><p class="pill"><span class="joint on" aria-hidden="true"></span>Robotics lab for AI agents<i></i>Building M0 · ${progress}</p>
<h1 class="d1" id="hero-title"><span>Name the job.</span> <span>Which <em class="g">robots</em></span> <span>could do it?</span></h1>
<p class="lede">The design lab is under construction. Watch robots cook minestrone in the kitchen simulation today. A camera preview works even with BADAS paused. Look for a WebGPU prediction and check <strong>Applied</strong> to see if the controller used it.</p>
<div class="cta"><a class="btn go" href="/kitchen/">Open the kitchen${icon("right")}</a><a class="btn" href="#lab">Explore the plan${icon("down")}</a><a class="btn" href="${repo}">${icon("star")}Star on GitHub</a></div></div>
<div class="wrap console-wrap"><div class="console"><div class="console-place"><p class="micro">Pick a place</p>${seg(
  "place",
  "Place",
  [
    ["door", "Narrow door"],
    ["shelf", "Low shelf"],
    ["landing", "Tight landing"],
    ["hall", "Open hall"],
  ],
  "door",
)}</div><div class="console-dials">${range("width", "Door width", 0.3, 1.2, 0.01, 0.6, "0.60 m")}${range("height", "Headroom", 0.2, 2, 0.01, 1.7, "1.70 m")}${range("circle", "Clear floor", 0.4, 2, 0.01, 1.2, "1.20 m")}</div><div class="console-out" role="status" aria-atomic="true" aria-describedby="fit-note"><p class="tally"><b data-n="fits">—</b> of <span data-total>—</span> fit by size</p><div class="tallybar" aria-hidden="true"><i data-bar="fits"></i><i data-bar="wide"></i><i data-bar="tall"></i><i data-bar="long"></i></div><p class="tallykeys"><span class="wide"><b data-n="wide">—</b> too wide</span><span class="tall"><b data-n="tall">—</b> too tall</span><span class="long"><b data-n="long">—</b> too long</span></p></div><button type="button" class="console-pause" data-pause aria-label="Pause" aria-pressed="false"><span class="on">${icon("pause")}</span><span class="off">${icon("play")}</span></button></div>
<p class="console-note" id="fit-note">Size only. The sliders compare each scaled body with the width, headroom and clear floor diameter, in that order. A body counts once at the first limit it exceeds. Fit alone cannot establish balance, grip or mission success.</p></div></section>
<div class="wrap"><ul class="stats">${stats
  .map(
    ([n, label, note, to]) =>
      `<li><a href="${to}"><b>${n}</b><strong>${label}</strong><span>${note}</span></a></li>`,
  )
  .join("")}</ul></div>`;

const roles: [name: string, pages: [string, string][], text: string][] = [
  ["You design robots", [["Skeleton", "14"], ["Habitat", "19"], ["Augur", "25"], ["Foundry", "31"]], "Bodies, buildings, missions and the workshop."],
  ["You build simulators", [["Kinesis", "16"], ["Traction", "18"], ["Spark", "21"], ["Speed", "36"]], "Dynamics, contact, GPU kernels and performance."],
  ["You build agents", [["Atelier", "28"], ["Tether", "32"], ["Arena", "24"], ["Safety", "37"]], "Commands, budgets and the sealed exam."],
  ["You’re here for the math", [["Constructions", "10"], ["Marrow", "13"], ["Lemma", "12"], ["Compendium", "appendix-d"]], "Lie groups, cones, certificates and proofs."],
];

const close = (ref: Refs, sections: number, words: string, progress: string) => `
<section class="libcta" aria-labelledby="lib-title"><div class="lattice" aria-hidden="true"></div><div class="wrap"><div class="reveal"><p class="kick"><span class="joint on" aria-hidden="true"></span>Building M0, in the open</p><h2 class="d2" id="lib-title">${title("Follow *the build*.")}</h2><p class="lede">The <a href="${repo}/blob/main/registries/gates.toml">gate register</a> shows ${progress}. The plan covers ${sections} sections and about ${words} words. The examples here grant no authorization to build or operate hardware.</p><div class="cta"><a class="btn go" href="${repo}">${icon("star")}Star on GitHub</a><a class="btn" href="/plan/">Read the plan${icon("right")}</a><a class="btn" href="/search/" data-palette>${icon("search")}Search it</a></div></div><div class="paths">${roles
  .map(
    ([name, pages, text]) =>
      `<div class="path reveal"><h3>${name}</h3><p>${text}</p><p class="steps">${pages.map(([l, s]) => `<a class="tag" href="${ref(s)}">${l}</a>`).join("")}</p></div>`,
  )
  .join("")}</div></div></section>`;

export function home(o: { ref: Refs; session: string; sections: number; words: string; gates: Gate[] }) {
  const progress = gateProgress(o.gates);
  return (
    hero(progress) +
    renderQuestion(o.ref, o.session) +
    renderBody(o.ref) +
    renderWorld(o.ref) +
    renderAnswer(o.ref) +
    renderEvidence(o.ref) +
    renderTest(o.ref) +
    close(o.ref, o.sections, o.words, progress)
  );
}
