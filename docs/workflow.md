# Runbook разработки KadrJ (для владельца и участников)

Локальный операционный справочник: пути на ПК, версии окружения, шпаргалка команд и порядок старта/закрытия чатов.

**Важно:** в рабочие чаты с ИИ этот файл **не прикладывать** — все инженерные правила, линт-гейты Clippy/Iced, границы крейтов и протокол релиза вынесены в скил `kadrj-dev` (`_local/kadrj-dev/`). Продуктовые требования и технические инварианты хранятся в `docs/spec.md`.

## 1. Окружение и локальные пути

- **Локальные пути (основной ПК):** `C:\Projects\kadrj` (Windows 11) и `~/projects/kadrj` (Альт Образование 11.2).
- **Git:** ветка `main`; единый `origin` с двойным push на `https://github.com/janzimi/kadrj.git` и `https://gitverse.ru/1oblivka/kadrj.git` (проверить `git remote -v` на Windows и Linux). Коммиты — на английском (`feat(v0.x.0): ...`, `fix: ...`, `fix(linux): ...`, `docs: ...`).
- **Windows:** `rustc 1.100.0` (edition `2024`, `resolver = "3"`), `target-dir = "C:\\RustTarget"`, `VCPKG_ROOT = "C:/vcpkg"`, `VCPKGRS_TRIPLET = "x64-windows-static-md"`, статический `libheif 1.23.7` (`dav1d` + `libde265`), PDFium `C:\RustTarget\pdfium\win-x64\pdfium.dll` (`160.0.8193.0`, тег `chromium/8193`), Windows SDK `10.0.26100.0`, Inno Setup `6.7.4+` (`"$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe"`).
- **Linux:** Альт Образование 11.2 (KDE Plasma 6.7.5, `libpdfium.so` в `/usr/local/lib64`, включая школьные ноутбуки Pentium Gold / 4 ГБ ОЗУ) и Debian 13 (KDE Plasma 6), X11 и Wayland. Локальный `.rpm` на Альт 11.2 ставится через `su -` + `apt-get install`; при пересборке той же `Version-Release` сначала выполнить `rpm -e --allmatches kadrj`.
- **Локальные референсы на ПК:** `Arke`, `PicView`, `pdfcraft`, `SumatraPDF` (подгружаются по запросу ИИ при проектировании).
- **Исключено из Git (`.gitignore`):** `_local/` (`tree.md`, `prompt_*.md`, `kadrj-dev/`) и `_context_bundle*.txt`.

## 2. Шпаргалка команд (PowerShell 5.1 и bash)

Подтянуть свежие коммиты перед началом этапа:

    git pull --ff-only

Обновить дерево проекта и собрать бандл контекста:

    cmd /c "git ls-files --cached --others --exclude-standard > _local\tree.md"
    .\scripts\pack-context.ps1 <пути и маски через пробел>

Применение патчей из буфера обмена (Windows / Linux):

    .\scripts\apply-patch.ps1 -Check
    .\scripts\apply-patch.ps1

    ./scripts/apply-patch.sh --check
    ./scripts/apply-patch.sh

Промежуточные проверки в ходе этапа (`cargo fmt` запускать строго в конце серии патчей):

    cargo clippy --workspace --all-targets -- -D warnings
    cargo test --workspace
    cargo run -p kadrj

## 3. Закрытие этапа и проверка на Linux

1. **Финал на Windows** (после бампа `version` в корневом `Cargo.toml`, обновления `docs/roadmap.md`, `docs/changelog.md`, `docs/spec.md` — если менялись требования или инварианты — и раздела «What works» в `README.md`):

    cargo fmt
    cargo fmt --check
    cargo clippy --workspace --all-targets -- -D warnings
    cargo test --workspace
    git status
    git add -A
    git commit -m "feat(v0.x.0): short english summary"
    git push origin main

2. **Проверка на Альт Образование 11.2 (bash):**

    git pull --ff-only
    cargo clippy --workspace --all-targets -- -D warnings
    cargo test --workspace
    cargo run -p kadrj

   При правках на Linux — проверить `git remote -v`, закоммитить `fix(linux): ...`, выполнить `git push origin main`, затем на Windows сделать `git pull --ff-only`.
3. **Тег строго после успешной проверки на Альт 11.2:**

    git tag -a v0.x.0 -m "Release v0.x.0"
    git push origin v0.x.0

4. **Если GitHub и GitVerse разошлись (`non-fast-forward`):** никогда не использовать `git pull --rebase` — объединять через `git merge` и затем `git push origin main`.

## 4. Старт нового чата (без `workflow.md` и `backlog.md`)

Правило **«1 чат = 1 режим»**: после закрытого этапа открывается новый чат и начинается строго с аудита. Если аудит нашёл баги или файлы тяжелее 1500 строк, текущий чат идёт только на фиксы, а следующая фича переносится в свежий чат.

Подача контекста (до 10 файлов в одном сообщении; бандлы от `pack-context.ps1`: `_context_bundle.txt` или `_context_bundle_part1.txt`..`_partN.txt`):

- **Промежуточные сообщения** (в первом — `docs/spec.md`, `_local/tree.md`, `_local/prompt_v0.x.y.md` и первые бандлы до 10 файлов всего; в следующих — оставшиеся бандлы):
  > Принимай проект KadrJ. Догружаю файлы, пока ничего не анализируй — ответь одним словом: Жду.
- **Финальное сообщение:**
  > Весь контекст в сборе. Начинай строго по `<имя_промпта>.md` (с аудита и плана пакетов без написания кода).

## 5. Прокачка и синхронизация скила `kadrj-dev`

Исходники скила хранятся локально в `_local/kadrj-dev/` (`SKILL.md` и `references/*.md`), вне Git: резервная копия делается вручную в облако, а брат забирает обновления по SMB.

1. В конце рабочего чата ИИ выводит разбор ошибок **Надо (целевой файл) / Не надо**.
2. После одобрения ИИ выдаёт `unified diff` для `docs/` и полные обновлённые файлы `_local/kadrj-dev/` (отдельным блоком каждый) плюс короткий промпт синхронизации.
3. Если обновились файлы внутри `_local/kadrj-dev/`, правки вносятся локально (плюс ручной бэкап в облако), затем в новом коротком чате прикладываются только изменённые файлы с командой обновить скил `kadrj-dev` напрямую из вложений.
4. Этот `docs/workflow.md` обновляется только при смене версий SDK, локальных путей, команд или шагов релиза.