# R0 price tables

`run` writes `amount_micros` using a `PriceTable` JSON file. It refuses to start
if the table has no entry for the selected `--provider` / `--model`.

`dev-zero.json` is **mock/smoke only** with all zero prices. Do not use it for
cost or CPS conclusions. For a real R0 run, freeze a real price table with:

- version id, currency (CNY), effective date, provider/model/model version;
- input_uncached, cache_read, cache_write, output and reasoning rates in
  micros per 1M tokens;
- time-of-day/service-tier rules if applicable.
