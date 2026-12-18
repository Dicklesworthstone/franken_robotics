+++
[[row]]
id = "KA-471"
carrier = "BD-078, N20a-07, BD-189"
tests = ["frob-conformance::registry_ka_sens::sens_arithmetic", "frob-sense::schedule_400hz_30hz_hold"]
+++

# KA-471: Physics at 400 Hz and a policy at 30 Hz under hold

- **Section:** §20.4.6, §20.20
- **Owner gate:** `GATE-SENS-04`
- **Tier / sites:** `G1` · `host, referee, strict, lockstep, cuda, metal`
- **Label / due:** `DESIGN` · `M3`
- **Carrying bead(s):** BD-078, N20a-07, BD-189
- **Stated truth:** h = 1/400 s, T = 1/30 s, Q = 1,200; a step is 3 quanta and a policy period 40; nominal decisions at 0, 40, 80, 120 quanta are realized at boundaries 0, 14, 27, 40 (42, 81, 120 quanta) with lateness 0, 2, 1, 0 quanta (0, 1.67, 0.83, 0 ms); decision intervals 14, 13, 13 steps repeating every 0.1 s; exactly 600 decisions in 20 s
- **Negative control:** Every-thirteenth-step scheduling gives 616 decisions on the same half-open window (400/13 = 30.77 Hz)

## Derivation

With `h = 1/400 s` and `T = 1/30 s`, `Q = lcm(400, 30) = 1200`, step = `1200/400 = 3` quanta, policy period = `1200/30 = 40` quanta. Under `hold`, nominal `40k` rounds up to `3 * ceil(40k / 3)`: `k = 0, 1, 2, 3` yield boundaries `0, 14, 27, 40` steps (`0, 42, 81, 120` quanta), lateness `0, 2, 1, 0` quanta (`0, 2/1200 = 1/600 s ~ 1.67 ms`, `1/1200 s ~ 0.83 ms`, `0 ms`), intervals `14, 13, 13` steps repeating every `40/400 = 0.1 s`, giving `20 * 30 = 600` decisions on `[0, 20 s)`. Reconciliation note `REC-06` (`N38b-55`): every-13th-step fires at steps `0, 13, ..., 7995` of `8000`, which is `floor(7999/13) + 1 = 616` decisions (`616/600 = +2.67%` counts, `400/13 = 30.769 Hz`, `+2.56%` rate).
