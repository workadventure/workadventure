{{/*
Expand the name of the chart.
*/}}
{{- define "workadventure.name" -}}
{{- default .Chart.Name .Values.nameOverride | trunc 63 | trimSuffix "-" }}
{{- end }}

{{/*
Reserve eleven characters for the -mapstorage and -moderation Service suffixes.
Keep distinct releases with a common prefix separate after shortening.
*/}}
{{- define "workadventure.fullname" -}}
{{- $name := default .Chart.Name .Values.nameOverride }}
{{- $full := .Release.Name }}
{{- if not (contains $name $full) }}
{{- $full = printf "%s-%s" $full $name }}
{{- end }}
{{- $full = default $full .Values.fullnameOverride | trimSuffix "-" }}
{{- if gt (len $full) 52 }}
{{- printf "%s-%s" (trunc 43 $full | trimSuffix "-") (sha256sum $full | trunc 8) }}
{{- else }}
{{- $full }}
{{- end }}
{{- end }}

{{- /* Ingress NGINX uses regex locations for every path on a host with rewrites. */ -}}
{{- define "workadventure.nginxRegex" -}}
{{- $ingress := .Values.ingress -}}
{{- $annotations := $ingress.annotationsPath | default dict -}}
{{- if and (not $ingress.traefikStripPrefix) (ne $ingress.className "traefik")
    (or (get $annotations "nginx.ingress.kubernetes.io/rewrite-target")
        (eq (toString (get $annotations "nginx.ingress.kubernetes.io/use-regex")) "true")) -}}
true
{{- end -}}
{{- end }}

{{- define "workadventure.preservedPathAnnotations" -}}
{{- omit (.Values.ingress.annotationsPath | default dict) "nginx.ingress.kubernetes.io/use-regex" "nginx.ingress.kubernetes.io/rewrite-target" | toYaml -}}
{{- end }}

{{- define "workadventure.pathAnnotations" -}}
{{- if .Values.ingress.traefikStripPrefix -}}
{{- $annotations := include "workadventure.preservedPathAnnotations" . | fromYaml -}}
{{- $key := "traefik.ingress.kubernetes.io/router.middlewares" -}}
{{- $strip := printf "%s-%s-strip@kubernetescrd" .Release.Namespace (include "workadventure.fullname" .) -}}
{{- $_ := set $annotations $key (join "," (compact (list (get $annotations $key) $strip))) -}}
{{- toYaml $annotations -}}
{{- else -}}
{{- .Values.ingress.annotationsPath | default dict | toYaml -}}
{{- end -}}
{{- end }}

{{/*
Create chart name and version as used by the chart label.
*/}}
{{- define "workadventure.chart" -}}
{{- printf "%s-%s" .Chart.Name .Chart.Version | replace "+" "_" | trunc 63 | trimSuffix "-" }}
{{- end }}

{{/*
Common labels
*/}}
{{- define "workadventure.labels" -}}
helm.sh/chart: {{ include "workadventure.chart" . }}
{{ include "workadventure.selectorLabels" . }}
{{- if .Chart.AppVersion }}
app.kubernetes.io/version: {{ .Chart.AppVersion | quote }}
{{- end }}
app.kubernetes.io/managed-by: {{ .Release.Service }}
{{- end }}

{{/*
Selector labels
*/}}
{{- define "workadventure.selectorLabels" -}}
app.kubernetes.io/name: {{ include "workadventure.name" . }}
app.kubernetes.io/instance: {{ .Release.Name }}
{{- end }}

{{/*
Create the name of the service account to use
*/}}
{{- define "workadventure.serviceAccountName" -}}
{{- if .Values.serviceAccount.create }}
{{- default (include "workadventure.fullname" .) .Values.serviceAccount.name }}
{{- else }}
{{- default "default" .Values.serviceAccount.name }}
{{- end }}
{{- end }}

{{/*
Create the domains
*/}}
{{- define "workadventure.playDomainName" -}}
{{- coalesce .Values.play.ingress.frontDomainName (printf "play%s%s" .Values.domainNamePrefix .Values.domainName) }}
{{- end }}
{{- define "workadventure.playUrl" -}}
{{- if .Values.singleDomain -}}
{{- printf "https://%s" .Values.domainName }}
{{- else -}}
{{- if .Values.play.ingress.frontDomainName -}}
{{ printf "https://%s" .Values.play.ingress.frontDomainName }}
{{- else -}}
{{- printf "https://play%s%s" .Values.domainNamePrefix .Values.domainName }}
{{- end }}
{{- end }}
{{- end }}

{{- define "workadventure.pusherDomainName" -}}
{{- coalesce .Values.play.ingress.pusherDomainName (printf "pusher%s%s" .Values.domainNamePrefix .Values.domainName) }}
{{- end -}}
{{- define "workadventure.pusherUrl" -}}
{{- if .Values.singleDomain -}}
/
{{- else -}}
{{- if .Values.play.ingress.pusherDomainName -}}
{{ printf "https://%s" .Values.play.ingress.pusherDomainName }}
{{- else -}}
{{- printf "https://pusher%s%s" .Values.domainNamePrefix .Values.domainName }}
{{- end }}
{{- end -}}
{{- end }}

{{- define "workadventure.roomApiDomainName" -}}
{{- coalesce .Values.play.ingress.roomApiDomainName (printf "room-api%s%s" .Values.domainNamePrefix .Values.domainName) }}
{{- end -}}
{{- define "workadventure.roomApiUrl" -}}
{{- if .Values.singleDomain -}}
/
{{- else -}}
{{- if .Values.play.ingress.roomApiDomainName -}}
{{ printf "https://%s" .Values.play.ingress.roomApiDomainName }}
{{- else -}}
{{- printf "https://room-api%s%s" .Values.domainNamePrefix .Values.domainName }}
{{- end }}
{{- end -}}
{{- end }}

{{- define "workadventure.mapStorageDomainName" -}}
{{- coalesce .Values.mapstorage.ingress.domainName (printf "map-storage%s%s" .Values.domainNamePrefix .Values.domainName) }}
{{- end -}}
{{- define "workadventure.mapStorageUrl" -}}
{{- if .Values.singleDomain -}}
https://{{ .Values.domainName }}/map-storage
{{- else -}}
{{- if .Values.mapstorage.ingress.domainName -}}
{{ printf "https://%s" .Values.mapstorage.ingress.domainName }}
{{- else -}}
{{- printf "https://map-storage%s%s" .Values.domainNamePrefix .Values.domainName }}
{{- end }}
{{- end -}}
{{- end }}

{{- define "workadventure.assetsDomainName" -}}
{{- coalesce .Values.front.ingress.domainName (printf "assets%s%s" .Values.domainNamePrefix .Values.domainName) }}
{{- end -}}
{{- define "workadventure.assetsUrl" -}}
{{- printf "https://%s" (include "workadventure.assetsDomainName" .) }}
{{- end -}}

{{- define "workadventure.iconDomainName" -}}
{{- coalesce .Values.icon.ingress.domainName (printf "icon%s%s" .Values.domainNamePrefix .Values.domainName) }}
{{- end -}}
{{- define "workadventure.iconUrl" -}}
{{- if .Values.singleDomain -}}
/icon
{{- else -}}
{{- if .Values.icon.ingress.domainName -}}
{{ printf "https://%s" .Values.icon.ingress.domainName }}
{{- else -}}
{{- printf "https://icon%s%s" .Values.domainNamePrefix .Values.domainName }}
{{- end }}
{{- end -}}
{{- end }}

{{- define "workadventure.mapsDomainName" -}}
{{- coalesce .Values.maps.ingress.domainName (printf "maps%s%s" .Values.domainNamePrefix .Values.domainName) }}
{{- end -}}
{{- define "workadventure.mapsUrl" -}}
{{- if .Values.singleDomain -}}
https://{{ .Values.domainName }}/maps
{{- else -}}
{{- if .Values.maps.ingress.domainName -}}
{{ printf "https://%s" .Values.maps.ingress.domainName }}
{{- else -}}
{{- printf "https://maps%s%s" .Values.domainNamePrefix .Values.domainName }}
{{- end }}
{{- end -}}
{{- end }}

{{- define "workadventure.livekitHost" -}}
{{- coalesce .Values.livekit.host (printf "https://%s" (include "workadventure.livekitDomainName" .)) -}}
{{- end }}

{{- define "workadventure.livekitDomainName" -}}
{{- coalesce .Values.livekit.ingress.domainName (printf "livekit%s%s" .Values.domainNamePrefix .Values.domainName) -}}
{{- end -}}

{{- define "workadventure.livekitServiceName" -}}
{{- $livekit := .Values.livekit | default dict -}}
{{- if $livekit.serviceName -}}
{{- $livekit.serviceName -}}
{{- else -}}
{{- $livekitServer := index .Values "livekit-server" | default dict -}}
{{- if $livekitServer.fullnameOverride -}}
{{- $livekitServer.fullnameOverride | trunc 63 | trimSuffix "-" -}}
{{- else -}}
{{- $name := default "livekit-server" $livekitServer.nameOverride -}}
{{- if contains $name .Release.Name -}}
{{- .Release.Name | trunc 63 | trimSuffix "-" -}}
{{- else -}}
{{- printf "%s-%s" .Release.Name $name | trunc 63 | trimSuffix "-" -}}
{{- end -}}
{{- end -}}
{{- end -}}
{{- end -}}

{{- define "workadventure.livekitCredentialsSecretName" -}}
{{- $defaultSecretName := printf "%s-livekit-credentials" .Release.Name -}}
{{- $livekitServer := index .Values "livekit-server" | default dict -}}
{{- $storeKeys := index $livekitServer "storeKeysInSecret" | default dict -}}
{{- $existingSecretTpl := index $storeKeys "existingSecret" | default "" -}}
{{- if $existingSecretTpl -}}
{{- tpl $existingSecretTpl . -}}
{{- else -}}
{{- $defaultSecretName -}}
{{- end -}}
{{- end }}

{{- define "workadventure.isBooleanText" -}}
{{- if or (or (or (eq . "false") (eq . "0")) (not .)) (eq . "FALSE") -}}{{- else -}}1{{- end -}}
{{- end }}

{{- define "imagePullSecret" }}
{{- with .Values.imageCredentials }}
{{- printf "{\"auths\":{\"%s\":{\"username\":\"%s\",\"password\":\"%s\",\"email\":\"%s\",\"auth\":\"%s\"}}}" (required "imageCredentials.registry is required when imageCredentials.enabled = true" .registry) (required "imageCredentials.username is required when imageCredentials.enabled = true" .username) (required "imageCredentials.password is required when imageCredentials.enabled = true" .password) (required "imageCredentials.email is required when imageCredentials.enabled = true" .email) (printf "%s:%s" .username  (required "imageCredentials.password is required when imageCredentials.enabled = true" .password) | b64enc) | b64enc }}
{{- end }}
{{- end }}

{{- define "workadventure.livekitEnv" -}}
{{- if .Values.livekit.enabled -}}
{{- $env := merge (dict) .Values.commonEnv .Values.back.env .Values.commonSecretEnv .Values.back.secretEnv -}}
{{- if .Values.server.enabled -}}
{{- $env = merge $env .Values.play.env .Values.play.secretEnv .Values.mapstorage.env .Values.mapstorage.secretEnv -}}
{{- end -}}
{{- range $key := list "LIVEKIT_API_KEY" "LIVEKIT_API_SECRET" }}
{{- if not (hasKey $env $key) }}
- name: {{ $key }}
  valueFrom:
    secretKeyRef:
      name: {{ include "workadventure.livekitCredentialsSecretName" $ }}
      key: {{ $key }}
{{- end }}
{{- end }}
{{- end }}
{{- end }}

{{- define "workadventure.mapStorageInit" -}}
initContainers:
  - name: mapstorage-init
    image: busybox
    securityContext:
      {{- toYaml .Values.mapstorage.securityContext | nindent 6 }}
    command: ["/bin/sh", "-c"]
    args:
      - |
        chown -R 1000:1000 /maps
    volumeMounts:
      - name: mapstorage
        mountPath: /maps
{{- end }}

{{- /* The entries of one list setting (field) for the play pod. With server.enabled that pod replaces the back and
map-storage ones, so it takes their entries too. Kubernetes requires a distinct key: entries that share it must be equal. */ -}}
{{- define "workadventure.playPodEntries" -}}
{{- $values := .context.Values -}}
{{- $entries := dict -}}
{{- $order := list -}}
{{- range $component := ternary (list $values.back $values.mapstorage $values.play) (list $values.play) $values.server.enabled -}}
{{- range $entry := include "common.tplvalues.render" (dict "value" (get $component $.field) "context" $.context) | fromYamlArray -}}
{{- $id := get $entry $.key -}}
{{- if not (hasKey $entries $id) -}}
{{- $_ := set $entries $id $entry -}}
{{- $order = append $order $entry -}}
{{- else if not (deepEqual $entry (get $entries $id)) -}}
{{- fail (printf "Two different %s entries of the play pod have the %s %s. With server.enabled it also takes the back and mapstorage entries." $.field $.key $id) -}}
{{- end -}}
{{- end -}}
{{- end -}}
{{- toYaml $order -}}
{{- end }}

{{- /* The Rust server image contains no front. Settings in an external ConfigMap or Secret cannot be checked here. */ -}}
{{- define "workadventure.requireFrontSource" -}}
{{- $sources := list "ASSETS_INTERNAL_URL" "ASSETS_URL" "FRONT_ASSETS_DIRECTORY" -}}
{{- $found := .Values.front.enabled -}}
{{- $settings := list .Values.commonEnv .Values.commonSecretEnv -}}
{{- range $component := list .Values.back .Values.mapstorage .Values.play -}}
{{- $found = or $found $component.externalConfigMapName $component.externalSecretName -}}
{{- $settings = concat $settings (list $component.env $component.secretEnv) -}}
{{- range $entry := include "common.tplvalues.render" (dict "value" $component.extraEnvVars "context" $) | fromYamlArray -}}
{{- $found = or $found (has $entry.name $sources) -}}
{{- end -}}
{{- end -}}
{{- range $env := $settings -}}
{{- range $source := $sources -}}
{{- $found = or $found (get ($env | default dict) $source) -}}
{{- end -}}
{{- end -}}
{{- if not $found -}}
{{- fail "server.enabled requires a front source: set front.enabled, or ASSETS_INTERNAL_URL in play.env" -}}
{{- end -}}
{{- end }}
