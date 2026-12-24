# plugin-host Specification

## Purpose

Executes integration plugins (WebAssembly components implementing `darkfactory:integrations@0.1.0`) so that HTTP through the host is their only way out and they never see credentials (ADR-0002, ADR-0028).

## Requirements

### Requirement: No ambient capabilities
Plugins SHALL run with standard WASI linked but no preopened directories, no environment variables, no sockets and no inherited stdin/stdout; stderr output SHALL be forwarded to the host's logs tagged with the plugin instance.

#### Scenario: Plugin reads the environment
- **WHEN** a plugin lists its environment variables
- **THEN** the list is empty

### Requirement: Outgoing HTTP restricted to allowed hosts
The host SHALL allow outgoing requests only to the host of the plugin instance's API base URL (the route's `apiUrl`, by default scheme and host of the project's repository URL), over HTTPS, and SHALL fail other requests with a transport error before any connection is made.

#### Scenario: Request to another host
- **WHEN** the Forgejo plugin for `git.example.org` requests `https://evil.example.com/`
- **THEN** the request fails with a transport error and no connection is opened

#### Scenario: Separate API host
- **WHEN** the route for `github.com` sets `apiUrl: https://api.github.com` and the plugin requests `https://api.github.com/repos/b/y/pulls`
- **THEN** the request is allowed, and a request to `https://github.com/` fails with a transport error

### Requirement: Credentials injected by the host
The host SHALL set the `Authorization` header from the instance's credential on every allowed request, in the plugin's configured scheme (`authScheme`: `token` → `token <credential>`, the default; `bearer` → `Bearer <credential>`), replacing any `Authorization` header set by the plugin. The credential SHALL be the current token of the project's forge credential, by its credential kind. The plugin SHALL never receive the credential value.

#### Scenario: Plugin sets its own header
- **WHEN** a plugin sends `Authorization: Bearer fake`
- **THEN** the upstream receives the host-injected credential instead

#### Scenario: Bearer scheme
- **WHEN** `plugins.github.authScheme` is `bearer`
- **THEN** the upstream receives `Authorization: Bearer <credential>`

#### Scenario: Unknown scheme
- **WHEN** `authScheme` is `basic`
- **THEN** `serve` exits at startup with an error naming the plugin and the value

#### Scenario: Minted token
- **WHEN** the project's forge credential has kind `github-app` and a plugin requests `https://api.github.com/repos/b/y/pulls`
- **THEN** the upstream receives the minted token in the `Authorization` header, and the private key is never sent

### Requirement: Non-secret configuration
Each plugin instance SHALL receive its non-secret settings (at least `base-url`) through `wasi:config/store`.

#### Scenario: Base URL
- **WHEN** the plugin reads `base-url` and the project's route sets no `apiUrl`
- **THEN** it gets the scheme and host of the project's repository URL

#### Scenario: Base URL from the route
- **WHEN** the plugin reads `base-url` and the route for the project's host sets `apiUrl: https://api.github.com`
- **THEN** it gets `https://api.github.com`

### Requirement: Resource limits
Each plugin call SHALL be bounded by a configurable timeout (default 30 s, at most 300 s) and memory limit (default 64 MiB); exceeding either SHALL fail the call with an internal error without affecting other calls. A configured timeout above 300 s SHALL be rejected at startup.

#### Scenario: Plugin loops forever
- **WHEN** a plugin call doesn't return within the timeout
- **THEN** the call fails, the instance is discarded and the next call uses a fresh instance

#### Scenario: Timeout above the maximum
- **WHEN** `plugins.forgejo.callTimeoutSeconds` is 600
- **THEN** the control plane refuses to start and names the key and the maximum of 300

### Requirement: Load from a file path
The host SHALL load each plugin component from its configured file path at startup and SHALL NOT download, unpack or cache components itself. A missing or invalid component SHALL be logged with a message naming the plugin and the path and skipped; startup SHALL fail only if no forge plugin (one exporting `pull-requests`) could be loaded. Loading SHALL log the component size and the load duration (everything after the file read).

#### Scenario: Missing component
- **WHEN** `plugins.forgejo.path` points to a file that does not exist and `forgejo` is the only plugin
- **THEN** `serve` exits at startup with an error naming `forgejo` and the path

#### Scenario: One of two plugins missing
- **WHEN** `plugins.github.path` does not exist and `plugins.forgejo` loads
- **THEN** `serve` starts, an error event names `github` and the path, and projects on hosts `github` claims fail as described in `forge-routing`

#### Scenario: Load is measured
- **WHEN** the Forgejo component loads
- **THEN** an info event carries the plugin name, the size in bytes and the load duration (`compile_ms`, everything after the file read)

### Requirement: Capability detection
At load time the host SHALL detect which capability interfaces (`pull-requests`, `issues`, `webhooks`, `ci`, `contents`) a component exports and SHALL refuse to load components whose imports go beyond world `plugin-base`. A component SHALL export `pull-requests` or `issues` to load; `contents` or `webhooks` alone SHALL NOT suffice. World `plugin-base` includes the host interface `webhook-signature`. Every import of world `plugin-base`, transitive ones included, SHALL be accepted.

#### Scenario: Forge plugin
- **WHEN** the Forgejo component is loaded
- **THEN** the host reports the capabilities `pull-requests`, `issues`, `webhooks`, `ci` and `contents`

#### Scenario: Plugin without contents
- **WHEN** a component exporting `pull-requests` but not `contents` is loaded
- **THEN** it loads and the host reports no `contents` capability

#### Scenario: Plugin with only contents
- **WHEN** a component exporting only `contents` is loaded
- **THEN** loading fails because the component has no forge capability

#### Scenario: Plugin importing filesystem
- **WHEN** a component imports `wasi:filesystem/preopens`
- **THEN** loading fails naming the import

#### Scenario: Plugin importing the signature check
- **WHEN** a component imports `webhook-signature`
- **THEN** it loads

#### Scenario: Contract gains an import
- **WHEN** world `plugin-base` imports an interface the host does not accept
- **THEN** the host's test suite fails naming that interface

#### Scenario: Plugin without CI
- **WHEN** a component exports `pull-requests` and `issues` but not `ci`
- **THEN** it loads, and CI tool calls for its projects fail as not supported

### Requirement: Retries per contract
The host SHALL retry calls failing with `rate-limited` or `transport`, at most 3 times, and SHALL NOT retry other errors. A `rate-limited` call SHALL be retried after its retry-after (1 s without one); when the retry-after exceeds the cap of 30 s, the host SHALL return the error without retrying.

#### Scenario: Rate-limited comment
- **WHEN** `add-comment` returns `rate-limited` with retry-after 2 s
- **THEN** the host waits 2 s and retries

#### Scenario: Retry-after beyond the cap
- **WHEN** `create` returns `rate-limited` with retry-after 600 s
- **THEN** the host returns the error at once and sends no further request

### Requirement: Webhook signature check in the host
The host SHALL offer plugins one signature check: given the signature bytes the plugin read from the request, it SHALL return whether they equal the HMAC-SHA256 of the raw request body with the plugin's webhook secret, compared in constant time. The plugin SHALL never receive the secret. Outside a webhook call the check SHALL return false.

#### Scenario: Matching signature
- **WHEN** the Forgejo plugin passes the decoded `X-Forgejo-Signature` of a correctly signed request
- **THEN** the check returns true

#### Scenario: Called outside a webhook
- **WHEN** a plugin calls the check during `create`
- **THEN** it returns false

### Requirement: Webhook parsing without a project
The host SHALL call `handle-webhook` on an instance without project, credential or allowed hosts, so that every outgoing request fails with a transport error. `whoami` and `author-role` SHALL run on the instance of the event's project, like other forge calls.

#### Scenario: Plugin requests the API while parsing
- **WHEN** a plugin sends an HTTP request inside `handle-webhook`
- **THEN** the request fails with a transport error and no connection is opened

### Requirement: Rejected expiring token
When a request of a plugin call that carried an expiring token gets HTTP `401` and the call fails as unauthorized, the host SHALL report the token as rejected, get the credential's token again and run the call once more. Any other failure, and any failure with a fixed token, SHALL NOT be repeated for this reason.

#### Scenario: Revoked GitHub App token
- **WHEN** a plugin call with a cached GitHub App token gets HTTP `401` and the next mint succeeds
- **THEN** the call runs once more with the new token and returns its result

#### Scenario: Still unauthorized
- **WHEN** the repeated call gets HTTP `401` as well
- **THEN** the call fails as unauthorized, and no third attempt is made

#### Scenario: Missing permission
- **WHEN** a plugin call with a GitHub App token gets HTTP `403` and fails as unauthorized
- **THEN** the call fails without a second attempt, and the cached token is kept

#### Scenario: Fixed token rejected
- **WHEN** a plugin call with a credential of kind `token` gets HTTP `401`
- **THEN** the call fails as unauthorized without a second attempt

### Requirement: Transient token failures are retried
Getting the credential's token SHALL be part of each attempt of a plugin call. When it fails for a reason that may pass on its own, the attempt SHALL fail as rate limited with the wait the error names, or as a transport error without one, so the call's retry policy and its callers retry it. Other token failures SHALL fail as configuration errors.

#### Scenario: Mint answered with 503
- **WHEN** a plugin call needs a new GitHub App token and the mint gets `503` twice, then succeeds
- **THEN** the call retries, waiting out each pause after a failed mint, and succeeds

#### Scenario: Issue creation during an outage
- **WHEN** an approved `create-issue` request runs while every mint gets `503`
- **THEN** the request is queued again and not recorded as failed

### Requirement: Bot login setting
For a forge credential of kind `github-app`, the host SHALL give the plugin instance the setting `bot-login` with the App's bot login. For kind `token`, the host SHALL NOT set `bot-login`. A `bot-login` in the plugin's configured settings SHALL never reach the plugin.

#### Scenario: GitHub App credential
- **WHEN** a plugin instance serves a project whose forge credential is `gh-app` with bot login `dark-factory-acme[bot]`
- **THEN** the plugin reads `bot-login` = `dark-factory-acme[bot]`

#### Scenario: Token credential
- **WHEN** a plugin instance serves a project whose forge credential has kind `token`
- **THEN** reading `bot-login` returns nothing

#### Scenario: Configured bot login
- **WHEN** `plugins.github.settings` sets `bot-login: someone` and the project's forge credential has kind `token`
- **THEN** reading `bot-login` returns nothing

### Requirement: Webhook signature scheme export
A plugin that exports `webhooks` SHALL declare how its deliveries are authenticated through the export `signature-scheme`, a variant: `hmac-sha256 { header, prefix }` or `static-credential { header, format }` with `format` `basic` or `raw`. The host SHALL call the export once at load time, without project, credential or network, SHALL refuse to load a plugin whose answer is an error or has an empty header, and SHALL pass the scheme to the receiver with the route.

#### Scenario: GitHub scheme
- **WHEN** the GitHub plugin is loaded
- **THEN** the host reads `hmac-sha256` with header `X-Hub-Signature-256` and prefix `sha256=`

#### Scenario: Forgejo scheme
- **WHEN** the Forgejo plugin is loaded
- **THEN** the host reads `hmac-sha256` with header `X-Forgejo-Signature` and an empty prefix

#### Scenario: Static credential scheme
- **WHEN** the test plugin declares `static-credential` with header `Authorization` and format `basic`
- **THEN** the host loads it and routes its deliveries through the static credential check

#### Scenario: Empty header
- **WHEN** a plugin returns an empty header name
- **THEN** the host refuses to load it and names the plugin

#### Scenario: No webhooks export
- **WHEN** a plugin exports no `webhooks` interface
- **THEN** the host calls no scheme export and sends no route for it

#### Scenario: Plugin built before the export
- **WHEN** a plugin exports `webhooks` from an older contract, without `signature-scheme`
- **THEN** the host refuses to load it with an error naming the plugin and the missing export `signature-scheme`

### Requirement: Scheme matches the host check
For an `hmac-sha256` plugin, the scheme SHALL describe the signature its `handle-webhook` passes to `webhook-signature.verify`: the hex-decoded value of the declared header (name matched case-insensitively, whitespace trimmed) after the declared prefix. Each forge plugin SHALL have a conformance test that checks this.

#### Scenario: Declared header is the one read
- **WHEN** the conformance test signs a delivery as the declared scheme describes and passes it to `handle-webhook`
- **THEN** the signature check succeeds

#### Scenario: Undeclared header
- **WHEN** the conformance test signs a delivery correctly but puts the signature only in another header
- **THEN** `handle-webhook` answers that the signature is not verified

### Requirement: Static credential check by the host
For a `static-credential` plugin the host SHALL check the declared header against the plugin's `webhookSecret` in constant time before it calls `handle-webhook` (`raw`: the trimmed value; `basic`: the decoded `Basic` value, `user:password`). On success it SHALL remove the header and call `handle-webhook` with the delivery marked verified, without a `webhook-signature.verify` call. On failure it SHALL answer not verified without calling the plugin.

#### Scenario: Correct Basic credential
- **WHEN** a delivery carries `Authorization: basic <base64 of the credential>`
- **THEN** the plugin is called, its events count, and the plugin does not see the `Authorization` header

#### Scenario: Wrong raw token
- **WHEN** a raw-token plugin receives a delivery with another token in its header
- **THEN** the delivery is not verified and the plugin is not called

#### Scenario: Missing header
- **WHEN** the declared header is absent
- **THEN** the delivery is not verified and the plugin is not called
