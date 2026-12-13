#!/usr/bin/env bash
load_microsoft_client() {
  local file="${LOCALAPPDATA}/FluentCal-Build/microsoft-client-id.txt"
  if [[ -z ${FLUENTCAL_MICROSOFT_CLIENT_ID:-} && -f "$file" ]]; then
    FLUENTCAL_MICROSOFT_CLIENT_ID="$(<"$file")"
    FLUENTCAL_MICROSOFT_CLIENT_ID="${FLUENTCAL_MICROSOFT_CLIENT_ID#$'\xef\xbb\xbf'}"
    FLUENTCAL_MICROSOFT_CLIENT_ID="${FLUENTCAL_MICROSOFT_CLIENT_ID%$'\r'}"
  fi
  if [[ -z ${FLUENTCAL_MICROSOFT_CLIENT_ID:-} ]]; then
    if [[ $1 == optional ]]; then return 0; fi
    echo 'Missing Outlook configuration. Set FLUENTCAL_MICROSOFT_CLIENT_ID or save the Entra application ID in FluentCal-Build/microsoft-client-id.txt. For an Outlook ICS-only build set FLUENTCAL_MICROSOFT_ICS_ONLY=1.' >&2
    return 1
  fi
  if [[ ! $FLUENTCAL_MICROSOFT_CLIENT_ID =~ ^[A-Fa-f0-9]{8}-[A-Fa-f0-9]{4}-[A-Fa-f0-9]{4}-[A-Fa-f0-9]{4}-[A-Fa-f0-9]{12}$ || $FLUENTCAL_MICROSOFT_CLIENT_ID == 00000000-0000-0000-0000-000000000000 ]]; then
    echo 'Invalid Microsoft application ID. Provide only the public Application (client) ID from Entra.' >&2
    return 1
  fi
  export FLUENTCAL_MICROSOFT_CLIENT_ID
}
