# Aether

![Иконка Aether](apps/desktop/assets/aether-icon.png)

Проект нативного браузера на Rust для Windows, Linux и macOS. Сейчас GPUI показывает живые кадры Servo в отдельном процессе; интерфейс, иконки Phosphor, вертикальные вкладки и браузерные функции развиваются по [плану](docs/plan.md).

Визуальный язык интерфейса описан в [дизайн-спецификации](design.md). Она
задаёт только оформление и не считается требованием к функциям, движку,
архитектуре или безопасности.

По умолчанию запускается окно Aether с GPUI и отдельным процессом Servo. При первом запуске Cargo автоматически соберёт Servo host в `apps/engine-host/target`, затем покажет встроенную локальную стартовую страницу. Окно остаётся открытым, пока вы его не закроете. Размер WebContent и масштаб экрана передаются Servo при изменении окна. Загрузка удалённых сайтов остаётся экспериментальной до прохождения security gate G3.

В штатном окне без аргументов слева отображается панель текущей локальной
вкладки. `Ctrl+B` сворачивает и раскрывает панель; при нехватке места она
скрывается, чтобы не перекрывать страницу. Это не включает вторую живую
вкладку или загрузку внешних сайтов.

Крестик справа от названия в раскрытой панели закрывает именно эту вкладку.
До кнопки можно дойти клавишей Tab и нажать Enter или пробел.
В компактной панели остаётся сочетание Ctrl+W; Ctrl+Shift+T возвращает закрытую вкладку.

## Запуск

Нужны Rust через rustup и системный линкер (на Windows — MSVC и Windows SDK). Команды из корня проекта:

```sh
cargo run --locked
```

Обычная команда выбирает desktop через `default-members` и включает фичу `native-ui`. Для явного включения всех фич desktop используйте `cargo run --locked --all-features`. Закройте окно крестиком или Alt+F4 в Windows. Автотест `window_smoke`, в отличие от приложения, намеренно закрывает окно после кадра. Для консольной проверки без окна: `cargo run --locked -p aether --no-default-features`.

Для первой сборки из исходников на Windows x64 дополнительно нужны PowerShell 7
и установленный MSVC v143 14.44 x64; см. [настройку Windows](docs/development-setup.md#windows-x86_64).
Обычный `cargo run --locked` использует те же сборку и подготовку DLL, что и CI.

На Linux установите собранное приложение вместе с desktop entry и значками для Wayland/X11: `./scripts/dev/install-linux.sh target/debug/aether`. Это добавит Aether в меню приложений и позволит панели задач найти значок по app ID.

### Оформление и клавиатура

По умолчанию Aether следует системной теме. Переменная окружения `AETHER_THEME`
при запуске принимает `system`, `light`, `light-lavender`, `dark` (графитовая
палитра) или `dark-lavender`. Неизвестное значение равнозначно `system`.
В Windows Aether учитывает системную настройку эффектов анимации без
перезапуска, если доступно уведомление WinRT. Если уведомление недоступно,
настройка читается только при запуске.
В Linux Aether следит за Reduced Motion через XDG Settings Portal, если он
доступен. Для неподвижного индикатора загрузки на любой ОС можно задать
`AETHER_REDUCE_MOTION=1`.
Явная тема учитывается оболочкой GPUI и тремя встроенными страницами
(стартовая, «О проекте» и 404). В режиме `system` эти страницы используют
`prefers-color-scheme` движка Servo. Стили обычных сайтов не меняются.
Переменные, заданные только для запуска, после выхода не сохраняются.

```sh
AETHER_THEME=dark AETHER_REDUCE_MOTION=1 cargo run --locked
AETHER_THEME=light-lavender cargo run --locked
AETHER_THEME=dark-lavender cargo run --locked
```

Внешний отступ и радиус страницы выбираются при запуске через
`AETHER_VIEWPORT`: `compact` (4/10 px), `soft` (8/14 px, по умолчанию),
`spacious` (16/20 px) или `flush` (без отступа и скругления). В полноэкранном
окне декоративная рамка убирается независимо от выбранного профиля.
Например: `AETHER_VIEWPORT=compact cargo run --locked`.

`Tab` и `Shift+Tab` перемещают фокус между элементами оболочки и областью
страницы; `Ctrl+L` или `⌘+L` возвращает его в адресную строку. `Esc` отменяет
ввод и возвращает фокус на открытую страницу. Масштаб открытой страницы:
`Ctrl/⌘ +`, `Ctrl/⌘ -` и `Ctrl/⌘ 0` для сброса. Он не меняет размер элементов
браузера. Элементы управления используют встроенные
[иконки Phosphor](assets/icons/README.md).

## Проверки

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo build --workspace --locked
cargo test --workspace --locked
```

## Движок и UI

Два независимых Cargo workspace: GPUI в корне, Servo в `apps/engine-host`.
Команда запуска собирает Servo host отдельным Cargo процессом и затем запускает
его рядом с GPUI; workspace не объединены в один бинарник.
Обычный `--workspace` не охватывает движок. Для расширенной проверки:

```sh
sh scripts/dev/check-deps.sh
cargo run --locked -p aether --example window_smoke
(cd apps/engine-host && cargo build --locked && cargo test --locked)
```

Для проверки панели навигации запустите после сборки `apps/engine-host`
в профиле debug команду `cargo run --locked -p aether --example toolbar_smoke`.
Нужен графический сеанс. Пример открывает собственное окно с локальной
страницей Servo, передаёт события клавиатуры только этому окну и проверяет
переходы фокуса, закрытие и восстановление вкладки. Это не тест физической
клавиатуры и не проверка внешнего вида.

Команда `cargo run --locked -p aether --example toolbar_smoke -- --disconnect-after-frame`
дожидается кадра и заголовка настоящего Servo, затем закрывает входной канал
только своего тестового процесса. После EOF проверяются смена поколения
реестра и очистка привязки вкладки, старого кадра и адреса. Это штатное
завершение, не имитация падения или проверка автоперезапуска.

Скрипт проверяет оба графа и сравнивает Servo с текущей версией на crates.io.
Для локальной диагностики без сверки с реестром есть `--locked`.
В Windows используйте Git Bash. [Версии, нативные зависимости и причины разделения](docs/architecture/ADR-001.md).

Для обычной Windows-сборки движка с его DLL из корня проекта в PowerShell 7:

```powershell
cargo build --locked -p aether
./scripts/dev/build-windows-engine.ps1
./scripts/dev/pair-smoke.ps1
```

Скрипт подготовки собирает Servo с MSVC v143 14.44 и кладёт его
`libEGL.dll` и `libGLESv2.dll` из одной сборки Cargo рядом с
`apps/engine-host/target/debug/aether-engine-host.exe`. Глобальный PATH
не меняется. Для release соберите desktop с `--release`, а скрипт
вызовите с `-Release`. Для запуска готового комплекта держите
`aether.exe`, `aether-engine-host.exe` и обе DLL одного профиля в одной папке.
PowerShell и Rust на машине с готовым комплектом для запуска не нужны;
системная среда MSVC должна быть доступна.

`pair-smoke.ps1` проверяет запуск дочернего процесса и пишет размеры,
SHA-256 и измерения в `target/pair-smoke.txt`, но не показывает его страницу в окне.


## Работа с Git

Одна задача — одна ветка от `main` и один PR. У каждого коммита обязателен тип, например `feat(tabs): add tab selection` или `fix(tabs): restore focus`. После успешных локальных проверок публикуем ветку и открываем PR. Слияние в main — только после успешного CI на последнем коммите. Публикуем коммиты как есть, объединяем через merge commit без squash и rebase. Подробности — в §8 плана.

[План](docs/plan.md) · [Дизайн интерфейса](design.md) · [Результаты и следующий шаг](docs/status.md)

### Живая страница Servo в GPUI (Windows, PowerShell)

Из корня проекта после установки нативных зависимостей:

```powershell
$env:CARGO_PROFILE_DEV_DEBUG = "0"
Push-Location apps/engine-host
cargo build --locked --example fixture
Pop-Location
$env:AETHER_WEBVIEW = (Resolve-Path apps/engine-host/target/debug/examples/fixture.exe).Path
$env:AETHER_FRAME_TRACE = "1"
cargo run --locked -p aether
```

В окне должна появиться форма с полем Servo. Цвет надписи Aether меняется каждые полсекунды.
Измените размер окна: поверхность Servo должна подстроиться. Щёлкните в поле,
введите букву и прокрутите страницу. Закройте окно крестиком.
Чтобы вернуться к обычному стартовому экрану, выполните
`Remove-Item Env:AETHER_WEBVIEW, Env:AETHER_FRAME_TRACE -ErrorAction SilentlyContinue`.
Используйте только собственную сборку: переменная задаёт путь к исполняемому файлу.

### Проверка кадров и ресурсов P01.6

После сборки fixture запустите из корня `py -3 -B scripts/dev/evidence.py`.
На Linux с Xvfb: `LIBGL_ALWAYS_SOFTWARE=1 xvfb-run -a python3 -B scripts/dev/evidence.py`.
Скрипт копирует только исполняемый файл во временный каталог, проверяет загрузку
встроенной HTTP-страницы, JS, цвет фона CSS и получение двух разных кадров.
PNG сохраняются в `target/servo-evidence`. В Linux CI они и engine.log доступны
в артефакте servo-evidence-x86_64-unknown-linux-gnu в течение семи дней.

Это кадры Servo, а не снимки окна GPUI. Smoke также меняет размер поверхности
с 320×180 на 640×360 и обратно. Допустимые границы потока — до 4096×4096.
Проверка использует системные библиотеки и шрифты; она не заменяет тест
установщика, аппаратного GPU или физической клавиатуры и мыши.

### Экспериментальный GPU-рендеринг Servo на Linux и Windows

По умолчанию Servo использует программный rendering context. На Windows
это ANGLE с D3D11 WARP. Для opt-in аппаратного контекста задайте
`AETHER_GPU=1` в Linux (OpenGL) или `$env:AETHER_GPU = "1"` в PowerShell
на Windows (ANGLE/D3D11). Пересоберите fixture и запустите Aether по
инструкции выше. В stderr ищите `Aether GPU renderer:` и имя адаптера;
если аппаратный контекст недоступен, host пишет причину и возвращается
к программному режиму. Linux поддерживает Wayland и X11.

Проверка Linux без GPUI окна: `AETHER_GPU=1 AETHER_SMOKE_BINARY=apps/engine-host/target/debug/examples/fixture python3 -B scripts/dev/webview-smoke.py`.
Для CPU readback сравнения из `apps/engine-host` используйте
`cargo run --locked --example readback -- --quick` и повторите с
`AETHER_GPU=1`. Замеряется получение кадра из Servo, а не его показ на экране.

На Linux короткий замер занятости GPU-движков для **самого тестового процесса**
можно повторить после сборки существующего примера:

```sh
(cd apps/engine-host && cargo build --locked --example resize)
python3 -B scripts/dev/drm_engine_usage.py \
  --binary apps/engine-host/target/debug/examples/resize --cycles 30
```

Скрипт сравнивает программный режим и `AETHER_GPU=1`, читает
[счётчики DRM](https://docs.kernel.org/gpu/drm-usage-stats.html) только у
запущенного им процесса и не требует sudo. Он проверяет количество полученных
кадров и штатный выход. Наблюдаемое время занятости считается между чтениями
счётчика и не является общей загрузкой GPU, временем одного кадра или
задержкой до экрана. Если драйвер не предоставляет счётчики, замер пропускается;
если Servo опустился до программного режима, аппаратный прогон считается
неподтверждённым. Ненулевое значение в программном режиме само по себе не
опровергает выбор программного контекста Servo.

Для того же процесса скрипт выводит наибольшие прочитанные значения
`VmRSS` и `Threads` из `/proc/<pid>/status` и отдельно максимум показаний
`VmHWM` (пик резидентной памяти по данным ядра). Выборка может пропустить
короткие всплески. Отсутствующие показания отмечаются `not measured`, а не
нулём. Это не память всего браузера или GPU и не проверка отсутствия утечек.

Servo рисует во внеэкранную поверхность, связанную со скрытым окном. Для Linux
и Windows контекст создаётся один раз на процесс движка. Имя
GL-рендерера — диагностика, не измерение загрузки GPU. Потеря устройства после
запуска не обрабатывается. Кадры по-прежнему читаются в RAM и передаются в GPUI
через канал процесса; прямого импорта текстур нет.

### Рабочая память и потоки при resize (Windows x64)

В PowerShell из корня проекта:

```powershell
Push-Location apps/engine-host
try {
    cargo build --locked --example resize
    if ($LASTEXITCODE) { throw 'resize build failed' }
} finally { Pop-Location }
./scripts/dev/test-resize-metrics.ps1
./scripts/dev/resize-metrics.ps1 -Cycles 30
```

Используйте доверенную локальную сборку с обычным каталогом Cargo.
Если DLL ANGLE недоступны при запуске примера, добавьте только на время
проверки в PATH текущей оболочки каталог `out` из сборки `mozangle`
с `libEGL.dll` и `libGLESv2.dll`. Для release отдельно соберите пример
с `--release` и запустите измеритель с `-Profile release`.

Измеритель запускает собственный `resize.exe` в штатном режиме
(`AETHER_GPU=0` только у дочернего процесса). Принимает от 1 до 60 циклов,
проверяет три размера и масштаба по порядку, `shutdown complete` и код 0.
При превышении 60 секунд останавливает свой процесс и сообщает об ошибке.
`MaxWorkingSetBytes` и `MaxThreads` — раздельные максимумы по выборке
с паузой 25 мс. Возможны пропуски коротких пиков. Это не память дерева
браузера, не память GPU и не проверка отсутствия утечек.
