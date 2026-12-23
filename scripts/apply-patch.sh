#!/usr/bin/env bash
set -euo pipefail

CHECK_ONLY=0
if [[ "$#" -gt 1 ]]; then
  echo "Использование: $0 [--check]" >&2
  exit 2
elif [[ "$#" -eq 1 ]]; then
  if [[ "$1" == "--check" ]]; then
    CHECK_ONLY=1
  else
    echo "Неизвестный аргумент: $1 (использование: $0 [--check])" >&2
    exit 2
  fi
fi

CLIP_TOOL=""
if [[ -n "${WAYLAND_DISPLAY:-}" ]]; then
  if command -v wl-paste >/dev/null 2>&1; then
    CLIP_TOOL="wl-paste"
  elif [[ -n "${DISPLAY:-}" ]] && command -v xclip >/dev/null 2>&1; then
    CLIP_TOOL="xclip"
  elif [[ -n "${DISPLAY:-}" ]] && command -v xsel >/dev/null 2>&1; then
    CLIP_TOOL="xsel"
  else
    echo "Сессия Wayland: не найден wl-paste (установите пакет wl-clipboard)." >&2
    exit 1
  fi
elif command -v xclip >/dev/null 2>&1; then
  CLIP_TOOL="xclip"
elif command -v xsel >/dev/null 2>&1; then
  CLIP_TOOL="xsel"
else
  echo "Не найден wl-paste, xclip или xsel." >&2
  exit 1
fi

TMP_RAW="$(mktemp)"
TMP_PATCH="$(mktemp)"
trap 'rm -f "$TMP_RAW" "$TMP_PATCH"' EXIT

clip_code=0
case "$CLIP_TOOL" in
  wl-paste) wl-paste --no-newline > "$TMP_RAW" 2>/dev/null || clip_code=$? ;;
  xclip)    xclip -o -selection clipboard > "$TMP_RAW" 2>/dev/null || clip_code=$? ;;
  xsel)     xsel -ob > "$TMP_RAW" 2>/dev/null || clip_code=$? ;;
esac

if [[ "$clip_code" -ne 0 ]] || [[ ! -s "$TMP_RAW" ]]; then
  echo "Буфер обмена пуст или не содержит текст." >&2
  exit 1
fi

tr -d '\r' < "$TMP_RAW" | awk '
  { lines[NR] = $0 }
  END {
    s = 1; e = NR; fence = ""; indent = ""; fchar = ""
    while (s <= e && lines[s] ~ /^[ \t]*$/) s++
    if (s <= e && (match(lines[s], /^[ \t]*```+[^`]*$/) || match(lines[s], /^[ \t]*~~~+/))) {
      match(lines[s], /^[ \t]*/)
      indent = substr(lines[s], 1, RLENGTH)
      rest = substr(lines[s], RLENGTH + 1)
      if (match(rest, /^```+/) || match(rest, /^~~~+/)) {
        fence = substr(rest, 1, RLENGTH)
        fchar = substr(fence, 1, 1)
        s++
      }
    }
    while (e >= s && lines[e] ~ /^[ \t]*$/) e--
    if (fence != "" && e >= s) {
      line = lines[e]
      if (substr(line, 1, length(indent)) == indent) {
        tail = substr(line, length(indent) + 1)
        sub(/[ \t]+$/, "", tail)
        if (length(tail) >= length(fence)) {
          if ((fchar == "`" && tail ~ /^`+$/) || (fchar == "~" && tail ~ /^~+$/)) {
            e--
          }
        }
      }
    }
    for (i = s; i <= e; i++) print lines[i]
  }
' > "$TMP_PATCH"

if [[ ! -s "$TMP_PATCH" ]] || ! grep -Eq '^(diff --git |---[[:blank:]])' "$TMP_PATCH"; then
  echo "В буфере обмена не найден unified diff." >&2
  exit 1
fi

if [[ "$CHECK_ONLY" -eq 1 ]]; then
  git apply --recount --ignore-whitespace --whitespace=fix --check "$TMP_PATCH"
  echo "Сухая проверка (--check) прошла без конфликтов."
else
  code=0
  git apply --recount --ignore-whitespace --reject --whitespace=fix "$TMP_PATCH" || code=$?
  if [[ "$code" -ne 0 ]]; then
    REJ="$(find . \( -path './target' -o -path './.git' \) -prune -o -type f -name '*.rej' -print 2>/dev/null || true)"
    if [[ -n "$REJ" ]]; then
      echo "Часть ханков не применилась (.rej):" >&2
      echo "$REJ" >&2
    fi
    exit "$code"
  fi
  git status --short
fi
