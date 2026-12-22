#!/usr/bin/env bash
set -euo pipefail

CHECK_ONLY=0
if [[ "${1:-}" == "--check" ]]; then
  CHECK_ONLY=1
fi

read_clipboard() {
  if [[ -n "${WAYLAND_DISPLAY:-}" ]] && command -v wl-paste >/dev/null 2>&1; then
    wl-paste --no-newline
  elif command -v xclip >/dev/null 2>&1; then
    xclip -o -selection clipboard
  elif command -v xsel >/dev/null 2>&1; then
    xsel -ob
  else
    echo "Не найден wl-paste, xclip или xsel." >&2
    exit 1
  fi
}

TMP_PATCH="$(mktemp)"
trap 'rm -f "$TMP_PATCH"' EXIT

read_clipboard | tr -d '\r' | awk '
  { lines[NR] = $0 }
  END {
    s = 1; e = NR
    while (s <= e && lines[s] ~ /^[[:space:]]*$/) s++
    if (s <= e && lines[s] ~ /^[[:space:]]*```/) s++
    while (e >= s && lines[e] ~ /^[[:space:]]*$/) e--
    if (e >= s && lines[e] ~ /^[[:space:]]*```[[:space:]]*$/) e--
    for (i = s; i <= e; i++) print lines[i]
  }
' > "$TMP_PATCH"

if [[ ! -s "$TMP_PATCH" ]]; then
  echo "В буфере обмена не найден unified diff." >&2
  exit 1
fi

if [[ "$CHECK_ONLY" -eq 1 ]]; then
  git apply --recount --whitespace=fix --check "$TMP_PATCH"
  echo "Сухая проверка (--check) прошла без конфликтов."
else
  git apply --recount --reject --whitespace=fix "$TMP_PATCH"
  REJ="$(find . -name '*.rej' -not -path './target/*')"
  if [[ -n "$REJ" ]]; then
    echo "Часть ханков не применилась (.rej):" >&2
    echo "$REJ" >&2
  fi
  git status --short
fi
