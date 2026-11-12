//! Setting, clearing and listing failures through `/control/failures`, and their effect on
//! GraphQL requests.
use harness::send_request;
use http_body_util::{BodyExt, Full};
use hyper::{Request, StatusCode, body::Bytes};
use std::sync::Arc;
use subgraph_mock::{handle::handle_request, state::State};
use tokio::time::{Duration, Instant};

mod harness;

const QUERY: &str = "{ posts { title } }";

/// Sends a control request and returns its status and body.
async fn control(
    state: &Arc<State>,
    method: &str,
    path: &str,
    body: &str,
) -> anyhow::Result<(StatusCode, String)> {
    let req = Request::builder()
        .method(method)
        .uri(path)
        .body(Full::new(Bytes::from(body.to_owned())))?;
    let response = handle_request(req, state.clone()).await?;
    let status = response.status();
    let bytes = response.into_body().collect().await?.to_bytes();
    Ok((status, String::from_utf8(bytes.to_vec())?))
}

/// Sends [QUERY] to `subgraph` (or `/` for `None`) and returns the response's status and body.
async fn query(state: &Arc<State>, subgraph: Option<&str>) -> anyhow::Result<(StatusCode, Bytes)> {
    let response = send_request(
        QUERY.to_owned(),
        None,
        state.clone(),
        subgraph.map(str::to_owned),
        true,
    )
    .await?;
    let status = response.status();
    Ok((status, response.into_body().collect().await?.to_bytes()))
}

#[tokio::test]
async fn http_status_fails_only_that_subgraph_until_cleared() -> anyhow::Result<()> {
    let (_, state) = harness::initialize(None, None)?;

    // Warm the response cache (on by default), so the failure must be checked before it.
    assert_eq!(StatusCode::OK, query(&state, Some("products")).await?.0);

    let (status, body) = control(
        &state,
        "PUT",
        "/control/failures/products",
        r#"{"http_status": 503}"#,
    )
    .await?;
    assert_eq!(StatusCode::OK, status);
    assert_eq!(r#"{"http_status":503}"#, body);

    let (status, body) = query(&state, Some("products")).await?;
    assert_eq!(StatusCode::SERVICE_UNAVAILABLE, status);
    assert!(body.is_empty(), "expected an empty body, got {body:?}");
    assert_eq!(StatusCode::OK, query(&state, Some("reviews")).await?.0);
    assert_eq!(StatusCode::OK, query(&state, None).await?.0);

    let (status, body) = control(&state, "DELETE", "/control/failures/products", "").await?;
    assert_eq!(StatusCode::NO_CONTENT, status);
    assert!(body.is_empty());
    assert_eq!(StatusCode::OK, query(&state, Some("products")).await?.0);

    Ok(())
}

#[tokio::test]
async fn empty_put_body_sets_a_503() -> anyhow::Result<()> {
    let (_, state) = harness::initialize(None, None)?;

    let (status, body) = control(&state, "PUT", "/control/failures/products", "").await?;
    assert_eq!(
        (StatusCode::OK, r#"{"http_status":503}"#),
        (status, body.as_str())
    );
    assert_eq!(
        StatusCode::SERVICE_UNAVAILABLE,
        query(&state, Some("products")).await?.0
    );

    Ok(())
}

#[tokio::test(start_paused = true)]
async fn delay_waits_then_answers_normally() -> anyhow::Result<()> {
    let (_, state) = harness::initialize(None, None)?;

    let (status, body) = control(
        &state,
        "PUT",
        "/control/failures/products",
        r#"{"delay": "5s"}"#,
    )
    .await?;
    assert_eq!(
        (StatusCode::OK, r#"{"delay":"5s"}"#),
        (status, body.as_str())
    );

    let started = Instant::now();
    let (status, _) = query(&state, Some("products")).await?;
    assert_eq!(StatusCode::OK, status);
    assert!(
        started.elapsed() >= Duration::from_secs(5),
        "answered after {:?}",
        started.elapsed()
    );

    Ok(())
}

#[tokio::test]
async fn get_reports_what_is_set() -> anyhow::Result<()> {
    let (_, state) = harness::initialize(None, None)?;

    assert_eq!(
        (StatusCode::OK, "{}".to_owned()),
        control(&state, "GET", "/control/failures", "").await?
    );
    let (status, body) = control(&state, "GET", "/control/failures/products", "").await?;
    assert_eq!(StatusCode::NOT_FOUND, status);
    assert!(body.contains("products"), "{body}");

    control(
        &state,
        "PUT",
        "/control/failures/products",
        r#"{"http_status": 429}"#,
    )
    .await?;
    control(
        &state,
        "PUT",
        "/control/failures/reviews",
        r#"{"delay": "2s"}"#,
    )
    .await?;

    assert_eq!(
        (StatusCode::OK, r#"{"http_status":429}"#.to_owned()),
        control(&state, "GET", "/control/failures/products", "").await?
    );
    assert_eq!(
        (
            StatusCode::OK,
            r#"{"products":{"http_status":429},"reviews":{"delay":"2s"}}"#.to_owned()
        ),
        control(&state, "GET", "/control/failures", "").await?
    );

    Ok(())
}

#[tokio::test]
async fn delete_without_a_failure_set_succeeds() -> anyhow::Result<()> {
    let (_, state) = harness::initialize(None, None)?;

    let (status, _) = control(&state, "DELETE", "/control/failures/products", "").await?;
    assert_eq!(StatusCode::NO_CONTENT, status);

    Ok(())
}

#[tokio::test]
async fn invalid_body_is_rejected_and_sets_nothing() -> anyhow::Result<()> {
    let (_, state) = harness::initialize(None, None)?;

    let (status, body) = control(
        &state,
        "PUT",
        "/control/failures/products",
        r#"{"http_status": 200}"#,
    )
    .await?;
    assert_eq!(StatusCode::BAD_REQUEST, status);
    assert_eq!("http_status must be between 400 and 599, got 200\n", body);
    assert_eq!(StatusCode::OK, query(&state, Some("products")).await?.0);

    Ok(())
}

#[tokio::test]
async fn unknown_control_routes_are_not_found() -> anyhow::Result<()> {
    let (_, state) = harness::initialize(None, None)?;

    for (method, path) in [
        ("GET", "/control/other"),
        ("GET", "/control/failures/"),
        ("PUT", "/control/failures"),
        ("DELETE", "/control/failures"),
        ("PUT", "/control/failures/products/extra"),
        ("PATCH", "/control/failures/products"),
    ] {
        let (status, _) = control(&state, method, path, "").await?;
        assert_eq!(StatusCode::NOT_FOUND, status, "{method} {path}");
    }
    // None of those requests set a failure.
    assert_eq!(
        "{}",
        control(&state, "GET", "/control/failures", "").await?.1
    );

    Ok(())
}
