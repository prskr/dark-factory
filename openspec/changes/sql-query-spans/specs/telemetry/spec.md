# Spec Delta

## ADDED Requirements

### Requirement: SQL query spans
With tracing enabled, each SQL query that the control plane runs inside a span SHALL be exported as a child of that span. The query span SHALL cover the time from the start to the end of the query and carry the SQL text and the number of rows returned. It SHALL NOT contain bound values. A query that runs outside of a span SHALL get no span.

#### Scenario: Queries of a view
- **WHEN** tracing is enabled and a request to the UI runs two SQL queries, one after the other
- **THEN** the `http.request` span has two child spans, each with the text, the row count and the duration of its query, and the second one starts after the first one ends

#### Scenario: Bound values
- **WHEN** a query with a bound value runs inside a span
- **THEN** its span contains the placeholder (`$1`) and not the value

#### Scenario: Query outside of a span
- **WHEN** a background loop runs a query while no span is active
- **THEN** no span is exported for the query

#### Scenario: Request that is not sampled
- **WHEN** the sampler drops the span of a request
- **THEN** no spans are exported for the queries of that request

### Requirement: Connection wait spans
With tracing enabled, a wait of 1 ms or longer for a connection of the database pool inside a span SHALL be exported as a child of that span that covers the wait.

#### Scenario: Busy pool
- **WHEN** every connection of the pool is in use and a request waits 50 ms for one before its query runs
- **THEN** the `http.request` span has a child span of about 50 ms for the wait, which ends before the query span starts

#### Scenario: Free connection
- **WHEN** a connection is available in less than 1 ms
- **THEN** no span is exported for the wait

### Requirement: Query spans and the log
The spans of queries and connection waits SHALL be exported whatever `RUST_LOG` says about the targets of `sqlx`, as long as the span they belong to is exported. Enabling tracing SHALL NOT change which events the log contains.

#### Scenario: Default log level
- **WHEN** tracing is enabled, `RUST_LOG` is unset and a request runs a query of less than 1 s
- **THEN** the query span is exported and the log has no line for the query
