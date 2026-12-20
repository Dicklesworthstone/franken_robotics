+++
rows = ["KA-568"]
tests = ["frob-conformance::compendium_d7::d7_energy_budget_tray_cart", "frob-conformance::compendium_d7::d7_energy_budget_cutoff_limits"]
pending = "N22b-11"
carrier = "N22b-09, N22b-10, N22b-11, N22b-12, N22b-13, N22bx-01, N22b-18, BD-337"
+++

# Reflex Known Answer `KA-568` (`reflex-ka-568-energy-drop-stop`)

- **Section:** §22.11, §22.16
- **Owner gate:** GATE-SHIELD-01
- **Tier / sites:** `G1` · host, auditor
- **Due:** `M4`
- **Carrying beads:** N22b-09, N22b-10, N22b-11, N22b-12, N22b-13, N22bx-01, N22b-18, BD-337

## Case and Truth

- **Case:** Energy drop-stop card: 8 kg effective mass at 0.4 m/s, 20 W drive for 25 ms cutoff, 8% slope over 40 mm, 0.10 J spring, 50 N absorber over 40 mm (outward-rounding note: 8*9.81*0.040*0.08 = 0.25114 J printed 0.25 J)
- **Truth:** T_ub = 0.64 J, drive 0.50 J, gravity 0.25 J (0.25114 J outward), spring 0.10 J, total 1.49 J <= 2.00 J; max cutoff delay 50.5 ms (45.5 ms with 0.10 J reserve)
- **Negative control:** Payload-only budget omits 50 kg reflected mass; budget with planted unlisted spring is refused with FROB-REF-451 (N22b-09..13, N22bx-01, N22b-18, BD-337)

## Derivation

Exact decimal components: $T_{\text{ub}} = \frac{1}{2}(8)(0.4)^2 = 0.64\,\text{J}$; drive $20 \times 0.025 = 0.50\,\text{J}$; gravity $8 \times 9.81 \times 0.040 \times 0.08 = 0.251136\,\text{J}$ (printed $0.25\,\text{J}$ — **outward-rounding note:** as an upper-bound energy card, owning beads must round outward to $\ge 0.25114\,\text{J}$, while this row retains the printed digits $0.25\,\text{J}$ and total $0.64 + 0.50 + 0.25 + 0.10 = 1.49\,\text{J} \le 2.00\,\text{J}$); max cutoff delay $(2.00 - 0.99)/20 = 0.0505\,\text{s} = 50.5\,\text{ms}$, or $(2.00 - 1.09)/20 = 45.5\,\text{ms}$ with $0.10\,\text{J}$ reserve.
