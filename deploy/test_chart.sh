#!/usr/bin/env bash
# Usage: test_chart.sh <helm> <kubeconform> <yq> <kube-linter> <.kube-linter.yaml> <k8s _definitions.json> <crds certificate_v1.json> <Chart.yaml> <values-dev.yaml> <receiver Chart.yaml> <receiver example values>
set -euo pipefail

helm="$1"
kubeconform="$2"
yq="$3"
kube_linter="$4"
KUBE_LINTER_CONFIG="$5"
# The vendored schema repos are located via one known file each: <root>/_definitions.json and <root>/<group>/certificate_v1.json.
k8s_schemas="$(dirname "$6")"
crd_schemas="$(dirname "$(dirname "$7")")"
CHART_FILE="$8"
VALUES_DEV_FILE="$9"
CHART_DIR="$(dirname "$CHART_FILE")"
RECEIVER_CHART_DIR="$(dirname "${10}")"
RECEIVER_VALUES_FILE="${11}"

echo "=== 1. Verifying every key in values.yaml is documented in README.md ==="
check_readme() { # <chart dir>
  # Leaf keys: scalars, arrays and empty maps; the ingress selectors are leaves even though they are maps.
  local leaves key count=0 missing=()
  leaves="$("$yq" '
    .. | select(tag != "!!map" or length == 0
        or (path | join(".")) == "networkPolicy.ingressController.namespaceSelector"
        or (path | join(".")) == "networkPolicy.ingressController.podSelector")
    | path | select(map(select(tag == "!!int")) | length == 0) | join(".")
    | select(test("^networkPolicy\.ingressController\.(namespaceSelector|podSelector)\.") | not)
  ' "$1/values.yaml")"
  while IFS= read -r key; do
    count=$((count + 1))
    grep -qF -- "\`$key\`" "$1/README.md" || missing+=("$key")
  done <<<"$leaves"
  if ((${#missing[@]})); then
    echo "Missing keys in $1/README.md: ${missing[*]}" >&2
    exit 1
  fi
  echo "All $count leaf keys documented in $1/README.md."
}
check_readme "$CHART_DIR"
check_readme "$RECEIVER_CHART_DIR"

echo "=== 2. Running helm lint ==="
HOME="$(mktemp -d)" "$helm" lint "$CHART_DIR"
HOME="$(mktemp -d)" "$helm" lint "$CHART_DIR" -f "$VALUES_DEV_FILE"
HOME="$(mktemp -d)" "$helm" lint "$RECEIVER_CHART_DIR" -f "$RECEIVER_VALUES_FILE"

echo "=== 3. Running kubeconform ==="
# Offline: schemas come from the vendored repos; unknown kinds fail instead of being skipped.
kubeconform_args=(
  -strict -summary
  -schema-location "$k8s_schemas/{{ .ResourceKind }}{{ .KindSuffix }}.json"
  -schema-location "$crd_schemas/{{ .Group }}/{{ .ResourceKind }}_{{ .ResourceAPIVersion }}.json"
)
HOME="$(mktemp -d)" "$helm" template dark-factory "$CHART_DIR" | "$kubeconform" "${kubeconform_args[@]}"
HOME="$(mktemp -d)" "$helm" template dark-factory "$CHART_DIR" -f "$VALUES_DEV_FILE" | "$kubeconform" "${kubeconform_args[@]}"
# A secret store plugin with a login Secret (a key `jwt`) and a projected token for the same plugin.
HOME="$(mktemp -d)" "$helm" template dark-factory "$CHART_DIR" -f "$CHART_DIR/tests/values/secret-store-openbao.yaml" \
  --set secretStore.plugins.openbao.existingSecret=bao-login \
  --set secretStore.plugins.openbao.serviceAccountToken.audience=openbao | "$kubeconform" "${kubeconform_args[@]}"
HOME="$(mktemp -d)" "$helm" template df "$RECEIVER_CHART_DIR" -f "$RECEIVER_VALUES_FILE" \
  --set networkPolicy.enabled=true | "$kubeconform" "${kubeconform_args[@]}"

echo "=== 4. Running kube-linter ==="
# --namespace avoids false positives for objects in the "default" namespace.
HOME="$(mktemp -d)" "$helm" template dark-factory "$CHART_DIR" --namespace dark-factory >"$TEST_TMPDIR/default.yaml"
HOME="$(mktemp -d)" "$helm" template dark-factory "$CHART_DIR" --namespace dark-factory -f "$VALUES_DEV_FILE" >"$TEST_TMPDIR/dev.yaml"
HOME="$(mktemp -d)" "$helm" template df "$RECEIVER_CHART_DIR" --namespace df-edge -f "$RECEIVER_VALUES_FILE" >"$TEST_TMPDIR/receiver.yaml"
"$kube_linter" lint --config "$KUBE_LINTER_CONFIG" "$TEST_TMPDIR/default.yaml" "$TEST_TMPDIR/dev.yaml" "$TEST_TMPDIR/receiver.yaml"
