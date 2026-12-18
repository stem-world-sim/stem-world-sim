# Sprint 21 — critic page

**Status:** locked for oracle
**Depends on:** S20 (`6fb1e00`).

UI only. No kernel changes. The page remains one tile. Its text is the template for later multi-tile click-to-inspect.

## Play timer

While playing, advance K ticks only when 500 ms of real time have elapsed since the last advance. Pointer down, drag, scroll, or any other input must not accelerate ticks. The timer is independent of egui's repaint rate.

## Plain words

Replace these symbols in all displayed text and the Key:
- θ → water
- θ_fc → field cap
- h_frac → height frac
- A → crowd
- over → overcrowded

Any other Greek or single-letter symbol gets a short plain word.

## Grouped selectable stats

All state text is ordinary selectable, copyable labels.

- Tile: pond depth; each soil layer as "layer N: water X / field cap Y"; soil pools (nitrogen and any others); dissolved pools if present.
- Plants: each plant in its own group — name, height, height frac, layer, crowd, overcrowded count, light, stores, conditions, reason.
- Events: elapsed-day stamps, newest first.

## Tests

No new acceptance tests required. Prior suite stays green. Rebuild and replace the critic release asset after merge.

## Non-goals

Multi-tile view. Kernel changes. New plant data.
