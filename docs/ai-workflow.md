# Памятка по работе с ИИ в проекте KadrJ (`unified diff`)

Рабочий цикл построен так, чтобы не переносить код вручную кусками «Было / Стало»: актуальные файлы собираются в один бандл `_context_bundl_*.txt`, а правки от ИИ применяются одной командой прямо из буфера обмена.

## Начала чатов

Принимай в работу проект KadrJ (этап v0.1.2). Это сообщение 1 из 3 — вводная документация (spec.md, promt8.md и tree.md).
Сейчас ничего не анализируй, не пиши длинных рассуждений и не выполняй задачи. Просто подтверди получение всех трёх файлов одной строкой: «Принято (1/3), жду первую часть кода».

Это сообщение 2 из 3 — первая половина среза кода (_context_bundle_1.txt и _context_bundle_2.txt).
По-прежнему ничего не анализируй и не выводи код или план. Просто подтверди получение файлов одной строкой: «Принято (2/3), жду финальную часть кода».

Это сообщение 3 из 3 — оставшаяся часть среза кода (_context_bundle_3.txt и _context_bundle_4.txt). Теперь весь контекст в сборе.
Начинай работу строго по разделу «С чего начать прямо сейчас» из promt8.md (аудит всех 5 задач и пошаговый план патчей без написания кода).


---

## 1. Ежедневный цикл правки (4 шага)

### Шаг 1. Собрать нужные файлы в `_context_bundle.txt`
Выполни в терминале VS Code (корень `C:\Projects\kadrj`) команду для нужного раздела (готовые пресеты — в разделе 2) и прикрепи получившийся `_context_bundle.txt` в чат. Файл уже добавлен в `.gitignore` и в Git не попадёт.

### Шаг 2. Скопировать патч (`diff`) от ИИ
Нажми кнопку копирования в правом верхнем углу блока `diff` в ответе ИИ.
- **Никуда вставлять патч не нужно** — он просто лежит в буфере обмена.
- **Ничего другого не копируй** до завершения Шага 3, иначе затрёшь патч в буфере.

### Шаг 3. Применить патч из буфера обмена
Кликни в терминал VS Code и **стрелкой вверх `↑`** (или набери вручную с клавиатуры) выполни:

**Windows 10/11 (PowerShell):**
```powershell
.\scripts\apply-patch.ps1 -Check
.\scripts\apply-patch.ps1
```

**Альт Образование 11.2 / Debian 13 (bash, X11 или Wayland):**
```bash
./scripts/apply-patch.sh --check
./scripts/apply-patch.sh
```

- Первый запуск (`-Check` / `--check`) — безопасная проверка без изменения файлов.
- Второй запуск применяет патч. Если появятся файлы `*.rej`, значит часть ханков не совпала с текущим кодом (см. раздел 4).

### Шаг 4. Визуальный контроль и проверка сборки
1. Открой в VS Code вкладку **Source Control** (`Ctrl+Shift+G`) и кликни по изменённым файлам — проверь зелёные и красные строки.
2. Прогони обязательную тройку проверок:

```powershell
cargo fmt
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo run -p kadrj 
```

---

## 2. Готовые команды сборки контекста (`pack-context.ps1`)

### Просмотр PDF, холст и панели (`kadrj` + `kadrj-pdf`)
```powershell
.\scripts\pack-context.ps1 `
  Cargo.toml, `
  crates/kadrj/src/app.rs, `
  crates/kadrj/src/viewer_canvas.rs, `
  crates/kadrj/src/bottom_bar.rs, `
  crates/kadrj/src/sidebars.rs, `
  crates/kadrj-pdf/src/cache.rs, `
  crates/kadrj-pdf/src/document.rs
```

### Декодеры изображений, многостраничный TIFF и SVG (`kadrj-viewer`)
```powershell
.\scripts\pack-context.ps1 `
  crates/kadrj-viewer/src/decode.rs, `
  crates/kadrj-viewer/src/decode/multipage_tiff.rs, `
  crates/kadrj-viewer/src/decode/svg.rs, `
  crates/kadrj/src/thumb_worker.rs
```

### Настройки `Arke`, дизайн-система и локализация (`kadrj-ui` + `kadrj-platform`)
```powershell
.\scripts\pack-context.ps1 `
  crates/kadrj-platform/src/config.rs, `
  crates/kadrj-platform/src/viewer_config.rs, `
  crates/kadrj-viewer/src/keymap.rs, `
  crates/kadrj-viewer/src/title.rs, `
  crates/kadrj-viewer/src/ui_layout.rs, `
  crates/kadrj-ui/src, `
  crates/kadrj/src/overlays.rs, `
  crates/kadrj/locales/ru.yml, `
  crates/kadrj/locales/en.yml
```

### Кастомная шапка и Win32-хром (`win_chrome.rs` + `top_bar.rs`)
```powershell
.\scripts\pack-context.ps1 `
  crates/kadrj-platform/src/win_chrome.rs, `
  crates/kadrj/src/top_bar.rs, `
  crates/kadrj/src/main.rs
```
На будущее правильный вызов этого скрипта для нескольких файлов выглядит так:
.\scripts\pack-context.ps1 -Paths файл1, файл2, файл3

---

## 3. Коммит и двойной push (GitHub + GitVerse)

Перед коммитом убедись, что нет временных переменных рендера (`WGPU_BACKEND` / `ICED_BACKEND`), а `fmt`, `clippy` и `test` зелёные:

```powershell
Remove-Item Env:WGPU_BACKEND, Env:ICED_BACKEND -ErrorAction SilentlyContinue
git status
git add .
git commit -m "краткое описание изменений"
```

### Отправить изменения сразу на GitHub и GitVerse
Сначала проверь список настроенных remote-репозиториев:
```powershell
git remote -v
```

**Вариант 1 — два отдельных remote (`origin` и `gitverse`):**
```powershell
git push origin main
git push gitverse main
```

**Вариант 2 — один раз настроить двойной push на `origin` (после этого достаточно одного `git push`):**
```powershell
# Подставь свои реальные URL для GitHub и GitVerse
git remote set-url --add --push origin [https://github.com/](https://github.com/)<user>/kadrj.git
git remote set-url --add --push origin [https://gitverse.ru/](https://gitverse.ru/)<user>/kadrj.git
```
*Проверка:* `git remote -v` покажет две строки `(push)` напротив `origin` — при обычном `git push` коммит уйдёт в оба репозитория сразу.

---

## 4. Аварийный откат (если патч лёг криво)

Пока не сделан `git commit`, любые правки откатываются за секунду:

- **Откатить все незакоммиченные правки и удалить `*.rej` (Windows):**
  ```powershell
  git checkout -- .
  Get-ChildItem -Recurse -Filter '*.rej' | Remove-Item -Force
  ```
- **Откатить все правки (Альт Линукс / Debian):**
  ```bash
  git checkout -- .
  find . -name '*.rej' -delete
  ```
- **Откатить только один файл (например, `app.rs`):**
  ```powershell
  git checkout -- crates/kadrj/src/app.rs
  ```

---

## 5. Чек-лист старта нового чата с ИИ

В первое сообщение нового чата приложи 4 элемента:
1. Актуальный стартовый промпт (`promt6.md`).
2. `docs/spec.md` — ТЗ проекта.
3. `prototip_ui.html` — визуальный эталон интерфейса (если задача касается UI).
4. `_context_bundle.txt` — свежий срез файлов по текущей задаче.

---

## 6. Разовая настройка на новой машине

**Windows (один раз в PowerShell):**
```powershell
Set-ExecutionPolicy -Scope CurrentUser -ExecutionPolicy RemoteSigned
```

**Альт Образование 11.2 / Debian 13 (один раз в bash):**
```bash
chmod +x scripts/apply-patch.sh
```
Для работы буфера обмена на Linux должен быть установлен `wl-clipboard` (Wayland) или `xclip` (X11).