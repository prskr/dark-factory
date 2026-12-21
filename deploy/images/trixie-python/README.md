# trixie-python: the shared rootfs of the Mistral Vibe live-test images

Task 7.6 of change `mistral-vibe-harness`. One genrule (`:rootfs_tar`, exposed as the image
layer `:rootfs_layer`) extracts the pinned Debian 13 (trixie) packages — python3, ca-certificates,
openssl and their dependencies, declared as `http_file`s in `MODULE.bazel` — into a rootfs
overlay that `deploy/images/fake-model-server` and `deploy/images/vibe-test-project` stack on
the pinned `debian:trixie-slim` base (`@debian_trixie_slim`).

No maintainer scripts run (a genrule cannot run the target architecture's binaries and dpkg
needs root), so:

- the genrule writes `/etc/ca-certificates.conf` itself (one enabled line per certificate of
  the pinned ca-certificates package, like the package postinst does);
- `/etc/ssl/certs` stays empty in the image — `vibe-test-project`'s entrypoint runs the real
  `update-ca-certificates` at container start, inside the target architecture's container.

Verified against a real `apt-get install python3 ca-certificates` on `debian:trixie-slim`: the
extracted rootfs runs python3 3.13 with ssl, and `update-ca-certificates` produces the same
297-entry store.
