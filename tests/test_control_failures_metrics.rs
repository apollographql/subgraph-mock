//! Verifies that setting and clearing a failure moves `subgraph_mock.injected_failure.active`
//! for that subgraph.
use http_body_util::Empty;
use hyper::{Request, StatusCode, body::Bytes};
use opentelemetry::global;
use opentelemetry_sdk::metrics::data::{AggregatedMetrics, MetricData};
use opentelemetry_sdk::metrics::{InMemoryMetricExporter, PeriodicReader, SdkMeterProvider};
use std::sync::Arc;
use subgraph_mock::{handle::handle_request, state::State};

mod harness;

async fn control(state: &Arc<State>, method: &str) -> anyhow::Result<StatusCode> {
    let req = Request::builder()
        .method(method)
        .uri("/control/failures/products")
        .body(Empty::<Bytes>::new())?;
    Ok(handle_request(req, state.clone()).await?.status())
}

/// The latest `subgraph_mock.injected_failure.active` value for `products`, if any was exported.
fn active_for_products(
    provider: &SdkMeterProvider,
    exporter: &InMemoryMetricExporter,
) -> anyhow::Result<Option<u64>> {
    provider.force_flush()?;
    Ok(exporter
        .get_finished_metrics()?
        .iter()
        .flat_map(|rm| rm.scope_metrics())
        .flat_map(|sm| sm.metrics())
        .filter(|m| m.name() == "subgraph_mock.injected_failure.active")
        .filter_map(|m| match m.data() {
            AggregatedMetrics::U64(MetricData::Gauge(gauge)) => Some(gauge),
            _ => None,
        })
        .flat_map(|gauge| gauge.data_points())
        .filter(|dp| {
            dp.attributes()
                .any(|kv| kv.key.as_str() == "subgraph.name" && kv.value.as_str() == "products")
        })
        .map(|dp| dp.value())
        .last())
}

/// Installing the provider before `harness::initialize` mirrors `main.rs` -- see
/// `tests/test_response_generation_metrics.rs` for why that ordering matters.
#[tokio::test]
async fn gauge_follows_set_and_clear() -> anyhow::Result<()> {
    let exporter = InMemoryMetricExporter::default();
    let provider = SdkMeterProvider::builder()
        .with_reader(PeriodicReader::builder(exporter.clone()).build())
        .build();
    global::set_meter_provider(provider.clone());

    let (_port, state) = harness::initialize(None, None)?;

    assert_eq!(None, active_for_products(&provider, &exporter)?);

    assert_eq!(StatusCode::OK, control(&state, "PUT").await?);
    assert_eq!(Some(1), active_for_products(&provider, &exporter)?);

    assert_eq!(StatusCode::NO_CONTENT, control(&state, "DELETE").await?);
    assert_eq!(Some(0), active_for_products(&provider, &exporter)?);

    Ok(())
}
