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

## Build causal ablation samples

After downloading archives and recording synchronized depth, build timestamp-aligned
samples for a 15-minute target with a one-minute execution delay:

```bash
python -m research.binance_feature_builder \
  --archive-root data/binance_um \
  --depth-root data/binance_um_live \
  --symbol BTCUSDT \
  --horizon-minutes 15 \
  --execution-delay-minutes 1 \
  --output data/qoin_samples.jsonl
```

The builder uses only depth updates and funding records timestamped at or before
each completed one-minute bar. It computes an EWMA volatility feature from past
closes, log trade-count intensity, a rolling mean of synchronized best-quote OFI,
and an as-of spread. If a force-order file exists, it also counts distinct liquidation
order IDs in the trailing feature window and records the latest liquidated side. The
target return begins at a later bar open after the
configured execution delay and ends at the horizon close. It records decision
timestamps and forward-label horizon metadata in each sample. The builder rejects
missing one-minute candles rather than silently changing the target horizon. Missing/stale spread remains missing, so the model's
abstention gate is not bypassed. Liquidation pressure remains zero until a
force-order stream is recorded; open-interest history is downloaded but is not
silently injected into a model that does not currently consume it.

Run the recorded-data ablation directly on the generated JSONL:

```bash
python -m research.feature_ablation \
  --input data/qoin_samples.jsonl \\
  --cost-bps 14 \\
  --output data/qoin_real_ablation_report.json
```

The report evaluates all 64 masks, paired attention/no-attention, leave-one-out
importance, pairwise interactions, permutation controls and purged/embargoed
walk-forward selection, and fixed-signal cost stress at 1.0x, 1.5x and 2.0x
round-trip costs against both the full model and OFI-only baseline. The sample metadata carries target horizon and execution
delay; the evaluator rejects purge/embargo gaps shorter than their combined span.
The deflated-Sharpe calculation samples non-overlapping out-of-sample observations
at that label-span interval, avoiding the false precision of overlapping 15-minute returns.
Do not mix symbols or randomly shuffle timestamps before walk-forward evaluation.

## Capture synchronized L2 depth prospectively

Install the optional research WebSocket dependency:

```bash
python -m pip install -r research-requirements.txt
```

Then, from the `backend` directory, capture two USD-M books for one hour:

```bash
python -m research.binance_depth_recorder \
  --symbols BTCUSDT ETHUSDT \
  --minutes 60 \
  --speed 100 \
  --output data/binance_um_live
```

The recorder runs both the USD-M depth-diff stream and the symbol force-order
snapshot stream. It opens each depth stream before fetching a REST snapshot, buffers
incoming updates, validates the first event against the snapshot update ID, and
requires each subsequent event's `pu` to match the previous final update ID.
A sequence gap invalidates the local book and triggers a fresh snapshot. Each
synchronized depth record includes the raw delta and top-10 spread/depth metrics.
Sequence gaps, resync snapshots, and reconnect errors are retained in JSONL for
audit; downstream research must use only records marked `book_synced: true`. Force-order
messages are one-second liquidation snapshots, not a guaranteed exhaustive tape; the
builder deduplicates by order ID within each as-of window.

Keep this recorder running on a stable machine for multiple weeks to accumulate
prospective order-book history. It cannot recreate historical depth before capture
began.

## Run the synthetic ablation harness

From the `backend` directory, the full 12-seed / 4,000-step synthetic runs are:

```bash
python -m research.feature_ablation --seeds 12 --steps 4000 --edge 0.0 --output feature_ablation_null.json
python -m research.feature_ablation --seeds 12 --steps 4000 --edge 1.0 --output feature_ablation_positive.json
```

CI runs a smaller smoke grid for fast feedback. The full grid evaluates all 64
feature subsets, pairwise interactions, six permutation controls, leave-one-out
feature importance, single-feature baselines, paired attention/no-attention runs, and
purged/embargoed walk-forward feature selection.

## Next research step

Load the downloaded trades, klines, funding and open-interest records into a
strictly timestamp-ordered event dataset. Build features using only information
available at each decision timestamp, align future returns after a configurable
execution delay, then run the same 64-subset ablation with chronological
walk-forward folds, purge and embargo. Keep the order-book feature family disabled
until synchronized historical depth exists.
