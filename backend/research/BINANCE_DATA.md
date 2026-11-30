# Binance USD-M research data acquisition

The downloader in `research/binance_data.py` gathers reproducible public inputs for
Qoin's offline research. It does not connect to the trading engine and cannot submit
orders.

## Download

From the repository's `backend` directory:

```bash
python -m research.binance_data \
  --symbols BTCUSDT ETHUSDT \
  --start 2026-11-01 \
  --end 2026-11-29 \
  --output data/binance_um
```

The downloader obtains:

- USD-M Futures aggregate trades from Binance Public Data archives.
- USD-M Futures one-minute klines from Binance Public Data archives.
- Funding-rate history from the public `/fapi/v1/fundingRate` endpoint.
- Five-minute open-interest history from `/futures/data/openInterestHist`.

Complete calendar months use monthly archives; partial months use daily archives.
The generated `manifest.json` records row counts, source details, timestamp units,
archive hashes and data limitations. Raw downloaded data is intentionally excluded
from Git.

## Important limitations

- Binance's public open-interest history endpoint only exposes approximately the
  latest month. Older requested ranges are explicitly marked unavailable.
- This downloader does not provide historical L2 order-book snapshots. Do not
  fabricate depth, queue position, or historical fills from OHLCV. To study those
  variables, Qoin must start a prospective depth-stream recorder and synchronize
  the stream with REST snapshots before using the resulting book data.
- Aggregate trades are not full order-book updates. They can support trade-flow
  features, but they are not a substitute for L2 depth.
- Archive availability is checked at download time. A missing archive is a hard
  failure rather than a silently skipped period.
- The dataset is research input only. No result from synthetic data or downloaded
  public data is proof of live profitability.

## Run the synthetic ablation harness

From the `backend` directory, the full 12-seed / 4,000-step synthetic runs are:

```bash
python -m research.feature_ablation --seeds 12 --steps 4000 --edge 0.0 --output feature_ablation_null.json
python -m research.feature_ablation --seeds 12 --steps 4000 --edge 1.0 --output feature_ablation_positive.json
```

CI runs a smaller smoke grid for fast feedback. The full grid is deliberately
separate from CI because it evaluates all 64 feature subsets, pairwise interactions,
and six permutation controls.

## Next research step

Load the downloaded trades, klines, funding and open-interest records into a
strictly timestamp-ordered event dataset. Build features using only information
available at each decision timestamp, align future returns after a configurable
execution delay, then run the same 64-subset ablation with chronological
walk-forward folds, purge and embargo. Keep the order-book feature family disabled
until synchronized historical depth exists.
