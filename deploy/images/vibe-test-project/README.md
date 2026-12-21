# vibe-test-project

The test project image of the Mistral Vibe live test (task 7.6 of change
`mistral-vibe-harness`): a project image whose system CA store holds a CA other than the
instance CA, which the scenario "Tools keep their CA store" needs. Never pushed; the live
test loads it with `:load` and runs it as `df-vibe-test-project:test`.

- Base: the pinned `debian:trixie-slim` (`@debian_trixie_slim`) plus the shared
  `//deploy/images/trixie-python` rootfs — python3, ca-certificates and openssl from pinned
  snapshot.debian.org packages, extracted without maintainer scripts.
- The second test CA of `//deploy/images/fake-model-server` (`certs/second-ca.crt`, issued
  like the chart's cert-manager CA issuer: ECDSA P-384, critical basicConstraints/keyUsage,
  SKID/AKID), installed at `/usr/local/share/ca-certificates/df-test-second-ca.crt`.
- `entrypoint.sh`: runs the real `update-ca-certificates` at container start — the image
  build cannot (a genrule cannot run the target architecture's openssl, and the build must
  cross-compile) — which builds `/etc/ssl/certs` from the pinned ca-certificates package
  plus the second CA, then execs the requested command. The store is therefore a real
  Debian-style store (bundle + hashed directory), like a project image built with apt.

Targets: `:image` (index over amd64 + arm64), `:oci_layout`, `:digest`, `:load` (loads
`df-vibe-test-project:test` into the local daemon; the loader is built for the host
platform).
