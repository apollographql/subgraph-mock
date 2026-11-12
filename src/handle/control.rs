//! The `/control/failures` endpoint, which sets, clears and lists injected failures.
//!
//! | Request                                | Response                                        |
//! |----------------------------------------|-------------------------------------------------|
//! | `PUT /control/failures/{subgraph}`     | `200` and the failure set, or `400` and why not |
//! | `DELETE /control/failures/{subgraph}`  | `204`, whether or not a failure was set         |
//! | `GET /control/failures/{subgraph}`     | `200` and the failure, or `404` if none is set  |
//! | `GET /control/failures`                | `200` and every failure, keyed by subgraph      |
use super::{ByteResponse, not_found, response};
use crate::state::{Failure, Failures};
use apollo_configuration::types::Duration;
use http_body_util::BodyExt;
use hyper::{
    Method, StatusCode,
    body::{Body, Bytes},
    header,
};
use serde::{Deserialize, Serialize};
use serde_json_bytes::serde_json;

/// Every control route starts with this. Only `GET`, `PUT` and `DELETE` are routed here; a `POST`
/// under it is still a GraphQL request for a subgraph named `control`.
pub const PREFIX: &str = "/control/";

const FAILURES: &str = "/control/failures";

/// The failure an empty `PUT` body sets.
const DEFAULT_FAILURE: Failure = Failure::HttpStatus(503);

/// Handles a `GET`, `PUT` or `DELETE` request under [PREFIX].
pub async fn handle<B: Body>(
    method: &Method,
    path: &str,
    body: B,
    failures: &Failures,
) -> Result<ByteResponse, B::Error> {
    let Some(rest) = path.strip_prefix(FAILURES) else {
        return Ok(not_found());
    };
    if rest.is_empty() {
        return Ok(match *method {
            Method::GET => json(StatusCode::OK, &failures.all()),
            _ => not_found(),
        });
    }
    let Some(subgraph) = rest
        .strip_prefix('/')
        .filter(|name| !name.is_empty() && !name.contains('/'))
    else {
        return Ok(not_found());
    };

    Ok(match *method {
        Method::PUT => {
            let body = body.collect().await?.to_bytes();
            match parse_failure(&body) {
                Ok(failure) => {
                    failures.set(subgraph, failure);
                    json(StatusCode::OK, &failure)
                }
                Err(message) => response(StatusCode::BAD_REQUEST, format!("{message}\n")),
            }
        }
        Method::DELETE => {
            failures.clear(subgraph);
            response(StatusCode::NO_CONTENT, Bytes::new())
        }
        Method::GET => match failures.get(subgraph) {
            Some(failure) => json(StatusCode::OK, &failure),
            None => response(
                StatusCode::NOT_FOUND,
                format!("No failure is set for subgraph `{subgraph}`\n"),
            ),
        },
        _ => not_found(),
    })
}

/// A `PUT` body: exactly one of the two keys, as JSON.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FailureBody {
    http_status: Option<u16>,
    delay: Option<Duration>,
}

/// Parses a `PUT` body into the failure it sets, or a message saying what is wrong with it.
fn parse_failure(body: &[u8]) -> Result<Failure, String> {
    if body.iter().all(u8::is_ascii_whitespace) {
        return Ok(DEFAULT_FAILURE);
    }
    let body: FailureBody =
        serde_json::from_slice(body).map_err(|err| format!("Invalid failure body: {err}"))?;
    match (body.http_status, body.delay) {
        (Some(status), None) if (400..=599).contains(&status) => Ok(Failure::HttpStatus(status)),
        (Some(status), None) => Err(format!(
            "http_status must be between 400 and 599, got {status}"
        )),
        (None, Some(delay)) => Ok(Failure::Delay(delay)),
        _ => Err("Set exactly one of http_status or delay".to_owned()),
    }
}

fn json(status: StatusCode, value: &impl Serialize) -> ByteResponse {
    let body = serde_json::to_vec(value).expect("failures always serialize to JSON");
    let mut resp = response(status, body);
    resp.headers_mut().insert(
        header::CONTENT_TYPE,
        header::HeaderValue::from_static("application/json"),
    );
    resp
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_body_sets_a_503() {
        assert_eq!(Ok(DEFAULT_FAILURE), parse_failure(b""));
        assert_eq!(Ok(DEFAULT_FAILURE), parse_failure(b" \n"));
    }

    #[test]
    fn parses_each_failure_mode() {
        assert_eq!(
            Ok(Failure::HttpStatus(429)),
            parse_failure(br#"{"http_status": 429}"#)
        );
        assert_eq!(
            Ok(Failure::Delay(
                std::time::Duration::from_millis(1500).into()
            )),
            parse_failure(br#"{"delay": "1s 500ms"}"#)
        );
    }

    #[test]
    fn rejects_invalid_bodies() {
        for (body, expected) in [
            (r#"{"http_status": 200}"#, "between 400 and 599, got 200"),
            (r#"{"http_status": 503, "delay": "1s"}"#, "exactly one of"),
            ("{}", "exactly one of"),
            (r#"{"status": 503}"#, "unknown field `status`"),
            (r#"{"delay": "soon"}"#, "Invalid failure body"),
            ("503", "Invalid failure body"),
        ] {
            let err = parse_failure(body.as_bytes()).expect_err(body);
            assert!(err.contains(expected), "{body}: {err}");
        }
    }
}
