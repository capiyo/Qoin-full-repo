# Adaptive engine readiness report

No evaluation results are recorded in this template. Every result field is intentionally empty until the user runs the replay harness against an immutable dataset and records the command, configuration, and output.

## Run identity

- Commit SHA:
- Dataset manifest/version:
- Venue:
- Instrument:
- Event-time range:
- Timezone:
- Event ordering:
- Replay command:
- Replay script commit:
- Replay environment:
- Configuration hash:
- Total configurations tried:
- Walk-forward folds:
- Fresh-reset vs carry-over comparison:
- Frozen configuration timestamp:
- Train window:
- Validation window:
- Embargo/purge interval:
- Out-of-sample test window:

## Replay realism

| Cost/market mechanic | Configuration | Evidence / result |
|---|---|---|
| Fees | | |
| Spread | | |
| Slippage | | |
| Funding settlements | | |
| Partial fills / participation | | |
| Market impact | | |
| Order latency | | |
| +50% transaction-cost stress (fees, slippage, impact, funding outflows; fills held fixed) | | |

## Baselines and candidate

| Model | Trades | Net return | Expectancy | Profit factor | Sharpe | Sortino | Max drawdown | Time under water |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| No-trade | | | | | | | | |
| Buy-and-hold | | | | | | | | |
| One-variable order-flow rule | | | | | | | | |
| Simple linear OFI/liquidity baseline | | | | | | | | |
| V1 seven-force engine | | | | | | | | |
| V2 shadow, learned influence 0% | | | | | | | | |
| V2 candidate, learned influence 20% | | | | | | | | |

## Ablations

| Ablation | Configurations tried | OOS result | Confidence interval | Notes |
|---|---:|---|---|---|
| No pairwise interactions | | | | |
| Remove each qualified variable (one run per variable) | | | | |
| Remove volatility context | | | | |
| Remove lead/lag terms | | | | |
| Remove regime-conditioned terms | | | | |
| Fresh episode reset | | | | |
| Carry-over state | | | | |

## Statistical and calibration checks

- Total tried configurations:
- Multiple-testing correction method (selection penalty; distinguish from Deflated Sharpe):
- Number of selection configurations included in correction:
- Bootstrap method and replicates:
- Regime splits:
- Probability fields exposed (yes/no):
- Calibration method:
- Calibration sample size:
- Brier score:
- Expected calibration error:
- Reliability plot evidence:
- If no probability is exposed, record: \`not applicable — score only\`.

## Leakage and safety audit

- Future-label maturity enforced:
- Feature snapshots frozen at decision timestamp:
- Purging and embargo applied:
- No single completed trade updates weights:
- Shadow-only updates confirmed:
- Snapshot version and rollback evidence:
- Warm-up gate evidence:
- Risk-check gate evidence:
- V1 regression evidence:
- Real-money execution remained disabled:
- Broker/order/auth/risk-policy code unchanged:

## Decision

- Research reviewer:
- Review date:
- Offline walk-forward evaluation accepted:
- Learned influence explicitly approved:
- Approved configuration fingerprint:
- Residual risks:
- Decision: \`NOT REVIEWED\`
