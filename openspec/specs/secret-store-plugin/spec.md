# secret-store-plugin Specification

## Purpose
Defines secret store plugins: the public `darkfactory:secret-store` WIT contract, how the control plane loads and calls each configured plugin (scheme, login settings, network, errors, retries, limits), and the OpenBao example plugin.

## Requirements

### Requirement: Secret store contract
A secret store plugin SHALL be a WebAssembly component that exports the interface `store` of the WIT package `darkfactory:secret-store@0.1.0` with the functions `get`, `create-if-absent`, `replace` and `delete`. Each takes the secret reference as an opaque string; values are strings. Failures SHALL be the contract's `error` variant. The contract SHALL contain no store-specific concept.

#### Scenario: Component with the export
- **WHEN** `secretStore.plugins.openbao.path` names a component that exports `darkfactory:secret-store/store@0.1.0`
- **THEN** `serve` loads it and logs "secret store plugin loaded" with the plugin name and the scheme

#### Scenario: Forge component as secret store
- **WHEN** `secretStore.plugins.openbao.path` names the Forgejo plugin
- **THEN** `serve` exits at startup with an error naming `secretStore.plugins.openbao` and the missing export

### Requirement: Secret store plugin imports
At load time the host SHALL reject a secret store plugin that imports anything outside its allow-list: `wasi:http`, `wasi:config`, `wasi:io`, `wasi:clocks`, `wasi:cli` and seeding of hash tables. Filesystem, sockets and the `darkfactory:integrations` interfaces SHALL NOT be linked. A rejected import SHALL stop startup, naming the import.

#### Scenario: Filesystem import
- **WHEN** the configured component imports `wasi:filesystem/preopens`
- **THEN** `serve` exits at startup with an error naming `wasi:filesystem/preopens`

### Requirement: Only the configured scheme reaches the plugin
A plugin SHALL receive only references that passed the shared grammar and have its configured scheme. A reference of another scheme passed to the plugin's store directly SHALL fail as invalid for the store, naming the reference, without calling the plugin.

#### Scenario: Kubernetes reference while an OpenBao plugin is configured
- **WHEN** the plugin serves scheme `bao` and `k8s://claude/token` is read
- **THEN** the Kubernetes store answers and the plugin is not called

#### Scenario: Other scheme at the plugin's store
- **WHEN** the plugin's store for `bao` is asked for `azkv://vault/a`
- **THEN** it fails as invalid for the store, naming `azkv://vault/a`, and the plugin is not called

### Requirement: The host supplies stored values
Create-if-absent and replace SHALL pass the value the host chose to the plugin, and the plugin SHALL store exactly that value. The contract SHALL offer no operation that asks the plugin for a new value.

#### Scenario: Generated webhook secret
- **WHEN** the control plane generates a webhook secret for `bao://secret/df/webhook-forgejo` and the store is empty
- **THEN** the plugin receives the generated value in `create-if-absent`, and a later `get` returns the same value

### Requirement: Login settings from files
The plugin SHALL receive through `wasi:config/store` its `settings`, then, read anew for every call, one entry per regular file directly in its `settingsDir` (file name as key, content without trailing line breaks as value; names starting with `.` skipped), then one entry per `settingFiles` item (setting name → file). A later source SHALL win over an earlier one for the same name.

#### Scenario: Rotated token file
- **WHEN** the file `token` in the settings directory changes between two plugin calls
- **THEN** the second call reads the new content as setting `token`

#### Scenario: Kubernetes Secret volume layout
- **WHEN** the settings directory is a mounted Kubernetes Secret with key `token`
- **THEN** the plugin reads setting `token`, and no setting named `..data` or `..<timestamp>` exists

#### Scenario: Setting file wins over the directory
- **WHEN** the settings directory has a file `jwt` with `a` and `settingFiles.jwt` names a file with `b`
- **THEN** the plugin reads setting `jwt` as `b`

#### Scenario: Unreadable settings directory
- **WHEN** the settings directory cannot be read during a call
- **THEN** the call fails as a backend error naming `secretStore.plugins.openbao.settingsDir`, and the plugin is not called

### Requirement: Base URL fixed by the configuration
The host SHALL take the plugin's `base-url` from `secretStore.plugins.<name>.settings` at startup; it SHALL be an `https://` URL without userinfo, query or fragment; `http://` only for a cluster-internal service host (third label `svc`) or with `network.allowPlainHttp`. A missing or invalid `base-url` SHALL stop startup. A file named `base-url` in the settings directory SHALL fail the call as a configuration error.

#### Scenario: Missing base URL
- **WHEN** `secretStore.plugins.openbao.settings` has no `base-url`
- **THEN** `serve` exits at startup with an error naming `secretStore.plugins.openbao.settings.base-url`

#### Scenario: Plain HTTP to a cluster-internal service
- **WHEN** `base-url` is `http://openbao.openbao.svc.cluster.local:8200` and `network.allowPlainHttp` is not set
- **THEN** `serve` starts, and the plugin may send plain HTTP to `openbao.openbao.svc.cluster.local:8200` and to no other host

#### Scenario: Plain HTTP base URL
- **WHEN** `base-url` is `http://bao.dev:8200`
- **THEN** `serve` exits at startup naming `secretStore.plugins.openbao.settings.base-url`, unless `network.allowPlainHttp` is set, in which case the plugin may send plain HTTP to `bao.dev:8200`

#### Scenario: Base URL file
- **WHEN** the settings directory contains a file `base-url`
- **THEN** the call fails as a backend error naming `base-url`, without any outgoing request

### Requirement: Secret store plugin network
The plugin SHALL reach the network only through `wasi:http`, over HTTPS, to the authority of its `base-url` and to `secretStore.plugins.<name>.extraHosts` (`host` or `*.suffix`, port 443). Other requests SHALL fail inside the plugin before any connection. The host SHALL NOT add, replace or remove request headers.

#### Scenario: Request to another host
- **WHEN** the plugin with `base-url: https://bao.example.org` requests `https://evil.example.com/`
- **THEN** the request fails before a connection is opened

#### Scenario: Plugin's own login header
- **WHEN** the plugin sends `X-Vault-Token: t1` to `https://bao.example.org/v1/secret/data/df`
- **THEN** the backend receives `X-Vault-Token: t1` unchanged and no header added by the host

### Requirement: Atomic create-if-absent
A plugin's create-if-absent SHALL be atomic: concurrent calls with different values SHALL all return the one value stored. A plugin that cannot guarantee this SHALL answer `unsupported`, and the host SHALL report a backend error naming the reference and `unsupported`.

#### Scenario: Store without check-and-set as default store
- **WHEN** `generatedPrefix` uses the scheme of a plugin that answers create-if-absent with `unsupported` and a persona needs its signing key
- **THEN** the key is not created and the error names `<generatedPrefix>/df-persona-key-<id>` and `unsupported`

### Requirement: Secret store plugin errors
The host SHALL map plugin errors: `not-found` to not found and `invalid-reference` to invalid for the store, both naming the reference; every other variant to a backend error naming the variant. Plugin text SHALL reach errors only with control characters replaced and cut to 512 bytes.

#### Scenario: Not found
- **WHEN** the plugin answers `get` for `bao://secret/df/a` with `not-found`
- **THEN** the store fails as not found naming `bao://secret/df/a`

#### Scenario: Message with control characters
- **WHEN** the plugin answers with `unauthorized` and a 2000-byte message containing a line break
- **THEN** the error names `unauthorized`, contains no line break, and its plugin text is at most 512 bytes

### Requirement: Secret store plugin retries
The host SHALL retry a call that failed with `unavailable` at most 3 times, 1 s apart, and SHALL return every other error at once.

#### Scenario: Backend restarts
- **WHEN** the plugin answers `unavailable` twice and then returns a value
- **THEN** the read returns the value after three calls

#### Scenario: Unauthorized
- **WHEN** the plugin answers `unauthorized`
- **THEN** the read fails after one call

### Requirement: Secret store plugin limits
Each call SHALL run in a fresh instance, bounded by `secretStore.plugins.<name>.callTimeoutSeconds` (default 30, from 1 to 300) and `secretStore.plugins.<name>.memoryMib` (default 64). Exceeding a bound SHALL fail only that call as a backend error. A timeout outside 1 to 300 SHALL stop startup, naming the key.

#### Scenario: Plugin loops forever
- **WHEN** a call does not return within the timeout
- **THEN** it fails as a backend error and the next call runs in a fresh instance

#### Scenario: No state between calls
- **WHEN** the plugin keeps a value in a global variable during one call
- **THEN** the next call does not see it

### Requirement: Secret store plugin logs
Lines the plugin writes to stderr SHALL be logged as event "plugin stderr" with fields `plugin` (the configured name) and `line`, like forge plugins. The host SHALL NOT log values passed to or returned by the plugin.

#### Scenario: Plugin warning
- **WHEN** the plugin writes `warning: token expires soon` to stderr
- **THEN** a `warn` event "plugin stderr" with `plugin=openbao` is logged

### Requirement: OpenBao example plugin references
The OpenBao plugin SHALL serve `<scheme>://<mount>/<path>[#<field>]` on a KV version 2 mount: the secret at `<path>` in mount `<mount>`, field `<field>` (default `value`). A reference with only one segment SHALL fail as `invalid-reference`.

#### Scenario: Read a field
- **WHEN** `bao://secret/forge/github#token` is read and the secret `forge/github` in mount `secret` holds `{token: t, user: u}`
- **THEN** the value is `t`

#### Scenario: Default field
- **WHEN** `bao://secret/df/webhook-forgejo` is read and the secret holds `{value: w}`
- **THEN** the value is `w`

#### Scenario: Mount only
- **WHEN** `bao://secret` is read
- **THEN** it fails as invalid for the store, without a request to OpenBao

### Requirement: OpenBao example plugin writes
The OpenBao plugin SHALL write only with check-and-set against the version it read (0 for a missing secret). Create SHALL NOT change an existing field; a secret with other fields but not this one SHALL be not found. Replace SHALL keep the other fields. Delete SHALL write the secret without the field and then destroy the versions up to the one it read, never removing the metadata.

#### Scenario: Lost create race
- **WHEN** create-if-absent writes `bao://secret/df/a` and OpenBao rejects the check-and-set because another writer created it
- **THEN** the plugin reads the secret again and returns the stored value

#### Scenario: Replace keeps other fields
- **WHEN** `bao://secret/grants#a` is replaced and the secret holds fields `a` and `b`
- **THEN** the new version holds the new `a` and the old `b`

#### Scenario: Delete the last field
- **WHEN** `bao://secret/grants#b` is deleted and version 3, the one read, holds only `b`
- **THEN** the plugin writes an empty version 4 with check-and-set 3, destroys versions 1 to 3, keeps the metadata, and a later read of `b` is not found

#### Scenario: Concurrent write during delete
- **WHEN** `bao://secret/grants#b` is deleted after reading version 3, and another writer adds field `c` as version 4 before the delete writes
- **THEN** the delete's check-and-set fails, the plugin reads version 4 again, writes version 5 with `c` and without `b`, and `c` is kept

#### Scenario: Create after the last field was deleted
- **WHEN** create-if-absent writes `bao://secret/grants#b` and the latest version is empty
- **THEN** the plugin writes the value with check-and-set against that version and returns it

### Requirement: OpenBao example plugin login
The OpenBao plugin SHALL log in by setting `auth-method`: `token` (setting `token`) or `kubernetes` (`role`, `jwt`, optional `kubernetes-mount`). A missing or unknown setting SHALL fail the call as `config`, naming the setting and never its value.

#### Scenario: Kubernetes login
- **WHEN** `auth-method` is `kubernetes` and a value is read
- **THEN** the plugin logs in at `/v1/auth/kubernetes/login` with `role` and `jwt` and reads with the returned token

#### Scenario: Missing service account token
- **WHEN** `auth-method` is `kubernetes` and `jwt` is not set
- **THEN** the call fails as `config` naming `jwt`

#### Scenario: Unknown login method
- **WHEN** `auth-method` is `approle`
- **THEN** the call fails as `config` naming `auth-method`, without a request to OpenBao
