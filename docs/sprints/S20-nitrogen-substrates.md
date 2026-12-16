# Sprint 20 — nitrogen substrates

**Status:** locked for oracle
**Depends on:** S19.2 (`55a34c4`).

Nitrogen is one element that can be drawn from and returned to named substrates. No magic flag.

## Design

A plant nitrogen need lists the substrates it can draw from. Default is soil only.

- Litter return: a fraction of each plant's daily nitrogen spend returns to the tile soil pool the same day. Herbs return more than trees (wood locks nitrogen longer).
- Deposition: a small named rate added to the liquid (or air) pool per tile per day.
- Fixation flux: a plant with a catalog fixation rate draws N from the air N2 pool and deposits it into the soil pool. Rate scales with height_frac and is zero if the plant is dead or its water or energy store is empty. This is the physical path (plant or its bacteria take N2 from air and put plant-available N in soil).
- Death still returns the plant's nitrogen remainder to the soil pool.

Cattail stays rate 0. Add one real fixer to the catalog (e.g. Trifolium pratense) with a realistic rate scaled to existing soil-pool units so one mature plant roughly balances a few moderate spenders. All other current rows get rate 0.

## Tests

- `d20_soil_only_starves` — pine on a tile with empty soil nitrogen and full air N2 dies when its store empties. Air presence does not save it.
- `d20_clover_holds_pool` — same tile with clover: soil pool does not fall (fixation deposits at least as much as spend + litter).
- `d20_herb_litter_slower` — herb tile loses soil nitrogen slower than a tree tile with the same daily spend.
- `d20_deposition_too_small` — deposition alone cannot keep a high-fertility monoculture alive.
- Prior suite green. No renames. `d19_nitrogen_returns` still holds (uptake lowers pool; death returns remainder).

## Non-goals

Global atmosphere mixing. Partial pressures. Animals. Phosphorus. Measured per-species fixation rates beyond one catalog row.
