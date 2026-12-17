"""Python parity reference for the authoritative seven-force Rust V1 engine.

This mirrors only the pure decision calculation. It does not ingest market data,
normalize observations, size positions, authorize orders, or execute trades.
"""
from __future__ import annotations

import math

FEATURE_NAMES = (
    "order_flow_imbalance",
    "liquidity_imbalance",
    "volatility",
    "funding_pressure",
    "open_interest_change",
    "liquidation_pressure",
    "basis",
)
DIRECTIONAL_WEIGHTS = (0.30, 0.18, 0.0, -0.10, 0.0, 0.12, -0.08)


def _softmax(values: list[float]) -> list[float]:
    peak = max(values)
    exps = [math.exp(value - peak) for value in values]
    total = sum(exps)
    if not math.isfinite(total) or total <= 0.0:
        return [1.0 / len(values)] * len(values)
    return [value / total for value in exps]


def decide(input_value: dict, config: dict, has_open_position: bool, *, use_attention: bool = True) -> dict:
    raw = [
        input_value["ofi"],
        input_value["liquidity"],
        input_value["volatility"],
        input_value["funding"],
        input_value["open_interest_change"],
        input_value["liquidation_pressure"],
        input_value["basis"],
    ]
    spread = input_value.get("spread_bps")
    spread_age = input_value.get("spread_age_ms")
    if any(not math.isfinite(value) for value in raw):
        raise ValueError("all observations must be finite")
    if spread is not None and (not math.isfinite(spread) or spread < 0.0):
        raise ValueError("spread must be finite and non-negative")
    if spread_age is not None and spread_age < 0:
        raise ValueError("spread age must be non-negative")

    threshold = config["signal_threshold"]
    input_clip = config["input_clip"]
    score_clip = config["score_clip"]
    top_k = config["top_k"]
    min_alignment = config["min_alignment"]
    max_angle = config["max_angle_radians"]
    volatility_dampener = config["volatility_dampener"]
    interaction_coefficient = config["interaction_coefficient"]
    max_spread = config["max_spread_bps"]
    max_spread_age = config["max_spread_age_ms"]
    if (
        not all(math.isfinite(value) for value in (
            threshold, input_clip, score_clip, min_alignment, max_angle,
            volatility_dampener, interaction_coefficient, max_spread,
        ))
        or max_spread_age <= 0
        or threshold <= 0.0
        or input_clip <= 0.0
        or score_clip <= 0.0
        or score_clip > 1.0
        or not 1 <= top_k <= 7
        or not -1.0 <= min_alignment <= 1.0
        or not 0.0 <= max_angle <= math.pi
        or volatility_dampener < 0.0
        or abs(interaction_coefficient) > 0.25
        or max_spread <= 0.0
    ):
        raise ValueError("invalid engine configuration")

    clipped = [max(-input_clip, min(input_clip, value)) for value in raw]
    attention: list[list[float]] = []
    attended: list[float] = []
    if use_attention:
        for row in range(7):
            weights = _softmax([clipped[row] * clipped[column] for column in range(7)])
            attention.append(weights)
            attended.append(clipped[row] + sum(
                weights[column] * clipped[column] for column in range(7)
            ))
    else:
        attended = list(clipped)

    rank = sorted(enumerate(attended), key=lambda item: (-abs(item[1]), item[0]))
    selected = [False] * 7
    for index, magnitude in rank[:top_k]:
        if magnitude != 0.0:
            selected[index] = True
    attended = [value if selected[index] else 0.0 for index, value in enumerate(attended)]
    active_force_count = sum(selected)

    attended_before_interaction = list(attended)
    interaction = max(-0.25, min(
        0.25,
        interaction_coefficient * attended[0] * abs(attended[4]),
    ))
    attended[0] += interaction / DIRECTIONAL_WEIGHTS[0]
    pressure_blades = [
        attended_before_interaction[index] * DIRECTIONAL_WEIGHTS[index]
        for index in range(7)
    ]
    pulse = [
        sum(max(value, 0.0) for value in pressure_blades) + max(interaction, 0.0),
        sum(max(-value, 0.0) for value in pressure_blades) + max(-interaction, 0.0),
    ]
    directional = sum(pressure_blades) + interaction
    dampener = 1.0 / (1.0 + abs(attended[2]) * volatility_dampener)
    score = max(-score_clip, min(score_clip, directional * dampener))

    observed_norm = math.sqrt(sum(value * value for value in attended))
    template_norm = math.sqrt(sum(value * value for value in DIRECTIONAL_WEIGHTS))
    dot = sum(attended[index] * DIRECTIONAL_WEIGHTS[index] for index in range(7))
    alignment = 0.0 if observed_norm <= float.fromhex("0x1.0000000000000p-52") else max(
        -1.0, min(1.0, dot / (observed_norm * template_norm))
    )
    angle = math.acos(alignment)
    spread_within_limit = spread is not None and spread <= max_spread
    spread_fresh = spread_age is not None and spread_age <= max_spread_age
    alignment_passed = abs(alignment) >= min_alignment
    magnitude_passed = abs(score) >= threshold
    angle_passed = (
        angle <= max_angle if score >= 0.0
        else (math.pi - angle) <= max_angle
    )

    if not (spread_within_limit and spread_fresh):
        decision = "WAIT"
    elif magnitude_passed and alignment_passed and angle_passed and score > 0.0:
        decision = "BUY"
    elif magnitude_passed and alignment_passed and angle_passed and score < 0.0:
        decision = "SELL"
    elif has_open_position:
        decision = "CLOSE"
    else:
        decision = "WAIT"

    return {
        "decision": decision,
        "action": decision.lower(),
        "score": score,
        "alignment": alignment,
        "angle_radians": angle,
        "active_force_count": active_force_count,
        "attention": attention,
        "attended_features": attended,
        "pulse": pulse,
        "decision_vector": [max(score, 0.0), max(-score, 0.0)],
        "magnitude": abs(score),
        "interaction_contribution": interaction,
    }
