# ADR-0084: AGPL-3.0 for the application, Apache-2.0 for the contracts and the plugin SDK

- **Status:** Accepted
- **Date:** 2026-12-18
- **Related:** [ADR-0002](0002-wasi-plugins-wasmtime-component-model.md)

## Context

The workspace declared `license = "Apache-2.0"` and the repository had no `LICENSE` file. The project is about to get outside users, plugin authors and client authors. Two goals pull in different directions: improvements to the application, including hosted ones, should stay open, and third parties should be able to implement plugins and clients without license duties.

## Decision

- The application is licensed under `AGPL-3.0-only`. We use `-only`: no project reason for `-or-later` exists, and `-or-later` would hand the choice of future terms to the FSF.
- `contract/` (WIT, protobuf and MCP tool contracts) and `plugins/forge-common` (the shared crate of forge and secret store plugins) are licensed under `Apache-2.0`. Each has its own `LICENSE`; `plugins/forge-common/Cargo.toml` sets the license itself instead of inheriting it.
- The `.wit` and `.proto` files of `contract/` carry an `SPDX-License-Identifier: Apache-2.0` header, because third parties copy them one at a time. The rest of the code base has no per-file headers: the license of a path comes from the nearest `LICENSE` file and `Cargo.toml`. Vendored WASI files keep their origin's license.
- `deny.toml` skips our own (`publish = false`) crates with `[licenses.private] ignore = true`. The allow list for third-party dependencies stays permissive and does not contain the AGPL or any other GPL-family license.

## Consequences

- Modified versions, including hosted ones, must offer their source to their users.
- Some companies ban the AGPL, which limits adoption and contributions from them.
- Dual licensing (a commercial license next to the AGPL) would need a contributor license agreement. Without one, the copyright of every outside contribution stays with its author, so the relicensing to AGPL needed their written consent.
- A new crate needs `publish = false`, otherwise `cargo deny` rejects its license.
- Whether the Claude harness image may be redistributed (`@anthropic-ai/claude-agent-sdk`) is a separate, open question this ADR does not settle.

## Alternatives considered

- **GPL-3.0:** has the network loophole: running a modified version as a hosted service needs no source offer.
- **LGPL-3.0:** has the same loophole, and its relinking duty fits Rust's static linking badly.
- **Apache-2.0 for everything (the previous state):** allows closed hosted forks.
- **AGPL for the contracts and the SDK too:** it is unclear whether a WASM plugin that implements the WIT contract, or a client of the protobuf contract, counts as a combined work. Third parties should not have to answer that, so the contract and SDK stay permissive.
- **`-or-later`:** see Decision.
- **`AGPL-3.0-only` on the `cargo deny` allow list:** a smaller diff, but it would also admit AGPL dependencies.
