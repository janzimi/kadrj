# Регламент разработки и работы с ИИ: KadrJ

Короткий операционный справочник проекта. Продуктовые требования, архитектура крейтов и технические инварианты (PDFium, `lopdf`, `Segoe UI`, `opaque`, `image::allocate`, `PatchedReader`) хранятся в `docs/spec.md` и здесь не дублируются.

## 1. Окружение и репозиторий
- **Локальные пути:** `C:\Projects\kadrj` (Windows 11 — основная разработка) и `~/projects/kadrj` (Альт Образование 11.2 — проверка на Linux).
- **Git:** ветка `main`; единый `origin` с двойным push на `https://github.com/janzimi/kadrj.git` и `https://gitverse.ru/1oblivka/kadrj.git` (оба push-URL должны быть настроены и на Windows, и на Linux — тогда достаточно `git push origin main` и `git push origin v0.x.0`). Сообщения коммитов — строго на английском (`feat(v0.x.0): ...`, `fix: ...`, `docs: ...`).
- **Сборка на Windows:** `rustc 1.100.0` (edition `2024`, `resolver = "3"`), `target-dir = "C:\\RustTarget"`, `VCPKG_ROOT = "C:/vcpkg"`, `VCPKGRS_TRIPLET = "x64-windows-static-md"`, статический `libheif 1.23.7` (`dav1d` + `libde265`), PDFium `C:\RustTarget\pdfium\win-x64\pdfium.dll` (`160.0.8193.0`, тег `chromium/8193`), Inno Setup 6 (`"$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe"`).
- **Сборка на Linux:** Альт Образование 11.2 (KDE Plasma 6.7.5, `libpdfium.so` в `/usr/local/lib64`, включая сенсорные школьные ноутбуки Pentium Gold / 4 ГБ ОЗУ) и Debian 13 (KDE Plasma 6), X11 и Wayland. Локальный `.rpm` на Альт 11.2 ставится через `su -` + `apt-get install`; при пересборке той же `Version-Release` предварительно выполнить `rpm -e --allmatches kadrj`.
- **Локальные референсы на ПК:** `Arke`, `PicView`, `pdfcraft`, `SumatraPDF` (ИИ может запросить нужные файлы при проектировании).
- **Исключено из Git (`.gitignore`):** каталог `_local/` (`tree.md`, `prompt_*.md`) и бандлы `_context_bundle*.txt` — не включать их в патчи и не коммитить.

## 2. Жёсткие границы кода и антиграбли Clippy / Iced
- **Изоляция платформ (не ломать сборку на Linux):** любой Win32-код (`windows`, `HWND`, `WM_*`, COM) разрешён строго внутри `#[cfg(windows)]` в `kadrj-platform` или `kadrj-win-shell` с кроссплатформенной заглушкой `#[cfg(not(windows))]` и одинаковым публичным API.
- **Границы Workspace:** `iced` строго только в `kadrj` и `kadrj-ui`; без `mod.rs` (`mod_module_files = "deny"`); без немых `#[allow]` (только `#[expect(..., reason = "...")]`); `unsafe_op_in_unsafe_fn = "deny"`; `multiple_unsafe_ops_per_block = "deny"`.
- **Кодировки:** код, `.ps1`, `.sh`, `.yml`, `.spec`, `.desktop` — UTF-8 без BOM + LF (в `.ps1` использовать только ASCII-строки из-за PowerShell 5.1); `.iss` — UTF-8 с BOM + CRLF.
- **Запрет emoji:** никаких emoji нигде в проекте (код, UI, локали, документация, комментарии, скрипты, коммиты, патчи).
- **Предотвращать в коде сразу (под `-D warnings`):**
  1. `clippy::too_many_lines` (`<= 120`) и `cognitive_complexity` (`<= 25`) — проверять длину как новых, так и изменяемых функций; декомпозировать на хелперы по 40–80 строк.
  2. `clippy::too_many_arguments` (`<= 7`) — группировать параметры в структуру.
  3. `clippy::manual_is_multiple_of` и `clippy::manual_midpoint` — использовать `.is_multiple_of(n)` и `usize::midpoint(a, b)`.
  4. `clippy::similar_names` — избегать похожих имён рядом (`path`/`patch`, `base_dx`/`base_dy`, `page_w_pt`/`page_h_pt`, `decoder`/`decoded`).
  5. `clippy::needless_pass_by_value`, `clippy::type_complexity` (выносить в `type`-алиас), `clippy::doc_markdown` (оборачивать термины в обратные кавычки), `clippy::if_not_else`, `clippy::redundant_else`, `clippy::match_wildcard_for_single_variants`, `clippy::match_same_arms`.
  6. `E0658` в `const fn` — не вызывать `u16::from(x)` внутри `const fn`, использовать `match`.
  7. `E0621` в `.style(move |_| ...)` — копировать нужные `Copy`-поля `UiTheme` в локальные переменные до замыкания; в `button::Style` всегда добавлять `..button::Style::default()`.
  8. Без заделов «на следующий патч» (`dead_code` / `unused_imports` / `unfulfilled_lint_expectations`): не добавлять неиспользуемые поля структур (в том числе с `#[derive(Debug)]`), варианты `Message` и временные `#[expect(dead_code)]`.

## 3. Режим взаимодействия и дисциплина патчей
1. **Сначала аудит и план пакетов** — код не писать до согласования. Недостающие файлы запрашивать одной строкой `.\scripts\pack-context.ps1 ...`, не гадать; перед изменением полей публичных структур/enum запрашивать `git grep -n "<ИмяТипа>" crates/`.
2. **Формат уточняющих вопросов:** при проектировании UI/UX и продуктовых развилок задавать короткий нумерованный список вопросов с буквенными подпунктами (`А`, `Б`, `В`) и пометкой рекомендуемого варианта, чтобы пользователь мог отвечать кратко (`1а, 2а, 3а`).
3. **Бюджет одного патча:** 1 логический шаг, до **~200–250 изменённых строк** и **1–3 связанных файла**. Каждый патч должен самостоятельно проходить `cargo clippy --workspace --all-targets -- -D warnings`; крупную задачу разбивать на серию (модель + тесты -> состояние -> UI -> локали/проводка).
4. **Формат правок:** для кода, конфигов, скриптов и крупных правок — строго `unified diff` (`diff --git a/... b/...`, `--- a/...`, `+++ b/...`, новые файлы `--- /dev/null`, минимум 3 строки точного контекста сверху и снизу каждого не-EOF ханка, без выхода за EOF, без префиксов нумерации из бандла и без `...`). Для коротких текстовых правок (1–3 абзаца/пункта в `docs/*.md`, `README.md`) — формат **Было / Стало**.
5. **Короткая памятка после каждого патча (на обычных шагах — только Windows; Linux-блок выдавать только на проверке под Linux; команды не копировать, чтобы не затереть `diff` в буфере обмена):**

    Копируй diff -> в терминале VS Code (↑):
    .\scripts\apply-patch.ps1 -Check
    .\scripts\apply-patch.ps1

    На Альт Образование 11.2 / Debian 13 (только при правках на Linux):
    ./scripts/apply-patch.sh --check
    ./scripts/apply-patch.sh

## 4. Безопасные команды PowerShell 5.1 и проверки
- Команды выдавать построчно, **без `&&`** и без переноса строки обратной кавычкой; в массивах `@(...)` всегда ставить явные запятые.
- `.\scripts\pack-context.ps1` вызывать строго одной строкой путями и масками через пробел (без `$переменных`, `@(...)` и `|`).
- Актуальное дерево проекта без плагинов и псевдографики:

    cmd /c "git ls-files --cached --others --exclude-standard > _local\tree.md"

- Промежуточные проверки в ходе этапа:

    cargo clippy --workspace --all-targets -- -D warnings
    cargo test --workspace
    cargo run -p kadrj

- **`cargo fmt` и `cargo fmt --check` запускать только в конце серии патчей**, чтобы автоформатирование не ломало контекст следующих `diff`.

## 5. Гейт закрытия этапа, Git и проверка на Linux
Перед началом нового этапа на Windows обязательно подтянуть свежие коммиты (`git pull --ff-only`), особенно после правок на Linux. Коммит делается один раз в конце этапа перед проверкой на Альт Образование 11.2 (или раньше по запросу ИИ, если нужна ранняя проверка Linux-специфики). Linux-команды выдаются только на этом шаге.

1. **Финал на Windows:**

    cargo fmt
    cargo fmt --check
    cargo clippy --workspace --all-targets -- -D warnings
    cargo test --workspace

2. **Коммит и push (после бампа `version` в `[workspace.package]` корневого `Cargo.toml`, обновления `docs/spec.md` и раздела «Что уже работает» в `README.md`):**

    git status
    git add -A
    git commit -m "feat(v0.x.0): short english summary"
    git push origin main

3. **Проверка на Альт Образование 11.2 (bash):**

    git pull --ff-only
    cargo clippy --workspace --all-targets -- -D warnings
    cargo test --workspace
    cargo run -p kadrj

   При правках на Linux — проверить, что в `git remote -v` настроены оба push-URL (GitHub и GitVerse), затем сделать фикс-коммит `fix(linux): ...` и `git push origin main`, а на Windows выполнить `git pull --ff-only`.
4. **Закрытие этапа (тег строго после успешной проверки на Альт 11.2):**

    git tag -a v0.x.0 -m "Release v0.x.0"
    git push origin v0.x.0

- **Если GitHub и GitVerse разошлись (`non-fast-forward`):** не использовать `git pull --rebase` (переписывание уже отправленного коммита сломает второе зеркало) — объединять ветки обычным `git merge`, затем `git push origin main`.

## 6. Эстафета в новый чат
- Перед стартом нового чата обновить `_local\tree.md` и собрать точечный контекст (только крейты текущего этапа + `lib.rs` смежных):

    cmd /c "git ls-files --cached --others --exclude-standard > _local\tree.md"
    .\scripts\pack-context.ps1 <пути и маски через пробел>

- **Цикл «Этап → Новый чат → Аудит → Следующий этап»:** после каждого закрытого этапа (`v0.3.0`, `v0.3.1`, …) открывать новый чат и **начинать с аудита предыдущего этапа** (логика, гонки, UX, тесты) до написания новых фич. Мелкие баги исправляются сразу перед стартом следующего этапа; при большом объёме правок чат закрывается багфиксом, а следующий функциональный этап переносится в свежий чат.
- **Памятка для аудита при закрытии этапа:** в конце каждого этапа ИИ формирует блок для `_local/prompt_v0.x.y.md`, фиксируя:
  1. точную однострочную команду `.\scripts\pack-context.ps1 ...` по всем изменённым/новым файлам этапа (сверяемо через `git diff --name-only <prev_tag>..HEAD`);
  2. список ключевых тонкостей, затронутых инвариантов и пограничных случаев для прицельного аудита;
  3. границы следующего этапа.
- Промпт для переноса в новый чат всегда оборачивать внешним блоком из четырёх тильд (`~~~~markdown` ... `~~~~`) и **не вставлять** внутрь сырые тройные обратные кавычки.
- Файл `docs/backlog.md` в рабочие чаты не прикладывать.
- Шаблон подачи контекста без счётчиков (до 10 файлов в одном сообщении; имена бандлов от `pack-context.ps1`: `_context_bundle.txt` или `_context_bundle_part1.txt`..`_partN.txt`):
  - **Все промежуточные сообщения** (в первом — `docs/spec.md`, `docs/workflow.md`, `_local/tree.md`, промпт этапа и первые бандлы до 10 файлов всего; в следующих при необходимости — очередная порция бандлов): *«Принимай проект KadrJ. Догружаю файлы, пока ничего не анализируй — ответь одним словом: Жду.»*
  - **Финальное сообщение** (оставшиеся бандлы): *«Весь контекст в сборе. Начинай строго по `<имя_промпта>.md` (с аудита и плана пакетов без написания кода).»*
