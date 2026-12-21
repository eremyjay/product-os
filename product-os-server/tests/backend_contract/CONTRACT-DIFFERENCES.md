# Contract comparison rules

The same fixture source runs with Flow and Axum. The following differences are permitted by the tests.

| Difference | Reason | Verification |
| --- | --- | --- |
| Rejection response text for invalid path values or missing custom headers | Extractors may format their diagnostic text differently. Applications should use the status for these cases. | `route_contract_table` checks the status, middleware header and that the handler did not run. |
| CSRF token and encrypted cookie values | Each issuance uses fresh randomness. | `csrf_requires_valid_cookie_and_submitted_token` verifies valid, tampered and forged submissions. |
| Backend types and raw framework escape hatches | The public adapter types have different implementations. Portable application code uses Product OS imports. | The fixture compiles and exercises the shared handlers, extractors, middleware and protocol types for both selections. |

The tests compare successful response bodies and relevant headers. Security rejection statuses and handler invocation counts are checked for both backends. Transport tests also exercise actual listeners and shutdown. External interoperability remains a release qualification task.
