# Sprint 20 — nitrogen substrates

**Status:** locked for oracle
**Depends on:** S19.2 (`55a34c4`).

Nitrogen is one element that can be drawn from and returned to named substrates. No magic flag. All rates below are in the same units as the existing soil nitrogen pool (starts at 50).

## Numbers

- Litter return fraction of daily nitrogen spend, same day, to the tile soil pool:
  - herb: 0.80
  - tree: 0.30
  - shrub: 0.50
- Deposition: 0.005 per tile per day, added to the soil nitrogen pool. (No liquid nitrogen pool this sprint.)
- Air N2 pool: world pool, starts at 10000. Effectively unlimited for these tests.
- Fixation: catalog column `n_fix_rate` (per day at height_frac = 1). Plant draws that amount × height_frac from the air N2 pool and deposits it into the tile soil pool. Rate is zero if the plant is dead or its water or energy store is empty.
- Clover (`trifolium_pratense`): `n_fix_rate` = 0.15. All other current rows: 0.
- Nitrogen need substrates: soil only for every plant this sprint. Fixation is a separate flux, not a second draw path for the plant's own store.

## Design

A plant nitrogen need lists the substrates it can draw from. Default is soil only.

- Litter return: fraction above of each plant's daily nitrogen spend returns to the tile soil pool the same day.
- Deposition: 0.005 to the soil pool per tile per day.
- Fixation flux: catalog `n_fix_rate` × height_frac, drawn from air N2, deposited to soil. Gated by living water and energy stores.
- Death still returns the plant's nitrogen remainder to the soil pool.

Cattail stays rate 0. Add `trifolium_pratense` (red clover) with rate 0.15.

## Tests

- `d20_soil_only_starves` — pine on a tile with empty soil nitrogen and full air N2 dies when its store empties. Air presence does not save it.
- `d20_clover_holds_pool` — same tile with clover: soil pool does not fall (fixation deposits at least as much as the clover's own spend after litter).
- `d20_herb_litter_slower` — herb tile loses soil nitrogen slower than a tree tile with the same daily spend.
- `d20_deposition_too_small` — deposition of 0.005 alone cannot keep a high-fertility monoculture (spend 0.10) alive.
- Prior suite green. No renames. `d19_nitrogen_returns` still holds (uptake lowers pool; death returns remainder).

## Non-goals

Global atmosphere mixing. Partial pressures. Animals. Phosphorus. Liquid nitrogen pool. Measured per-species fixation rates beyond the one clover row.
