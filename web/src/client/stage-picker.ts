import { roster } from "../figures/archetypes";

// The kitchen link works as soon as a radio is visible, including while the 3D module is loading.
function selectBody(event: MouseEvent | KeyboardEvent) {
  const target = event.target instanceof Element
    ? event.target.closest<HTMLButtonElement>("#fig-stage .stage-list button[data-robot-id]")
    : null;
  if (!target) return;
  const root = target.closest<HTMLElement>("#fig-stage")!;
  const buttons = [...target.parentElement!.querySelectorAll<HTMLButtonElement>("button[data-robot-id]")];
  let index = buttons.indexOf(target);
  if (event instanceof KeyboardEvent) {
    const step = { ArrowDown: 1, ArrowRight: 1, ArrowUp: -1, ArrowLeft: -1 }[event.key];
    if (!step) return;
    event.preventDefault();
    index = (index + step + buttons.length) % buttons.length;
  }
  const choice = buttons[index]!;
  const body = roster.find(body => body.id === choice.dataset.robotId)!;
  for (const button of buttons) {
    button.setAttribute("aria-checked", String(button === choice));
    button.tabIndex = button === choice ? 0 : -1;
  }
  const list = choice.parentElement!;
  if (list.scrollWidth > list.clientWidth) {
    const reduced = matchMedia("(prefers-reduced-motion: reduce)").matches;
    list.scrollTo({ left: choice.offsetLeft - list.clientWidth / 2 + 80, behavior: reduced ? "auto" : "smooth" });
  }
  if (event instanceof KeyboardEvent) choice.focus({ preventScroll: true });
  const link = root.querySelector<HTMLAnchorElement>("[data-kitchen-link]");
  if (!link) {
    // A streamed page can expose the radios before the link has reached the browser.
    document.addEventListener("DOMContentLoaded", () => {
      if (choice.getAttribute("aria-checked") === "true") choice.click();
    }, { once: true });
    return;
  }
  link.href = `/kitchen/?robot=${encodeURIComponent(body.id)}`;
  link.setAttribute("aria-label", `Try in kitchen with ${body.name}`);
  root.querySelector("[data-no]")!.textContent = `Body ${index + 1} of ${buttons.length}`;
  root.querySelector("[data-name]")!.textContent = body.name;
  root.querySelector("[data-layout]")!.textContent = body.layout;
  root.querySelector("[data-tests]")!.textContent = body.tests;
  root.querySelector("[data-dof]")!.textContent = String(body.dof);
  root.querySelector("[data-sym]")!.textContent = body.symmetry;
  root.dispatchEvent(new Event("stage-selection"));
}

document.addEventListener("click", selectBody);
document.addEventListener("keydown", selectBody);
