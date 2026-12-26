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
TMP_REJ_BEFORE="$(mktemp)"
TMP_REJ_AFTER="$(mktemp)"
trap 'rm -f "$TMP_RAW" "$TMP_PATCH" "$TMP_REJ_BEFORE" "$TMP_REJ_AFTER"' EXIT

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

preflight_patch() {
  local patch_file="$1"

  if command -v python3 >/dev/null 2>&1; then
    python3 - "$patch_file" <<'PY'
import os
import re
import sys

patch_path = sys.argv[1]
with open(patch_path, "r", encoding="utf-8", errors="replace") as fh:
    lines = fh.read().splitlines()

def has_emoji(text: str) -> bool:
    for ch in text:
        cp = ord(ch)
        if cp >= 0x10000 or (0x2600 <= cp <= 0x27BF) or cp == 0xFE0F:
            return True
    return False

line_cache = {}
def file_line_count(rel: str) -> int:
    if rel in line_cache:
        return line_cache[rel]
    if not os.path.isfile(rel):
        line_cache[rel] = -1
        return -1
    with open(rel, "r", encoding="utf-8", errors="replace") as f:
        content = f.read().replace("\r\n", "\n").replace("\r", "\n").rstrip("\n")
    count = 0 if not content else content.count("\n") + 1
    line_cache[rel] = count
    return count

errors = []
warnings = []
cur_file = None
is_new_file = False
in_hunk = False
hunk_header = ""
hunk_old_start = 0
hunk_old_count = 0
hunk_trailing_ctx = 0
hunk_has_change = False

hunk_re = re.compile(r"^@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@")
leak_re = re.compile(r"^[+\- ][ ]*\d+\| ")

def complete_hunk():
    global in_hunk
    if not in_hunk:
        return
    if not is_new_file and cur_file is not None and hunk_old_count > 0:
        actual = file_line_count(cur_file)
        if actual >= 0:
            old_end = hunk_old_start + hunk_old_count - 1
            if old_end < actual and hunk_has_change and hunk_trailing_ctx == 0:
                warnings.append(
                    f"Предупреждение: ханк в '{cur_file}' ({hunk_header}) не имеет нижнего контекста до EOF (строка {old_end} из {actual})."
                )
    in_hunk = False

for idx, line in enumerate(lines, start=1):
    if line.startswith("diff --git "):
        complete_hunk()
        cur_file = None
        is_new_file = False
        continue
    if line.startswith("--- ") or line.startswith("---\t"):
        complete_hunk()
        src = line[4:].strip().split("\t", 1)[0]
        if src == "/dev/null":
            is_new_file = True
            cur_file = None
        else:
            is_new_file = False
            cur_file = src[2:] if src.startswith("a/") else src
        continue
    if line.startswith("+++ ") or line.startswith("+++\t"):
        continue
    m = hunk_re.match(line)
    if m:
        complete_hunk()
        in_hunk = True
        hunk_header = m.group(0)
        hunk_old_start = int(m.group(1))
        hunk_old_count = 1 if m.group(2) is None else int(m.group(2))
        hunk_trailing_ctx = 0
        hunk_has_change = False
        if not is_new_file and cur_file is not None:
            actual = file_line_count(cur_file)
            if actual >= 0:
                old_end = hunk_old_start if hunk_old_count == 0 else hunk_old_start + hunk_old_count - 1
                if (hunk_old_count > 0 and old_end > actual) or hunk_old_start > actual + 1:
                    errors.append(
                        f"Строка патча {idx}: в '{cur_file}' всего {actual} строк, но {hunk_header} выходит до строки {old_end} (за EOF)."
                    )
        continue
    if in_hunk:
        if line.startswith("+") and has_emoji(line):
            errors.append(f"Строка патча {idx}: обнаружен emoji в добавленной строке (emoji запрещены в KadrJ).")
        if leak_re.match(line):
            errors.append(f"Строка патча {idx}: в diff попала нумерация строк ('N| ') из бандла.")
        if line.startswith(" "):
            hunk_trailing_ctx += 1
        elif line.startswith("+") or line.startswith("-"):
            hunk_has_change = True
            hunk_trailing_ctx = 0

complete_hunk()

for w in warnings:
    print(w, file=sys.stderr)
if errors:
    for e in errors:
        print(f"Ошибка pre-flight: {e}", file=sys.stderr)
    sys.exit(1)
PY
    return $?
  fi

  # Fallback when python3 is unavailable: check leaked bundle prefixes
  if grep -Eq '^[+\- ][ ]*[0-9]+\| ' "$patch_file"; then
    echo "Ошибка pre-flight: в diff попала нумерация строк ('N| ') из бандла." >&2
    return 1
  fi
}

snapshot_rej() {
  local out_file="$1"
  find . \( -path './target' -o -path './.git' \) -prune -o -type f -name '*.rej' -printf '%T@ %p\n' 2>/dev/null | sort > "$out_file" || true
}

preflight_patch "$TMP_PATCH"

if [[ "$CHECK_ONLY" -eq 1 ]]; then
  git apply --recount --ignore-whitespace --whitespace=nowarn --check "$TMP_PATCH"
  echo "Сухая проверка (--check) прошла без конфликтов."
else
  snapshot_rej "$TMP_REJ_BEFORE"
  code=0
  git apply --recount --ignore-whitespace --reject --whitespace=nowarn "$TMP_PATCH" || code=$?
  if [[ "$code" -ne 0 ]]; then
    snapshot_rej "$TMP_REJ_AFTER"
    NEW_REJ="$(comm -13 "$TMP_REJ_BEFORE" "$TMP_REJ_AFTER" | awk '{ $1=""; sub(/^ /, ""); print }')"
    if [[ -n "$NEW_REJ" ]]; then
      echo "Часть ханков не применилась (.rej):" >&2
      echo "$NEW_REJ" >&2
    fi
    exit "$code"
  fi
  git status --short
fi
