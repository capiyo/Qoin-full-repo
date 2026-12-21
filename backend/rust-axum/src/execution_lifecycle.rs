//! Provider-neutral, deterministic order lifecycle state machine.
//!
//! This is the shared execution contract for future broker adapters. It does
//! not send orders or claim durable idempotency: adapters must persist the
//! client_order_id and processed execution IDs transactionally before enabling
//! live execution.

use std::collections::{HashMap, HashSet};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OrderStatus {
    PendingSubmit,
    Accepted,
    PartiallyFilled,
    Filled,
    CancelPending,
    Cancelled,
    Rejected,
    Failed,
}

impl OrderStatus {
    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Filled | Self::Cancelled | Self::Rejected | Self::Failed)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum BrokerEvent {
    Accepted { broker_order_id: String },
    PartialFill { execution_id: String, quantity: Decimal, price: Decimal },
    Filled { execution_id: String, quantity: Decimal, price: Decimal },
    CancelRequested,
    Cancelled,
    Rejected { reason_code: String },
    Failed { reason_code: String },
}

#[derive(Debug, Clone, PartialEq)]
pub enum LifecycleError {
    TerminalOrder,
    InvalidTransition,
    InvalidBrokerOrderId,
    InvalidExecution,
    Overfill,
    Arithmetic,
    MissingBrokerOrderId,
    MissingReason,
    InvalidFee,
    ConflictingExecutionReplay,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OrderLifecycle {
    pub client_order_id: String,
    pub broker_order_id: Option<String>,
    pub status: OrderStatus,
    pub requested_quantity: Decimal,
    pub filled_quantity: Decimal,
    pub average_fill_price: Option<Decimal>,
    #[serde(default)]
    pub total_fees: Decimal,
    #[serde(default)]
    pub fee_currency: Option<String>,
    pub last_reason_code: Option<String>,
    /// Persist with the order so replayed fills remain idempotent after restart.
    #[serde(default)]
    seen_execution_ids: HashSet<String>,
    /// Canonical payloads make an execution-ID replay with altered economics a hard error.
    /// Empty on legacy records; legacy IDs remain safely deduplicated without reinterpretation.
    #[serde(default)]
    execution_payloads: HashMap<String, String>,
}

impl OrderLifecycle {
    pub fn new(client_order_id: String, requested_quantity: Decimal) -> Result<Self, LifecycleError> {
        if client_order_id.trim().is_empty()
            || client_order_id.len() > 128
            || requested_quantity <= Decimal::ZERO
        {
            return Err(LifecycleError::InvalidExecution);
        }
        Ok(Self {
            client_order_id,
            broker_order_id: None,
            status: OrderStatus::PendingSubmit,
            requested_quantity,
            filled_quantity: Decimal::ZERO,
            average_fill_price: None,
            total_fees: Decimal::ZERO,
            fee_currency: None,
            last_reason_code: None,
            seen_execution_ids: HashSet::new(),
            execution_payloads: HashMap::new(),
        })
    }

    /// Apply one broker event. Duplicate execution IDs are harmless no-ops.
    pub fn apply(&mut self, event: BrokerEvent) -> Result<bool, LifecycleError> {
        // A terminal order may still receive a duplicate fill delivery. Let the
        // fill handler verify its immutable execution fingerprint first; it
        // rejects any genuinely new fill against the terminal state.
        // Broker cancel acknowledgements can race with executions already
        // completed at the venue. Accept a previously unseen execution after
        // cancellation so the durable ledger can reconcile the true final fill.
        if self.status.is_terminal()
            && !(self.status == OrderStatus::Cancelled
                && matches!(event, BrokerEvent::PartialFill { .. } | BrokerEvent::Filled { .. }))
            && !matches!(event, BrokerEvent::PartialFill { .. } | BrokerEvent::Filled { .. })
        {
            return Err(LifecycleError::TerminalOrder);
        }
        match event {
            BrokerEvent::Accepted { broker_order_id } => {
                if self.status != OrderStatus::PendingSubmit {
                    return Err(LifecycleError::InvalidTransition);
                }
                if broker_order_id.trim().is_empty() || broker_order_id.len() > 128 {
                    return Err(LifecycleError::InvalidBrokerOrderId);
                }
                self.broker_order_id = Some(broker_order_id);
                self.status = OrderStatus::Accepted;
            }
            BrokerEvent::PartialFill { execution_id, quantity, price } => {
                return self.apply_fill(execution_id, quantity, price, false);
            }
            BrokerEvent::Filled { execution_id, quantity, price } => {
                return self.apply_fill(execution_id, quantity, price, true);
            }
            BrokerEvent::CancelRequested => {
                if !matches!(self.status, OrderStatus::Accepted | OrderStatus::PartiallyFilled) {
                    return Err(LifecycleError::InvalidTransition);
                }
                self.status = OrderStatus::CancelPending;
            }
            BrokerEvent::Cancelled => {
                if !matches!(self.status, OrderStatus::Accepted | OrderStatus::PartiallyFilled | OrderStatus::CancelPending) {
                    return Err(LifecycleError::InvalidTransition);
                }
                self.status = OrderStatus::Cancelled;
            }
            BrokerEvent::Rejected { reason_code } => {
                if self.status != OrderStatus::PendingSubmit {
                    return Err(LifecycleError::InvalidTransition);
                }
                if reason_code.trim().is_empty() {
                    return Err(LifecycleError::MissingReason);
                }
                self.last_reason_code = Some(reason_code);
                self.status = OrderStatus::Rejected;
            }
            BrokerEvent::Failed { reason_code } => {
                if reason_code.trim().is_empty() {
                    return Err(LifecycleError::MissingReason);
                }
                self.last_reason_code = Some(reason_code);
                self.status = OrderStatus::Failed;
            }
        }
        Ok(true)
    }

    /// Apply a provider execution report while preserving fill-ID idempotency
    /// and aggregating fees in the broker account currency.
    pub fn apply_execution(
        &mut self,
        execution_id: String,
        quantity: Decimal,
        price: Decimal,
        final_fill: bool,
        fee_amount: Option<Decimal>,
        fee_currency: Option<&str>,
    ) -> Result<bool, LifecycleError> {
        let next_fees = match (fee_amount, fee_currency) {
            (Some(amount), Some(currency)) if !currency.trim().is_empty() && currency.len() <= 12 => {
                if self.fee_currency.as_deref().is_some_and(|existing| existing != currency) {
                    return Err(LifecycleError::InvalidFee);
                }
                Some((self.total_fees.checked_add(amount).ok_or(LifecycleError::Arithmetic)?, currency.to_owned()))
            }
            (None, None) => None,
            _ => return Err(LifecycleError::InvalidFee),
        };
        let base_fingerprint = format!(
            "{}|{}|{}",
            quantity.normalize(),
            price.normalize(),
            final_fill,
        );
        let fee_fingerprint = match (&next_fees, fee_amount) {
            (Some((_, currency)), Some(amount)) => format!("{}|fee:{}|currency:{}", base_fingerprint, amount.normalize(), currency),
            (None, None) => format!("{}|fee:none", base_fingerprint),
            _ => return Err(LifecycleError::InvalidFee),
        };
        if self.seen_execution_ids.contains(&execution_id) {
            return match self.execution_payloads.get(&execution_id) {
                Some(previous) if previous != &fee_fingerprint => Err(LifecycleError::ConflictingExecutionReplay),
                _ => Ok(false),
            };
        }
        let event = if final_fill {
            BrokerEvent::Filled { execution_id: execution_id.clone(), quantity, price }
        } else {
            BrokerEvent::PartialFill { execution_id: execution_id.clone(), quantity, price }
        };
        let applied = self.apply(event)?;
        if applied {
            self.execution_payloads.insert(execution_id, fee_fingerprint);
            if let Some((total, currency)) = next_fees {
                self.total_fees = total;
                self.fee_currency = Some(currency);
            }
        }
        Ok(applied)
    }

    fn apply_fill(
        &mut self,
        execution_id: String,
        quantity: Decimal,
        price: Decimal,
        final_fill: bool,
    ) -> Result<bool, LifecycleError> {
        if execution_id.trim().is_empty()
            || execution_id.len() > 128
            || quantity <= Decimal::ZERO
            || price <= Decimal::ZERO
        {
            return Err(LifecycleError::InvalidExecution);
        }
        let payload_fingerprint = format!(
            "{}|{}|{}",
            quantity.normalize(),
            price.normalize(),
            final_fill,
        );
        if self.seen_execution_ids.contains(&execution_id) {
            let matches_original_fill = self.execution_payloads.get(&execution_id)
                .is_none_or(|previous| previous == &payload_fingerprint || previous.starts_with(&format!("{}|", payload_fingerprint)));
            return if matches_original_fill {
                Ok(false)
            } else {
                Err(LifecycleError::ConflictingExecutionReplay)
            };
        }
        if !matches!(
            self.status,
            OrderStatus::Accepted | OrderStatus::PartiallyFilled | OrderStatus::CancelPending
                | OrderStatus::Cancelled | OrderStatus::Rejected | OrderStatus::Failed
        ) {
            return Err(if self.status == OrderStatus::PendingSubmit {
                LifecycleError::MissingBrokerOrderId
            } else {
                LifecycleError::InvalidTransition
            });
        }
        let next_filled = self.filled_quantity.checked_add(quantity).ok_or(LifecycleError::Arithmetic)?;
        if next_filled > self.requested_quantity {
            return Err(LifecycleError::Overfill);
        }
        // Validate the complete transition before mutating state. A malformed
        // "filled" event must not leave a partially changed in-memory order.
        if final_fill && next_filled != self.requested_quantity {
            return Err(LifecycleError::InvalidExecution);
        }
        let previous_notional = self.average_fill_price.unwrap_or(Decimal::ZERO)
            .checked_mul(self.filled_quantity).ok_or(LifecycleError::Arithmetic)?;
        let fill_notional = price.checked_mul(quantity).ok_or(LifecycleError::Arithmetic)?;
        let total_notional = previous_notional.checked_add(fill_notional).ok_or(LifecycleError::Arithmetic)?;
        self.average_fill_price = Some(total_notional.checked_div(next_filled).ok_or(LifecycleError::Arithmetic)?);
        self.filled_quantity = next_filled;
        self.seen_execution_ids.insert(execution_id.clone());
        self.execution_payloads.insert(execution_id, payload_fingerprint);
        self.status = if next_filled == self.requested_quantity {
            OrderStatus::Filled
        } else if matches!(self.status, OrderStatus::Cancelled | OrderStatus::Rejected | OrderStatus::Failed) {
            // Preserve the broker-confirmed terminal outcome for the unfilled
            // remainder while recording late-arriving venue executions.
            self.status
        } else if self.status == OrderStatus::CancelPending {
            OrderStatus::CancelPending
        } else {
            OrderStatus::PartiallyFilled
        };
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(value: &str) -> Decimal { value.parse().expect("valid test decimal") }

    fn accepted() -> OrderLifecycle {
        let mut order = OrderLifecycle::new("qoin-001".into(), d("10")).unwrap();
        order.apply(BrokerEvent::Accepted { broker_order_id: "broker-001".into() }).unwrap();
        order
    }

    #[test]
    fn tracks_partial_fills_and_weighted_average_price() {
        let mut order = accepted();
        order.apply(BrokerEvent::PartialFill { execution_id: "exec-1".into(), quantity: d("4"), price: d("100") }).unwrap();
        order.apply(BrokerEvent::Filled { execution_id: "exec-2".into(), quantity: d("6"), price: d("110") }).unwrap();
        assert_eq!(order.status, OrderStatus::Filled);
        assert_eq!(order.filled_quantity, d("10"));
        assert_eq!(order.average_fill_price, Some(d("106")));
    }

    #[test]
    fn execution_fees_are_aggregated_once_per_execution_id() {
        let mut order = accepted();
        assert!(order.apply_execution(
            "fee-fill-1".into(), d("4"), d("100"), false,
            Some(d("-0.25")), Some("USD"),
        ).unwrap());
        assert!(!order.apply_execution(
            "fee-fill-1".into(), d("4"), d("100"), false,
            Some(d("-0.25")), Some("USD"),
        ).unwrap());
        assert_eq!(order.total_fees, d("-0.25"));
        assert_eq!(order.fee_currency.as_deref(), Some("USD"));
    }

    #[test]
    fn execution_id_replay_with_changed_fee_is_rejected() {
        let mut order = accepted();
        assert!(order.apply_execution(
            "fee-conflict".into(), d("4"), d("100"), false,
            Some(d("-0.25")), Some("USD"),
        ).unwrap());
        assert_eq!(
            order.apply_execution(
                "fee-conflict".into(), d("4"), d("100"), false,
                Some(d("-0.30")), Some("USD"),
            ),
            Err(LifecycleError::ConflictingExecutionReplay)
        );
        assert_eq!(order.total_fees, d("-0.25"));
        assert_eq!(order.filled_quantity, d("4"));
    }


    #[test]
    fn duplicate_execution_id_is_a_noop() {
        let mut order = accepted();
        let event = BrokerEvent::PartialFill { execution_id: "exec-1".into(), quantity: d("4"), price: d("100") };
        assert!(order.apply(event.clone()).unwrap());
        assert!(!order.apply(event).unwrap());
        assert_eq!(order.filled_quantity, d("4"));
    }

    #[test]
    fn reused_execution_id_with_changed_economics_is_rejected() {
        let mut order = accepted();
        let original = BrokerEvent::PartialFill {
            execution_id: "exec-conflict".into(),
            quantity: d("4"),
            price: d("100"),
        };
        assert!(order.apply(original).unwrap());
        let replay = BrokerEvent::PartialFill {
            execution_id: "exec-conflict".into(),
            quantity: d("4"),
            price: d("101"),
        };
        assert_eq!(order.apply(replay), Err(LifecycleError::ConflictingExecutionReplay));
        assert_eq!(order.filled_quantity, d("4"));
        assert_eq!(order.average_fill_price, Some(d("100")));
    }

    #[test]
    fn legacy_execution_id_without_fingerprint_remains_idempotent() {
        let mut order = accepted();
        let event = BrokerEvent::PartialFill {
            execution_id: "exec-legacy".into(),
            quantity: d("2"),
            price: d("100"),
        };
        assert!(order.apply(event.clone()).unwrap());
        order.execution_payloads.remove("exec-legacy");
        let encoded = serde_json::to_vec(&order).unwrap();
        let mut restored: OrderLifecycle = serde_json::from_slice(&encoded).unwrap();
        assert!(!restored.apply(event).unwrap());
        assert_eq!(restored.filled_quantity, d("2"));
    }


    #[test]
    fn duplicate_final_fill_is_a_noop_after_order_becomes_terminal() {
        let mut order = accepted();
        let event = BrokerEvent::Filled {
            execution_id: "exec-final".into(),
            quantity: d("10"),
            price: d("100"),
        };
        assert!(order.apply(event.clone()).unwrap());
        assert_eq!(order.status, OrderStatus::Filled);
        assert!(!order.apply(event).unwrap());
        assert_eq!(order.filled_quantity, d("10"));
    }

    #[test]
    fn older_lifecycle_records_restore_with_zero_fee_totals() {
        let order = accepted();
        let mut value = serde_json::to_value(&order).expect("serialize lifecycle");
        let object = value.as_object_mut().expect("lifecycle object");
        object.remove("total_fees");
        object.remove("fee_currency");
        let restored: OrderLifecycle = serde_json::from_value(value).expect("deserialize legacy lifecycle");
        assert_eq!(restored.total_fees, Decimal::ZERO);
        assert_eq!(restored.fee_currency, None);
    }

    #[test]
    fn lifecycle_serialization_preserves_execution_deduplication_across_restart() {
        let mut order = accepted();
        let event = BrokerEvent::PartialFill {
            execution_id: "exec-durable".into(),
            quantity: d("4"),
            price: d("100"),
        };
        assert!(order.apply(event.clone()).unwrap());
        let encoded = serde_json::to_vec(&order).expect("serialize lifecycle");
        let mut restored: OrderLifecycle = serde_json::from_slice(&encoded).expect("restore lifecycle");
        assert!(!restored.apply(event).unwrap());
        assert_eq!(restored.filled_quantity, d("4"));
    }


    #[test]
    fn rejects_overfill_and_invalid_fill() {
        let mut order = accepted();
        assert_eq!(
            order.apply(BrokerEvent::PartialFill { execution_id: "exec-1".into(), quantity: d("11"), price: d("100") }),
            Err(LifecycleError::Overfill)
        );
        assert_eq!(
            order.apply(BrokerEvent::PartialFill { execution_id: "exec-2".into(), quantity: Decimal::ZERO, price: d("100") }),
            Err(LifecycleError::InvalidExecution)
        );
    }

    #[test]
    fn cancellation_preserves_partial_fill_and_is_terminal() {
        let mut order = accepted();
        order.apply(BrokerEvent::PartialFill { execution_id: "exec-1".into(), quantity: d("3"), price: d("100") }).unwrap();
        order.apply(BrokerEvent::CancelRequested).unwrap();
        order.apply(BrokerEvent::Cancelled).unwrap();
        assert_eq!(order.status, OrderStatus::Cancelled);
        assert_eq!(order.filled_quantity, d("3"));
        assert_eq!(order.apply(BrokerEvent::Failed { reason_code: "late".into() }), Err(LifecycleError::TerminalOrder));
    }

    #[test]
    fn late_fill_during_cancel_keeps_cancel_pending_unless_fully_filled() {
        let mut order = accepted();
        order.apply(BrokerEvent::CancelRequested).unwrap();
        order.apply(BrokerEvent::PartialFill { execution_id: "exec-1".into(), quantity: d("3"), price: d("100") }).unwrap();
        assert_eq!(order.status, OrderStatus::CancelPending);
        order.apply(BrokerEvent::Filled { execution_id: "exec-2".into(), quantity: d("7"), price: d("101") }).unwrap();
        assert_eq!(order.status, OrderStatus::Filled);
    }

    #[test]
    fn late_execution_after_rejection_preserves_terminal_remainder_status() {
        // A broker rejection is valid only before acceptance. Start from the
        // pending-submit state, then verify a late venue execution is still
        // reconciled without reopening the rejected remainder.
        let mut order = OrderLifecycle::new("qoin-rejected-001".into(), d("10")).unwrap();
        order.apply(BrokerEvent::Rejected { reason_code: "remainder_rejected".into() }).unwrap();
        assert!(order.apply(BrokerEvent::PartialFill {
            execution_id: "late-rejected-fill".into(),
            quantity: d("3"),
            price: d("100"),
        }).unwrap());
        assert_eq!(order.status, OrderStatus::Rejected);
        assert_eq!(order.filled_quantity, d("3"));
        assert!(!order.apply(BrokerEvent::PartialFill {
            execution_id: "late-rejected-fill".into(),
            quantity: d("3"),
            price: d("100"),
        }).unwrap());
    }

    #[test]
    fn execution_report_arriving_after_cancel_ack_is_still_accounted_once() {
        let mut order = accepted();
        order.apply(BrokerEvent::CancelRequested).unwrap();
        order.apply(BrokerEvent::Cancelled).unwrap();

        let late_fill = BrokerEvent::PartialFill {
            execution_id: "venue-race-fill".into(),
            quantity: d("2"),
            price: d("100"),
        };
        assert!(order.apply(late_fill.clone()).unwrap());
        assert_eq!(order.status, OrderStatus::Cancelled);
        assert_eq!(order.filled_quantity, d("2"));
        assert!(!order.apply(late_fill).unwrap());
        assert_eq!(order.filled_quantity, d("2"));

        order.apply(BrokerEvent::Filled {
            execution_id: "venue-final-fill".into(),
            quantity: d("8"),
            price: d("101"),
        }).unwrap();
        assert_eq!(order.status, OrderStatus::Filled);
        assert_eq!(order.filled_quantity, d("10"));
    }

    #[test]
    fn rejects_fill_before_broker_acknowledgement() {
        let mut order = OrderLifecycle::new("qoin-002".into(), d("1")).unwrap();
        assert_eq!(
            order.apply(BrokerEvent::PartialFill { execution_id: "exec-1".into(), quantity: d("1"), price: d("1") }),
            Err(LifecycleError::MissingBrokerOrderId)
        );
    }

    #[test]
    fn arithmetic_overflow_does_not_mutate_lifecycle() {
        let mut order = accepted();
        assert_eq!(
            order.apply(BrokerEvent::PartialFill {
                execution_id: "exec-overflow".into(),
                quantity: d("2"),
                price: Decimal::MAX,
            }),
            Err(LifecycleError::Arithmetic)
        );
        assert_eq!(order.filled_quantity, Decimal::ZERO);
        assert_eq!(order.average_fill_price, None);
        assert_eq!(order.status, OrderStatus::Accepted);
    }

    #[test]
    fn filled_event_must_close_exact_remaining_quantity() {
        let mut order = accepted();
        assert_eq!(
            order.apply(BrokerEvent::Filled { execution_id: "exec-1".into(), quantity: d("2"), price: d("100") }),
            Err(LifecycleError::InvalidExecution)
        );
        assert_eq!(order.filled_quantity, Decimal::ZERO);
        assert_eq!(order.status, OrderStatus::Accepted);
    }
}
