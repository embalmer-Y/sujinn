# R0 price tables

`run` writes `amount_micros` using a `PriceTable` JSON file. It refuses to start
if the table has no entry for the selected `--provider` / `--model`.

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

When a schedule is present, `ModelPrice.time_of_day` must be `"peak"` or
`"off_peak"`. `PriceTable::cost()` selects the row using the current UTC time
converted by `utc_offset_minutes`; `cost_at()` is deterministic for tests and
reports. A row without `time_of_day` is a fallback. Historical costs stay fixed
in each run/event record and are not recomputed when the table changes.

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
