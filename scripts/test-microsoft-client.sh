#!/usr/bin/env bash
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
source "$root/scripts/microsoft-client.sh"
export LOCALAPPDATA="$(mktemp -d)"
directory="$LOCALAPPDATA/FluentCal-Build"
file="$directory/microsoft-client-id.txt"
mkdir "$directory"
trap 'rm -f -- "$file"; rmdir -- "$directory" "$LOCALAPPDATA"' EXIT
unset FLUENTCAL_MICROSOFT_CLIENT_ID FLUENTCAL_MICROSOFT_ICS_ONLY
load_microsoft_client optional
for command in build-native.sh 'build-msix.sh FluentCal.Release'; do
  read -ra args <<< "$command"
  if output="$(bash "$root/scripts/${args[0]}" "${args[@]:1}" 2>&1)" || [[ $output != *'Missing Outlook configuration'* ]]; then
    echo "Expected missing configuration to stop $command before packaging" >&2
    exit 1
  fi
done
for invalid in '00000000-0000-0000-0000-000000000000' 'store-id' $'12345678-1234-1234-1234-123456789abc\nextra'; do
  printf '%s' "$invalid" > "$file"
  if (load_microsoft_client required) 2>/dev/null; then exit 1; fi
done
expected='12345678-1234-1234-1234-123456789abc'
printf '\xef\xbb\xbf%s\r\n' "$expected" > "$file"
load_microsoft_client required
[[ $(printenv FLUENTCAL_MICROSOFT_CLIENT_ID) == "$expected" ]]
printf 'invalid' > "$file"
load_microsoft_client required
[[ $FLUENTCAL_MICROSOFT_CLIENT_ID == "$expected" ]]
echo 'PASS: Outlook release checks, ID validation, Windows file encoding and environment override'
