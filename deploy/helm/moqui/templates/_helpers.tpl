{{- define "moqui.labels" -}}
app.kubernetes.io/part-of: mr-moqui
app.kubernetes.io/managed-by: {{ .Release.Service }}
moqui.org/env: {{ .Values.env | quote }}
{{- end -}}
