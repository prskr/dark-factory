{{/*
Expand the name of the chart.
*/}}
{{- define "dark-factory.name" -}}
{{- default .Chart.Name .Values.nameOverride | trunc 63 | trimSuffix "-" }}
{{- end }}

{{/*
Create a default fully qualified app name.
*/}}
{{- define "dark-factory.fullname" -}}
{{- if .Values.fullnameOverride }}
{{- .Values.fullnameOverride | trunc 63 | trimSuffix "-" }}
{{- else }}
{{- $name := default .Chart.Name .Values.nameOverride }}
{{- if contains $name .Release.Name }}
{{- .Release.Name | trunc 63 | trimSuffix "-" }}
{{- else }}
{{- printf "%s-%s" .Release.Name $name | trunc 63 | trimSuffix "-" }}
{{- end }}
{{- end }}
{{- end }}

{{/*
Create chart name and version as used by the chart label.
*/}}
{{- define "dark-factory.chart" -}}
{{- printf "%s-%s" .Chart.Name .Chart.Version | replace "+" "_" | trunc 63 | trimSuffix "-" }}
{{- end }}

{{/*
Common labels
*/}}
{{- define "dark-factory.labels" -}}
helm.sh/chart: {{ include "dark-factory.chart" . }}
app.kubernetes.io/name: {{ include "dark-factory.name" . }}
app.kubernetes.io/instance: {{ .Release.Name }}
app.kubernetes.io/managed-by: {{ .Release.Service }}
app.kubernetes.io/part-of: dark-factory
app.kubernetes.io/version: {{ .Chart.AppVersion | quote }}
{{- end }}

{{/*
Control plane selector labels
*/}}
{{- define "dark-factory.controlPlane.selectorLabels" -}}
app.kubernetes.io/name: {{ include "dark-factory.name" . }}
app.kubernetes.io/instance: {{ .Release.Name }}
app.kubernetes.io/component: control-plane
{{- end }}

{{/*
Gateway selector labels
*/}}
{{- define "dark-factory.gateway.selectorLabels" -}}
app.kubernetes.io/name: {{ include "dark-factory.name" . }}
app.kubernetes.io/instance: {{ .Release.Name }}
app.kubernetes.io/component: gateway
{{- end }}

{{/*
The `affinity:` of a Deployment pod: the `affinity` override when set, else the pod anti-affinity
preset (`soft`, `hard`, `none`) against pods of the same component, release and revision.
Arguments: dict "ctx" <root context> "values" <component values> "selector" <selector labels template name>
*/}}
{{- define "dark-factory.podAffinity" -}}
{{- if .values.affinity }}
affinity:
  {{- toYaml .values.affinity | nindent 2 }}
{{- else if ne .values.podAntiAffinity "none" }}
{{- $term := dict "topologyKey" "kubernetes.io/hostname" "matchLabelKeys" (list "pod-template-hash") "labelSelector" (dict "matchLabels" (include .selector .ctx | fromYaml)) }}
affinity:
  podAntiAffinity:
    {{- if eq .values.podAntiAffinity "hard" }}
    requiredDuringSchedulingIgnoredDuringExecution:
      - {{- toYaml $term | nindent 8 }}
    {{- else }}
    preferredDuringSchedulingIgnoredDuringExecution:
      - weight: 100
        podAffinityTerm:
          {{- toYaml $term | nindent 10 }}
    {{- end }}
{{- end }}
{{- end }}

{{/*
Gateway mount path of the Git mirror emptyDir, also rendered as gateway.mirrorDir
*/}}
{{- define "dark-factory.gateway.mirrorDir" -}}
/var/lib/dark-factory/git-mirrors
{{- end }}

{{/*
Host name of the gateway Git proxy in sandbox remote URLs and the gateway certificate
*/}}
{{- define "dark-factory.gateway.gitHost" -}}
{{ include "dark-factory.fullname" . }}-gateway.{{ .Release.Namespace }}.svc
{{- end }}

{{/*
Control plane image reference (supports digest or tag)
*/}}
{{- define "dark-factory.controlPlane.image" -}}
{{- if .Values.image.controlPlane.digest }}
{{- printf "%s@%s" .Values.image.controlPlane.repository .Values.image.controlPlane.digest }}
{{- else }}
{{- printf "%s:%s" .Values.image.controlPlane.repository (.Values.image.controlPlane.tag | default .Chart.AppVersion) }}
{{- end }}
{{- end }}

{{/*
Runtime image reference (supports digest or tag)
*/}}
{{- define "dark-factory.runtime.image" -}}
{{- if .Values.image.runtime.digest }}
{{- printf "%s@%s" .Values.image.runtime.repository .Values.image.runtime.digest }}
{{- else }}
{{- printf "%s:%s" .Values.image.runtime.repository (.Values.image.runtime.tag | default .Chart.AppVersion) }}
{{- end }}
{{- end }}

{{/*
Claude Code harness image reference (supports digest or tag)
*/}}
{{- define "dark-factory.harness.claudeCode.image" -}}
{{- $img := .Values.image.harness.claudeCode -}}
{{- if $img.digest }}
{{- printf "%s@%s" $img.repository $img.digest }}
{{- else }}
{{- printf "%s:%s" $img.repository (required "image.harness.claudeCode.tag or .digest is required (the harness is tagged with its adapter version, not the chart appVersion)" $img.tag) }}
{{- end }}
{{- end }}

{{/*
OpenCode harness image reference (supports digest or tag)
*/}}
{{- define "dark-factory.harness.opencode.image" -}}
{{- $img := .Values.image.harness.opencode -}}
{{- if $img.digest }}
{{- printf "%s@%s" $img.repository $img.digest }}
{{- else }}
{{- printf "%s:%s" $img.repository (required "image.harness.opencode.tag or .digest is required (the harness is tagged with its OpenCode version, not the chart appVersion)" $img.tag) }}
{{- end }}
{{- end }}

{{/*
Mistral Vibe harness image reference (supports digest or tag)
*/}}
{{- define "dark-factory.harness.mistralVibe.image" -}}
{{- $img := .Values.image.harness.mistralVibe -}}
{{- if $img.digest }}
{{- printf "%s@%s" $img.repository $img.digest }}
{{- else }}
{{- printf "%s:%s" $img.repository (required "image.harness.mistralVibe.tag or .digest is required (the harness is tagged with its Vibe version, not the chart appVersion)" $img.tag) }}
{{- end }}
{{- end }}

{{/*
Control plane ServiceAccount name
*/}}
{{- define "dark-factory.controlPlane.serviceAccountName" -}}
{{- default (printf "%s-control-plane" (include "dark-factory.fullname" .)) .Values.controlPlane.serviceAccountName }}
{{- end }}

{{/*
Gateway ServiceAccount name
*/}}
{{- define "dark-factory.gateway.serviceAccountName" -}}
{{- default (printf "%s-gateway" (include "dark-factory.fullname" .)) .Values.gateway.serviceAccountName }}
{{- end }}

{{/*
Cluster-scoped name base: release namespace and fullname, so releases with the same name in
different namespaces do not collide on cluster-scoped objects, in the cert-manager namespace or in
shared cluster target namespaces. At most 40 characters, so that base plus the longest suffix
(`-cluster-targets-reader`, 23) stays within 63; a longer base keeps its first 31 characters and
gets an 8-character hash of the full base, so two long namespaces with the same prefix still differ.
*/}}
{{- define "dark-factory.clusterScoped.base" -}}
{{- $base := printf "%s-%s" .Release.Namespace (include "dark-factory.fullname" .) }}
{{- if gt (len $base) 40 }}
{{- printf "%s-%s" ($base | trunc 31 | trimSuffix "-") ($base | sha256sum | trunc 8) }}
{{- else }}
{{- $base }}
{{- end }}
{{- end }}

{{/*
Name of the issuer that signs all certificates (control plane, gateway, sandboxes)
*/}}
{{- define "dark-factory.issuer.name" -}}
{{- if .Values.tls.ca.create }}
{{- printf "%s-ca-issuer" (include "dark-factory.clusterScoped.base" .) }}
{{- else }}
{{- .Values.tls.ca.existingIssuer.name }}
{{- end }}
{{- end }}

{{/*
Kind of the issuer that signs all certificates. The chart-created CA is always a ClusterIssuer:
sandbox certificates are requested from the sandbox namespace and can only use a ClusterIssuer.
*/}}
{{- define "dark-factory.issuer.kind" -}}
{{- if .Values.tls.ca.create }}ClusterIssuer{{- else }}{{ .Values.tls.ca.existingIssuer.kind | default "ClusterIssuer" }}{{- end }}
{{- end }}

{{/*
Certificate Issuer reference
*/}}
{{- define "dark-factory.issuerRef" -}}
name: {{ include "dark-factory.issuer.name" . }}
kind: {{ include "dark-factory.issuer.kind" . }}
group: cert-manager.io
{{- end }}

{{/*
Secret holding the lifecycle event signing key: the existing one or the chart's Certificate.
*/}}
{{- define "dark-factory.lifecycleEvents.secretName" -}}
{{- .Values.lifecycleEvents.signingKey.existingSecret | default (printf "%s-lifecycle-events-key" (include "dark-factory.fullname" .)) }}
{{- end }}

{{/*
Kind of the issuer for sandbox client certificates. Sandbox certificates are requested from the
sandbox namespace, where only a ClusterIssuer can be referenced, so anything else is refused.
*/}}
{{- define "dark-factory.sandbox.issuerKind" -}}
{{- $kind := .Values.sandboxNamespace.issuerKind | default (include "dark-factory.issuer.kind" .) }}
{{- if ne $kind "ClusterIssuer" }}
{{- fail (printf "sandbox certificates need a ClusterIssuer but the issuer kind is %q: set sandboxNamespace.issuerName and sandboxNamespace.issuerKind=ClusterIssuer (or use tls.ca.existingIssuer.kind=ClusterIssuer)" $kind) }}
{{- end }}
{{- $kind }}
{{- end }}

{{/*
Fails with the new home of a value that moved or went away. Renders nothing otherwise.
*/}}
{{- define "dark-factory.sandbox.refuseOldKeys" -}}
{{- range $key := list "runtimeClassName" "imagePullSecrets" "serviceAccountName" }}
{{- if hasKey $.Values.sandboxNamespace $key }}
{{- fail (printf "sandboxNamespace.%s moved to sandbox.%s: move the value and remove the old key" $key $key) }}
{{- end }}
{{- end }}
{{- if hasKey .Values.sandboxNamespace "limitRange" }}
{{- fail "sandboxNamespace.limitRange was removed: the chart renders no LimitRange, the sandbox size is sandbox.resources (defaultRequestCpu -> requests.cpu, defaultRequestMemory -> requests.memory, defaultCpu -> limits.cpu, defaultMemory -> limits.memory)" }}
{{- end }}
{{- end }}

{{/*
Fails when sandbox.resources or sandbox.sidecarDefaultResources lacks a cpu or memory request
or limit: the sandbox ResourceQuota rejects every pod with a container without all four.
*/}}
{{- define "dark-factory.sandbox.checkQuota" -}}
{{- $missing := list }}
{{- range $key := list "resources" "sidecarDefaultResources" }}
{{- $resources := get $.Values.sandbox $key | default dict }}
{{- range $kind := list "requests" "limits" }}
{{- range $name := list "cpu" "memory" }}
{{- if not (get (get $resources $kind | default dict) $name) }}
{{- $missing = append $missing (printf "sandbox.%s.%s.%s" $key $kind $name) }}
{{- end }}
{{- end }}
{{- end }}
{{- end }}
{{- if $missing }}
{{- fail (printf "the sandbox ResourceQuota needs a cpu and a memory request and limit on every sandbox pod, but %s are not set: set them, or use an existing namespace (sandboxNamespace.create=false)" (join ", " $missing)) }}
{{- end }}
{{- end }}

{{/*
The `requests` and `limits` maps of a resources value, at the indentation of a `sandbox` key.
*/}}
{{- define "dark-factory.sandbox.resourceMaps" -}}
{{- $resources := . | default dict }}
{{- range $kind := list "requests" "limits" }}
{{- $entries := get $resources $kind | default dict }}
{{- if $entries }}
    {{ $kind }}:
{{- range $name, $quantity := $entries }}
      {{ $name | quote }}: {{ $quantity | quote }}
{{- end }}
{{- else }}
    {{ $kind }}: {}
{{- end }}
{{- end }}
{{- end }}

{{/*
The `sandbox:` section of the instance configuration (shared by the config and migrate ConfigMaps).
*/}}
{{- define "dark-factory.sandboxConfig" -}}
{{- include "dark-factory.sandbox.refuseOldKeys" . -}}
sandbox:
  {{- with .Values.sandbox.defaultImage }}
  defaultImage: {{ . | quote }}
  {{- end }}
  logLevel: {{ .Values.sandbox.logLevel | quote }}
  landlock: {{ .Values.sandbox.landlock | quote }}
  gitNetworkTimeoutSeconds: {{ .Values.sandbox.gitNetworkTimeoutSeconds }}
  namespace: {{ .Values.sandboxNamespace.name | quote }}
  instanceNamespace: {{ .Release.Namespace | quote }}
  serviceAccountName: {{ .Values.sandbox.serviceAccountName | quote }}
  {{- if hasKey .Values.sandboxNamespace "storageClass" }}
  storageClass: {{ .Values.sandboxNamespace.storageClass | quote }}
  {{- end }}
  pvcSize: {{ .Values.sandboxNamespace.pvcSize | quote }}
  readOnlyDataSizeLimit: {{ .Values.sandboxNamespace.readOnlyDataSizeLimit | quote }}
  {{- if hasKey .Values.sandbox "runtimeClassName" }}
  runtimeClassName: {{ .Values.sandbox.runtimeClassName | quote }}
  {{- end }}
  issuerName: {{ .Values.sandboxNamespace.issuerName | default (include "dark-factory.issuer.name" .) | quote }}
  issuerKind: {{ include "dark-factory.sandbox.issuerKind" . | quote }}
  issuerGroup: {{ .Values.sandboxNamespace.issuerGroup | quote }}
  certificateDuration: {{ .Values.sandboxNamespace.certificateDuration | quote }}
  certificateRenewBefore: {{ .Values.sandboxNamespace.certificateRenewBefore | quote }}
  runtimeImage: {{ include "dark-factory.runtime.image" . | quote }}
  clusterDomain: {{ .Values.sandboxNamespace.clusterDomain | quote }}
  controlPlaneServiceName: {{ printf "%s-control-plane" (include "dark-factory.fullname" .) | quote }}
  gatewayServiceName: {{ printf "%s-gateway" (include "dark-factory.fullname" .) | quote }}
  controlPlaneTlsServerName: {{ printf "%s-control-plane" (include "dark-factory.fullname" .) | quote }}
  {{- with .Values.sandbox.imagePullSecrets }}
  imagePullSecrets:
    {{- range . }}
    - {{ .name | quote }}
    {{- end }}
  {{- end }}
  {{- with .Values.sandbox.nodeSelector }}
  nodeSelector:
    {{- toYaml . | nindent 4 }}
  {{- end }}
  {{- with .Values.sandbox.tolerations }}
  tolerations:
    {{- toYaml . | nindent 4 }}
  {{- end }}
  {{- with .Values.sandbox.affinity }}
  affinity:
    {{- toYaml . | nindent 4 }}
  {{- end }}
  resources:
    {{- include "dark-factory.sandbox.resourceMaps" .Values.sandbox.resources }}
  sharedDirSizeLimit: {{ .Values.sandbox.sharedDirSizeLimit | quote }}
  sidecarDefaultResources:
    {{- include "dark-factory.sandbox.resourceMaps" .Values.sandbox.sidecarDefaultResources }}
  {{- if .Values.sandboxNamespace.controlPlaneIp }}
  controlPlaneIp: {{ .Values.sandboxNamespace.controlPlaneIp | quote }}
  {{- end }}
  {{- if .Values.sandboxNamespace.gatewayIp }}
  gatewayIp: {{ .Values.sandboxNamespace.gatewayIp | quote }}
  {{- end }}
{{- end }}

{{/*
The `imageBuild:` section of the instance configuration; nothing while image builds are off.
The namespace is `buildNamespace.name`.
*/}}
{{- define "dark-factory.imageBuildConfig" -}}
{{- with .Values.imageBuild }}
{{- if .enabled }}
imageBuild:
  namespace: {{ $.Values.buildNamespace.name | quote }}
  registryPrefix: {{ required "imageBuild.registryPrefix is required with imageBuild.enabled" .registryPrefix | quote }}
  pushSecret: {{ required "imageBuild.pushSecret is required with imageBuild.enabled" .pushSecret | quote }}
  retentionSeconds: {{ .retentionSeconds | int }}
  builder:
    image: {{ .builder.image | quote }}
    {{- with .builder.args }}
    args: {{ toJson . }}
    {{- end }}
  pusher:
    image: {{ .pusher.image | quote }}
    {{- with .pusher.args }}
    args: {{ toJson . }}
    {{- end }}
  deadlineSeconds: {{ .deadlineSeconds }}
  {{- if hasKey . "maxConcurrent" }}
  maxConcurrent: {{ .maxConcurrent }}
  {{- end }}
  {{- with .nodeSelector }}
  nodeSelector:
    {{- toYaml . | nindent 4 }}
  {{- end }}
  {{- with .tolerations }}
  tolerations:
    {{- toYaml . | nindent 4 }}
  {{- end }}
  resources:
    {{- $resources := .resources | default dict }}
    {{- range $kind := list "requests" "limits" }}
    {{- $entries := get $resources $kind | default dict }}
    {{- if $entries }}
    {{ $kind }}:
      {{- range $name, $quantity := $entries }}
      {{ $name | quote }}: {{ $quantity | quote }}
      {{- end }}
    {{- else }}
    {{ $kind }}: {}
    {{- end }}
    {{- end }}
{{- end }}
{{- end }}
{{- end }}

{{/*
Whether the control plane and gateway serve Prometheus metrics
*/}}
{{- define "dark-factory.telemetry.prometheus" -}}
{{- if has "prometheus" .Values.telemetry.metrics.exporters }}true{{- end }}
{{- end }}

{{/*
OTEL_* environment of the control plane and gateway containers.
Arguments: dict "ctx" <root context> "component" <service name suffix>
*/}}
{{- define "dark-factory.telemetry.env" -}}
{{- $t := .ctx.Values.telemetry -}}
- name: OTEL_SERVICE_NAME
  value: {{ printf "dark-factory-%s" .component | quote }}
- name: OTEL_METRICS_EXPORTER
  value: {{ if $t.metrics.exporters }}{{ join "," $t.metrics.exporters | quote }}{{ else }}"none"{{ end }}
{{- if has "prometheus" $t.metrics.exporters }}
- name: OTEL_EXPORTER_PROMETHEUS_PORT
  value: {{ $t.metrics.port | quote }}
{{- end }}
- name: OTEL_TRACES_EXPORTER
  value: {{ if $t.traces.enabled }}"otlp"{{ else }}"none"{{ end }}
{{- if $t.traces.enabled }}
- name: OTEL_TRACES_SAMPLER
  value: {{ $t.traces.sampler | quote }}
{{- if $t.traces.samplerArg }}
- name: OTEL_TRACES_SAMPLER_ARG
  value: {{ $t.traces.samplerArg | quote }}
{{- end }}
{{- end }}
{{- if $t.otlp.endpoint }}
- name: OTEL_EXPORTER_OTLP_ENDPOINT
  value: {{ $t.otlp.endpoint | quote }}
- name: OTEL_EXPORTER_OTLP_PROTOCOL
  value: {{ $t.otlp.protocol | quote }}
{{- if $t.otlp.insecure }}
- name: OTEL_EXPORTER_OTLP_INSECURE
  value: "true"
{{- end }}
{{- if $t.otlp.headersSecret }}
- name: OTEL_EXPORTER_OTLP_HEADERS
  valueFrom:
    secretKeyRef:
      name: {{ $t.otlp.headersSecret | quote }}
      key: headers
{{- end }}
{{- end }}
{{- end }}

{{/*
NetworkPolicy ingress rule that lets the metrics scraper reach the metrics port; renders nothing
without a scraper namespace selector or without Prometheus metrics. Only a
`kubernetes.io/metadata.name` selector that names the sandbox namespace is rejected; other labels
the sandbox namespace shares with the selector are not checked (its default-deny egress blocks
sandboxes anyway).
*/}}
{{- define "dark-factory.netpol.scraper" -}}
{{- $scraper := .Values.networkPolicy.metricsScraper -}}
{{- if eq (index $scraper.namespaceSelector "kubernetes.io/metadata.name" | default "") .Values.sandboxNamespace.name -}}
{{- fail "networkPolicy.metricsScraper.namespaceSelector must not select the sandbox namespace: sandboxes must not reach the metrics port" -}}
{{- end -}}
{{- if and $scraper.namespaceSelector (include "dark-factory.telemetry.prometheus" .) -}}
- from:
    - namespaceSelector:
        matchLabels:
          {{- toYaml $scraper.namespaceSelector | nindent 10 }}
      {{- if $scraper.podSelector }}
      podSelector:
        matchLabels:
          {{- toYaml $scraper.podSelector | nindent 10 }}
      {{- end }}
  ports:
    - protocol: TCP
      port: {{ .Values.telemetry.metrics.port }}
{{- end }}
{{- end }}

{{/*
Fails the render when the health port of a component equals another port of it (the bind would
fail at start), or `telemetry.metrics.port`. Takes `ctx` (the root
context), `values` (`.Values.controlPlane` or `.Values.gateway`) and its key `name`; renders nothing.
*/}}
{{- define "dark-factory.checkHealthPort" -}}
{{- range $key, $port := .values.ports -}}
{{- if and (ne $key "health") (eq (int $port) (int $.values.ports.health)) -}}
{{- fail (printf "%s.ports.health and %s.ports.%s are both %v: set a different %s.ports.health" $.name $.name $key $port $.name) -}}
{{- end -}}
{{- end -}}
{{- if eq (int .ctx.Values.telemetry.metrics.port) (int .values.ports.health) -}}
{{- fail (printf "%s.ports.health and telemetry.metrics.port are both %v: set a different %s.ports.health" .name .values.ports.health .name) -}}
{{- end -}}
{{- end }}

{{/*
Plugin image reference of the entry `.plugin` (supports digest or tag; an empty tag is the appVersion)
*/}}
{{- define "dark-factory.plugin.image" -}}
{{- $img := .plugin.image -}}
{{- if $img.digest }}
{{- printf "%s@%s" $img.repository $img.digest }}
{{- else }}
{{- printf "%s:%s" $img.repository ($img.tag | default .Chart.AppVersion) }}
{{- end }}
{{- end }}

{{/*
The `webhookReceiver:` section of the instance configuration; nothing without an address.
*/}}
{{- define "dark-factory.webhookReceiverConfig" -}}
{{- with .Values.webhookReceiver }}
{{- if .address }}
webhookReceiver:
  address: {{ .address | quote }}
  id: {{ required "webhookReceiver.id is required with webhookReceiver.address" .id | quote }}
  {{- with .publicUrl }}
  publicUrl: {{ . | quote }}
  {{- end }}
  {{- with .retention }}
  retention: {{ . | quote }}
  {{- end }}
  {{- with .signingKey }}{{- with .ref }}
  signingKey:
    ref: {{ . | quote }}
  {{- end }}{{- end }}
  {{- with .tls }}{{- with .ca }}
  tls:
    ca: {{ . | quote }}
  {{- end }}{{- end }}
{{- end }}
{{- end }}
{{- end }}

{{/*
The `plugins:` section of the instance configuration
*/}}
{{- define "dark-factory.pluginsConfig" -}}
{{- if .Values.plugins }}
plugins:
  {{- range $name, $plugin := .Values.plugins }}
  {{ $name | quote }}:
    path: {{ ternary (printf "/plugins/%s/plugin.wasm" $name) $plugin.path (not (empty $plugin.image)) | quote }}
    callTimeoutSeconds: {{ $plugin.callTimeoutSeconds | default 30 }}
    memoryMib: {{ $plugin.memoryMib | default 64 }}
    settings: {{ $plugin.settings | default dict | toJson }}
    {{- with $plugin.hosts }}
    hosts: {{ toJson . }}
    {{- end }}
    {{- with $plugin.authScheme }}
    authScheme: {{ quote . }}
    {{- end }}
    {{- with $plugin.extraHosts }}
    extraHosts: {{ toJson . }}
    {{- end }}
    {{- if $plugin.webhookReceiver }}
    {{- if not ($.Values.webhookReceiver | default dict).address }}
    {{- fail (printf "plugins.%s.webhookReceiver needs webhookReceiver.address, which is not set" $name) }}
    {{- end }}
    webhookReceiver: true
    {{- end }}
    {{- $webhook := $plugin.webhookSecret | default dict }}
    webhookSecret:
      {{- if $webhook.ref }}
      ref: {{ $webhook.ref | quote }}
      generate: false
      {{- else if $webhook.existingSecret }}
      ref: {{ printf "k8s://%s/%s" $webhook.existingSecret ($webhook.key | default "secret") | quote }}
      generate: false
      {{- else if $.Values.secretStore.generatedPrefix }}
      ref: {{ printf "%s/%s-webhook-%s" $.Values.secretStore.generatedPrefix (include "dark-factory.fullname" $) $name | quote }}
      generate: true
      {{- else }}
      ref: {{ printf "k8s://%s-webhook-%s/secret" (include "dark-factory.fullname" $) $name | quote }}
      generate: true
      {{- end }}
  {{- end }}
{{- end }}
{{- end }}

{{/*
The `secretStore:` section of the instance configuration. Fails on entries the schema cannot compare.
*/}}
{{- define "dark-factory.secretStoreConfig" -}}
{{- $store := .Values.secretStore }}
{{- $schemes := dict }}
{{- range $name, $plugin := $store.plugins }}
{{- if eq $plugin.scheme "k8s" }}
{{- fail (printf "secretStore.plugins.%s.scheme must not be k8s: the Kubernetes store always serves it" $name) }}
{{- end }}
{{- if hasKey $schemes $plugin.scheme }}
{{- fail (printf "secretStore.plugins: scheme %s is used by %s and %s" $plugin.scheme (get $schemes $plugin.scheme) $name) }}
{{- end }}
{{- $_ := set $schemes $plugin.scheme $name }}
{{- end }}
{{- if $store.generatedPrefix }}
{{- if not (hasKey $schemes (regexReplaceAll "://.*$" $store.generatedPrefix "")) }}
{{- fail (printf "secretStore.generatedPrefix %q has a scheme that no secretStore.plugins entry serves" $store.generatedPrefix) }}
{{- end }}
{{- end }}
secretStore:
  cacheTtlSeconds: {{ $store.cacheTtlSeconds }}
  {{- with $store.generatedPrefix }}
  generatedPrefix: {{ quote . }}
  {{- end }}
  {{- if $store.plugins }}
  plugins:
    {{- range $name, $plugin := $store.plugins }}
    {{ $name | quote }}:
      path: {{ ternary (printf "/secret-stores/%s/plugin.wasm" $name) $plugin.path (not (empty $plugin.image)) | quote }}
      scheme: {{ $plugin.scheme | quote }}
      settings: {{ $plugin.settings | default dict | toJson }}
      {{- if $plugin.existingSecret }}
      settingsDir: {{ printf "/etc/dark-factory/secret-stores/%s" $name | quote }}
      {{- end }}
      {{- if and $plugin.serviceAccountToken $plugin.serviceAccountToken.audience }}
      settingFiles: {{ dict "jwt" (printf "/var/run/secrets/dark-factory/secret-stores/%s/jwt" $name) | toJson }}
      {{- end }}
      {{- with $plugin.extraHosts }}
      extraHosts: {{ toJson . }}
      {{- end }}
      {{- with $plugin.callTimeoutSeconds }}
      callTimeoutSeconds: {{ . }}
      {{- end }}
      {{- with $plugin.memoryMib }}
      memoryMib: {{ . }}
      {{- end }}
    {{- end }}
  {{- end }}
{{- end }}
