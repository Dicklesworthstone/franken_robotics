# FrankenRobotics Pilot Register

Generated from `crates/frob-conformance/registry/pilots.toml` (`frob.gauntlet.pilot/1`); do not edit by hand.

**Convention 15:** A pilot's script exits 0 when its measurement was made and its record written whichever status the record carries, and non-zero only when a step could not run, a sanity assertion failed, or a negative control was not caught; the record's status, not the script's exit code, carries the verdict.

## Summary

- Pilots: 1 (Solid-required [S]: 0, Frontier [F]: 1, Moonshot [M]: 0)
- Statuses: registered=0, running=0, reproduced=0, differs=0, falsifier-holds=0, falsifier-rejected=1, inconclusive=0, withdrawn=0, void=0

## Pilots

| ID | Mechanism | Tier | Falsifier | Ceiling | Fallback | Status | Last Verdict |
|---|---|---|---|---|---|---|---|
| PILOT-SENSE-01 | exposure integration: two or four sub-instants per row with the `mixed` mask | F | over 0.05 to 3.0 m/s (12 log steps) and exposures {2, 8, 16} ms, difference in mean depth error between midpoint and 4-sample integration < sigma_z (0.005 m) and difference in masked-pixel fraction < static baseline sampling variation (0.002206) | none on speed (changes what a perception policy must tolerate) | midpoint sampling [KILL-EXPOSURE] | falsifier-rejected | falsifier-rejected (host) |
