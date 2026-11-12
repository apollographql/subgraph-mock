//! Failures injected at runtime through the `/control/failures` endpoint, e.g. to open and close
//! a router's circuit breaker during a load test.
use apollo_configuration::types::Duration;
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
#[derive(Default)]
pub struct Failures {
    by_subgraph: RwLock<HashMap<String, Failure>>,
}

impl Failures {
    /// Sets `failure` for `subgraph`, replacing any failure already set for it.
    pub fn set(&self, subgraph: &str, failure: Failure) {
        self.by_subgraph
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(subgraph.to_owned(), failure);
        info!(subgraph.name = subgraph, %failure, "injected failure set");
    }

    /// Clears the failure set for `subgraph`, if there is one.
    pub fn clear(&self, subgraph: &str) {
        let removed = self
            .by_subgraph
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(subgraph);
        if removed.is_some() {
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
