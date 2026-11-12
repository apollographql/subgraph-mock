# Subgraph Mock

A minimal, configurable subgraph mock. See `example-config.yaml` for documentation of the available
configuration options.

### Example usage

```bash
$ subgraph-mock --config example-config.yaml --schema my-schema.graphql
```

### Limitations

This is a minimal mock server designed for use in testing/development scenarios where a real GraphQL
server is needed to respond to queries. It is not a fully spec-compliant GraphQL server.

It does not support:

- subscriptions
- mutations
- mixed queries with both introspection and concrete fields

### Configuration files

Any string value anywhere in the config file can reference an environment variable with
`${env.VAR_NAME}`, optionally with a default for when it's unset: `${env.VAR_NAME:-fallback}`. A
referenced variable with no default that's unset at parse time is an error. See
`example-config.yaml` for a live example.

### Features

This mock server is mainly designed to act as multiple subgraphs behind a federated supergraph. It
will respond to correct queries with randomly generated data as specified by the configuration
provided. Invalid queries will be rejected with their validation errors included in the response.

Introspection-only queries will be responded to with correct data, not random data. Mixed queries
with both introspection and concrete data will be populated entirely with random data.

#### Federation

This mock server has partial Federation v2 support. It can understand and parse subgraph schemas
that use the built-in Federation v2 directives. It does not currently do any actual resolution of
the `@link` directive, so any imports or renames as specified in that directive will not work.

`_entities` queries resolve the way a real subgraph's entity resolvers would: the response list
contains exactly one entry per representation, in order, with each representation's values
(including nested key fields) echoed back and each entry's concrete type taken from the
representation's `__typename`. Fields not present in the representation are randomly generated as
usual. This means a federated router can merge the mock's entity responses back into its client
response correctly.

#### Federated Tracing (FTV1)

This mock server can emit per-field federated tracing (FTV1) data, the mechanism real subgraphs use
to report field-level timing to GraphOS through the router. When a request carries the
`apollo-federation-include-trace: ftv1` header, the response includes a base64-encoded protobuf
trace in `extensions.ftv1`, which the router decodes and stitches into its query plan.

The router only sends this header on a sampled fraction of subgraph requests (3% by default, per
`field_level_instrumentation_sampler`), so `response_generation.ftv1` lets you force emission on or
off regardless of the header: `true` always emits a trace, `false` never does, and omitting it (the
default) follows the header. This can be set per-subgraph via `subgraph_overrides`. See
`example-config.yaml` for details.

Traces are approximate rather than exact reproductions of a real subgraph's timing:

- List fields are flattened: their sub-selections appear directly as children rather than through
  the per-element `index` nodes real traces use, so per-element timing isn't represented.
- Timing is synthetic — spans nest and stay ordered, but `duration_ns` bears no relation to the
  request's real duration or to any configured latency injection.
- Interface and union (abstract-typed) fragments are pooled across a list's elements rather than
  resolved per element: the trace's field set is pruned to match what the response actually
  generated (a field never present in any element won't appear), but a field present on some
  elements and not others still shows up once, with no way to say which element(s) had it.

None of these prevent the router from decoding, redacting, stitching, or reporting the trace — they
only affect timing and field-usage fidelity for abstract-typed queries.

#### OpenTelemetry

This mock server can export OpenTelemetry traces and metrics. Both are disabled by default — see
`example-config.yaml`'s `telemetry:` section for how to point them at a collector (or `console:` for
local debugging) and turn on HTTP-layer spans/metrics. The metrics below exist as instruments
regardless, but nothing is actually collected anywhere until `telemetry.otel` is configured with an
enabled meter provider.

**HTTP-layer metrics**

Emitted for every request by `apollo-http-server-telemetry`, following the
[OpenTelemetry HTTP semantic conventions](https://opentelemetry.io/docs/specs/semconv/http/http-metrics/).
See that crate's own docs for the full attribute set attached to each.

| Metric                           | Type          | Unit | Notes                                                                                            |
| -------------------------------- | ------------- | ---- | ------------------------------------------------------------------------------------------------ |
| `http.server.request.duration`   | Histogram     | `s`  | Always recorded.                                                                                 |
| `http.server.active_requests`    | UpDownCounter | -    | Always recorded.                                                                                 |
| `http.server.request.body.size`  | Histogram     | `By` | Opt-in via `telemetry.http.metrics.request_body_size` (on by default in `example-config.yaml`).  |
| `http.server.response.body.size` | Histogram     | `By` | Opt-in via `telemetry.http.metrics.response_body_size` (on by default in `example-config.yaml`). |

**subgraph-mock metrics**

Emitted directly by this server:

| Metric                                       | Type      | Unit | Attributes                                                                                     | Description                                                                                                                                                                                                       |
| -------------------------------------------- | --------- | ---- | ---------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `subgraph_mock.response_generation.duration` | Histogram | `s`  | `subgraph.name` (if known)                                                                     | Time spent parsing, validating, and building a response body. Excludes cache hits, injected latency, and HTTP-layer overhead.                                                                                     |
| `subgraph_mock.response_cache.lookups`       | Counter   | -    | `cache.result` (`hit`/`miss`), `subgraph.name` (if known)                                      | Count of response-cache lookups for `cache_responses`-enabled subgraphs (on by default). A miss paid the cost recorded by `subgraph_mock.response_generation.duration`; a hit didn't.                             |
| `subgraph_mock.cache.size`                   | Gauge     | -    | `cache` (`parse_and_validate`, `cached_trace_shape`, or `into_response_bytes_and_status_code`) | Current entry count of subgraph-mock's internal caches, sampled every 30 seconds. None of them ever evict, so steady growth over a run's lifetime signals unbounded memory use rather than expected cache reuse.  |
| `subgraph_mock.injected_failure.active`      | Gauge     | -    | `subgraph.name`                                                                                | Whether requests to this subgraph are being failed on purpose: 1 while a failure is set through the `/control/failures` endpoint, 0 after it is cleared. Reported only for subgraphs that have had a failure set. |

The OTel SDK's default histogram bucket boundaries are calibrated for millisecond-scale values, not
the seconds these two duration histograms record in — see the `views` example in
`example-config.yaml` for why that matters and the boundaries to use instead.

#### Subgraph Overrides

If your test scenario calls for behavioral differences between subgraphs, the mock server will
respond using those subgraphs' specific configurations to requests made at `/<subgraph name>`
instead of at `/`. See `example-config.yaml` for details on how to specify these overrides.

If the server is started with a federated supergraph schema, it will not infer subgraph-specific
schemas for any requests to the subgraph-overridden endpoints. The subgraph endpoints only inherit
behavioral differences, and still operate under the full provided schema for all validation and
introspection purposes.

#### Injecting Failures

While the mock is running, you can make one subgraph fail and later recover, for example to open and
close a router's circuit breaker during a load test. Send the failure to
`/control/failures/<subgraph name>`, where the name is the one in that subgraph's `/<subgraph name>`
route:

| Request                                    | Body                                        | Response                                                 |
| ------------------------------------------ | ------------------------------------------- | -------------------------------------------------------- |
| `PUT /control/failures/<subgraph name>`    | `{"http_status": 503}` or `{"delay": "5s"}` | `200` with the failure set, or `400` saying what's wrong |
| `DELETE /control/failures/<subgraph name>` | none                                        | `204`, whether or not a failure was set                  |
| `GET /control/failures/<subgraph name>`    | none                                        | `200` with the failure, or `404` if none is set          |
| `GET /control/failures`                    | none                                        | `200` with every failure set, keyed by subgraph name     |

While a failure is set, requests to `/<subgraph name>` fail in one of two ways:

- `http_status` (400-599) answers at once with that status and an empty body, even when a cached
  response exists. An empty `PUT` body sets `{"http_status": 503}`.
- `delay` waits that long, then answers normally. It accepts durations such as `500ms`, `5s` or
  `1m30s`.

Configured `latency` is still added in both cases. A failure stays set until you clear it; `PUT`
replaces one already set.

```sh
curl -X PUT localhost:8080/control/failures/products -d '{"http_status": 503}'
curl localhost:8080/control/failures   # {"products":{"http_status":503}}
curl -X DELETE localhost:8080/control/failures/products
```

Things to know:

- **The router counts some failures, not all.** Its circuit breaker counts 5xx and 429 responses as
  failures, but not other 4xx. A `delay` counts only when it's longer than the router's subgraph
  timeout.
- **Each replica keeps its own failures.** A call through a load balancer reaches one replica, so
  call each replica directly, or run a single replica.
- **Failures aren't saved.** Restarting the mock clears them.
- **Only `/<subgraph name>` routes can fail.** Requests to `/` are never failed.
- **Older images don't have this endpoint**, and answer these requests with `404`.

#### Non-federated Usage

This mock server can also be used as a standalone GraphQL mock server without any federation
behavior. Just provide a standard schema file and configuration without subgraph overrides and it
will respond to valid queries for that schema.
