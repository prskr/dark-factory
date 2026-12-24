{{- define "webhook-receiver.fullname" -}}
{{- if .Values.fullnameOverride }}
{{- .Values.fullnameOverride | trunc 55 | trimSuffix "-" }}
{{- else }}
{{- $name := default .Chart.Name .Values.nameOverride }}
{{- if contains $name .Release.Name }}
{{- .Release.Name | trunc 55 | trimSuffix "-" }}
{{- else }}
{{- printf "%s-%s" .Release.Name $name | trunc 55 | trimSuffix "-" }}
{{- end }}
{{- end }}
{{- end }}

{{- define "webhook-receiver.selectorLabels" -}}
app.kubernetes.io/name: {{ default .Chart.Name .Values.nameOverride }}
app.kubernetes.io/instance: {{ .Release.Name }}
{{- end }}

{{- define "webhook-receiver.labels" -}}
helm.sh/chart: {{ printf "%s-%s" .Chart.Name .Chart.Version | replace "+" "_" | trunc 63 | trimSuffix "-" }}
{{ include "webhook-receiver.selectorLabels" . }}
app.kubernetes.io/managed-by: {{ .Release.Service }}
app.kubernetes.io/part-of: dark-factory
app.kubernetes.io/version: {{ .Chart.AppVersion | quote }}
{{- end }}

{{/*
Secret of the gRPC certificate: the existing one or the chart's Certificate; empty with ACME.
*/}}
{{- define "webhook-receiver.grpcSecretName" -}}
{{- if .Values.grpc.tls.certManager.issuerRef.name }}
{{- include "webhook-receiver.fullname" . }}-grpc-tls
{{- else }}
{{- .Values.grpc.tls.existingSecret }}
{{- end }}
{{- end }}

{{/*
The receiver's configuration file. JSON strings and arrays are valid TOML values.
*/}}
{{- define "webhook-receiver.config" -}}
{{- $grpc := .Values.grpc.tls }}
{{- $webhook := .Values.webhook.tls }}
{{- $sources := 0 }}
{{- range list $grpc.existingSecret $grpc.certManager.issuerRef.name $grpc.acme }}
{{- if . }}{{ $sources = add1 $sources }}{{ end }}
{{- end }}
{{- if ne (int $sources) 1 }}
{{- fail (printf "grpc.tls needs exactly one certificate source (existingSecret, certManager.issuerRef.name or acme), %d are set" (int $sources)) }}
{{- end }}
{{- if and $webhook.existingSecret $webhook.acme }}
{{- fail "webhook.tls: set existingSecret or acme, not both" }}
{{- end }}
{{- if and $grpc.acme (not $webhook.acme) }}
{{- fail "webhook.tls.acme must be true with grpc.tls.acme: the ACME challenge is answered on the webhook port" }}
{{- end }}
trustedProxies = {{ toJson .Values.trustedProxies }}

[auth]
id = {{ required "auth.id is required" .Values.auth.id | toJson }}
{{- if not .Values.auth.publicKeys }}{{ fail "auth.publicKeys is required" }}{{ end }}
publicKeys = {{ toJson .Values.auth.publicKeys }}

[retention]
maxAge = {{ toJson .Values.retention.maxAge }}
maxBytes = {{ int64 .Values.retention.maxBytes }}

[delivery]
inFlight = {{ int64 .Values.delivery.inFlight }}

[rateLimit]
perMinute = {{ int64 .Values.rateLimit.perMinute }}
{{- if $webhook.acme }}

[webhook.tls]
acme = true
{{- else if $webhook.existingSecret }}

[webhook.tls]
certFile = "/etc/df-webhook-receiver/tls/webhook/tls.crt"
keyFile = "/etc/df-webhook-receiver/tls/webhook/tls.key"
{{- end }}

[grpc.tls]
{{- if $grpc.acme }}
acme = true
{{- else }}
certFile = "/etc/df-webhook-receiver/tls/grpc/tls.crt"
keyFile = "/etc/df-webhook-receiver/tls/grpc/tls.key"
{{- end }}
{{- if or $webhook.acme $grpc.acme }}

[acme]
domains = {{ required "acme.domains is required with ACME" .Values.acme.domains | toJson }}
{{- with .Values.acme.directory }}
directory = {{ toJson . }}
{{- end }}
{{- with .Values.acme.contact }}
contact = {{ toJson . }}
{{- end }}
{{- end }}
{{- end }}
