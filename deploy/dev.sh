#!/usr/bin/env bash
set -euo pipefail
export PATH="$PATH:$HOME/.local/bin:/opt/homebrew/bin:/usr/local/bin"

if [[ -z "${RUNFILES_DIR:-}" && -d "${0}.runfiles" ]]; then
  export RUNFILES_DIR="${0}.runfiles"
fi

PUSH_IMAGES="$1"
CP_DIGEST_FILE="$2"
RT_DIGEST_FILE="$3"
TP_DIGEST_FILE="$4"
HARNESS_PUSH="$5"
HARNESS_DIGEST_FILE="$6"
OPENCODE_PUSH="$7"
OPENCODE_DIGEST_FILE="$8"
MISTRAL_VIBE_PUSH="$9"
MISTRAL_VIBE_DIGEST_FILE="${10}"
CHART_FILE="${11}"
VALUES_DEV_FILE="${12}"
shift 12

# then one name=helmkey=digestfile per plugin; everything after them goes to helm
PLUGIN_SETS=()
PLUGIN_LINES=()
while [[ $# -gt 0 && "$1" != -* && "$1" == *=*=* ]]; do
  IFS='=' read -r plugin_name helm_key digest_file <<<"$1"
  plugin_digest="$(tr -d '[:space:]' < "$digest_file")"
  plugin_repo="${DARK_FACTORY_REGISTRY:-ghcr.io/prskr/dark-factory}/plugin-${plugin_name}"
  PLUGIN_SETS+=(--set "${helm_key}.image.repository=${plugin_repo}" --set "${helm_key}.image.digest=${plugin_digest}")
  PLUGIN_LINES+=("Plugin Image ${plugin_name}: ${plugin_repo}@${plugin_digest}")
  shift
done

CHART_DIR="$(dirname "$CHART_FILE")"

REGISTRY="${DARK_FACTORY_REGISTRY:-ghcr.io/prskr/dark-factory}"
RELEASE="${DARK_FACTORY_RELEASE:-dark-factory}"
NAMESPACE="${DARK_FACTORY_NAMESPACE:-dark-factory-dev}"

CP_REPO="${REGISTRY}/control-plane"
RT_REPO="${REGISTRY}/runtime"
TP_REPO="${REGISTRY}/test-project"

CP_DIGEST="$(tr -d '[:space:]' < "$CP_DIGEST_FILE")"
RT_DIGEST="$(tr -d '[:space:]' < "$RT_DIGEST_FILE")"
TP_DIGEST="$(tr -d '[:space:]' < "$TP_DIGEST_FILE")"
HARNESS_REPO="${REGISTRY}/claude-harness"
HARNESS_DIGEST="$(tr -d '[:space:]' < "$HARNESS_DIGEST_FILE")"
OPENCODE_REPO="${REGISTRY}/opencode-harness"
OPENCODE_DIGEST="$(tr -d '[:space:]' < "$OPENCODE_DIGEST_FILE")"
MISTRAL_VIBE_REPO="${REGISTRY}/mistral-vibe-harness"
MISTRAL_VIBE_DIGEST="$(tr -d '[:space:]' < "$MISTRAL_VIBE_DIGEST_FILE")"

echo "=== Pushing multi-arch OCI images to ${REGISTRY} ==="
# shellcheck disable=SC2086
"$PUSH_IMAGES" ${DARK_FACTORY_PUSH_ARGS:-}
# shellcheck disable=SC2086
"$HARNESS_PUSH" ${DARK_FACTORY_PUSH_ARGS:-}
# shellcheck disable=SC2086
"$OPENCODE_PUSH" ${DARK_FACTORY_PUSH_ARGS:-}
# shellcheck disable=SC2086
"$MISTRAL_VIBE_PUSH" ${DARK_FACTORY_PUSH_ARGS:-}

# Builds deploy/images/<name> (Dockerfile) for amd64 and arm64, pushes ${REGISTRY}/<name>:dev and prints the digest.
push_dockerfile_image() {
  local name="$1" ref="${REGISTRY}/$1:dev" digestfile
  digestfile="$(mktemp)"
  case "$BUILDER" in
  buildah)
    buildah manifest rm "$ref" >/dev/null 2>&1 || true # --manifest appends to an existing list
    # --layers: Buildah caches no build steps by default, so every deploy reran npm/apt (emulated for the foreign arch)
    buildah build --layers --platform "$PLATFORMS" --manifest "$ref" "$IMAGES_DIR/$name" >&2
    # shellcheck disable=SC2086
    buildah manifest push --all ${DARK_FACTORY_BUILDAH_PUSH_ARGS:-} --digestfile "$digestfile" "$ref" "docker://$ref" >&2
    ;;
  docker)
    local meta
    meta="$(mktemp)"
    docker buildx build --platform "$PLATFORMS" --push --tag "$ref" --metadata-file "$meta" "$IMAGES_DIR/$name" >&2
    sed -n 's/.*"containerimage.digest": *"\([^"]*\)".*/\1/p' "$meta" > "$digestfile"
    rm -f "$meta"
    ;;
  *)
    echo "DARK_FACTORY_IMAGE_BUILDER must be buildah or docker, got '${BUILDER}'" >&2
    exit 1
    ;;
  esac
  tr -d '[:space:]' < "$digestfile"
  rm -f "$digestfile"
}

if [[ "${DARK_FACTORY_SKIP_PROJECT_IMAGE:-0}" != "1" ]]; then
  echo "=== Building and pushing the Dockerfile image (claude-project) ==="
  IMAGES_DIR="${BUILD_WORKSPACE_DIRECTORY:-$(cd "$(dirname "$(readlink -f "$0")")/.." && pwd)}/deploy/images"
  PLATFORMS="linux/amd64,linux/arm64"
  BUILDER="${DARK_FACTORY_IMAGE_BUILDER:-$(command -v buildah >/dev/null && echo buildah || echo docker)}"
  PROJECT_DIGEST="$(push_dockerfile_image claude-project)"
  [[ -n "$PROJECT_DIGEST" ]] || { echo "no digest for the pushed project image" >&2; exit 1; }
  echo "Project Image:       ${REGISTRY}/claude-project@${PROJECT_DIGEST}"
fi

echo "Control Plane Image: ${CP_REPO}@${CP_DIGEST}"
echo "Runtime Image:       ${RT_REPO}@${RT_DIGEST}"
echo "Test Project Image:  ${TP_REPO}@${TP_DIGEST}"
printf '%s\n' "${PLUGIN_LINES[@]}"
echo "Harness Image:       ${HARNESS_REPO}@${HARNESS_DIGEST}"

if [[ "${DARK_FACTORY_PUSH_ONLY:-0}" == "1" ]]; then
  echo "DARK_FACTORY_PUSH_ONLY=1 set; skipping helm upgrade."
  exit 0
fi

echo "=== Running helm upgrade --install ${RELEASE} in namespace ${NAMESPACE} ==="
helm upgrade --install "$RELEASE" "$CHART_DIR" \
  --namespace "$NAMESPACE" \
  --create-namespace=false \
  --values "$VALUES_DEV_FILE" \
  --set "image.controlPlane.repository=${CP_REPO}" \
  --set "image.controlPlane.digest=${CP_DIGEST}" \
  --set "image.runtime.repository=${RT_REPO}" \
  --set "image.runtime.digest=${RT_DIGEST}" \
  "${PLUGIN_SETS[@]}" \
  --set "image.harness.claudeCode.repository=${HARNESS_REPO}" \
  --set "image.harness.claudeCode.digest=${HARNESS_DIGEST}" \
  --set "image.harness.opencode.repository=${OPENCODE_REPO}" \
  --set "image.harness.opencode.digest=${OPENCODE_DIGEST}" \
  --set "image.harness.mistralVibe.repository=${MISTRAL_VIBE_REPO}" \
  --set "image.harness.mistralVibe.digest=${MISTRAL_VIBE_DIGEST}" \
  --wait \
  --timeout 3m "$@"
