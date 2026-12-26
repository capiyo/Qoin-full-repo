use std::{
    collections::HashMap,
    future::Future,
    sync::{Arc, Mutex},
};

use tokio::{
    sync::watch,
    task::JoinHandle,
};

struct SupervisedTask {
    cancel: watch::Sender<bool>,
    handle: JoinHandle<()>,
}

/// In-process duplicate guard and cooperative cancellation registry.
///
/// Durable session documents remain authoritative across process restarts; this
/// registry supervises the corresponding local Tokio task instances only.
#[derive(Clone, Default)]
pub(crate) struct TaskSupervisor {
    tasks: Arc<Mutex<HashMap<String, SupervisedTask>>>,
}

impl TaskSupervisor {
    /// Starts a task only when the same key has no live task.
    pub(crate) fn spawn<F, Fut>(&self, key: impl Into<String>, task: F) -> bool
    where
        F: FnOnce(watch::Receiver<bool>) -> Fut,
        Fut: Future<Output = ()> + Send + 'static,
    {
        let key = key.into();
        let Ok(mut tasks) = self.tasks.lock() else {
            return false;
        };
        if tasks.get(&key).is_some_and(|task| !task.handle.is_finished()) {
            return false;
        }
        tasks.remove(&key);
        let (cancel, receiver) = watch::channel(false);
        let handle = tokio::spawn(task(receiver));
        tasks.insert(key, SupervisedTask { cancel, handle });
        true
    }

    /// Requests cooperative cancellation. The task must observe the receiver.
    pub(crate) fn cancel(&self, key: &str) -> bool {
        let Ok(tasks) = self.tasks.lock() else {
            return false;
        };
        tasks.get(key).is_some_and(|task| task.cancel.send(true).is_ok())
    }

    /// Requests cancellation for every task managed by this process.
    pub(crate) fn cancel_all(&self) {
        if let Ok(tasks) = self.tasks.lock() {
            for task in tasks.values() {
                let _ = task.cancel.send(true);
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn contains_running(&self, key: &str) -> bool {
        self.tasks
            .lock()
            .ok()
            .and_then(|tasks| tasks.get(key).map(|task| !task.handle.is_finished()))
            .unwrap_or(false)
    }
}

#[cfg(test)]
mod tests {
    use super::TaskSupervisor;
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    };
    use tokio::sync::oneshot;

    #[tokio::test]
    async fn duplicate_start_for_the_same_task_key_is_rejected() {
        let supervisor = TaskSupervisor::default();
        let (started_tx, started_rx) = oneshot::channel();
        assert!(supervisor.spawn("scanner:owner-1", move |mut cancel| async move {
            let _ = started_tx.send(());
            let _ = cancel.changed().await;
        }));
        started_rx.await.expect("task should start");
        assert!(!supervisor.spawn("scanner:owner-1", |_| async {}));
        assert!(supervisor.contains_running("scanner:owner-1"));
        assert!(supervisor.cancel("scanner:owner-1"));
    }

    #[tokio::test]
    async fn cancellation_is_delivered_to_the_supervised_task() {
        let supervisor = TaskSupervisor::default();
        let observed = Arc::new(AtomicBool::new(false));
        let (started_tx, started_rx) = oneshot::channel();
        let task_observed = observed.clone();
        assert!(supervisor.spawn("backtest:session-1", move |mut cancel| async move {
            let _ = started_tx.send(());
            if cancel.changed().await.is_ok() && *cancel.borrow() {
                task_observed.store(true, Ordering::SeqCst);
            }
        }));
        started_rx.await.expect("task should start");
        assert!(supervisor.cancel("backtest:session-1"));
        tokio::task::yield_now().await;
        assert!(observed.load(Ordering::SeqCst));
    }
}
