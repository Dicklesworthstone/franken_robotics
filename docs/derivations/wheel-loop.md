+++
pilot = "PILOT-PT-17"

[[row]]
id = "KA-035"
tests = ["ka_doctrine::ka035_values_recorded (N09-KA)"]
carrier = "N09-KA, N38a-11"
+++

# Sampled wheel loop (KA-035)

The 75 mm wheel has reflected inertia `J = 0.00107890625 kg·m²`, viscous shaft damping
`b = 0.002 N·m·s/rad`, torque constant `k = 0.2 N·m/A`, inductance `L = 0.010 H` and
winding resistance `R = 1 Ω`. Hold `u = −Kω·ω(0)` for `T = 0.010 s` with `Kω = 2`.
For inner gain `Ki = 4 Ω`, reference-current feed-forward gives `a = (Ki+R)/L`,
while measured-current feed-forward gives `a = Ki/L`. The claim must specify the law.

Integrate `i' = a(u − i)` and `ω' = −cω + (k/J)i` with `c = b/J`. Write
`A = exp(−aT)`, `C = exp(−cT)`, `D = (C−A)/(a−c)` and `E = (1−C)/c − D`.
In the basis (speed, current), one held tick maps the state by

```text
[ C − (k/J)Kω E    (k/J) D ]
[ −Kω(1−A)         A       ]
```

The maximum modulus of the two eigenvalues is 1.4820 for reference current and 0.9207
for measured current. The four-decimal error budget is ±0.00005. The chapter's 1.48
and 0.92 allow ±0.005. Replacing the winding by instantaneous current would give
`|C − (k/b)Kω(1−C)| = 2.6917` for both laws and lose the stability change.
The G1 host check also advances both basis vectors through twenty 0.5 ms actuator steps.
The pilot records exactly 24 changed labels out of 156. N38a-11 owns that sweep and rerun.
