+++
rows = ["KA-663"]
carrier = "BD-274, N26a-17, N26a-18, N26a-34"
+++

# KA-663: Delta-Debugging Reference Traces and Pair-Check Bound (§26.7, §26.14)

- **Owner gate:** `GATE-NEMESIS-03` | **Due:** `M3` | **Tier · site:** `G1 · referee` | **Label:** `DESIGN`
- **Reference script:** `docs/derivations/nemesis/dd_reference.py` (independent of `frob-nemesis`).
- **Proof obligation cross-reference:** 1-minimality and termination proof belong to `docs/derivations/nemesis/po-nemesis-01-one-minimal.md` (`PO-NEMESIS-01`, owned by `N26b-16`).

## 1. Exact Reference Trace Counts (Planted Causes of Size 1, 2, 3)

For $n \in \{8, 16, 32\}$ edits indexed $1, \dots, n$, Zeller's `ddmin` (splitting into $n_{\text{parts}}$ contiguous chunks of size $\lfloor k/n_{\text{parts}}\rfloor$ followed by $\lceil k/n_{\text{parts}}\rceil$, testing chunks before complements, memoizing every subset) recovers each planted cause exactly with the following distinct-test counts:

| $n$ | Planted $\{2\}$ | Planted $\{2, n - 1\}$ | Planted $\{1, n/2, n\}$ |
|---:|---:|---:|---:|
| 8 | 4 | 16 | 26 |
| 16 | 5 | 23 | 41 |
| 32 | 6 | 30 | 56 |

## 2. Order-Dependence Control (`CX-288`, `N26a-18:nemesis-shrink-skip-pair-check`)

Let the edit list be ordered `(a, c, d, e, b)` with failure predicate:
$$\text{fails}(S) \iff \{a, b\} \subseteq S \;\lor\; \{c, d, e\} \subseteq S.$$

1. **Plain `ddmin`** queries exactly **15** distinct subsets in order:
   `ac, deb, a, c, d, eb, cdeb, ceb, cd, e, b, cdb, cde, de, ce`
   and terminates at the 1-minimal 3-edit set `{c, d, e}` (not globally minimum, because `{a, b}` fails with 2 edits).
2. **One- and two-edit subset check** scans all $\binom{5}{1} = 5$ singletons (all 5 already cached) and all $\binom{5}{2} = 10$ pairs (5 already cached: `ac, cd, ce, de, eb`; 5 new queries: `ad, ae, ab, cb, db`), bringing the total to $15 + 5 = 20$ distinct tests and recovering the minimum 2-edit cause `{a, b}`.
3. **Worst-case pair-check budget for $n = 12$ edits:**
   $$\binom{12}{1} + \binom{12}{2} = 12 + \frac{12 \times 11}{2} = 12 + 66 = 78 \text{ distinct tests.}$$

## 3. Pinned Output of `dd_reference.py`

```text
n=8: counts=[4, 16, 26]
n=16: counts=[5, 23, 41]
n=32: counts=[6, 30, 56]
order-dep-ddmin: result=cde distinct=15 trace=ac,deb,a,c,d,eb,cdeb,ceb,cd,e,b,cdb,cde,de,ce
order-dep-pair-check: result=ab distinct=20
pair-check-bound-n12: 78
```
