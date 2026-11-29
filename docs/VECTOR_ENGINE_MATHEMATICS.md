# V1 seven-force vector engine: Attend, pressure blades and Pulse

Authority: `backend/rust-axum/crates/qoin-vector-engine`. This document describes the implemented deterministic research signal. It does not authorize an order, size capital, or claim profitability.

## Inputs and ordering

The engine consumes seven causally normalized coordinates in fixed order:

1. Order-flow imbalance
2. Liquidity imbalance
3. Volatility
4. Funding pressure
5. Open-interest change
6. Liquidation pressure
7. Basis

All input values and configuration coefficients must be finite. The caller is responsible for past-only normalization. Missing or stale spread data produces an abstention.

## Attend

For configured clip (c>0), each coordinate is clipped:

\[
z_i=\operatorname{clip}(x_i,-c,c).
\]

The row-wise Attend matrix is a stable softmax of pairwise coordinate products:

\[
A_{ij}=\frac{\exp(z_i z_j-m_i)}{\sum_{k=1}^{7}\exp(z_i z_k-m_i)},
\qquad m_i=\max_k(z_i z_k).
\]

Attended coordinates are:

\[
h_i=z_i+\sum_{j=1}^{7}A_{ij}z_j.
\]

A deterministic top-(k) selection retains the largest (|h_i|), breaking ties by fixed feature index. Unselected coordinates are zeroed. The serialized `attend` field is an explicit alias of `attention`; both expose the same row-normalized matrix.

## Pressure blades and interaction

The fixed directional template is:

\[
w=[0.30,0.18,0,-0.10,0,0.12,-0.08].
\]

Each feature contributes one signed pressure blade:

\[
B_i=w_i h_i.
\]

The OFI/open-interest interaction is calculated separately from the post-selection Attend coordinates:

\[
I=\operatorname{clip}(\gamma h_{\mathrm{ofi}}|h_{\mathrm{openInterest}}|,-0.25,0.25),
\]

where (|\gamma|\leq0.25). The interaction is converted into an OFI-equivalent adjustment for the effective vector used by score, alignment and angle gates. For attribution, the original (h_i) values are retained: the OFI blade remains (w_{\mathrm{ofi}}h_{\mathrm{ofi}}), and (I) is recorded once as a separate interaction contribution. It is not folded into the blade and counted a second time.

## Pulse

Pulse is the positive/negative decomposition of the signed pressure blades and the separate interaction:

\[
P_{+}=\sum_i\max(B_i,0)+\max(I,0),
\]

\[
P_{-}=\sum_i\max(-B_i,0)+\max(-I,0).
\]

The serialized `pulse` field is `[P_+, P_-]`, before volatility damping and score clipping. Therefore (P_+-P_- = \sum_i B_i+I), subject only to floating-point tolerance.

`FeatureTrace.directional_contribution` contains (B_i); `FeatureTrace.interaction_contribution` contains (I) on the OFI row only. `FeatureTrace.attended_value` is the pre-interaction (h_i). `Signal.attended_features` is the effective vector after the interaction adjustment.

## Score and decision gates

The volatility dampener is:

\[
D=\frac{1}{1+\lambda|h_{\mathrm{volatility}}|},\qquad \lambda\geq0.
\]

The signed score is:

\[
s=\operatorname{clip}\left((P_+-P_-)D,-s_{\max},s_{\max}\right).
\]

The decision also requires configured magnitude, directional alignment, angular, spread-width and spread-freshness gates. Missing, stale or too-wide spread data always produces `WAIT`. If a position is already open and the candidate does not pass entry gates, the engine may return `CLOSE`; it does not submit an order.

The serialized `decision_vector` is the positive/negative decomposition of the dampened, clipped score. It is not the same quantity as Pulse. Independent account, portfolio and execution risk controls remain mandatory downstream.

## Verification

The vector-engine test suite checks Attend row normalization, deterministic feature selection, numerical validation, decision gates, and the identity between Pulse net pressure and the separately attributed pressure-blade plus interaction ledger. The paper-session fixture also initializes the new diagnostics explicitly.
