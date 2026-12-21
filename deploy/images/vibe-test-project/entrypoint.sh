#!/bin/sh
# Entrypoint of the vibe-test-project image (task 7.6 of change mistral-vibe-harness).
#
# The image is built from pinned .deb files without maintainer scripts (deploy/images/
# trixie-python), so /etc/ssl/certs is empty and the second test CA below
# /usr/local/share/ca-certificates is not in the store yet. A Bazel genrule cannot run the
# target architecture's openssl to build the store at image build time (the build must also
# cross-compile), so the store is built here, at container start, with the real
# update-ca-certificates inside the target architecture's container: the mozilla certificates
# of the pinned ca-certificates package (listed in /etc/ca-certificates.conf, which the
# rootfs genrule writes) plus this image's second test CA. The live test may instead pre-build
# the store in a root container and mount it read-only, which skips this step (fix round 7).
# Then the requested command runs.
set -e
# Build the store only when it is missing: the live test pre-builds it in a root container
# (update-ca-certificates needs root) and mounts it read-only, so the harness containers can
# run as the non-root sandbox user like in the pod (fix round 7).
if [ ! -s /etc/ssl/certs/ca-certificates.crt ]; then
  update-ca-certificates >&2
fi
exec "$@"
