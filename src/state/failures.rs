//! Failures injected at runtime through the `/control/failures` endpoint, e.g. to open and close
//! a router's circuit breaker during a load test.
use apollo_configuration::types::Duration;
use opentelemetry::{KeyValue, metrics::Gauge};
use serde::Serialize;
use std::{
    collections::{BTreeMap, HashMap},
    fmt,
    sync::{PoisonError, RwLock},
};
use tracing::info;

/// How requests to a subgraph fail while a failure is set for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Failure {
    /// Respond at once with this status (400-599) and an empty body.
    HttpStatus(u16),
    /// Wait this long, then respond normally.
    Delay(Duration),
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::HttpStatus(status) => write!(f, "http_status {status}"),
            Self::Delay(delay) => write!(f, "delay {delay}"),
        }
    }
}

/// The failure set for each subgraph, keyed by the name in its `/<subgraph name>` route.
///
/// Held in process memory only: a restart clears every failure, and replicas don't share them.
pub struct Failures {
    by_subgraph: RwLock<HashMap<String, Failure>>,
    /// `subgraph_mock.injected_failure.active`
    active: Gauge<u64>,
}

impl Default for Failures {
    fn default() -> Self {
        Self {
            by_subgraph: RwLock::default(),
            active: active_gauge(),
        }
    }
}

impl Failures {
    /// Rebuilds the gauge from whichever meter provider is currently installed.
    pub(super) fn rebuild_metrics(&mut self) {
        self.active = active_gauge();
    }

    /// Sets `failure` for `subgraph`, replacing any failure already set for it.
    pub fn set(&self, subgraph: &str, failure: Failure) {
        let mut by_subgraph = self
            .by_subgraph
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        by_subgraph.insert(subgraph.to_owned(), failure);
        // Recorded under the lock, so racing calls leave the gauge matching the last one to win.
        self.active.record(1, &subgraph_attribute(subgraph));
        drop(by_subgraph);
        info!(subgraph.name = subgraph, %failure, "injected failure set");
    }

    /// Clears the failure set for `subgraph`, if there is one.
    pub fn clear(&self, subgraph: &str) {
        let mut by_subgraph = self
            .by_subgraph
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        if by_subgraph.remove(subgraph).is_some() {
            self.active.record(0, &subgraph_attribute(subgraph));
            drop(by_subgraph);
            info!(subgraph.name = subgraph, "injected failure cleared");
        }
    }

    /// The failure set for `subgraph`, if any.
    pub fn get(&self, subgraph: &str) -> Option<Failure> {
        self.by_subgraph
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(subgraph)
            .copied()
    }

    /// Every failure set, ordered by subgraph name.
    pub fn all(&self) -> BTreeMap<String, Failure> {
        self.by_subgraph
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .map(|(subgraph, failure)| (subgraph.clone(), *failure))
            .collect()
    }
}

fn subgraph_attribute(subgraph: &str) -> [KeyValue; 1] {
    [KeyValue::new("subgraph.name", subgraph.to_owned())]
}

/// Builds the `subgraph_mock.injected_failure.active` gauge from the currently installed global
/// meter provider.
fn active_gauge() -> Gauge<u64> {
    super::meter()
        .u64_gauge("subgraph_mock.injected_failure.active")
        .with_description(
            "Whether requests to this subgraph are being failed on purpose: 1 while a failure is \
             set through the `/control/failures` endpoint, 0 after it is cleared. Reported only \
             for subgraphs that have had a failure set.",
        )
        .build()
}
