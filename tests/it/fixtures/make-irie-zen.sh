#!/bin/bash
# Writes the made-up zen history Mycylic's tests import (never anyone's real zen): seven versions
# in Irie's export format, irie-zen/1 (Irie's docs/proposals/zen.md §4), one canonical JSON
# document a line. Each name is `shasum -a 512` of a line without its newline, so the tests also
# check Mycylic's SHA-512 against another implementation. Run from this folder.
set -euo pipefail
export LC_ALL=C
z1='{"breaks":0,"columns":100,"full_screen":true,"gentle":true,"layout":"centred","night":true,"text_size":0}'
z2='{"breaks":0,"columns":100,"full_screen":true,"gentle":true,"layout":"centred","night":true,"text_size":16}'
z3='{"breaks":50,"columns":100,"full_screen":true,"gentle":true,"layout":"centred","night":true,"text_size":16}'
z4='{"breaks":0,"columns":100,"full_screen":true,"gentle":true,"layout":"edge","night":true,"text_size":16}'
sha() { printf '%s' "$1" | shasum -a 512 | cut -d' ' -f1; }
: >irie-zen-export.jsonl
parent=""
names=()
add() { # created, why as JSON, zen
  local p=""
  [ -n "$parent" ] && p="\"parent\":\"$parent\","
  line="{\"created\":\"$1\",\"format\":\"irie-zen/1\",$p\"why\":$2,\"zen\":$3}"
  printf '%s\n' "$line" >>irie-zen-export.jsonl
  parent="sha512:$(sha "$line")"
  names+=("$parent")
}
short() { printf '%s' "${1:7:6}"; }
add 2026-11-15T09:00:00Z '"Your zen as it was"' "$z1"
add 2026-11-15T09:20:00Z '"Text a size bigger"' "$z2"
add 2026-11-16T08:00:00Z '"A rest every 50 minutes"' "$z3"
add 2026-11-17T21:30:00Z "\"Back to $(short "${names[1]}")…\"" "$z2"
add 2026-11-18T07:45:00Z '"The \"edge\" layout — more room"' "$z4"
add 2026-11-19T12:00:00Z "\"Back to $(short "${names[2]}")…\"" "$z3"
add 2026-11-20T10:00:00Z "\"Back to $(short "${names[3]}")…\"" "$z2"
# What `irie ctl zen log -n 1 --json` prints for that history: the newest version, with its state.
printf '[{"created":"2026-11-20T10:00:00Z","name":"%s","parent":"%s","state":"sha512:%s","why":"Back to %s…","zen":%s}]\n' \
  "${names[6]}" "${names[5]}" "$(sha "$z2")" "$(short "${names[3]}")" "$z2" >irie-zen-head.json
for i in "${!names[@]}"; do echo "version $((i + 1)) ${names[$i]}"; done
for z in "$z1" "$z2" "$z3" "$z4"; do echo "state sha512:$(sha "$z")"; done
