# R0 price tables

`run` writes `amount_micros` using a `PriceTable` JSON file. It refuses to start
if the table has no entry for the selected `--provider` / `--model`.

> 2026-12-29 update: R0.1's primary budget is total tokens
> (`budget_tokens`); cache hit rate is reported separately. Price/cost is a
> secondary diagnostic, and peak/off-peak money-budget calibration is no longer
> required. The dual-budget fields below remain supported for R0 compatibility
> and cost reporting but are not the R0.1 decision metric.

`dev-zero.json` is **mock/smoke only** with all zero prices. Do not use it for
cost or CPS conclusions. For a real R0 run, freeze a real price table with:

- version id, currency (CNY), effective date, provider/model/model version;
- input_uncached, cache_read, cache_write, output and reasoning rates in
  micros per 1M tokens;
- time-of-day/service-tier rules if applicable.

`PriceTable.schedule` (optional) defines peak windows:

```json
"schedule": {
  "utc_offset_minutes": 480,
  "weekdays": [1, 2, 3, 4, 5],
  "peak_windows": [
    {"start": "09:00", "end": "12:00"},
    {"start": "14:00", "end": "18:00"}
  ],
  "holidays": []
}
```

When a schedule is present, the `"peak"`/`"off_peak"` rows are used by
`cost()`/`cost_at()` according to the UTC time converted by
`utc_offset_minutes`; `cost_at_unix_millis()` uses a specific gateway call
timestamp. A `time_of_day = null` row is the **fixed-base** reference:
`cost_base()` always uses it, independent of call time. Historical costs stay
fixed in each run/event record and are not recomputed when the table changes.

## Real model price used for the DeepSeek pilot

`shengsuanyun-deepseek-v4.1-flash-1214-2026-12-28.json` is frozen from:

- `GET https://router.shengsuanyun.com/api/v1/models`: off-peak/base
  `input_price=1`, `output_price=4`, `cached_price=0.02`, currency CNY per
  1M tokens; model context 1M, max output 384K.
- The model page `https://model.shengsuanyun.com/en/model/deepseek/deepseek-v4.1-flash-1214`
  lists DeepSeek base prices plus peak windows Mon–Fri 09:00–12:00 and
  14:00–18:00 Beijing time with input 2, output 8, cached 0.04 CNY per 1M
  tokens.
- The router responses observed in the pilot returned
  `provider: "Other-D-1"`; the price table assumes the router's advertised
  DeepSeek time-based schedule applies to that route. Reconcile this against
  the router bill before treating the R0 cost numbers as final.
- Holiday pricing is not listed yet (`holidays: []`); do not run a final
  baseline across Chinese legal holidays until the calendar is added.

## Dual price table for the R0.1 measurement fix

`shengsuanyun-deepseek-v4.1-flash-1214-2026-12-28-dual.json` keeps the same
peak/off-peak schedule and adds a `time_of_day = null` base row equal to the
published base rates. New `sujinn-eval run` records both:

- `cost_micros` / `cost_components`: actual-time cost, computed per gateway
  model call using that call's timestamp;
- `base_cost_micros` / `base_cost_components`: fixed-base cost, computed from
  the base row regardless of when the call ran.

When every run has a base cost, the report includes a nested `base_pricing`
report with the same arms, comparisons and budget curves. R0.1 suites may
declare a separate `base_budget_micros` per task; the base report then uses
that budget for success@B, budget curves and budget-exhausted rates. If a
legacy suite does not declare base budgets, the base report falls back to
`budget_micros` to keep old reports reproducible. `meta.json` records both
scenarios under `budgets`.

The primary R0 report remains the old `...-2026-12-28.json` artifact; the dual
table is for subsequent runs and must not rewrite historical results.
