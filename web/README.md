# FrankenRobotics.com

The marketing site for FrankenRobotics, plus a reader for the plan in `../COMPREHENSIVE_PLAN_FOR_FRANKEN_ROBOTICS.md`. The home page shows what the lab does in six chapters with interactive figures. The reader at `/plan/` holds every section and appendix, cross-linked and searchable.

The home page sells the project: it says what FrankenRobotics does, in plain words, and that it is in design. Caveats, open questions and the evidence behind each number belong in the plan. Each figure opens with one line saying what to do with it and a tag, "Interactive" or "Worked example".

## Build and preview

Run these commands in `web/` with Bun installed.

```sh
bun install --frozen-lockfile
bun run dev
```

`bun run build` reads the plan, writes static pages to `out/`, indexes them with Pagefind, and then checks every internal link, the share cards, search coverage and the Markdown download. Pages can be read with JavaScript disabled. The story and construction catalogues are extracted from §7 and §10 while building, and the build stops if either section changes shape.

`bun run test` type-checks and runs the unit tests of the figures. With Google Chrome installed and a preview running, `bun run smoke` mounts every figure and exercises the controls, the palette, search, the share cards and the phone layout. Supply a URL to check a deployment.

## Run the kitchen with BADAS

From the repository root, build the site and launch the local camera worker on an Apple Silicon Mac.

```sh
bun run --cwd web build
tools/kitchen_demo/run_demo.sh --web-kitchen --wm-mode nexar-hf --robot optimus
```

The launcher opens the kitchen in a browser. Choose a body in **Robot catalog**, click **Add to kitchen**, then use **Inspect** for a close view or **Eye POV** to ride its camera. Clicking another robot switches the input camera and starts a fresh clip. The same selection controls the eye monitor, model display and actuator telemetry.

Optimus is a named humanoid alongside the 18 robot classes. Its Gen 2 reconstruction has two head-mounted lenses and 11 moving joints in each hand. Link masses, joint assignments and the 63 kg total are simulation parameters. The shape and visible motion are based on [Tesla’s Gen 2 demonstration](https://www.youtube.com/watch?v=cpraXaw7dyc) and [Tesla’s scale figure](https://shop.tesla.com/product/tesla-bot-action-figure).

The worker uses the BADAS 3.0 checkpoint `empiricearth/badas-3.0@3.10.0`. Set `BADAS3_MODEL` to its local directory and `BADAS3_PYTHON` to the MPS-capable Python environment if they differ from the defaults in `tools/kitchen_demo/badas_pipe.mjs`. A static site preview uses the browser vision heuristic. The **BADAS 3.0 · checkpoint** panel appears when the local model connects.

Each prediction consumes 16 onboard RGB frames at 8 Hz of simulation time. Physics and capture continue during inference. When inference falls behind, the worker retains the newest complete clip for its next prediction. The model display shows the six trajectory modes, their selected mode’s probability and the RMS of 16 groups of pooled channels. **Applied** identifies the model’s input frame and the first control tick that used its result. The road-trained checkpoint’s risk and desired speed are model outputs. The kitchen controller applies its own speed and contact limits.

With the launcher running, `node tools/kitchen_demo/verify_weighted_camera.mjs --robot humanoid` exercises two consecutive clips in Chrome, including camera switching and control.

## Layout

| Path | Holds |
| --- | --- |
| `src/plan.ts`, `src/reader.ts` | The plan parsed into pages, and the reader around them |
| `src/home.ts`, `src/chapters/` | The home page, rendered to HTML |
| `src/figures/` | One module per figure, each with a `mount(root)` and its arithmetic exported for tests |
| `src/client/home.ts` | Loads a figure when it nears the screen |
| `src/catalogue.ts` | Stories and constructions, read from the plan |
| `src/stills.ts` | The hero posters and the share cards |
| `static/` | Stylesheets, the script every page shares, and the icon |

## Share cards

`media/share/` holds a 1200 × 630 card for every page and a 1200 × 600 version of the home card. They are photographed in Chrome from the site's own figures:

```sh
bun run build
bun run stills          # what is missing or whose text has changed
bun run stills --all    # everything, after a figure has changed
```

Their URLs carry a content hash. They point at frankenrobotics.com unless `SITE_ORIGIN` names another host when the site is built, which a deployment on another host needs for its previews to load.

## Publish

`bun run deploy` rebuilds the site and publishes it to the Cloudflare Worker configured in `wrangler.jsonc`, which serves frankenrobotics.com and redirects www to it.

The Vercel deployment at frankenrobotics.vercel.app is a prebuilt upload. Build with `SITE_ORIGIN=https://frankenrobotics.vercel.app`, then run `bun run vercel-output <directory>` to write the Build Output API layout and `vercel deploy --prebuilt --prod` in that directory once it is linked to the project.
