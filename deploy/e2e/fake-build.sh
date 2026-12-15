#!/bin/sh
# Builder and pusher of the image builds in the e2e cluster (design D7 of `project-image-builds`),
# one script for both: `fake-build builder` and `fake-build pusher <digest>`. The test project image
# carries it at /opt/harness/bin/fake-build, `deploy/values-e2e.yaml` starts it through the
# `args` of both containers (the image has no entrypoint, so the arguments are the command). It
# builds nothing and pushes nothing.
#
# builder: prints the Containerfile as the build log, fails when it contains FAIL, waits while it
#          contains SLOW (the test cancels the build meanwhile), writes an empty tarball.
# pusher:  writes `<image>@<digest>` to the termination log, the way `crane push --image-refs` does;
#          the digest is the one of the preloaded test project image (`just e2e-local`).
set -eu

case "${1:-}" in
builder)
    while IFS= read -r line; do
        printf '%s\n' "$line"
    done <"$DF_CONTAINERFILE"
    if grep -q FAIL "$DF_CONTAINERFILE"; then
        echo "error: the Containerfile asks for a failure" >&2
        exit 1
    fi
    if grep -q SLOW "$DF_CONTAINERFILE"; then
        sleep 3600
    fi
    : >"$DF_OUTPUT"
    ;;
pusher)
    echo "pushing $DF_IMAGE_REF"
    printf '%s@%s\n' "$DF_IMAGE_REF" "$2" >/dev/termination-log
    ;;
*)
    echo "usage: fake-build builder | pusher <digest>" >&2
    exit 2
    ;;
esac
