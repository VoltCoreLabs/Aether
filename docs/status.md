## P01.3 · DONE · запуск GPUI + Servo через `cargo run`

Root workspace получил `default-members = ["apps/desktop"]`, где `native-ui`
остаётся default feature. Обычный `cargo run --locked` теперь выбирает Aether;
desktop сам собирает engine-host отдельным Cargo workspace (с `--all-features`,
locked, в отдельном `apps/engine-host/target`) и подключает его как дочерний
процесс. При `AETHER_WEBVIEW` сохраняется явный override для fixtures. Новый
`aether-engine-host --stream` отдаёт локальную стартовую страницу, события и
живые кадры Servo, принимает bounded Navigate-команды, завершает цикл при EOF
и корректно вызывает shutdown.

- После merge commit `1878139` проверено на main: `cargo run --locked
  --all-features` собрал engine-host и GPUI получил живые Servo кадры.
  Обычный `cargo run` и `--all-features` используют один профиль UI/host.
  Окно завершилось по timeout smoke; xkbcommon вывел существующее предупреждение
  об отсутствующем `/usr/share/omarchy/default/xcompose`.
- Engine host fmt/clippy/build/test — PASS; прямой AE01 smoke получил кадр
  320×180 и после закрытия stdin завершился кодом 0.
- Проверка профиля `cargo run` собирает engine-host в dev или release согласно
  профилю desktop. Стартовая страница работает локально; удалённые сайты
  остаются за security gate G3.
- Root README fmt/clippy/build/test — PASS. Engine host fmt/clippy/build/test —
  PASS. `sh scripts/dev/check-deps.sh` — PASS (Servo 0.9.0 from crates.io).
- ОС/архитектура: Linux x86_64. На локальной стартовой странице удалённая
  загрузка отключена до прохождения G3.

## 2026-12-16 · P03.3 · IN_PROGRESS — выдача ID при создании вкладки

`CreateTab` выбирает ID больше всех ранее открытых в данном `BrowserState`.
Существующее событие `TabOpened` возвращает выбранный ID. Только успешно
применённое событие обновляет максимум, в том числе при явном `OpenTab`
или воспроизведении событий. После `u64::MAX` автоматическое создание
возвращает `TabIdExhausted`, а явное открытие доступного ID остаётся возможным.

- Четыре новых теста проверяют два окна, закрытие и восстановление,
  воспроизведение событий, истечение истории, отказы и границу ID.
  Linux x86_64: fmt, Clippy, rustdoc, сборка и 19 тестов `browser-domain`
  прошли; `check-deps.sh` подтвердил Servo 0.9.0.
- Реализована только команда модели. Дальше нужно подключить создание
  вкладки в GPUI и сопоставление с реальным WebView. Приложение и движок
  в этой задаче не запускались.

## P03.1 · DONE — browser domain invariants

В `browser-domain` добавлены typed IDs для профиля, workspace и окна, модели
Profile/Workspace/BrowserWindow/Tab и reducer с контрактом BrowserCommand →
BrowserEvent. Первый таб становится активным; переключение разрешено только
между вкладками того же окна. Reducer отклоняет дубли ID, пустые имена,
несуществующие связи и workspace другого профиля без частичного изменения state.

- Добавлены проверки, что отклонённые команды создания workspace/window/tab,
  close и activation не изменяют ни одну часть состояния. Тест связей профиля
  также проверяет atomicity; счётчик профилей оформлен точным assertion.
- `cargo test --locked -p browser-domain` — PASS (12 тестов). Существующие
  проверки охватывают replay command/event, ID границы, duplicate ID/name,
  принадлежность вкладки окну, MRU и разделение recently closed по окнам.
- Проверки README: `cargo fmt --all -- --check`, root `cargo clippy --workspace
  --all-targets --locked -- -D warnings`, `cargo build --workspace --locked`,
  `cargo test --workspace --locked`, `cargo run --locked -p aether --example
  window_smoke`, а также `cargo build --locked` и `cargo test --locked` в
  `apps/engine-host` — PASS. Smoke сообщил `GPUI rendered a frame and closed
  the window cleanly`; xkbcommon вывел предупреждение об отсутствующем
  `/usr/share/omarchy/default/xcompose`, на результат smoke не повлияло.
- `sh scripts/dev/check-deps.sh` — PASS, Servo 0.9.0 совпадает с crates.io.
  ОС/архитектура: Linux x86_64. CI ещё не запускался для текущего коммита.

## 2026-12-16 · P03.5 · IN_PROGRESS — фокус окна в доменной модели

`ReportWindowFocus` фиксирует уведомление о фокусе окна, а не запрашивает
фокус у ОС. Пока ни одно окно не получило фокус или после его потери
`BrowserState::focused_window()` возвращает `None`. Если окно B уже получило
фокус, запоздалое сообщение о потере фокуса окном A не сбрасывает выбор B.

- Три теста проверяют повторное воспроизведение событий, независимость
  фокуса от порядка активации вкладок в окнах разных профилей и отклонение
  сообщений о неизвестном окне без изменения состояния.
- Linux x86_64: fmt, Clippy, сборка и 18 тестов `browser-domain` прошли;
  `check-deps.sh` подтвердил Servo 0.9.0. Следующий шаг: подключить сообщения
  нативных окон в GPUI и проверить переключение между ними. Полную сборку
  приложения и запуск Servo в этой задаче не выполняли.

## 2026-12-14 · P01.4 · DONE — ввод и прокрутка GPUI → Servo

Убрана инверсия scroll delta GPUI перед Servo, а из обоих тестовых HTML fixture
удалён ручной `scrollBy`, конфликтовавший со штатной прокруткой Servo. Regression
test проверяет оба знака. Владелец подтвердил физическим wheel вводом в видимом
GPUI окне, что страница движется вниз и вверх, а `Scroll` меняется без рывков.

- Сначала regression test упал до реализации converter. После исправления
  `cargo test --locked -p aether` и root `cargo fmt`, `clippy`, `build`, `test`
  прошли; полные engine-host tests, сборка fixture и `cargo run --locked
  --example input` прошли. Smoke с `Wheel(-50)` дал реальный `scrolled` от Servo.
- `sh scripts/dev/check-deps.sh` — PASS; Servo 0.9.0 совпадает с crates.io.
- Локальный rerun пользователь подтвердил на Linux/Hyprland. Плавную анимацию
  прокрутки отложили; она не входит в эту правку.

## P02.6 · IN_PROGRESS

Windows x64: из apps/engine-host выполнено cargo run --locked --example resize -- --cycles 30. Получены 90 кадров, shutdown complete, код 0. Нулевое число циклов отклонено. Тест границ и fmt, clippy, build, test обоих workspace прошли. Это короткий стресс-тест, не оценка утечек или GPU.

## 2026-12-16 · P04.4 · IN_PROGRESS — порядок обычных вкладок в окне

`MoveTab` переставляет вкладку перед другой вкладкой того же окна или в
конец списка. Событие `TabMoved` изменяет только порядок отображения:
активная вкладка, история активации и список недавно закрытых не меняются.
Перенос между окнами и профилями не поддерживается.

- На четырёх вкладках проверены все 20 сочетаний перемещаемой вкладки
  и места вставки, повтор команды и воспроизведение событий. Неизвестные,
  закрытые или чужие вкладки отклоняются без изменения модели.
- Linux x86_64: fmt, Clippy, rustdoc, сборка и 18 тестов `browser-domain`
  прошли; `check-deps.sh` подтвердил Servo 0.9.0. GPUI и Servo не запускались.
  Следующий шаг: связать команду с интерфейсом переупорядочения. Закреплённые
  вкладки и Essentials в этой задаче не затрагивались.

## 2026-12-14 · P04.2 · IN_PROGRESS — Linux app icon

GPUI задаёт отображаемые имя и app ID `Aether`. Добавлены desktop entry
`Aether.desktop` и hicolor значки от 16 до 256 px, пересобранные из исходного
1254×1254 PNG пользователя; `scripts/dev/install-linux.sh` ставит их в
XDG-каталоги пользователя и копирует бинарник в `~/.local/bin`. На Wayland
панель задач сопоставляет app ID с установленным desktop entry; на X11 GPUI
передаёт PNG напрямую.

- Regression test сначала упал до появления установщика; затем
  `scripts/dev/test-linux-app-icon.sh`, `desktop-file-validate`, `bash -n` и
  `git diff --check` прошли. Тест установил приложение во временный XDG-профиль
  и проверил все размеры и запуск с путём, содержащим пробел.
- В живой Hyprland/Wayland-сессии `WAYLAND_DEBUG=client` подтвердил
  `xdg_toplevel.set_app_id("Aether")`; GPUI title и desktop entry также имеют
  отображаемое имя `Aether`.
- README проверки root workspace (fmt, clippy, build, test), Servo build/test и
  `sh scripts/dev/check-deps.sh` — PASS; Servo 0.9.0 актуален.
- Физический значок в сторонних панелях/desktop shell проверяется после установки
  приложения; P04.2 остаётся незавершённой до полного браузерного окна.

## 2026-12-16 · P04.2 · IN_PROGRESS · профили WebContent

Теперь `AETHER_VIEWPORT` выбирает отступ/радиус в логических px:
[Compact 4/10](screenshots/p04.2-compact-light.png),
[Soft 8/14](screenshots/p04.2-soft-light.png) по умолчанию,
[Spacious 16/20](screenshots/p04.2-spacious-dark.png) или
[Flush 0/0](screenshots/p04.2-flush-light.png). В полноэкранном окне
оформление отключается. Отрисовка и обработка указателя используют
один профиль. Название страницы перенесено в заголовок окна, вместо
постоянного служебного блока показываются сообщения под адресной строкой.

- До изменения живой тест Compact обнаружил 8 px вместо 4 px и 128 px
  под страницей. После изменения в одинаковом окне GPUI 467×470 px
  `toolbar_smoke --close-after-frame` измерил области 459×410, 451×402,
  435×386 и 467×418 px соответственно. Для снимков использованы отдельные
  окна Xwayland других размеров и локальная страница Servo.
- Linux x86_64: fmt, clippy, build, test обоих workspace, пять проверок
  профилей, координат и заголовка, `--engine-smoke`, `window_smoke`,
  `toolbar_smoke` (Graphite, фокус, закрытие, возврат) прошли. Системное
  предупреждение XCompose не прервало проверки. `check-deps.sh` подтвердил
  Servo 0.9.0. Полноэкранный режим проверен на уровне геометрии, не
  переключением ОС. macOS и Windows локально не проверялись.

## 2026-12-16 · P04.2 · IN_PROGRESS — Soft viewport

- Стандартный профиль из `design.md`: наружные отступы 8 px и скругление
  14 px на нативном изображении Servo. Координаты мыши считаются
  от внутренней области и переводятся в физические пиксели; отступы и
  срезанные углы не передают ввод в Servo. CSS и содержимое страниц не меняются.
- Регрессия: `toolbar_smoke --close-after-frame` до исправления показал
  x=0 и ширину кадра равную ширине окна. После исправления smoke в светлой
  и графитовой темах подтвердил оба боковых отступа; обычный
  `toolbar_smoke` прошёл фокус, закрытие и восстановление. Все три выхода 0.
- Linux x86_64: fmt, clippy (`-D warnings`), build, 42 теста
  workspace и `git diff --check` — PASS. Новые unit-тесты покрывают
  границы области, скруглённые углы, малую геометрию и перевод координат 1×/2×.
  Ручная проверка внешнего вида, нативные тесты других платформ, переключение
  профилей и полноэкранный вариант не проверялись и не закрывают P04.2.

## 2026-12-16 · P04.5 · IN_PROGRESS — обновление страницы с клавиатуры

- В `apps/desktop/src/window.rs` один обработчик GPUI принимает Ctrl+R
  (на macOS ⌘R) и F5 при фокусе в адресной строке, на панели или на
  странице. Не срабатывает на автоповтор, лишние модификаторы, для
  закрытой вкладки или до появления кадра. Подтверждение того же URL
  от Servo сохраняет черновик, переход на другой URL по-прежнему очищает
  его. Изменений IPC, адресной политики, движка и разметки нет.
- Linux x86_64: `cargo fmt --all -- --check`, `cargo clippy --workspace
  --all-targets --locked -- -D warnings`, `cargo build --workspace --locked`,
  `cargo test --workspace --locked` (51 тест, из них три новых),
  `git diff --check` и `sh scripts/dev/check-deps.sh` прошли. С готовым
  локальным Servo host 0.9.0 (палитры #61 в стандартных темах) прошли
  `toolbar_smoke` и `window_smoke`.
- Xwayland, `AETHER_FRAME_TRACE=1`: до правки Ctrl+R вне страницы
  не давал кадров. После неё Ctrl+R в трёх областях и F5 на странице
  и в адресной строке дали по 4–5 новых кадров. Ctrl+Alt+R и Shift+F5
  на странице и оба сочетания при закрытой вкладке не дали ни одного.
  При Ctrl+R с черновиком снимки окна до и после совпали; переход
  по «О проекте» заменил черновик адресом `/about`. Следующий шаг:
  проверить физические сочетания на macOS и Windows.

## 2026-12-16 · P04.3 · IN_PROGRESS — две вертикальные вкладки GPUI

Пример `vertical_tabs` показывает два настоящих локальных документа Servo.
Порядок и выбор задаёт `BrowserState`, а `Presentation` отклоняет опоздавшие
кадры. Для переключения доступны мышь, ↑/↓, Home/End и Ctrl+Tab. Tab и Shift+Tab
переносят фокус без активации, Enter и Пробел активируют. Ctrl+B или кнопка
панели меняют [широкий вид](screenshots/p04.3-local-vertical-light.png)
на [вид с иконками](screenshots/p04.3-local-vertical-rail-dark.png) и обратно.

- `AETHER_SIDEBAR_WIDTH`: 256 px по умолчанию, границы 180–420, свёрнуто 56.
  `AETHER_TAB_DENSITY=compact|standard|airy`: высота 32/38/44 px, зазор 2/4/6 px.
- Запуск из корня (PowerShell, стандартный каталог сборки, [требования Servo](native-smoke.md)):

```powershell
cargo build --locked --manifest-path apps/engine-host/Cargo.toml -p engine-servo --features local-views --example local_views_gpui_fixture
$env:AETHER_LOCAL_VIEWS_FIXTURE = (Resolve-Path apps/engine-host/target/debug/examples/local_views_gpui_fixture.exe).Path
cargo run --locked -p aether --example vertical_tabs -- $env:AETHER_LOCAL_VIEWS_FIXTURE
```

На Windows x64 прошли rustfmt, Clippy с `-D warnings`, три теста
(`cargo test --locked -p aether --example vertical_tabs -- --include-ignored`)
и скрытый прогон (добавить `--smoke` после пути к fixture). Проверены кадры A/B,
фокус, размеры и отсутствие наложения на страницу при 180/256/420 px и всех
трёх плотностях. Снимки получены с поверхности GPUI 840×420. Физический ввод
и Linux локально не проверялись.

Это изолированный пример для фиксированной пары, не основной браузер.
Создание и закрытие вкладок, контекстное меню, состояния сайтов и свободное
изменение ширины мышью пока не реализованы. AE01 и основная панель не изменены.

## 2026-12-16 · P04.5 · IN_PROGRESS — управление плотностью в окне

Меню «Вид» переключает три существующих профиля в текущем окне GPUI.
Панель использует радиус 16 px, строки не ниже 40 px и отдельную
метку выбора. Изменения не сохраняются при перезапуске.

- Windows x64, PR #119: исправлена сигнатура помощника для
  Keystroke::parse в тесте Linux. Прошли fmt, строгий Clippy для всех
  целей пакета aether, сборка desktop, 52 теста и check-deps.sh
  (Servo 0.9.0). Поддержка других ОС этим прогоном не подтверждена.
- Остались проверка сценария клавиатуры на изолированном Linux с
  локальным Servo host и проверка отображения на разных размерах окна.

## 2026-12-16 · P04.2 · IN_PROGRESS — плотность панели навигации

Панель GPUI использует отдельные токены из `design.md`. Выбор при запуске:
`AETHER_TOOLBAR_DENSITY=compact|standard|airy`. Если значения нет или оно
неизвестно, остаётся прежний Standard. Это пока настройка запуска, не пункт
меню и не плотность будущей боковой панели.

| Профиль | Панель | Кнопка | Иконка | Адресная строка |
|---|---:|---:|---:|---:|
| Compact | 44 px | 32 px | 18 px | 38 px |
| Standard | 52 px | 36 px | 18 px | 40 px |
| Airy | 60 px | 40 px | 20 px | 40 px |

- Standard сохраняет прежнюю геометрию, радиусы, роли и фокус. В Compact
  уменьшены только вертикальные отступы адресной строки, чтобы текст и
  рамка фокуса помещались. Закрытые кнопки сохраняют тот же размер, что
  работающие. Профиль `AETHER_VIEWPORT` независим; прокрутка, команды
  панели, адрес, zoom, IPC и загрузка страниц не менялись.
- Arch Linux x86_64, приватный Xwayland, GPUI из `4decdaf` с этой правкой
  и совместимый stock Servo `8fc35ea`: три нативных прогона подтвердили
  44/52/60 px, фокус, закрытие/восстановление и zoom. Compact с отдельным
  Spacious viewport дал 44 px панели + 16 px отступа, origin Y=60 px.
  Оба GPUI target и три unit-теста прошли; известное предупреждение
  XCompose не сорвало проверку.
- Не закрывает P04.2 целиком. Windows/macOS и реальный screen reader
  отдельно не проверялись.

## P02.2 · DONE · исследование API GPUI 0.3.0

Проверены исходники crates.io GPUI 0.3.0 из Cargo.lock: публичный `SurfaceSource`
имеет только Apple `CVPixelBuffer`; D3D11 renderer получает surface batch, но
ничего не рисует; WGPU renderer пропускает surface batch. Для продолжения выбран
узкий backend-specific fork renderer с сохранением CPU baseline. ADR-003 содержит
сравнение альтернатив, платформенные ограничения, имеющийся Windows DXGI PoC и
критерии реальной интеграции.

- Проверка: просмотр точных исходников зависимостей GPUI 0.3.0 — PASS;
  `tools/gpu-probe/README.md` и реализация PoC сверены — PASS; `git diff --check` — PASS.
- DXGI PoC проверялся ранее на Windows x64 / RTX 5070, но Servo и GPUI не
  подключены; Linux/macOS GPU-путь не запускался. Это не zero-copy и не
  результат производительности. Импорт реального Servo surface остаётся P02.3.
- Изменены `docs/architecture/ADR-003.md`, `docs/plan.md`, `docs/status.md`.

## 2026-12-16 · P02.6 · IN_PROGRESS — трассировка кадров окна GPUI

- `apps/desktop/src/{frame_trace,window}.rs`: запуск с
  `AETHER_FRAME_TRACE=1` добавляет к `WebContent received` номер `seq`
  в пределах одного потока. Для него возможен один итог: `WebContent
  presented … stage=gpui_next_frame receive_to_callback_us=…` либо
  `WebContent skipped` с причиной. Старый префикс `presented` означает
  только callback GPUI. Время считается от обработки пакета в UI, без
  ожидания в очереди; это не GPU-present, FPS или полная задержка ввода.
  Диагностика хранит один замер, без URL, текста и пикселей. Удалите
  переменную из окружения, чтобы отключить её. Рендерер и IPC не менялись.
- Linux x86_64, debug, Xwayland, локальная страница: запуск, три цикла
  Ctrl+L/Esc, закрытие кнопкой, два Ctrl+L, восстановление и три Ctrl+R.
  В контрольном запуске прежняя трассировка дала 59 отметок на 26 пакетов.
  После правки на 26 пакетов пришлось 20 уникальных callback, 5 замещений
  и 1 кадр для закрытой вкладки. Повтор фокуса на закрытой вкладке не
  добавил событий. Для 20 callback p50/p95 по ближайшему рангу составили
  23 921 / 35 288 мкс. Это единичный диагностический прогон, не замер
  производительности графического пути.
- `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets
  --locked -- -D warnings`, `cargo build --workspace --locked`,
  `cargo test --workspace --locked` (53 теста, пять новых), `git diff --check`
  и `sh scripts/dev/check-deps.sh` прошли. С ранее собранным Servo host
  0.9.0 (палитры #61 в стандартных темах) прошли `window_smoke` и
  `toolbar_smoke`. В отдельной паре запусков `toolbar_smoke` без переменной
  не было сообщений трассировки, с ней у всех 10 кадров был уникальный исход.
  Следующий шаг: раздельно проверить задержку рендера и вывода на эталонных
  машинах. Windows, macOS и длительный прогон не проверены; G2 открыт.

## 2026-12-16 · P02.3 · IN_PROGRESS — остановка пула кадров

В `crates/render-bridge/src/pool.rs` метод `Pool::stop` запрещает выдачу и
показ кадров. Остановка не освобождает занятые слоты: `is_drained` станет
истиной только после подтверждения всех билетов, включая выданные до resize.
Ожидание неблокирующее: владелец продолжает принимать уведомления о завершении.

- В `crates/render-bridge/tests/pool.rs` три новых теста проверяют пустой пул,
  повторную остановку, завершение кадров разных поколений и отказ принимать
  чужие или устаревшие подтверждения. До реализации тесты не собирались
  (E0599); после неё прошли все 17 тестов `cargo test --locked -p render-bridge`.
- Windows x64, отдельный кэш сборки: `cargo fmt --all -- --check`,
  `cargo clippy --workspace --all-targets --locked -- -D warnings`,
  `cargo build --workspace --locked`, `cargo test --workspace --locked` и
  `sh scripts/dev/check-deps.sh` прошли. Проверена модель владения, не GPU.
  Следующий шаг — связать освобождение с реальным завершением чтения текстур
  и проверить остановку при потере устройства.

## 2026-12-16 · P02.3 · IN_PROGRESS — принадлежность билета кадра пулу

Модель `render-bridge::pool` включает идентификатор выдающего пула в билет.
Подтверждение из соседнего или уже закрытого пула не считается подтверждением
кадра в активном пуле, даже если локальные slot, sequence и generation
совпадают. Идентификатор действует только в текущем процессе; новый транспорт
GPU, межпроцессная синхронизация и изменения Servo не добавлялись.

- Два регрессионных теста до исправления воспроизвели совпадение билетов;
  после исправления все 11 тестов `render-bridge` прошли на Linux x86_64.
- Fmt, Clippy (`-D warnings`), сборка `render-bridge` и `git diff --check`
  прошли; нативные тесты других платформ не запускались.

## 2026-12-16 · P03.4 · IN_PROGRESS · встроенные страницы Servo

У стартовой страницы, «О проекте» и локальной 404 общие стили из
`design.md`: Light и Dark Graphite, лавандовый фокус, адаптивные отступы.
`AETHER_THEME=light|dark` задаёт палитру явно; в остальных случаях её
выбирает `prefers-color-scheme` Servo. Значок Aether встроен в бинарник;
путь запроса не используется для доступа к файлам и не попадает в HTML.

- Linux x86_64: fmt, clippy, build и тесты обоих workspace прошли, включая
  четыре новых теста документов, тем, MIME и локальных ссылок.
- `AETHER_SMOKE_BINARY=apps/engine-host/target/debug/aether-engine-host python3 -B scripts/dev/webview-smoke.py`:
  прошли AE01, resize 640×360 → 320×180, переход на `/about` и чистый выход.
  Отдельно проверены шесть кадров Servo (три страницы в обеих темах):
  [стартовая Light](screenshots/p03.4-start-light.png),
  [стартовая Graphite](screenshots/p03.4-start-graphite.png),
  [404 при ширине 320 px](screenshots/p03.4-404-graphite.png).
- `--engine-smoke`, `window_smoke` и `toolbar_smoke` (Graphite) прошли,
  включая фокус, закрытие и восстановление. Предупреждения xkbcommon об
  отсутствующем XCompose не сорвали проверки. `sh scripts/dev/check-deps.sh`
  подтвердил актуальный Servo 0.9.0.
- Это только локальная 404, не экран ошибок TLS или сети. Удалённая
  навигация не включалась. Смена системной темы во время работы и другие
  ОС не проверялись.

## 2026-12-16 · P03.3 · IN_PROGRESS — порядок активации вкладок

`BrowserWindow::tabs_by_recency()` позволяет обойти открытые вкладки окна
от активной до самой давней или в обратном порядке. Метод читает историю
активации без копирования списка и не меняет порядок вкладок в панели.

- Проверены 100 вкладок модели и повторная активация без дублей. Во втором
  тесте закрытие и восстановление вкладок воспроизводятся по событиям,
  не затрагивая соседнее окно.
- Linux x86_64: fmt, Clippy, сборка, rustdoc и 17 тестов `browser-domain`
  прошли; `check-deps.sh` подтвердил Servo 0.9.0. GPUI и Servo не запускались.
  Переключение с клавиатуры и подсчёт реальных WebView для TAB-01 ещё
  предстоит проверить в приложении.

### 2026-12-16 · P03.3 · IN_PROGRESS — предварительный выбор вкладки по MRU

`crates/browser-domain/src/tab_cycle.rs` хранит порядок активации вкладок
на время одного жеста. Пока пользователь перебирает вкладки в обе стороны,
ни панель, ни история активации не меняются. При подтверждении `finish`
возвращает одну команду `ActivateTab`. Если поменялось окно в фокусе или
порядок активации, либо выбор вернулся к исходной вкладке, команды нет.

- Windows x64: все 4 теста `tab_recency` и остальные тесты изменённого
  `browser-domain`, fmt, Clippy, сборка, rustdoc и `check-deps.sh`
  (Servo 0.9.0) прошли.
- Это цикл выбора в модели. Подключение Ctrl+Tab и Ctrl+Shift+Tab в GPUI,
  отмена жеста при потере фокуса и проверка физического ввода — следующий шаг.

## P03.4 · IN_PROGRESS · адресная строка и локальная навигация Servo

В GPUI добавлена адресная строка: ввод/Backspace/Enter и Ctrl+L. Она использует
существующий parser omnibox. В протоколе появилась bounded UTF-8 команда
Navigate (до 2 КиБ) и структурированные события адреса, заголовка, загрузки и
ошибки подключены к production `aether-engine-host --stream`. BrowserEngine,
адресная строка и Servo delegate разрешают навигацию только по HTTP к точному
origin `127.0.0.1` с портом стартовой страницы; Servo отклоняет чужой main-frame
origin. UI отображает текущий адрес, title и статус загрузки. Поиск и внешняя
навигация отключены до security gate G3. Кнопки назад/вперёд/обновить и
Alt+←/→, Ctrl/⌘+R, F5 сохранены.

- Сначала добавлен тест round-trip переменного Navigate frame и отказа от
  oversized payload. `cargo test --locked -p render-bridge` — PASS (7 unit и
  2 integration tests). GPUI policy test проверяет same-origin allowlist;
  root workspace tests — PASS (3 desktop unit, 3 omnibox tests и остальные).
- `cargo run --locked --example input` в `apps/engine-host` — PASS: Servo
  открыл локальный `/navigation`, удалённый URL отвергнут.
  `python3 -B scripts/dev/webview-smoke.py` — PASS: AE01, адрес fixture,
  live navigation на `/about`, title/load events, resize, ввод, прокрутка,
  clean shutdown.
- Root fmt/clippy/build/test и engine-host fmt/clippy/build/test — PASS.
  `cargo run --locked --example input` — PASS; live smoke прошёл и на fixture,
  и на production engine-host (AE01, local `/about`, title, resize, clean exit).
  После подключения host `cargo run --locked --all-features` снова показал кадры
  Servo в GPUI. ОС/архитектура: Linux x86_64.
- CI на SHA `0d9aec3` выявил устаревшие маркеры событий в `evidence.py` после
  перехода на структурированные `AETHER_TITLE` / `AETHER_LOAD`. Regression test
  сначала упал на новом wire формате; затем `python3 -B
  scripts/dev/test_evidence.py` прошёл (3 теста), а захват двух разных кадров и
  clean shutdown прошли через `LIBGL_ALWAYS_SOFTWARE=1 python3 -u
  scripts/dev/evidence.py` на Linux x86_64. `xvfb-run` в локальном окружении
  отсутствует, поэтому повторена та же проверка на доступном `DISPLAY=:1`.
- После merge PR #46 в `main` разрешены пересечения с вкладками закрытия и
  восстановления. Root fmt/clippy/build/test, engine-host fmt/clippy/build/test,
  `cargo run --locked --example input` (включая hide/show и сохранение DOM),
  `AETHER_SMOKE_BINARY=apps/engine-host/target/debug/aether-engine-host
  python3 -B scripts/dev/webview-smoke.py`, regression-тест evidence и захват
  двух Servo кадров прошли на Linux x86_64. `sh scripts/dev/check-deps.sh` —
  PASS, Servo 0.9.0 совпадает с crates.io. CI для обновлённого merge-коммита
  ожидает повторного запуска после push.
  Физический ввод с клавиатуры в адресную строку в окне ещё не проверен.
  Search и remote browsing остаются закрыты до G3. Stop, favicon, error page,
  zoom и TLS UI остаются открытыми.

## 2026-12-16 · P04.5 · IN_PROGRESS — отправка видимого адреса

- В `apps/desktop/src/omnibox.rs` и `apps/desktop/src/window.rs` поле,
  его доступное значение и Enter используют один текст. Ctrl+L → Enter
  без правок открывает текущий локальный адрес вместо ошибки `Empty`.
  Непустой ввод, включая пробелы, проходит обычную проверку без подмены
  адресом страницы. Подсказка не обещает отключённый поиск. Ошибки
  объясняются на русском. Для закрытой вкладки предлагается восстановление,
  а не переход. Ограничения на адреса, поиск, IPC и изоляция не менялись.
- Linux x86_64: `cargo fmt --all -- --check`, `cargo clippy --workspace
  --all-targets --locked -- -D warnings`, `cargo build --workspace --locked`,
  `cargo test --workspace --locked` (50 тестов, в том числе две новые
  проверки поля), `git diff --check` и `sh scripts/dev/check-deps.sh`
  прошли. С ранее собранным локальным Servo host 0.9.0 (палитры #61,
  стандартные темы) прошли `toolbar_smoke` и `window_smoke`.
- Xwayland: до исправления Enter без правок приводил к `Empty`, после
  него Servo снова отрисовал локальную страницу. Проверены ошибка при
  вводе `/` ([светлая тема](screenshots/p04.5-omnibox-submit-light.png),
  [тёмная тема](screenshots/p04.5-omnibox-submit-dark.png)), отказ в поиске,
  при переходе на другой origin и при попытке загрузки в закрытой вкладке.
  На высоте 315 px нижний статус может быть за краем окна. Следующий шаг:
  проверить размещение уведомлений в низком окне и ввод на macOS и Windows.

## 2026-12-16 · P03.4 · IN_PROGRESS — адрес только после ответа Servo

Адресная строка не заменяет подтверждённый адрес при отправке локального
перехода: этот адрес меняется только по прежнему событию `AETHER_URL`. Если
очередь занята или соединение уже закрыто, черновик остаётся в поле и
появляется сообщение о причине. Политика адресов и протокол AE01 не менялись.

- Linux x86_64: тесты GPUI и парсера 30+3, scoped Clippy и fmt — PASS.
  Проверены обычное принятие команды, занятая и отключённая очередь, прежнее
  поведение черновика при подтверждении того же URL.
- В отдельном Xwayland прошли оба режима `desktop_lifecycle.py`. В /about→EOF
  после отправки оставался исходный адрес, затем Servo подтвердил `/about`;
  GPUI и собственный Servo завершились. Проверялись GPUI из этой ветки
  (Rust 1.100.1, debug0, native-ui) и намеренно смешанный совместимый
  Servo host из `8fc35ea` (локально не пересобирался).
- Внешняя навигация, Windows и macOS не проверялись.

## 2026-12-16 · P03.4 · IN_PROGRESS — масштаб страницы

- Ctrl/⌘ с `+`, `-` или `0` меняет или сбрасывает масштаб текущей
  страницы. Значения 50–300% передаются ограниченной командой AE01.
  Процент отображается только после подтверждения из Servo. Это CSS page
  zoom WebView, не масштаб окна или оболочки; пользовательский масштаб
  не сохраняется между перезапусками.
- Linux x86_64: тесты клавиш, ограничения IPC и сброса прошли.
  Настоящий Servo host через `webview-smoke.py` подтвердил 150% → 100% и
  сохранил навигацию на локальную /about. Пример `input` подтвердил из DOM
  `devicePixelRatio` 100% → 150% → 100%. `toolbar_smoke` прошёл
  Ctrl+=/Ctrl+0 в нативном GPUI с подтверждением движка.
- Root: fmt, Clippy, сборка, 43 теста workspace и diff --check — PASS.
  Отдельный Servo workspace: fmt, Clippy, последовательная сборка host и
  примеров `fixture`/`input`, все 6 тестов — PASS. Перед push
  `check-deps.sh` подтвердил Servo 0.9.0 из crates.io.
- Изоляция, внешние сайты и настройки CI не менялись. Остановка загрузки,
  физические сочетания на macOS/Windows и дальнейшие пункты P03.4 не проверялись.

## 2026-12-16 · P04.5 · IN_PROGRESS — сброс масштаба на панели

- В `apps/desktop/src/{toolbar,window}.rs` индикатор масштаба теперь
  работает как кнопка с подсказкой и доступным именем. Появляется только
  при подтверждённом Servo значении, отличном от 100%. Нажатие мышью,
  Enter или пробелом отправляет тот же запрос, что Ctrl/⌘+0.
  Сфокусированная кнопка передаёт фокус странице при отправке запроса
  на сброс и исчезает после подтверждения. Протокол и движок не менялись.
- Linux x86_64: `cargo fmt --all -- --check`, `cargo clippy --workspace
  --all-targets --locked -- -D warnings`, `cargo build --workspace --locked`,
  `cargo test --workspace --locked` (48 тестов), `sh scripts/dev/check-deps.sh`
  и `git diff --check` прошли. С локальным Servo host 0.9.0
  (сборка с палитрами #61 в стандартных темах) прошли `window_smoke` и расширенный `apps/desktop/examples/toolbar_smoke.rs`:
  Tab из адресной строки, Enter при 110% и пробел при 90%, возврат
  к 100% и проверка фокуса страницы.
- В отдельных окнах Xwayland проверен щелчок по 110% в обеих темах:
  [светлая](screenshots/p04.5-zoom-reset-light.png),
  [тёмная](screenshots/p04.5-zoom-reset-dark.png).
  Windows, macOS и экранный диктор не проверялись. Следующий шаг:
  проверить доступное имя и фокус на этих платформах. Остальные
  задачи P04.5 остаются открытыми.
- Уточнение #65 после #60: кнопка и обработчик используют одно условие
  открытой вкладки, живого кадра и доступного канала Servo. Смена масштаба
  и табуляция по устаревшей кнопке недоступны после удаления кадра/канала.
  Проведён отдельный unit-тест условия, не нативный прогон EOF на 110%.

## 2026-12-14 · P00.6 · IN_PROGRESS — gate проверен локально

В `ci.yml` gate теперь вызывает `scripts/dev/ci-gate.sh` и требует ровно
`success` для native, security и lint. Добавлены тесты для failure, skipped,
cancelled, неизвестного статуса и неверного числа аргументов; lint job запускает
эти тесты до публикации результатов. Checkout gate job использует pinned SHA.

- Сначала regression test завершился ожидаемой ошибкой: `ci-gate.sh` ещё не
  существовал. После реализации `sh scripts/dev/test-ci-gate.sh` — PASS;
  `sh scripts/dev/ci-gate.sh success success success` — PASS.
- `sh -n scripts/dev/ci-gate.sh scripts/dev/test-ci-gate.sh`, actionlint 1.7.12
  и `git diff --check` — PASS.
- Workflow-dispatch [run #49222593892](https://github.com/VoltCoreLabs/Aether/actions/runs/49222593892)
  — PASS как failure-probe: обычные jobs skipped, `gate-probe` failure,
  `ci-gate` failure. Gate не пропустил намеренный сбой.
- `bash scripts/dev/test-bootstrap-linux.sh`, `bash -n` обоих bootstrap-скриптов
  и проверка точного package list через `--print` — PASS. Список совпадает с
  Ubuntu 24.04 CI job; `--install` ограничен Ubuntu 24.04 и локально не запускался.
- Добавлены [инструкция разработки](development-setup.md) и
  [чеклист владельца CI](ci-owner-setup.md) для Linux/Windows/macOS и защиты main.
- Read-only GitHub audit 14.12.2026: branch protection endpoint вернул
  `Branch not protected`, rulesets пусты, Actions включены, workflow secrets
  не нужны. Настройки не изменялись. P00.6 остаётся незавершённой, пока владелец
  не потребует `ci-gate` для main и не проверит блокировку слияния.

В `ci.yml` добавлен manual `probe_required_job_failure`: при явном запуске он
пропускает обычные тяжёлые jobs, запускает преднамеренно неуспешный required-job
и оставляет `ci-gate` проверять полученные статусы. Этот run нужен только для
проверки реакции gate и не является обычным PR check; выше записан результат.

## 2026-12-16 · P05.2 · IN_PROGRESS — раскладка открытых окон профиля

`BrowserState::profile_layout` создаёт в памяти снимок окон одного профиля.
Окна отсортированы по ID; для каждого сохранены ID рабочего пространства,
порядок открытых вкладок и текущая вкладка. `active_tabs()` выбирает по одной
вкладке из каждого непустого окна для будущей отложенной загрузки.

- Три теста проверяют изоляцию двух профилей, различие между пустым
  и неизвестным профилем, порядок 100 вкладок и неизменность старого снимка
  после закрытия вкладки. Linux x86_64: fmt, Clippy, rustdoc, сборка и 18
  тестов `browser-domain` прошли; `check-deps.sh` подтвердил Servo 0.9.0.
- Снимок не содержит URL, истории или WebView. Приложение и движок не
  запускались. Запись на диск, восстановление сессии и запуск выбранных
  страниц в движке остаются отдельными задачами.

### 2026-12-16 · P05.2 · IN_PROGRESS — проверка кандидатов для ленивой загрузки

В `crates/browser-domain/src/session.rs` метод `ProfileLayout::lazy_candidates`
сверяет выбор из снимка с живой моделью и реестром. Совпадения ID окна
и вкладки недостаточно: проверяются также профиль, рабочее пространство,
текущая активная вкладка и отсутствие уже привязанного представления.
Исходный снимок не меняется. Метод не резервирует и не открывает WebView:
после асинхронной паузы нужно повторить проверку.

Windows x64: все 5 тестов `profile_layout`, fmt, строгий Clippy, rustdoc,
сборка, тесты корневого workspace и `check-deps.sh` (Servo 0.9.0) прошли.
Следующий шаг — применить проверку при создании представлений движка.
Запуск Servo и чтение сохранённой сессии с диска в эту проверку не входят.

### 2026-12-16 · P05.2 · IN_PROGRESS — восстановление раскладки в памяти

`restore_profile_layout` восстанавливает открытые окна, порядок вкладок и
активную вкладку в зарегистрированном профиле без окон. Изменения применяются
только после проверки всей раскладки. Ошибка в любом окне оставляет другие
профили и счётчик ID неизменными. Используются существующие доменные события.

- Проверены пустые окна, перенос раскладки в новую модель, дубли ID
  (включая недавно закрытые вкладки другого окна), чужие рабочие пространства,
  некорректная активная вкладка и откат при поздней ошибке.
- Linux x86_64: 31 тест и два примера rustdoc `browser-domain`, fmt, Clippy,
  сборка и документация прошли. `check-deps.sh` подтвердил Servo 0.9.0.
- На диск ничего не пишется. История страниц, недавно закрытые вкладки,
  прежний порядок активации и счётчик ID после перезапуска не восстанавливаются.
  Следующий шаг: определить проверяемый источник данных для запуска.
  GPUI и Servo не запускались.

### 2026-12-16 · P05.2 · IN_PROGRESS — восстановление порядка активации вкладок

Снимок открытого окна хранит порядок в панели и порядок активации отдельно.
После восстановления закрытие активной вкладки возвращает к прежней последней
активной вкладке, а не к соседней в панели. До применения всей раскладки
проверяется, что порядок активации перечисляет открытые вкладки окна ровно
по одному разу, начиная с активной.

- Два новых теста проверяют ту же последовательность переключений до и
  после снимка и отказ без изменения состояния при пропуске, дубле, чужом
  ID или неверной активной вкладке в порядке активации.
- Linux x86_64: 46 тестов и 2 примера rustdoc `browser-domain`, fmt,
  Clippy, сборка, документация и `check-deps.sh` (Servo 0.9.0) прошли.
- Изменена только раскладка в памяти, не формат на диске. Список недавно
  закрытых вкладок и запуск WebView остаются отдельными задачами.

### 2026-12-16 · P05.2 · IN_PROGRESS — история закрытых вкладок по окнам

`crates/browser-domain/src/session.rs` переносит в снимок до 20 закрытых ID
на окно, начиная с последнего. Для ручной сборки `WindowLayout` нужно задать
`recently_closed`, для пустой истории — `Vec::new()`. Лимит общий с моделью
в `src/lib.rs`. При восстановлении события применяются к копии состояния:
закрытые ID учитываются при выдаче новых, но не открывают страницы.
Дубли, пересечения с другим профилем и лишние записи отклоняются целиком.

- Windows x64: новый тест до исправления получил пустой список вместо
  двух закрытых ID. После исправления прошли 9 тестов `session_restore`,
  3 теста `profile_layout` и 5 тестов `recently_closed`, а также fmt,
  Clippy, rustdoc, сборка, тесты корневого workspace и `check-deps.sh`
  (Servo 0.9.0).
- Только оперативная память, без URL, истории переходов, WebView и записи
  на диск. Следующий шаг — сверить кандидатов для ленивой загрузки с живой
  моделью до создания представлений.

## 2026-12-14 · P00.5 · DONE — проверка архитектуры и upstream API

Обновлены `docs/architecture/ADR-002.md`, `docs/security/threat-model-v0.md`
и `docs/plan.md`. Документы теперь описывают текущий ограниченный stdin/stdout
протокол между GPUI и отдельным Servo host, вместо прежнего утверждения, что
IPC и передача кадров отсутствуют.

- Код Aether проверен: host стартует отдельным дочерним процессом обычным
  `Command::new`; путь приходит из `AETHER_WEBVIEW`, UI и host работают с
  правами пользователя, OS sandbox/ACL не включены. Контракт — `AE01`,
  фиксированные команды и bounded сообщения; он не аутентифицирует peer и
  не является production security boundary.
- Исходник Servo v0.9.0 проверен по закреплённому тегу: sandboxed multiprocess
  path есть для Linux x86_64 и macOS; Windows path запускает только unsandboxed
  child, а sandbox profile завершает работу как неподдерживаемый. `Opts::default`
  держит `multiprocess` и `sandbox` выключенными; Aether их не включает.
- Runtime sandbox, filesystem/API negative tests, Windows restricted token,
  macOS entitlements, Linux namespaces/seccomp — NOT RUN. Эти ограничения
  перенесены в threat model и ADR как blockers для внешнего browsing.
- Проверка: source review точного Servo tag и `git diff --check` — PASS.
  Код не менялся, поэтому Cargo проверки не запускались.

Следующий пункт плана: P00.6 — подтвердить failure gate в CI и записать
инструкции для владельца GitHub settings.

## 2026-12-16 · P02.5 · IN_PROGRESS — вторая страница рядом с живым Engine

В opt-in `local-views` вызов `LocalViewPair::from_active` добавляет
скрытую WebView с отдельной CPU-поверхностью на том же loopback-источнике.
Уже выбранная WebView остаётся на месте: её контекст, размер, DOM и фокус
не заменяются. Обычная ошибка возвращает исходный Engine; невозможность
восстановить активный графический контекст имеет отдельный результат
и не означает, что GL после неё доказанно работоспособен.

- Linux x86_64: тест `local_view_open_peer` с feature `local-views` —
  1/1. Guard вернул неоткрытый Engine, которым затем открылась страница.
  В живой First 480×270 ввод продолжился `Servoa → Servoac` без
  повторного клика; Second начала с чистой формы и получила `Servob`.
  Возврат в First сохранил `Servoac`, shutdown штатный.
- Прошли fmt и scoped Clippy. Старые open/select/shutdown приложения
  не заменены. Сбой нативного восстановления контекста и Windows/macOS
  локально не проверены; это не подтверждает разделение профилей.

## 2026-12-16 · P02.5 · IN_PROGRESS · скрытый WebView

До исправления после Hide у настоящего WebView читался ожидающий кадр,
а запоздавший Focus позволял вписать `x` в скрытое поле (`axb` вместо `ab`).
Теперь адаптер пропускает paint/readback и ввод скрытой страницы, не выдаёт
её курсор, сохраняет флаг готового кадра и не теряет события навигации.
Потеря фокуса без скрытия не останавливает отрисовку.

- Linux x86_64: `cargo test --locked --test visibility` в `apps/engine-host`
  проверил Hide, показ без фокуса и восстановление после resize при 2×,
  1,5× и 1×. Примеры `input`, `resize --cycles 3` (9 кадров) и `multi_view`
  (6 активаций для 2 и 4 поверхностей с проверкой фокуса и цвета) прошли.
- `scripts/dev/webview-smoke.py` прошёл с реальным host и трижды с fixture:
  после скрытых Focus, Text и Wheel получены `Servoab` и прокрутка 60 px.
  `--engine-smoke`, `window_smoke`, `toolbar_smoke` прошли. Системное
  предупреждение XCompose не прервало проверки.
- fmt, clippy, build и test обоих workspace прошли, `check-deps.sh`
  подтвердил Servo 0.9.0. Проверка не доказывает остановку внутренних
  задач Servo, работу split view, восстановление GPU или смену монитора.
- В Windows CI на `0859d9e` тест `visibility` падал до первой проверки:
  `RequiredExtensionUnavailable` при создании программной поверхности WGL.
  Для тестов и примеров Windows включён `no-wgl` из Servo 0.9.0 (ANGLE/WARP).
  Сценарий и проверки не изменены. В `cargo tree --locked` обычная сборка
  Windows сохраняет WGL; на Linux и обеих архитектурах macOS граф без ANGLE.
  На Linux прошли все 7 тестов движка и пример `input`; исполнение на Windows
  требует новой проверки CI.
- На `7babbad` в Windows CI срабатывал STL1000: LLVM 20.1.8 из образа
  не может разобрать заголовки MSVC 14.52 при генерации привязок mozangle.
  Для примеров и тестов движка на Windows x64 `native-build.sh` теперь
  выбирает установленный v143 14.44 через vswhere и vcvarsall. Несовпадение
  версии, отсутствие x64 или ошибка Cargo прерывают сборку. Установки ПО,
  изменений workflow и отключения проверок нет.
- `bash scripts/dev/test-native-build.sh` проверил команды для четырёх
  платформ и передачу ошибок. На Linux x86_64 прошли настоящий native-build,
  fmt, Clippy, сборка обоих workspace, 40 тестов корня с all-features и все
  7 тестов движка, включая visibility. `check-deps.sh` подтвердил Servo 0.9.0.
  Вызов Windows CMD и работу ANGLE/WARP на Windows должен подтвердить CI.

## 2026-12-16 · P02.5 · IN_PROGRESS — независимый resize двух WebView

В `apps/engine-host`: `cargo run --locked -p engine-servo --example multi_view -- --resize`.
Два WebView на встроенных data-страницах используют отдельные программные
поверхности. Скрипт страницы сообщает CSS viewport через заголовок,
изменение цвета по media query подтверждает, что Servo отрисовал новый размер.

- Linux x86_64, два запуска: A изменилось с 320×180 на 432×256 и с красного
  канала 40 на 80. B после скрытия и повторного выбора сохранило 384×216
  и красный канал 120. Фокус всегда только у выбранного WebView; после
  возврата в A новый размер и цвет сохранились.
- Прошли fmt, сборка примера и Clippy с `-D warnings`. Прежний запуск
  без `--resize` отдельно подтвердил все шесть активаций для 2/4 WebView.
- Это проверка двух CPU-поверхностей и обычного переключения, не вывод
  о работе split, GPUI/GPU и фоновом рендеринге. Windows и macOS локально
  не проверены.

## P02.5 · IN_PROGRESS · Windows x64

В apps/engine-host команда cargo run --locked -p engine-servo --example multi_view проверила шесть активаций в группах из двух и четырёх WebView: фокус только у активного, цвет центрального пикселя соответствует странице. Добавлен запуск на Linux CI, actionlint прошёл. Потеря контекста и смена монитора не проверены. fmt, clippy, build, test обоих workspace прошли.

## 2026-12-16 · P02.5 · IN_PROGRESS — независимая история двух WebView

В `apps/engine-host` opt-in тест: `cargo test --locked -p engine-servo --features local-views --test local_view_history`.
Два локальных документа в одном Servo используют обычную историю.
Тест наблюдает URL и Back/Forward только у выбранного WebView.

- Linux x86_64: после фрагмента в First у Second изначально нет истории.
  Back в Second оставляет First на её фрагменте (Back доступен, Forward
  нет). После Back/Forward в First переключение обратно в Second
  сохраняет её отдельное состояние (Back недоступен, Forward доступен).
- Запущен один opt-in тест, он прошёл и штатно завершился; прошли fmt
  и scoped Clippy. Без `local-views` в файле нет активных тестов.
  Это история двух локальных DOM, не изоляция профилей или сайтов;
  Windows/macOS локально не проверены.

## 2026-12-14 · P01.5 · DONE — локальные проверки Linux x86_64

В `feat/p01.5-gpui-resize` GPUI теперь измеряет область WebContent, переводит
размер в физические пиксели с учетом `Window::scale_factor()` и передаёт Servo
команду Resize. Servo host возвращает кадры с явными width/height; GPUI создаёт
изображение фактического размера. Команды и кадры ограничены 4096×4096, а
неверные размеры кадра отклоняются до выделения буфера пикселей.

- `cargo run --locked --example resize` в apps/engine-host — PASS: три цикла,
  девять кадров 320×180 / 640×360 / 480×270 при масштабах 1× / 2× / 1.5×,
  clean shutdown и отсутствие событий после close.
- `python3 -B scripts/dev/webview-smoke.py` — PASS: Servo получил запросы
  640×360 и 320×180, затем прошли клик, ввод текста и прокрутка.
- Живое окно GPUI на Wayland: после стартового кадра 320×180 получены и
  показаны повторные кадры 627×731, что соответствует измеренной области окна.
- `python3 -B scripts/dev/evidence.py` — PASS: staged fixture отдал два PNG
  320×180; завершение Servo с кодом 0.
- README проверки root workspace: fmt, clippy, build, test — PASS (10 тестов).
  apps/engine-host: fmt, clippy, build, test — PASS (2 integration tests).
  `cargo run --locked -p aether --example window_smoke` — PASS.
- `sh scripts/dev/check-deps.sh` — PASS, Servo 0.9.0 совпадает с crates.io.

Физический GPU не проверялся. Linux, x86_64; Windows/macOS CI для этого SHA
ещё ожидает запуска. Следом закрыть недостающие проверки P01.2/P01.4 и P01.6.

## 2026-12-16 · P08.4 · IN_PROGRESS — локальная TLS-фикстура

Подготовка SEC-01: тестовый HTTPS-сервер слушает только `127.0.0.1:0`.
Одноразовый корень и сертификат с IP SAN `127.0.0.1` выпускаются локальным OpenSSL
во временном приватном каталоге. Закрытые ключи удаляются до запуска сервера;
публичный корень остаётся доступен только на время теста. Проверка TLS и имени
включена, корень передаётся конкретному клиенту, системное доверие не меняется.
Заголовок ограничен 8 КиБ, на TLS и HTTP отведено 1,5 с на соединение.

Linux: `python3 -B -m unittest discover -s tests -p test_local_https.py -v` — 3/3.
Со своим тестовым корнем клиент получил HTTP 200 и HTML; без него тот же
сертификат отклонён. Проверены освобождение порта и удаление файлов при
выходе по исключению, а также закрытие ожидающего TLS-клиента при остановке.

Это проверка фикстуры, не TLS в Servo: продуктовый запрет HTTPS, IPC/CI и
системные корни не менялись. SEC-01 end-to-end, Windows и macOS не проверены.

## 2026-12-16 · P03.6 · IN_PROGRESS — примеры API browser-domain

[Руководство по модели и реестру](../crates/browser-domain/README.md)
включено в rustdoc. Оба примера выполняются как тесты: команды и повторное
воспроизведение событий; обработка запоздалых ответов, перезапуск движка
и освобождение привязки вкладки.

- Linux x86_64: `cargo test --locked -p browser-domain --doc` — 2 из 2.
  Документация пакета собралась с `RUSTDOCFLAGS="-D warnings"`. Прошли
  15 интеграционных тестов пакета, fmt, Clippy, сборка и `check-deps.sh`
  (Servo 0.9.0).
- Примеры не запускают GPUI или Servo. Проверка завершения работы приложения
  и фоновых процессов на обязательных ОС остаётся отдельной задачей P03.6.

## P03.2 · IN_PROGRESS · Windows x64

Реестр TabId ↔ ViewId проверяет владельца и поколение. cargo test --locked -p browser-domain подтвердил отклонение повторных, устаревших и отменённых ответов. Подключение к реальным событиям Servo ещё не проверено. fmt, clippy, build, test обоих workspace прошли.

## 2026-12-16 · P03.2 · IN_PROGRESS — привязка потока Servo к вкладке GPUI

Для текущего протокола AE01 один процесс обслуживает один WebView. Окно
связывает его с вкладкой в Registry; пакеты и завершение потока сверяются
с поколениями процесса и привязки. Скрытие не разрывает связь. При EOF
очищаются кадр, адрес и origin страницы, заголовок, загрузка, ввод и геометрия.

- До исправления после EOF оставались кадр, origin и заголовок. После него
  `toolbar_smoke --disconnect-after-frame` проверил реальный кадр Servo,
  штатное завершение по закрытию входного канала, смену поколения и очистку.
  Отдельный тест отклоняет другую вкладку, повторно использованный ViewId,
  старый выход процесса и завершение отменённой навигации.
- Linux x86_64: fmt, Clippy, build и test обоих workspace прошли (46 + 6
  тестов), как и `--engine-smoke`, `window_smoke`, обычный `toolbar_smoke`
  и `sh scripts/dev/check-deps.sh` (Servo 0.9.0). Предупреждение XCompose
  не прервало проверки.
- Это не тест аварийного выхода или автоперезапуска. Несколько WebView на
  поток, ID навигации в IPC и проверка Windows/macOS остаются открытыми.

## 2026-12-16 · P02.6 · IN_PROGRESS — завершение GPUI и Servo на Linux

Добавлена ограниченная локальная проверка двух штатных сценариев:
`toolbar_smoke --close-after-frame` ждёт живой кадр перед закрытием окна,
`--disconnect-after-frame` ждёт сброс привязки и кадра после EOF.
Оба сценария требуют успешного выхода GPUI и исчезновения именно запущенного
Servo (PID и время запуска из Linux `/proc`). Временный launcher заменяется
через `exec`, не удерживая каналы движка. Скрипт не посылает сигналы и
останавливается на первой ошибке; оба исполняемых файла нужно собрать заранее.

```sh
cargo build --locked -p aether --example toolbar_smoke
(cd apps/engine-host && cargo build --locked)
python3 -B scripts/dev/test_desktop_lifecycle.py
python3 -B scripts/dev/desktop_lifecycle.py \
  --toolbar target/debug/examples/toolbar_smoke \
  --engine apps/engine-host/target/debug/aether-engine-host --cycles 3
```

- Нужна графическая сессия Linux; по умолчанию одна пара проверок, максимум
  три. Arch Linux x86_64, приватный Xwayland, GPUI и Servo собраны из
  `8fc35ea`: три нормальных закрытия после живого кадра и три EOF завершились
  кодом 0 у GPUI; все шесть собственных процессов Servo исчезли. В тесте
  использован стандартный CPU-путь передачи кадров.
- Linux x86_64: 7 Python-тестов проходят; fmt, Clippy, сборка и тесты
  корневого workspace, сборка Servo/примеров и живой `window_smoke` проходят.
- Не измеряет потребление памяти, время кадра или настоящий вывод GPU, не
  подтверждает код завершения Servo отдельно и не заменяет длительный
  тест или проверки Windows/macOS. Не закрывает P02.6 и G2.

## 2026-12-16 · P02.6 · IN_PROGRESS — отчёт о рендеринге Windows и Linux

[Сравнение режимов и процедура повторного замера](render-performance.md)
отделяют архивные измерения Servo от нового теста транспорта. Windows x64,
`1e5f5cc`: `./tools/gpu-probe/test.ps1` на RTX 5070 подтвердил смену цветов
для 320×180 и 640×360. `sh scripts/dev/check-deps.sh` подтвердил Servo 0.9.0.
Новых измерений браузера и запуска Linux нет. Следующий шаг — собрать
сопоставимые release-замеры в окне и память дерева процессов на обеих ОС.
G2 не пройден.

## 2026-12-16 · P02.6 · IN_PROGRESS — сводка задержки callback GPUI

У штатной проверки завершения из #85 есть необязательный
`--frame-trace-summary`. Он включает существующий `AETHER_FRAME_TRACE` из #81
только в собственных smoke-процессах и добавляет сводку после их проверенного
выхода. Передайте этот флаг обычной команде `scripts/dev/desktop_lifecycle.py`
с теми же `--toolbar` и `--engine`. Без флага поведение не меняется.

- Сводка разделяет окно после первого живого кадра и обычный EOF. Для каждого
  процесса она показывает число принятых кадров, callback, пропусков по
  причинам и последний кадр без итога (если окно успело завершиться).
  Дубли, пропуски нумерации, старый формат и другие некорректные записи
  отклоняются. Необработанные строки, URL и содержимое страниц не выводятся.
- p50/p95 по ближайшему рангу считаются только для завершённых callback.
  Это микросекунды от обработки фрейма в UI до callback следующего кадра
  GPUI, не FPS, интервалы кадров, GPU-present или задержка ввода.
- Arch Linux x86_64, приватный Xwayland, GPUI `d4e94e3` и совместимый
  stock Servo `8fc35ea`. В одном штатном прогоне закрытие после кадра: 1
  приём / 1 callback, p50=p95 40 194 мкс. Штатный EOF: 6 / 3 callback,
  2 замещения и 1 итог при выходе потока, p50/p95 37 249 / 55 025 мкс.
  Кадров без итога не осталось. Это диагностический пример, не baseline
  производительности. Оба smoke-режима, 16 Python-тестов и check-deps прошли.
- Не добавляет стресс-нагрузку и не проверяет вывод GPU, другие платформы
  или G2 целиком.

## 2026-12-16 · P03.2 · IN_PROGRESS — сброс реестра при выходе Servo

Добавлена операция `Registry::invalidate_engine`. Для завершающегося процесса
она очищает привязки и незавершённые навигации и продвигает поколение
реестра. Повторный или запоздалый выход старого процесса игнорируется.
Последовательность идентификаторов не сбрасывается, поэтому прежняя привязка
не подходит даже после повторного использования TabId и ViewId.

- Linux x86_64: тест прошёл для двух привязок, запоздалого выхода и выполнения
  новой навигации после повторной привязки. Все 15 тестов browser-domain, fmt,
  Clippy, сборка пакета и diff --check — PASS.
- Это модель. Подключение к обработчику реального процесса Servo, проверка
  аварийного выхода в окне и Windows/macOS остаются открытыми.

### 2026-12-16 · P03.2 · IN_PROGRESS — принадлежность токенов реестру

- `crates/browser-domain/src/registry.rs`: у каждого реестра есть собственный
  идентификатор внутри процесса. Он входит в привязку представления и в
  поколение движка; навигация уже содержит привязку. Формат IPC не менялся.
- Три теста в `crates/browser-domain/tests/registry_ownership.rs` воспроизвели
  принятие чужих привязки, ответа на навигацию и сообщения о выходе при
  совпадающих локальных счётчиках. Теперь эти события не затрагивают
  запросы и представления другого реестра, в том числе после перезапуска.
- Linux x86_64: `cargo fmt --all -- --check`, `cargo test --locked -p browser-domain`
  (18 тестов), `cargo clippy --locked -p browser-domain --all-targets -- -D warnings`,
  `cargo build --locked -p browser-domain`, `sh scripts/dev/check-deps.sh`
  (Servo 0.9.0) прошли. Проверялась модель без повторной сборки GPUI и Servo.
  Для проверки двух одновременно работающих движков нужен отдельный сценарий.

### 2026-12-16 · P03.2 · IN_PROGRESS — проверка ожидающей навигации

`Registry::is_pending` проверяет текущий токен навигации без завершения
запроса. Повторные проверки не меняют реестр. Замещённые, завершённые и
отозванные запросы и токены другого реестра не считаются ожидающими.
`complete` использует ту же проверку и удаляет запрос только при совпадении.

- Два новых теста покрывают повторную проверку, другую вкладку, владельца,
  замещение, завершение, отвязку и потерю движка. Linux x86_64: 40 тестов
  и 2 примера rustdoc `browser-domain`, fmt, Clippy, сборка, документация
  и `check-deps.sh` (Servo 0.9.0) прошли.
- Это внутрипроцессный токен, не проверка содержимого IPC. Потребители,
  Servo и протокол не менялись. Подключение событий реального движка
  остаётся отдельной задачей.

### 2026-12-16 · P03.2 · IN_PROGRESS — адресная отмена навигации

В `crates/browser-domain/src/registry.rs` метод `pending_for` возвращает токен
текущей загрузки для конкретной привязки. При постановке команды остановки
сохраняем этот токен, а не ищем его заново при исполнении. Метод `cancel`
проверяет и адресата, и запрос. Отмена сохраняет саму привязку, отклоняет
поздний ответ и не прерывает следующую загрузку.

- Windows x64: все 4 теста `pending_navigation` в `crates/browser-domain/tests`
  прошли, включая чужой реестр, другую вкладку, повторную отмену, смену
  привязки и запоздалый Stop. Прошли fmt, строгий Clippy, сборка, тесты
  корневого workspace и `check-deps.sh` (Servo 0.9.0).
- Это отзыв запроса в локальной модели, не остановка загрузки в Servo.
  Следующий шаг — сопоставить события движка с навигацией на уровне IPC.

## 2026-12-16 · P03.2 · IN_PROGRESS — ручной запуск локального Servo после EOF

EOF отвязывает старый поток и очищает страницу как раньше. Только когда
worker подтвердил завершение и reaping своего процесса, у текущей открытой
вкладки появляется «Открыть стартовую заново». Действие использует тот же
путь engine-host, новую привязку и поколение, открывает локальную стартовую
и не повторяет старый адрес, масштаб или данные страницы. Неподтверждённое
завершение и закрытая вкладка не дают такой команды; автоматического
перезапуска нет. AE01, навигационная политика и retained restore прежние.

- Linux x86_64: 39 unit GPUI и три теста omnibox, scoped Clippy/build
  `aether` и `toolbar_smoke`, fmt и check-deps прошли.
- Отдельная headless-проверка production `EngineSession` на собственном
  простом child подтвердила отсутствие receipt до закрытия stdin и
  `Reaped` после обычного EOF и выхода child. Это проверка worker, не UI.
- `toolbar_smoke --restart-after-disconnect` собран, но нативная проверка
  кнопки не выполнена: изолированный виртуальный compositor не создал
  сокет. Пользовательский дисплей не использовался. Windows/macOS не проверялись.

## Сверка плана с main · 4e763de

- DONE: P00.4, P01.1, P01.3. В видимом окне Windows x64 подтверждены повторные WebContent presented. Это дополняет прежнюю проверку скрытого окна.
- IN_PROGRESS: P00.5–P00.7, P01.2, P01.4–P01.6. Оставшиеся проверки указаны в [плане](plan.md). Ближайшая задача — связать размер окна GPUI с поверхностью Servo.
- Изменены docs/plan.md и docs/status.md. Сверены git log и GitHub PR, проверено сохранение всех идентификаторов и формулировок задач. Ниже — журнал на момент каждой проверки, а не текущий статус CI.

## 2026-12-16 · P04.2/P04.5 · IN_PROGRESS — полноэкранное окно с клавиатуры

F11 в Linux и Windows, а на macOS Control+Command+F, переключают нативное
полноэкранное окно Aether. Сочетание действует только в окне приложения;
удержание клавиши не переключает режим повторно. Повторное нажатие
возвращает обычное окно. Как и в #59, в fullscreen только декоративные
отступы и скругления WebContent убираются автоматически; профиль
возвращается при выходе. Панель навигации остаётся видимой. Это не
полноэкранный режим, запрошенный веб-страницей.

- Проверка точного keymap для обеих схем прошла. В обычном приватном
  Xwayland, GPUI из `287db6a` с этой правкой и совместимый Servo `8fc35ea`:
  фокус, закрытие/восстановление вкладки и zoom прошли. Сам нативный переход
  fullscreen не проверен: изолированный виртуальный KWin завершился с
  кодом 137 ещё на preflight. Системный дисплей не использовался.
- Не меняет команды Servo, адрес, фокус по Tab, zoom или обычный запуск.
  Windows и macOS нативно не проверялись.

## P04.2 · IN_PROGRESS · Windows x64

build.rs создаёт ICO из исходного PNG. В EXE проверены RT_ICON, RT_GROUP_ICON и семь размеров 16–256, Windows извлекла значок 32×32. Добавлена проверка в CI. fmt, clippy, build, test обоих workspace прошли.

## 2026-12-16 · P08.4 · IN_PROGRESS — ресурсы встроенных страниц

Встроенные HTML /, /about и 404 возвращают фиксированный CSP с
`default-src 'none'`. Только `style-src` оставляет встроенные стили текущих
палитр, а `img-src 'self'` — упакованную иконку; исключений для скриптов нет.
Также явно запрещены base URI, отправка форм и встраивание в frame.
Тела HTML, HTTP-статусы, маршруты и ответ PNG не изменились.

- Linux x86_64: 6 unit local_pages, fmt, scoped Clippy/build host и
  `local_favicon` прошли. Servo получил favicon 128×128 на / и /about.
  `webview-smoke.py --error-history` подтвердил настоящий 404 и Back/Forward,
  а кадр dark-lavender сохранил цвет фона `#1d1a24`. Все запуски локальные.
- Это политика встроенных документов, не sandbox, TLS или выполнение G3
  целиком. Внешние сайты и другие платформы не проверялись.

## 2026-12-16 · P03.4 · IN_PROGRESS — favicon встроенных страниц

Общая разметка стартовой страницы, /about и 404 объявляет иконкой уже
существующий `/aether-icon.png`. Новый метод `Engine::favicon_size()` читает
размер декодированной иконки через `WebView::favicon()` из Servo 0.9.0,
не копирует пиксели и не заводит отдельный кэш. Правила навигации и
маршруты приложения не менялись.

- До правки проверка HTML не находила ссылку на иконку. После правки все
  четыре проверки разметки и ответов сервера прошли.
- Из `apps/engine-host`: `cargo run --locked --example local_favicon`.
  Два запуска на Linux x86_64 подтвердили 128×128 на стартовой странице,
  отсутствие старой иконки на документе без неё, восстановление 128×128
  после Back и такой же размер на /about. До открытия и после закрытия
  WebView возвращается None. Контрольный документ есть только в примере.
- Прошли fmt, Clippy, build, test обоих workspace (48 + 10), `--engine-smoke`,
  `window_smoke`, `webview-smoke.py` и `check-deps.sh` (Servo 0.9.0).
  XCompose сообщил системное предупреждение.
- Это подтверждение API двигателя, не отрисовка значков в панели вкладок
  GPUI. Внешние сайты, Windows и macOS локально не проверены.

## P01.1 · Локальная проверка пройдена, CI ожидается

После слияния #9, #8 и #6 в main (75eca27) внутри apps/engine-host выделены browser-engine и engine-servo. Только адаптер зависит от Servo. GPUI остаётся в отдельном процессе. В каталоге apps/engine-host выполнить cargo run --locked --example fixture. Сервер слушает только 127.0.0.1 на временном порту, отдаёт встроенную страницу по / и 404 по другому пути.

Windows: форма вызвала JS-обработчик, заголовок изменился, проверены цвет фона CSS и неоднородность кадра. После close заголовок и кадр отсутствуют. Вывод: Aether: Servo DOM ready; 320x180 non-uniform frame; shutdown complete (код 0). Предупреждение surfman о выборе GPU; аппаратный GPU не проверен. Оба workspace: fmt, clippy, build, test прошли; cargo deny движка прошёл. Временный polling только для примера; вывод кадра в окно GPUI ещё не реализован.


## 2026-12-16 · P02.5 · IN_PROGRESS — ввод при HiDPI в Servo

В `apps/engine-host`: `cargo run --locked --example hidpi_input`.
Существующая loopback-фикстура проверяет одну CSS-точку (319.5, 179.5):
клик по нижнему правому маркеру должен изменить заголовок DOM и цвет кадра.

- Linux x86_64, два прогона: 320×180 при 1× — зелёный, 480×270 при 1,5× —
  синий, 640×360 при 2× — возврат исходного вида. Каждый шаг совпал по
  физическому размеру, заголовку и RGBA; Servo и поток страницы завершились.
- Прошли fmt, сборка и строгий Clippy примера. Это синтетический ввод на
  программном пути, не проверка смены реального монитора, GPUI или GPU.
  Windows и macOS локально не проверены.

## P02.4 · IN_PROGRESS · Windows x64

В CPU-пути исключена промежуточная копия RGBA (14 745 600 байт на QHD-кадр). cargo test --locked --example fixture проверяет формат и границы, evidence.py получил два разных кадра. Это не GPU zero-copy. fmt, clippy, build, test обоих workspace прошли.

## P01.3 · Локальная проверка

Требуется #11: AETHER_WEBVIEW задаёт абсолютный путь к fixture.exe, AETHER_FRAME_TRACE=1 включает диагностику. Получены 11 кадров по 230400 байт за 5 с, проверены размеры и перестановка каналов. В скрытом окне callback показа не получен, нужна проверка на экране. fmt, clippy, build, test обоих workspace прошли. CI ожидается.

## P01.4 · Локальная проверка

Управление через AETHER_WEBVIEW: клик, движение, колесо, текст, Enter и Backspace. После сборки fixture запустить py -3 scripts/dev/webview-smoke.py из корня. Windows: Load(Complete), Input: Servoa, Scroll: 60, выход 0. Проверка канала синтетическая, физические устройства и системный курсор не проверены. fmt, clippy, build, test обоих workspace прошли. CI ожидается.
## 2026-12-13 · P00.6 · Локальные проверки пройдены, CI не подтверждён

- Servo 0.9.0 совпадает с crates.io. В apps/engine-host/compat временно сохранены src и манифест webdriver 0.54.0 с crates.io (MPL-2.0): требование cookie 0.16 заменено на 0.18.3, в lock 0.18.4. В README удлинено подчёркивание заголовка Contact.
- Адаптер rusqlite 0.38 реэкспортирует 0.41.0 с bundled и fallible_uint (libsqlite3-sys 0.39.1). 0.44 несовместима с ToSql в sea-query-rusqlite. Удалить обе подмены при переходе Servo на исправленные зависимости и повторить аудит обоих графов.
- Windows: fmt, clippy, build, test обоих workspace прошли. cargo audit: 0 уязвимостей, 5 предупреждений UI и 8 движка. cargo deny: все четыре категории прошли, лицензии пяти зависимостей разрешены точечно, собственные непубликуемые пакеты не требуют лицензии. RustSec ignore пуст.
- actionlint и Gitleaks прошли. Локальная команда ci-gate: failure/skipped/cancelled → 1, все success → 0. Первая передача через PowerShell добавила BOM (127); повтор без BOM. Реальный gate и матрицу проверять на последнем SHA PR до слияния.


## P01.4 · Локальная проверка

В `engine-servo` cursor event добавлен в поток событий, приложение преобразует
состояния Servo в GPUI CursorStyle. Прогон `cargo run --locked --example input`
подтвердил hover A, Cursor::Pointer, link clicked, focused, typed a и scrolled
на масштабе 2; всё выполняется в настоящем WebView. GPUI focus/blur listeners
однократно подключены к протоколу управления. Unit checks сопоставления cursor
и round-trip focus control, тесты root workspace и engine-servo, clippy/build
root, fixture check и input example прошли. Физические действия мышью и
клавиатурой в окне GPUI ещё не наблюдались, поэтому P01.4 остаётся открытой.

## 2026-12-16 · P02.5 · IN_PROGRESS — выбранная страница после закрытия второй

В opt-in `local-views` вызов `LocalViewPair::into_active` освобождает
припаркованный WebView и передаёт уже выбранный Engine без повторной
навигации. Обычный `shutdown` пары и запуск браузера не изменились.

- Linux x86_64, локальный пример `local_views`: без флагов прежнее
  переключение и штатный shutdown прошли. С `--keep-first` сохранились
  640×360 и ввод `Servoac → Servoacx`; с `--keep-second` — 480×270 и
  `Servobd → Servobdx`. Продолженный ввод без второго клика подтверждает
  сохранённый фокус и DOM. Кадры и завершение обоих сценариев проверены.
- Прошли fmt, сборка и строгий Clippy opt-in примера. IPC, GPU и
  одновременный split не затронуты; Windows/macOS локально не проверены.

## 2026-12-16 · P02.5 · IN_PROGRESS — идентичность кадра локальной вкладки

Доменный контракт связывает отметку кадра с живым Binding, эпохой Engine,
исходным токеном активации и возрастающей последовательностью кадров.
Производитель проставляет отметку при получении кадра, до очереди, а не
по состоянию выбранной вкладки в момент показа. A → B → A создаёт новую
активацию даже для той же привязки и эпохи. Повтор, опоздавшая отметка,
деактивированное представление и отметка другого presenter не принимаются.
Владение буферами и поколение поверхности при resize остаются отдельными.

- Linux x86_64: offline 53 теста browser-domain (из них 6 тестов публичного
  контракта) и 2 rustdoc, strict Clippy и fmt прошли. Проверялись синтетические
  отметки обычных кадров, без пикселей и окна.
- Это внутрипроцессный контракт. Registry, AE01, Servo, Desktop и URL-политика
  не менялись. Интеграция проверяется отдельно в `local_views_gpui_smoke`.

## 2026-12-16 · P02.5 · IN_PROGRESS — две локальные страницы в одном Engine

В `engine-servo` добавлен эксперимент `local-views` без включения по умолчанию.
В `apps/engine-host` для запуска:
`cargo run --locked -p engine-servo --features local-views --example local_views`.
Используются один Servo, два WebView, две программные поверхности и один
локальный источник. При переключении WebView меняется вместе с делегатом,
поверхностью и размером. Фоновые события забираются отдельно, на чтение кадра
и ввод доступна только выбранная страница. Аппаратный контекст не поддержан.

- Сначала пример не собирался: API отсутствовал. После реализации на Linux
  x86_64 два запуска прошли: кадры 640×360 при 2× и 480×270 при 1,5×,
  фокус только на выбранной странице. После возврата без повторного клика
  в первом поле Servoa → Servoac, во втором Servob → Servobd. Использована
  штатная HTTP-фикстура проекта и проверен выход из процесса.
- Пример прошёл Clippy. В стандартной сборке модуль не подключён: fmt,
  Clippy, build, test обоих workspace (48 + 10), `--engine-smoke`,
  `window_smoke`, `webview-smoke.py` и `check-deps.sh` (Servo 0.9.0)
  прошли. Системное предупреждение XCompose осталось.
- Это переключение, не одновременный split, не изоляция профилей и не
  подключение нескольких вкладок к GPUI. Правила URL, запуск и AE01 не менялись.
  Windows, macOS и восстановление после потери контекста не проверены.

## 2026-12-16 · P02.5 · IN_PROGRESS — переключение локальных WebView в GPUI smoke

Два запускаемых вручную примера связывают эксперимент `local-views` из #77
с нативным окном GPUI. Фикстура запускает один Servo, две программные
поверхности и два фиксированных документа на одном loopback-origin с
автоматически выбранным портом. Она принимает только тестовые A/B и EOF и
отдаёт подтверждение и кадр только сфокусированной поверхности. GPUI
использует существующий разбор кадров, держит только выбранное изображение
и переключает A → B → A через Tab и Enter. По завершении он закрывает
локальный канал и требует успешного выхода Servo.

```sh
(cd apps/engine-host && cargo build --locked -p engine-servo \
  --features local-views --example local_views_gpui_fixture)
cargo build --locked -p aether --example local_views_gpui_smoke
target/debug/examples/local_views_gpui_smoke \
  apps/engine-host/target/debug/examples/local_views_gpui_fixture
```

- Arch Linux x86_64, приватный Xwayland: обычные Tab/Enter открыли реальные
  кадры A → B → A. Фикстура подтвердила фокус только выбранного WebView
  и цвет центра в каждом кадре; оба процесса и Xwayland штатно завершились.
  Оба opt-in примера собраны, `fmt` и отдельный unit-тест A/B/EOF прошли.
  Существующее предупреждение об отсутствии XCompose не сорвало проверку.
- Это проверка двух настоящих WebView по очереди, не две production-вкладки,
  не одновременный split и не GPU-путь. Обычный запуск браузера, протокол
  production UI и правила доступа к URL не менялись; Windows/macOS и G2
  целиком не проверялись.

## 2026-12-16 · P02.5 · IN_PROGRESS — запоздалый кадр при возврате на A

В `local_views_gpui_smoke` каждый выбор получает отдельную активацию.
Производитель ставит метку при получении кадра, до очереди. При возврате
A → B → A в ту же очередь перед свежим ответом попадает копия первого
кадра A. Кадры совпадают по вкладке и цвету, но не по активации. Только
новый кадр может стать изображением GPUI и завершить ожидание ответа.

- Windows x64: тест с синтетическим кадром и отдельный прогон без окна
  с настоящей парой Servo прошли. Проверены A, B, отбрасывание первого A,
  приём нового A и штатный выход дочернего процесса. После сборки фикстуры
  из раздела выше команду можно повторить из корня (PowerShell):

  ```powershell
  $env:AETHER_LOCAL_VIEWS_FIXTURE = (Resolve-Path apps/engine-host/target/debug/examples/local_views_gpui_fixture.exe).Path
  cargo test --locked -p aether --example local_views_gpui_smoke -- --include-ignored
  ```

- В скрытом окне Windows проверка вывода не завершилась за 45 с. Прогон
  без окна не подтверждает отрисовку, фокус или вывод на экран. Linux
  локально не проверялся. Повтор кадра намеренный и только в диагностике;
  AE01, встроенные страницы и основное окно не менялись.

## P02.6 · IN_PROGRESS · Windows x64

Тесты evidence.py воспроизвели ложное распознавание смены кадра и фиксированный порог 320×180. После исправления прошли три теста и два запуска Servo с разными PNG и Clean shutdown. fmt, clippy, build, test обоих workspace прошли.

## 2026-12-16 · P07.4 · IN_PROGRESS — локальная проверка WAV metadata

В `apps/engine-host`: `cargo run --locked -p engine-servo --example media_capabilities`.
Встроенный data-документ проверяет только синтетический моно PCM WAV
(100 мс, 8 кГц, 16 бит, тишина). Элемент остаётся paused, загрузка ограничена
metadata; нет воспроизведения, HTTP-запросов и новых зависимостей.

- Linux x86_64, два запуска: `canPlayType("audio/wav")` вернул пустую строку;
  за 8 с не поступили ни metadata, ни завершившая запрос ошибка. WAV в этом
  режиме не подтверждён. В locked-графе default-сборки есть
  `servo-media-dummy`, нет feature `media-gstreamer`.
- Прошли fmt, сборка, строгий Clippy и unit формата WAV/тишины (1/1).
  Это проверка заявленной поддержки и metadata, не воспроизведения,
  устройств, других форматов или Windows/macOS.

## P01.6 · Локальная проверка

Windows: из временной папки с одной копией fixture.exe получены Load(Complete), два разных PNG 320×180 и Clean shutdown; PNG повторно открыты через System.Drawing.

Linux CI: [run 49223557992](https://github.com/VoltCoreLabs/Aether/actions/runs/49223557992)
на SHA `382f1d6169e3b5ed37e1c746a87476047ae4c1a8` завершился success на всех
четырёх native targets, lint, security и ci-gate. В артефакте
`servo-evidence-x86_64-unknown-linux-gnu` скачаны и проверены `first.png`,
`changed.png` (оба 320×180 RGBA) и `engine.log`: fixture скопирован во временный
каталог без дерева исходников, зафиксированы Load(Complete), две разные суммы
SHA-256 и Clean shutdown. Dev resource check пройден; установочный пакет не
проверялся. Demo и ограничения записаны в README.
## 2026-12-13 · P00.4 · IN_PROGRESS — локальные проверки PASS, CI ожидается

Ветка build/p00.4-integration-graph. В apps/desktop добавлен диагностический
`--engine-smoke`: приложение запускает настоящий Servo host из явного
`AETHER_ENGINE_HOST`, требует успешный код выхода и сообщение о завершении.
При отсутствии или неверном пути — fail closed (2/2 теста). В обычном режиме
окно работает без запуска движка. В `pair-smoke.ps1` проверены два бинарника,
раздельные SHA-256, окно GPUI и запуск host дочерним процессом (exit 0).
Последний запуск: UI 29 436 416 байт, host 179 499 008 байт, UI working set
58 990 592 байта, свободно на D: 75 215 433 728 байт. Результаты находятся
в `target/pair-smoke.txt`; это измерение Windows x64, не бюджет всех платформ.
Cargo tree: UI содержит gpui 0.3.0 и gpui_platform 0.3.0, host содержит
servo 0.9.0. Конфликты FreeType/Unicode/ICU остаются разведены по двум
lockfile; бинарники не линкуются в один адресный простор. Пути ресурсов:
приложение берёт host только из переменной окружения, встроенный Servo
fixture загружается из `include_str!`, сетевых ресурсов нет.

`cargo fmt`, `cargo clippy --all-targets -- -D warnings`, `cargo test --locked`
для обоих workspace — PASS (5/5 + 1/1). actionlint — PASS. Проверка актуальности
Servo — PASS. Первое выполнение cargo test FAIL: оставшийся скрытый процесс
держал aether.exe; остановлен конкретный процесс и повторная проверка PASS.
Первый pair-smoke FAIL на закрытии скрытого окна через CloseMainWindow;
harness теперь завершает тестовый процесс принудительно и не заявляет clean
shutdown. Windows job в native-smoke.yml расширен на проверку пары.
IPC, sandbox и GPU bridge NOT RUN; они относятся к дальнейшим задачам.
Следующее действие: CI на PR этой ветки, затем P00.5.

## 2026-12-16 · P03.5 · IN_PROGRESS — отказ в неподдерживаемом окне

Servo 0.9.0 уже отклонял запрос при отсутствии обработчика. Теперь Aether
явно отказывает в создании дополнительного WebView через `request_create_new`
и считает отказы для текущего WebView без сохранения адресов и содержимого.
Закрытие сбрасывает счётчик. Запрос не перенаправляется в исходную страницу.

- До явного обработчика `window.open` вернул null, но тест увидел 0 отказов.
  После правки `cargo run --locked --example popup` из `apps/engine-host`
  и три повтора с настоящим Servo подтвердили два отказа: `window.open`
  и `target="_blank"`. На локальной странице сохранились URL и история,
  фокус поля и ввод текста работают. Использован только loopback.
- Linux x86_64: fmt, Clippy, build и test обоих workspace прошли (48 + 10).
  Прошли `--engine-smoke`, `window_smoke`, `scripts/dev/webview-smoke.py`
  и `scripts/dev/check-deps.sh` (Servo 0.9.0).
- При закрытии `toolbar_smoke` после успешной проверки фокуса, восстановления
  и масштаба один раз получен код 134 (`corrupted double-linked list`).
  Четыре повтора тем же GPUI завершились с кодом 0: два с этим host, два с
  предыдущим. Причина не установлена. Есть системное предупреждение XCompose.
- Это отказ в неподдерживаемом окне, не реализация многооконного режима,
  интерфейса разрешений или безопасной внешней навигации. Исполнение на
  Windows и macOS локально не проверено.

## 2026-12-16 · P03.4 · IN_PROGRESS — доступность истории активного WebView

Engine хранит только два флага из фактической истории Servo: есть ли шаг
назад и вперёд. До первого снимка, при скрытии или закрытии WebView
`history_availability()` возвращает `None`; после показа снимок сохранён.
Список URL, индексы и заголовки не добавлены. Host, события AE01 и UI
не меняются.

- Linux x86_64, два локальных прогона `history_availability`: старт
  `(false, false)` → fragment `(true, false)` → назад `(false, true)`
  → вперёд `(true, false)`. Hide/show/close дали ожидаемый снимок,
  оба процесса завершились штатно.
- Прошли fmt, сборка и строгий Clippy примера. Это состояние Engine,
  не отображение кнопок и не проверка внешней навигации. Windows/macOS
  локально не проверены.

## 2026-12-16 · P03.4 · IN_PROGRESS — опциональный снимок истории в host

Только при явном `--stream --history-availability` host передаёт
`AETHER_HISTORY=00|10|01|11`: два флага наличия шагов назад и вперёд по
фактическому снимку Servo. До первого снимка отсутствие сообщения означает
«неизвестно», не `00`. Если уже известный снимок становится недоступен при
Hide, приходит `?`; после Show доступный снимок передаётся снова.
Повторные одинаковые снимки не отправляются. URL, индексы, список истории,
формат прежних событий и правила доступа не изменены; GPUI ещё не подключён.

- Linux x86_64: `python3 -B scripts/dev/webview-smoke.py --history-availability`
  с собранным engine-host проверил отсутствие нового поля без флага и
  обычные локальные переходы / → /about → Back → Forward, Hide и Show
  с флагом: `00 → 10 → 01 → 10 → ? → 10`, чистый EOF.
- Stock host `8fc35ea` с дополнительным аргументом открыл обычный поток
  и не прислал поле (совместимость, не поддержка новой опции).
  Прошли scoped Clippy/build host, fmt, проверка AST и check-deps.
- Это не управление кнопками, не открытие внешних сайтов и не проверка
  Windows/macOS.

## P03.4 · IN_PROGRESS · Windows x64

Три теста omnibox проверяют URL, IDN, IPv6, кодирование поиска и отклонение специальных схем. Только локальный разбор, без подключения к сети и интерфейсу. fmt, clippy, build, test обоих workspace прошли.

## 2026-12-16 · P05.1 · IN_PROGRESS — один писатель на профиль

`browser-storage::ProfileWriteGuard` пытается получить эксклюзивную блокировку
пустого файла `.aether-writer.lock` в существующем доверенном локальном
каталоге. Занятость отличается от ошибки ввода-вывода. Блокировка действует,
пока жив guard; файл не удаляется, чтобы все процессы открывали один и тот
же объект. Это координация писателей, а не изоляция профилей или запрет чтения.

- Linux x86_64, Rust 1.100.1: прошли три теста на временных каталогах. Второй
  процесс отклоняется для занятого профиля, но может открыть другой.
  Проверены освобождение при закрытии guard и выходе процесса, сохранение
  пустого файла и отказ для неверного пути. fmt, строгий Clippy, сборка,
  rustdoc и `check-deps.sh` (Servo 0.9.0) прошли.
- У пакета нет зависимостей времени исполнения. Windows и macOS не
  запускались. К приложению guard не подключён, реальные профили не
  использовались. Следом нужны пути ОС, постоянные ID и подключение
  блокировки к будущему писателю SQLite.

## P00.7 · Локальный список проверок платформ

Отчёт `scripts/dev/platform-report.sh` и его тест проходят на Windows
(`x86_64-pc-windows-msvc`, runtime 10.0.26300.0; проверка неверного target
отклонена) и Linux (`x86_64-unknown-linux-gnu`, Arch rolling, glibc 2.44,
kernel 7.3.7; `minimum=unverified`). Последняя полная native matrix в
[Actions run 49153573940](https://github.com/VoltCoreLabs/Aether/actions/runs/49153573940)
на SHA `7bf55576fb0ebabc7a5b898d4d000d4996398ff1` прошла для всех четырёх
targets. Обновлена [матрица](platform-support.md). CI runner и локальные версии
не задают minimum supported OS/runtime.

Проверки `bash scripts/dev/test-platform-report.sh`, отчёт для Linux и
`git diff --check` — PASS. Остались проверки минимальных версий, аппаратной
графики и sandbox для Windows/Linux/macOS; по Intel macOS нужно принять решение.

- [ ] Windows x64: проверить старейший заявляемый build, GPU и sandbox.
- [ ] Linux x64: сверить glibc и ядро на целевом дистрибутиве, повторить запуск без Xvfb с аппаратным GPU и проверить sandbox.
- [ ] macOS arm64: зафиксировать SDK, deployment target, проверить Metal и sandbox на минимальной версии.
- [ ] macOS Intel: проверить тот же сценарий отдельно и решить, оставлять ли цель экспериментальной.


## 2026-12-16 · P03.6 · IN_PROGRESS — закрытие с подключённым клиентом

В `apps/engine-host/src/page_server.rs` новый тест дожидается, пока поток
примет соединение на 127.0.0.1, и оставляет клиент открытым без запроса.
До закрытия клиента штатный `shutdown` должен вернуть успех в пределах
двух секунд и освободить обработчик. Затем проверяется закрытие порта.
Это предел ожидания в тесте, не норматив задержки остановки приложения.

- Windows x64, Rust 1.100.1: для модулей `local_pages` и `page_server`
  в отдельной тестовой обёртке `rustc --edition 2024 --test -D warnings`
  прошли 10/10 тестов. Новый сценарий прошёл ещё пять раз. Прошли
  `clippy-driver --test` для тех же модулей, fmt движка и
  `sh scripts/dev/check-deps.sh` (Servo 0.9.0).
- Для повтора с полным host из `apps/engine-host`:
  `cargo test --locked --bin aether-engine-host page_server::tests`.
  Локально не пересобирались Servo и полный host; следующая проверка —
  интеграция в штатные тесты Windows и Linux. Профили не затронуты.

## 2026-12-16 · P03.6 · IN_PROGRESS — завершение сервера встроенных страниц

Поток локальных документов больше не остаётся без владельца до выхода host.
После завершения Servo владелец выставляет флаг, будит поток через `Thread::unpark`
и ждёт его завершения. Неблокирующий accept в простое перепроверяет флаг
через паузу до 25 мс: join не зависит от успешного TCP-соединения для пробуждения.
До join исходный сокет остаётся у владельца; при Drop работает тот же механизм.
Чтение и запись одного клиента сохраняют тайм-ауты 250 мс на операцию,
не на весь shutdown.

- На прежней схеме оба теста видели открытый порт после завершения владельца.
  После изменения проверены освобождение при Drop и явное завершение после
  запросов стартовой страницы, /about и 404 с прежней темой и кодами ответов.
- После замены механизма: Linux x86_64, 7/7 локальных тестов двух модулей,
  новый тест закрытия без пробуждения и освобождения порта прошёл ещё
  15 повторов. Полный host и `--stream` после этой замены не перепроверялись.
- Linux x86_64: fmt, Clippy, build и test обоих workspace прошли (48 + 12).
  Прошли `--engine-smoke`, `window_smoke`, штатный цикл `--stream`
  через `webview-smoke.py` и `check-deps.sh` (Servo 0.9.0).
  XCompose сообщил системное предупреждение.
- Привязка только к 127.0.0.1, маршруты и формат AE01 сохранены. Это проверка
  штатного выхода сервера страниц, не всех потоков host и не аварийного
  завершения. Windows и macOS локально не проверены.

## P01.5 · Локальная проверка

Windows: cargo run --locked --example resize в apps/engine-host. Три цикла WebView, девять кадров 320×180, 640×360, 480×270 при 1×, 2×, 1.5×. После двойного close нет кадра, заголовка или событий при следующем tick. Завершение с кодом 0. ShellCheck и actionlint прошли. Изменение размера из GPUI ещё не подключено. fmt, clippy, build, test обоих workspace прошли. CI ожидается.
## 2026-12-13 · P00.3 · DONE; P00.4 · IN_PROGRESS

PR #3 объединён merge commit b630206 без squash после CI на SHA 2895de5:
Linux x64, Windows x64, macOS ARM64 и macOS Intel — все 4 native-smoke jobs PASS.
Это сборка и тесты отдельных приложений, не интеграция Servo в окно GPUI.

P00.4 выполняется локально в ветке build/p00.4-integration-graph.
Добавлен scripts/dev/pair-smoke.ps1. После cargo build --locked в обоих
workspace он проверил два настоящих бинарника: GPUI окно оставалось открытым
2 секунды, host Servo завершился с exit=0. SHA-256 и размеры записаны в
target/pair-smoke.txt. Первый запуск скрипта FAIL: CloseMainWindow для
скрытого тестового окна не обеспечил чистое завершение; исправлено явной
остановкой harness и честной записью результата. IPC и GPU bridge NOT RUN.
Следующий шаг P00.4: измерить ресурсы и проверить границу/обмен между процессами.

## 2026-12-16 · P05.1 · IN_PROGRESS — корни хранилища по правилам ОС

`browser-platform::AppRoots` вычисляет корни данных, конфигурации и кеша
из переданных путей. Linux использует абсолютные XDG-пути или значения
по умолчанию от абсолютного HOME. macOS размещает данные и конфигурацию
в Application Support, кеш в Caches. Windows использует LocalAppData.
При отсутствии нужного корня или относительном базовом пути возвращается
ошибка; текущий каталог не используется.

- Linux x86_64: пять тестов на синтетических путях, fmt, Clippy, сборка,
  rustdoc и `check-deps.sh` (Servo 0.9.0) прошли. Тесты macOS/Windows
  здесь проверяют только правила выбора, не нативное разрешение путей;
  отдельный тест синтаксиса Windows не запускался.
- У пакета нет зависимостей. Он не читает переменные окружения, не
  открывает и не создаёт каталоги. Подключение к приложению и путь
  конкретного профиля остаются отдельными задачами.

## 2026-12-12 · P00.3 · IN_PROGRESS — запуск desktop

В apps/desktop/Cargo.toml включён native-ui по умолчанию. В src/main.rs и
src/window.rs обычный запуск отделён от window_smoke. Windows x64:
cargo build --locked -p aether — PASS. Через 5 секунд окно Aether отвечало,
CloseMainWindow завершил приложение с кодом 0. Загрузка сайтов не подключена.
README, AGENTS и план: push после локальных проверок; merge только после CI.

## 2026-12-12 · P00.3 · IN_PROGRESS — Windows PASS, CI NOT RUN

Ветка feat/p00.3-native-smoke, без push. Добавлены scripts/dev/native-build.sh,
scripts/dev/servoshell-smoke.ps1, .github/workflows/native-smoke.yml,
[инструкция](native-smoke.md) и ссылка из README.

- Windows x64, чистый checkout Servo d3c09dcb1e33f1106af961a2bb2e9db953b1edf8
  (v0.9.0). Локальная распаковка обоих GStreamer MSI 1.22.8 с msiexec /a:
  exit 0. gst-inspect-1.0 --version подтвердил 1.22.8. Без системной установки.
- После ошибки lld-link (-flavor link) и отсутствия clang-cl применены
  MSVC link.exe и cl.exe. Для mozangle нужен libclang: после ошибки STL1000
  с 18.1.1 взят 23.1.5 из NuGet (dotnet nuget verify --all прошёл).
  .\mach build --dev -j 6 — exit 0 с GStreamer, без правок upstream.
- servoshell-smoke.ps1: отсутствующий бинарник отклонён. Первый запуск без
  --exit завершён по таймауту. Добавлены --exit и сохранение дескриптора
  процесса для чтения ExitCode в Windows PowerShell 5.1. Два повторных запуска
  прошли: PNG 320×180, 54888 пикселей фона и 1790 пикселей текста.
  В stderr были предупреждения WebRender и профилировщика при завершении.
- bash scripts/dev/native-build.sh x86_64-pc-windows-msvc — PASS, 3+1 теста,
  неверная архитектура — exit 1. Повторены оба примера, PASS. Servo 0.9.0
  совпадает с crates.io. ShellCheck 0.12.0 и actionlint 1.7.12 — PASS.
- Далее: проверить native-smoke на GitHub Actions после разрешения опубликовать
  ветку для CI. Linux и macOS локально недоступны. Программный рендеринг не
  подтверждает аппаратную совместимость. P00.4 и интеграция IPC не начаты.

## 2026-12-16 · P05.1 · IN_PROGRESS — путь данных конкретного профиля

- Windows x64, проверка PR #118: для локальной зависимости browser-domain
  указана точная версия =0.1.0-dev, без изменений Cargo.lock и правил
  cargo-deny. Прошли fmt, строгий Clippy, сборка и тесты browser-platform
  и browser-domain, а также check-deps.sh (Servo 0.9.0). Повторный аудит в CI.

`AppRoots::profile_data_dir(ProfileStorageId)` строит `data/profiles/<uuid>`
из доверенного абсолютного корня данных и канонического постоянного UUID.
При вручную заданном пустом или относительном корне возвращается `None`
без подстановки каталога конфигурации, кеша или текущей папки.

- Linux x86_64: три новых теста публичного API на синтетических путях,
  остальные тесты `browser-platform` и `browser-domain`, fmt, строгий Clippy,
  сборка и rustdoc прошли.
- Изменено только вычисление пути. Код не открывает и не создаёт каталоги,
  не разрешает символьные ссылки и пока не подключён к запуску приложения;
  нативные прогоны macOS/Windows не выполнялись.

## 2026-12-12 · P00.3 · BLOCKED (история до установки GStreamer)

Локальная ветка feat/p00.3-native-smoke от e461231. Windows x86_64-pc-windows-msvc.
Изменены apps/desktop/Cargo.toml, apps/desktop/examples/window_smoke.rs,
apps/engine-host/examples/fixture.rs, tests/fixtures/smoke.html и этот журнал.
Профили dev/test: debug=0. В обоих workspace прошли cargo fmt --check,
cargo clippy --all-targets --locked -- -D warnings и cargo test --locked
(в корне с --workspace --all-features, 3/3 и в engine-host 1/1).

1. Из корня: `cargo run --locked -p aether --example window_smoke --features native-ui`
   — окно GPUI, render и callback следующего кадра, выход 0. Не проверяет GPU readback.
2. Из apps/engine-host: `cargo run --locked --example fixture` — Servo 0.9.0,
   встроенный HTML через data URL, заголовок после JavaScript и проверка пикселей
   320×180 через SoftwareRenderingContext, выход 0. Предупреждение Surfman о
   выборе адаптера NVIDIA/AMD; конкретный GPU не подтверждён.
3. [Upstream Servo v0.9.0](https://github.com/servo/servo/tree/d3c09dcb1e33f1106af961a2bb2e9db953b1edf8)
   отдельно, uv 0.13.15 в изолированном окружении. `.\mach build --dev -j 4` — exit 1:
   `FileNotFoundError: GStreamer libraries not found (>= version 1.18).`
   [Windows bootstrap](https://github.com/servo/servo/blob/d3c09dcb1e33f1106af961a2bb2e9db953b1edf8/python/servo/platform/windows.py)
   использует MSVC x64 runtime и devel 1.22.8 с повышением прав через msiexec.
   Следующий шаг: подготовить GStreamer, повторить сборку и проверить servoshell
   на локальном HTML. Не заменять медиа-стек заглушкой.
4. Linux, macOS и нативная CI-матрица NOT RUN. Нет подтверждения передачи кадров
   между процессами. P00.3 не публиковать до завершения проверок.

## 2026-12-16 · P07.3 · IN_PROGRESS — стрелки и Delete в веб-странице

Немодифицированные ←, → и Delete передаются в Servo через существующий
фиксированный AE01 только при видимом WebView под фокусом. Сочетания
с модификаторами, Alt+стрелки для истории и редактор адреса не изменены.

- Linux x64: в обоих workspace прошли fmt, Clippy с `-D warnings`, build и test
  с `--locked` для Cargo; прошли `--engine-smoke`, окно `window_smoke` и обычный
  запуск локального `webview-smoke.py` с engine-host и примером `fixture`.
- Опция `python3 scripts/dev/webview-smoke.py --edit-keys` с локальным примером
  `fixture` подтверждает позицию курсора по результату ввода и удаления:
  `Servoab → Servoaxb → Servoaxby → Servoaxb`. Затем прошли скролл и переход
  на `/about`, завершение с кодом 0.
- В отдельном GPUI-окне на изолированном Xwayland клик по полю страницы и
  синтетические системные события клавиатуры дали
  `Servo12 → Servo132 → Servo1324 → Servo132`; адрес не изменился, окно
  завершилось штатно. Windows/macOS локально не проверены. IME, clipboard
  и расширенные сочетания клавиш не входят в этот срез P07.3.

## P02.3 · IN_PROGRESS · DXGI

Windows x64, RTX 5070: tools/gpu-probe/test.ps1 и три повтора interop.exe прошли. Проверены два процесса, смена цветов и размеров. Реальные Servo и GPUI ещё не подключены. Оба Rust workspace прошли fmt, clippy, build, test.

## 2026-12-16 · P05.1 · IN_PROGRESS — постоянный идентификатор каталога профиля

`ProfileStorageId` отличается от `ProfileId` работающего приложения. Он
принимает уже разобранные ненулевые биты UUID и выдаёт одно относительное
имя каталога для `profiles/<uuid>`: строчные группы 8-4-4-4-12.
Пользовательские имена профилей не подставляются в этот компонент пути.

- Проверены отказ для nil, сохранение битов и ведущих нулей, разные
  имена для разных ID и один компонент пути без разделителей.
  Linux x86_64: 30 тестов и 2 примера rustdoc `browser-domain`, fmt,
  Clippy, сборка, документация и `check-deps.sh` (Servo 0.9.0) прошли.
- Парсинг и генерация UUID, выбор корней ОС и открытие каталогов не
  реализованы. Файловые операции и реальные профили не использовались.

## 2026-12-12 · P00.2 · DONE

Windows x86_64-pc-windows-msvc. Изменены конфигурации Cargo, оба lockfile,
инструменты Rust, apps/desktop, apps/engine-host, scripts/dev/check-deps.sh,
.gitignore, README, AGENTS, план и [ADR-001](architecture/ADR-001.md).
UI и движок — независимые сборки без патчей зависимостей. GitHub v0.9.0
и crates.io servo 0.9.0 совпали. Совместная линковка в одном бинарнике
отклонена из-за FreeType, Unicode и ICU.

- Для локальных сборок CARGO_PROFILE_DEV_DEBUG=0, CARGO_PROFILE_TEST_DEBUG=0.
- UI: на Rust 1.99.1 получен E0658; 1.100.1 — cargo fmt, clippy --all-targets
  --all-features с -D warnings, build, test --workspace --all-features (3/3),
  run --features native-ui (GPUI headless + TabId) — PASS, с --locked для Cargo build/test/run.
- Из apps/engine-host, Rust 1.99.1: cargo fmt, build, clippy --all-targets с
  -D warnings, test --locked (1/1, дочерний процесс Servo стартует и завершается) — PASS.
- sh scripts/dev/check-deps.sh — PASS; несовпадение с тестовой версией 999.0.0
  отклонено (1), неверный аргумент — 2, режим --locked — 0.
- Следующий пункт P00.3: отдельное окно и локальная страница. GPU, IPC,
  sandbox, Linux и macOS пока NOT RUN.

## 2026-12-12 · P00.2 · BLOCKED (история до разделения)

Ветка build/p00.2-dependencies. См. [ADR-001](architecture/ADR-001.md).
Зафиксирован Rust 1.99.1 в rust-toolchain.toml. На Windows x64 повторены
проверки README: fmt, clippy, build, 3/3 теста и запуск прошли для базового приложения.

Новый scripts/dev/check-deps.sh проверен в Git Bash. Аргументы и коды выхода:
invalid — 2; facade — 101 (unicode-properties); desktop — 101 (freetype-sys);
control — 0 (1052 пакета, только разрешение графа с Servo 0.4.0).
Рабочий Cargo.lock не изменён. Совместная сборка, GPU, Linux, macOS — NOT RUN.

Далее в P00.2: проверить совместимость zed-font-kit и freetype-sys 0.23
с Servo 0.9.0. Не переходить к интеграции, пока граф не разрешён.

## 2026-12-12 · Git · DONE

Репозиторий стал публичным. Исходные коммиты P00.1 опубликованы в main и chore/p00.1-bootstrap. Правила веток и типов коммитов: docs/plan.md §8, AGENTS.md и README.md.

## 2026-12-16 · P05.1 · IN_PROGRESS — каталог метаданных профилей

`ProfileCatalog` проверяет переданные пары постоянного `ProfileStorageId`
и отображаемого имени. Повтор UUID или пустое после обрезки имя отклоняет
весь набор без перезаписи другой записи. Разные профили могут называться
одинаково. Поиск идёт только по точному UUID, без выбора профиля по умолчанию;
перечисление упорядочено по UUID.

- Проверены пустой каталог, поиск по точному ID, одинаковые имена разных
  профилей, поздний повтор ID и пустое имя. Linux x86_64: 50 тестов и
  2 примера rustdoc `browser-domain`, fmt, Clippy, сборка, документация и
  `check-deps.sh` (Servo 0.9.0) прошли.
- Это тесты публичной загрузки и поиска на синтетических записях. Чтения
  и записи данных нет; связь с временным `ProfileId`, SQLite и запуском
  приложения остаётся отдельной задачей.

### 2026-12-16 · P05.1 · IN_PROGRESS — связь идентификаторов профилей

В `crates/browser-domain/src/profile_catalog.rs` метод
`ProfileCatalog::bind_profiles` строит двустороннее соответствие между
`ProfileStorageId` из каталога и `ProfileId` из модели по явным парам.
Неизвестный или повторный ID с любой стороны отклоняет весь набор.
Одинаковые имена и числовые значения не создают связь автоматически.

- Windows x64: прошли 5 тестов `profile_catalog`, все тесты изменённого
  пакета, fmt, Clippy, сборка, rustdoc и `check-deps.sh` (Servo 0.9.0).
- Только снимок в памяти, не право на доступ к хранилищу. Запуск профилей,
  чтение и запись на диск, SQLite и интеграция с приложением не проверялись.

## 2026-12-12 · P00.1 · DONE

Исходно присутствовал только `docs/plan.md`. Созданы Git (main), приватный репозиторий VoltCoreLabs/Aether и remote origin. В плане закреплены название и Phosphor для интерфейса (P04.1).

- Файлы: Cargo.toml, Cargo.lock, rust-toolchain.toml, rustfmt.toml, .editorconfig, .gitattributes, .gitignore, apps/desktop, crates/browser-domain, README.md, AGENTS.md, docs/plan.md и docs/status.md.
- Windows x86_64-pc-windows-msvc, rustc 1.99.1. Канал stable временный. Внешних crates нет.
- `cargo generate-lockfile`, `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, `cargo build --workspace --locked` — PASS.
- `cargo test --workspace --locked` — PASS, 3/3: нулевой ID отклоняется, значения до u64::MAX сохраняются, разные ID различимы.
- `cargo run --locked -p aether` — PASS: `Aether 0.1.0-dev | domain smoke: TabId(1)`.
- Linux и macOS, GPU, sandbox, упаковка, CI — NOT RUN. GPUI и Servo ещё не подключены; результат не подтверждает совместимость стека.

## 2026-12-16 · P08.2 · IN_PROGRESS — единые границы кадра и события AE01

Чтение и запись потока host используют одну проверку размера RGBA и
один предел для события. Заголовки валидных пакетов и порядок записи
stdout/flush сохранены; `Control`, handshake и политика страниц не изменены.

- Linux x86_64: положительный round-trip события и кадра, весь
  `render-bridge` 13/13, fmt и строгий Clippy прошли.
- Штатный `webview-smoke.py` с собранным host подтвердил кадры 640×360 и
  320×180, zoom 150→100, переход на встроенную `/about` и чистый выход.
  Это совместимость прототипа, не подтверждение аутентификации или sandbox.

## 2026-12-16 · P08.2 · IN_PROGRESS — текст заголовка и ошибки в пределах AE01

Host ограничивает только отображаемый текст заголовков и ошибок прежним
лимитом события AE01. Префикс поля и многоточие входят в тот же бюджет; символ
UTF-8 не разрывается, короткие строки передаются без изменений. URL, загрузка,
масштаб, байтовый формат и ограничения приёмника остаются прежними.

- Linux x86_64: 3 теста форматирования host, 14 тестов render-bridge,
  scoped Clippy host и fmt обоих workspace прошли.
- Штатный `webview-smoke.py` с собранным host подтвердил кадры 640×360 /
  320×180, zoom 150→100, прежний заголовок встроенной `/about` и чистый выход.
  Граница длины проверялась только в unit-тесте формирования строки.
- Это не подтверждает безопасность IPC целиком. Внешние страницы и другие
  платформы не проверялись.

## P00.4 · Повторяемость smoke на Windows

До исправления scripts/dev/test-pair-smoke.ps1 завершался с Changed engine host environment. После: два запуска из scripts/dev с заданным и отсутствующим AETHER_ENGINE_HOST сохранили окружение и каталог; окно GPUI оставалось открыто 2 с, Servo завершился с кодом 0. fmt, clippy, build, test обоих workspace прошли.

## 2026-12-16 · P04.5 · IN_PROGRESS — клавиши закрытия и восстановления

- `apps/desktop/src/window.rs`: Ctrl+W и Ctrl+Shift+T (на macOS ⌘W и
  ⌘⇧T) вызывают существующие действия текущей вкладки только в окне
  GPUI. Закрытие передаёт фокус в адресную строку, восстановление
  возвращает его странице при наличии кадра. Лишние модификаторы,
  AltGr и автоповтор не запускают действия. Глобальных привязок нет.
  Протокол, движок, история вкладок и правила переходов не менялись.
- Linux x86_64: `cargo fmt --all -- --check`, `cargo clippy --workspace
  --all-targets --locked -- -D warnings`, `cargo build --workspace --locked`,
  `cargo test --workspace --locked` (50 тестов, включая две проверки
  сочетаний), `git diff --check` и `sh scripts/dev/check-deps.sh` прошли.
  С готовым локальным Servo host 0.9.0 (палитры #61 в стандартных темах)
  прошли `toolbar_smoke` и `window_smoke`.
- В отдельных окнах Xwayland проверены ввод со страницы и из адресной
  строки, повторные команды, сохранение черновика и возврат страницы.
  [Закрытие, светлая тема](screenshots/p04.5-tab-shortcuts-closed.png)
  и [восстановление, тёмная тема](screenshots/p04.5-tab-shortcuts-restored.png).
  Сейчас у окна одна вкладка. Следующий шаг: проверить реальные клавиши
  на Windows и macOS, затем сценарий с несколькими вкладками.

### 2026-12-16 · P03.3 · IN_PROGRESS — запоздалый кадр при передаче ViewId

В `crates/browser-domain/tests/presentation_routes.rs` закрываем вкладку
во время загрузки, отсоединяем её и передаём тот же ViewId **другой**
вкладке в том же поколении движка. Поздний кадр не проходит ни в промежутке
между повторной привязкой и активацией, ни после активации. Первый кадр
новой вкладки и её ответ на навигацию принимаются.

Windows x64: все 7 тестов `cargo test --locked -p browser-domain --test
presentation_routes`, fmt, строгий Clippy, сборка и тесты корневого workspace,
`sh scripts/dev/check-deps.sh` (Servo 0.9.0) прошли. Проверена модель,
не доставка из реального процесса Servo. Следующий шаг — повторить
последовательность при выводе нескольких WebView в GPUI.

## P03.3 · IN_PROGRESS · восстановление закрытой вкладки

**2026-12-16 · Закрытие во время загрузки.** Два теста в
`crates/browser-domain/tests/tab_lifecycle.rs` проверяют совместную работу
`BrowserState` и `Registry`. При освобождении view продолжается загрузка
предыдущей активной вкладки, а после восстановления с прежними ID поздний
ответ не завершает новую загрузку. При потере движка со скрытой последней
вкладкой повторная привязка возможна только после её восстановления.

Linux x86_64: fmt, Clippy, сборка и 17 тестов `browser-domain` прошли;
`check-deps.sh` подтвердил Servo 0.9.0. Это проверка модели. Следующий шаг:
воспроизвести оба порядка событий с реальным движком и GPUI.

GPUI-кнопки закрытия и восстановления подключены к BrowserState и production
engine-host. Закрытие скрывает текущий Servo WebView, восстановление показывает
его же с прежним DOM; история и состояние формы не теряются. History controls
и root launcher остаются подключены.

- Регрессионный `cargo run --locked --example input` проверяет hide/show и
  продолжает ввод с `typed a` до `typed ab`; Servo history back/forward/reload
  также проходит. `scripts/dev/webview-smoke.py` выполняет hide/show через IPC.
- Root и engine-host fmt/clippy/build/test — PASS; P03.3 тесты browser-domain
  проходят. ОС/архитектура: Linux x86_64. `check-deps.sh` и CI этого обновления
  ещё не запускались.
- P03.3 остаётся открытой: несколько активных вкладок и views, дублирование
  страницы, fallback при закрытии активной вкладки и race/crash tests.

### 2026-12-16 · P03.3 · IN_PROGRESS — владелец ID в истории закрытых вкладок

- В `crates/browser-domain/src/lib.rs` событие `TabOpened` отклоняет занятый
  идентификатор (`DuplicateTabId`), пока вкладка доступна для восстановления
  в другом окне. История и активные вкладки при отказе не меняются.
- В `crates/browser-domain/tests/recently_closed.rs` до исправления второе
  окно получало чужой ID. После исправления проверены команда и повтор события,
  повторное открытие в исходном окне и освобождение ID после вытеснения из
  истории последних 20 закрытых вкладок.
- Linux x86_64: `cargo fmt --all -- --check`, `cargo test --locked -p browser-domain`
  (18 тестов), `cargo clippy --locked -p browser-domain --all-targets -- -D warnings`,
  `cargo build --locked -p browser-domain` и `sh scripts/dev/check-deps.sh`
  (Servo 0.9.0) прошли. Проверялась модель; GPUI и Servo не менялись и
  повторно не собирались. Следующий шаг — проверить закрытие во время загрузки.


## 2026-12-16 · P03.4 · IN_PROGRESS — локальная 404 в истории

`scripts/dev/webview-smoke.py --error-history` с бинарником engine-host
сначала открывает встроенную `/about`. Один прямой GET того же loopback
host подтверждает HTTP 404 для `/missing` (без прокси и редиректов).
Навигация в Servo показывает титул «Страница не найдена», команды Back
и Forward возвращают ожидаемые URL и титулы `/about` и `/missing`.

- Linux x86_64: opt-in и обычный smoke отдельно прошли со штатным выходом.
  Намеренно совместимая связка: скрипт от main `90f3ea0` с этим изменением
  и проверенный host от `8fc35ea` (Rust 1.99.1); это не сборка current main.
- Поведение default и ветка `--edit-keys` без изменений. Это проверка
  встроенного loopback HTTP, не HTTPS, внешних сайтов или системных ошибок.

## 2026-12-16 · P03.4 · IN_PROGRESS — локальный HTTP-редирект и история

В `apps/engine-host` команда `cargo run --locked --example local_redirect`
проверяет переход в настоящем Servo. На одном адресе 127.0.0.1 с временным
портом запрос /go получает 302 с Location: /destination. Адаптер сообщает
конечные URL, заголовок и завершение загрузки. Один переход назад возвращает
стартовую страницу, вперёд — конечную, без отдельной записи для /go.

- Сначала проверка ошибочно ждала нового Load(Complete) при каждом переходе
  по истории. Servo восстановил документ без новой загрузки. Теперь для
  истории обязательны свежее событие URL, заголовок и точные состояния
  назад/вперёд. Для reload требуется и завершение загрузки, и новый HTTP-ответ
  от /destination: счётчик вырос с 1 до 2 без повторного запроса /go.
- На Linux x86_64 сценарий прошёл дважды. Прошли fmt, Clippy, build и test
  обоих workspace (48 + 10), `--engine-smoke`, `window_smoke`,
  `webview-smoke.py` и `check-deps.sh` (Servo 0.9.0). Осталось системное
  предупреждение XCompose. Windows и macOS локально не проверены.
- Это только тест одного локального источника. Приложение и правила доступа
  не изменены; внешняя навигация, TLS и межсайтовые переходы не проверялись.

## P01.2 · Локальная проверка

Servo просыпается по сигналу без опроса каждые 5 мс. В режиме fixture --stream проверены URL, title, Load(Complete), два разных кадра и остановка с кодом 0. Приём в GPUI вынесен в P01.3. fmt, clippy, build, test обоих workspace прошли. CI ожидается.

После P01.5 `window_smoke` проверяет GPUI close lifecycle: следующий frame
callback вызывает `Window::remove_window`, `on_window_closed` фиксирует закрытие
последнего окна и завершает event loop. Команда с 30-секундным пределом завершилась
успешно: `Aether: GPUI rendered a frame and closed the window cleanly`.
Проверены `cargo fmt --all -- --check` и запуск примера.

## P02.3 · IN_PROGRESS · Windows x64

- AETHER_GPU=1: GL_RENDERER NVIDIA GeForce RTX 5070/PCIe/SSE2, два разных PNG через evidence.py, три цикла resize и девять кадров. webview-smoke.py прошёл с 1 и 0 после исправления знака Wheel в тесте согласно #29. В обоих режимах Input: Servoa и Scroll: 60.
- Бенчмарк readback из #30, dev, 20 измерений на размер, медиана/p95 take_frame в мс. GPU: 720p 2,616/2,954; 1080p 4,063/4,678; QHD 6,319/7,537. Стандартный путь: 2,550/2,854; 4,112/4,426; 6,316/6,854. Один прогон, не FPS. Выигрыш не подтверждён: передача всё ещё через CPU, стандартный режим не меняем.
- Оба workspace: fmt, clippy, build, test прошли; cargo deny движка прошёл. Далее: импорт общей текстуры в GPUI и проверка потери устройства.

## 2026-12-16 · P03.3 · IN_PROGRESS — восстановление при потере связи с Servo

Восстановление скрытой вкладки меняет модель только после того, как очередь
действующей привязки принимает `Show`. При потере связи или переполнении
очереди вкладка остаётся в списке недавно закрытых, а интерфейс объясняет
причину. Принятый запрос не считается подтверждением показа страницы.

- Linux x86_64: три теста desktop без `native-ui` проверили отсутствующий
  и отключённый канал, переполнение, явный повтор и ошибочный ID. Прошли
  20 тестов `browser-domain`, fmt, Clippy и сборка desktop без `native-ui`.
  `check-deps.sh` подтвердил Servo 0.9.0.
- GPUI и Servo не запускались. Следующий шаг: проверить закрытие вкладки,
  отключение движка и повторное открытие в живом окне. IPC и перезапуск
  процесса в этой задаче не менялись.

## 2026-12-16 · P02.6 · CPU процесса engine-host в простое

Из `apps/engine-host` соберите `cargo build --locked --bin aether-engine-host`
с обычным каталогом target. Из корня в PowerShell запустите
`./scripts/dev/windows-host-idle.ps1 -Intervals 30`. Для release добавьте
`--release` при сборке и `-Profile release` при измерении.

Скрипт запускает только собственный `--stream`, программный режим и светлую
встроенную страницу. Ожидает AE01, заголовок Aether, загрузку до Complete
и целый кадр 320×180. После 3 с прогрева снимает разности TotalProcessorTime
и фактического времени монотонного таймера с шагом около секунды. Чтение
обоих выходных потоков продолжается. Результат выводится после штатного EOF
и кода выхода 0, без содержимого страницы и необработанных логов.

- Windows x64 10.0.26300, dev `6e76d6a`, Servo 0.9.0, PowerShell 7.7.0:
  30 интервалов, 30 269,023 мс по таймеру, 46,875 мс CPU. Среднее по
  суммарному времени — 0,155% одного логического процессора. p50/p95/p99
  по интервалам, ближайший ранг: 0 / 1,549 / 1,554%. Ноль в отдельном
  интервале возможен из-за дискретности счётчика; p99 здесь равен максимуму.
- `./scripts/dev/test-windows-host-idle.ps1` и короткие прогоны host прошли
  в Windows PowerShell 5.1 и PowerShell 7. SHA-256 бинарника и переменные
  родительского процесса не изменились. `sh scripts/dev/check-deps.sh` прошёл.
- Это отдельная диагностика host, не бюджет браузера, GPUI или GPU.
  Release и Linux не измерялись. P02.6 и G2 остаются открытыми.

## 2026-12-16 · P02.6 · IN_PROGRESS — p99 для readback

В `apps/engine-host/examples/readback.rs` добавлен необязательный
[`--p99`](readback.md). Без флага
по-прежнему восемь полей CSV. Каждая серия сортируется один раз.

- Windows x64, Rust 1.99.1: `cargo test --locked --example readback` (5/5),
  `cargo build --locked --example readback`, fmt и `check-deps.sh` прошли.
  Для сборки использовалась проверенная libclang 23.1.5; после ошибки
  загрузки EGL в PATH процесса добавлен каталог сборки mozangle с
  `libEGL.dll` и `libGLESv2.dll`.
- Проверены оба формата через `cargo run --locked --example readback --`
  с `--quick` и `--p99 --quick`. Во втором запуске (dev, штатный контекст,
  720p) p50/p95/p99 в мкс: чтение 6 399 / 8 179 / 8 445, синтетический
  клик до CPU-кадра 30 752 / 32 645 / 34 176. При 20/30 измерениях p99
  равен максимуму. Не измерялись GPUI и показ на экране.
- Linux и release в этой проверке не запускались. Следующий шаг —
  повторные release-серии на опорных машинах.

## P02.1 · DONE · базовый замер CPU readback

Windows x64: 20 кадров в каждом размере 720p/1080p/QHD, p50/p95 и
пропускная способность, а также суммарное время CPU процесса — см.
`docs/readback.md`. Добавлен `--quick` для одного 720p измерения и синтетическая
задержка до CPU-кадра, подтверждённая изменением пикселя на экране Servo.
Linux x86_64, Intel Core i5-1135G7, Arch Linux: 1280×720, p50/p95 времени
кадра 3993/4851 мкс, 895,0 МБ/с; p50/p95 задержки от клика до CPU-кадра
20179/22936 мкс.

`cargo test --locked --example readback` — PASS (4 теста); `cargo run --locked
--example readback -- --quick` — PASS. Полный прогон в этой Linux-среде с
программным рендерером остановился по 45-секундному лимиту на 1080p; ранее записанный
Windows-замер покрывает все три разрешения. Загрузка GPU для
`SoftwareRenderingContext` неприменима; загрузка аппаратного GPU и задержка до показа
относятся к P02.3 и ещё не измерены. Это не измерение физического ввода или
задержки показа.
## Дизайн-спецификация · DONE

Из пользовательского дизайн-ТЗ оставлены только требования к визуальному
направлению Aether, компоновке, внешнему виду компонентов, палитрам, геометрии,
типографике, анимации, доступности и платформенной адаптации. Функциональные,
движковые, архитектурные, безопасностные и плановые требования из него удалены.
README ссылается на `design.md` и уточняет, что файл описывает только дизайн.

- `git diff --check` — PASS. Проверка Cargo не запускалась: изменена только
  документация.

## 2026-12-15 · P02.3 · Linux GPU context · IN_PROGRESS

Добавлен opt-in `AETHER_GPU=1` для Linux: Servo создаёт скрытое окно через
Winit и аппаратный OpenGL context поверх Wayland/X11. Программные GL renderer
отклоняются, ошибка инициализации сохраняет рабочий software fallback.
Стандартный режим не изменён. Прямого импорта Servo texture в GPUI, GPU
synchronization между процессами и device-loss recovery пока нет.

- Regression test `rejects_software_renderers` — PASS. Linux live smoke под
  Wayland получил кадры 640×360 и 320×180, выполнил ввод и локальную навигацию;
  renderer сообщил `Mesa Intel(R) Iris(R) Xe Graphics (TGL GT2)`.
- Один 720p readback прогон, Linux x86_64 / Intel Iris Xe: software p50/p95
  4361/10878 мкс, 641.2 MB/s; GPU p50/p95 4312/8264 мкс, 745.3 MB/s.
  Синтетический input-to-CPU-frame p50/p95: software 19898/23782 мкс, GPU
  19856/25499 мкс. Это единичное измерение и не доказывает ускорение или
  задержку фактического показа; загрузка GPU не измерялась.
- Root fmt/clippy/build/test и `cargo run --locked -p aether --example
  window_smoke` — PASS. Engine host fmt/clippy/build/test,
  `cargo run --locked --example input`, `cargo build --locked --example fixture`
  и GPU `webview-smoke.py` — PASS. `sh scripts/dev/check-deps.sh` — PASS,
  Servo 0.9.0 совпадает с crates.io. `git diff --check` — PASS.
- CI ожидает запуска на опубликованной ветке. На других ОС аппаратный контекст
  этим изменением не добавлен; P02.3 остаётся IN_PROGRESS.

## 2026-12-16 · P04.1 · IN_PROGRESS — две лавандовые палитры

`AETHER_THEME=light-lavender` и `AETHER_THEME=dark-lavender` выбирают палитры
из ТЗ для GPUI и трёх встроенных документов. Ссылки и метки в светлой теме
темнее рамки фокуса: на активной подложке их контраст 5,11:1 вместо 3,61:1.
Системная тема, настройки сайтов и ограничения навигации не менялись.

- До правки оба новых теста выбора темы воспроизвели системную подстановку.
  После неё проверены соответствие цветов GPUI и CSS, контраст текста и фокуса,
  существующие режимы и обработка неизвестного значения.
- Linux x86_64: fmt, Clippy, build и test обоих workspace прошли (50 + 11
  тестов), как и `--engine-smoke`, `window_smoke` и `scripts/dev/check-deps.sh`
  (Servo 0.9.0). Для обеих тем прошёл `webview-smoke.py`. Проверены
  реальные кадры Servo для /, /about и 404 в каждой теме:
  [светлая](screenshots/p04.1-start-light-lavender.png) и
  [тёмная](screenshots/p04.1-start-dark-lavender.png) стартовые страницы.
- В `toolbar_smoke` прошли фокус, закрытие, восстановление и масштабирование.
  После одного прогона при выходе поток `wgpu-atlas-reclaim` сообщил panic
  в `khronos-egl` при коде 0. На трёх повторах с backtrace не воспроизведено.
  Есть системное предупреждение XCompose. Проверки Windows/macOS, пользовательская
  палитра и переключение темы без перезапуска остаются открытыми.

## 2026-12-16 · P04.1 · IN_PROGRESS — системная тема и типографика

- В GPUI подключены Light и Dark Graphite из design.md по системной теме.
  При её смене окно запрашивает перерисовку. В адресной строке высотой
  40 px радиус 12 px; при фокусе меняются толщина и цвет границы.
- Inter выбирается при наличии семейства, иначе остаётся шрифт GPUI.
  Применены стили Body, Display и Caption. Изменения не затрагивают Servo.
- Linux x86_64: cargo fmt, clippy с запретом предупреждений, build и test
  корневого workspace прошли (34 теста). В том числе проверены выбор палитры,
  контраст текста не менее 4,5:1 на двух фонах и выбор шрифта.
- Локальный запуск target/debug/aether с собранным engine-host и
  AETHER_FRAME_TRACE=1 за 8 секунд показал 12 кадров; остановлен по таймауту.
  Сохраняется известное предупреждение xkbcommon об отсутствующем xcompose.
- Внешний вид и смена темы во время работы вручную не проверены.
  Иконки Phosphor, reduced motion и полная проверка доступности остаются открыты.
- Ctrl/Cmd+L из области страницы переводит фокус в адресную строку,
  Escape отменяет редактирование и возвращает фокус при наличии живого кадра.
  Проверены распознавание сочетаний, исключение AltGr и повторно fmt, clippy,
  build и 35 тестов workspace. Сам переход фокуса вручную не проверен.

## 2026-12-16 · P03.3 · IN_PROGRESS — история скрытого WebView

Новые Back, Forward и Reload не передаются скрытому WebView. Видимая страница
работает как раньше, даже если фокус ушёл в адресную строку. Это не отмена
команд, уже переданных до Hide. Navigate, zoom, resize, IPC и правила адресов
не менялись.

- Linux x86_64: `cd apps/engine-host` и `cargo run --locked --example input --
  --hidden-history` (выполнен собранный бинарник с этим флагом). Скрытые
  команды не дали URL/load-событий в целевой проверке; после show сохранилось
  `typed ab`. На видимой странице Back → `/`, Forward → `/#here`,
  Reload → `ready`, выход 0. Scoped Clippy и fmt прошли.
- Этот режим использует только существующую loopback-фикстуру и заканчивает
  работу до прежнего хвоста с проверкой внешнего адреса и zoom. Без флага
  прежние проверки остаются на месте; стандартный сценарий здесь не запускался.
- Windows, macOS и завершение P03.3 целиком не проверялись.

## 2026-12-16 · P03.4 · IN_PROGRESS — масштаб сохранённой скрытой страницы

Page zoom по-прежнему работает на видимой странице, даже если фокус ушёл
в chrome. Скрытый WebView не принимает новую команду масштаба и не шлёт
подтверждение; ранее установленный масштаб сохраняется после Show.
Формат AE01, навигация, resize и Desktop не менялись.

- Linux x86_64: только локальный `input --hidden-zoom` проверил обычные
  150%, отклонение скрытой команды 200% без события и свежий DOM-отчёт
  150% на Enter после Show. Затем видимые 100% подтверждены снова.
- Штатный `webview-smoke.py` с собранным `aether-engine-host --stream`
  показал кадры 640×360 и 320×180, 150→100 и встроенную /about, чистый EOF.
  Scoped Clippy/build, fmt и offline locked check-deps прошли.
- Старый default input не запускался; новый флаг завершает проверку до
  прежнего внешнего этапа. Windows/macOS и реальное окно не проверялись.

## 2026-12-16 · P04.1 · IN_PROGRESS — навигация при закрытой вкладке

- До исправления после закрытия единственной вкладки Shift+Tab выделял
  «Обновить», и нажатие по кнопке меняло статус скрытой страницы.
  В `apps/desktop/src/{toolbar,window}.rs` вместо действий «Назад»,
  «Вперёд» и «Обновить» для такой вкладки показаны статичные иконки
  тех же размеров. Причина недоступности есть в подписи и подсказке;
  нет обработчика нажатия и остановки Tab. Событие от предыдущего кадра
  дополнительно проверяет состояние вкладки. Кнопка восстановления
  остаётся активна, IPC, Servo и политика переходов не менялись.
- Linux x86_64: `cargo fmt --all -- --check`, `git diff --check` и
  `sh scripts/dev/check-deps.sh` прошли. Проверена актуальность Servo 0.9.0.
- `cargo clippy --workspace --all-targets --locked -- -D warnings`,
  `cargo build --workspace --locked` и `cargo test --workspace --locked`
  (49 тестов, включая новую проверку неактивных действий) прошли.
  С локальным Servo host 0.9.0 (палитры #61 в стандартных темах)
  прошли `toolbar_smoke` и `window_smoke`.
- Xwayland: в обеих темах снимки до и после щелчков по трём иконкам
  совпали. Shift+Tab из адресной строки перенёс фокус на восстановление,
  Enter вернул страницу. [Подсказка, светлая тема](screenshots/p04.1-inactive-navigation-light.png)
  и [фокус, тёмная тема](screenshots/p04.1-inactive-navigation-dark.png).
  Следующий шаг: проверить экранный диктор, macOS и Windows. Доступность
  истории для открытой страницы пока не определяется этим изменением.

## 2026-12-16 · P04.1/P04.6 · IN_PROGRESS — Reduced Motion меняется без перезапуска

Панель GPUI теперь следит за уже используемой настройкой Linux XDG portal,
а не только читает её при старте. Меняется только режим необязательных
анимаций: при Reduce Motion индикатор загрузки статичен; после отмены
настройки снова может анимироваться. GPUI сам запрашивает перерисовку.
Стандартное разрешение настроек пользователя не расширяется.

- Явное `AETHER_REDUCE_MOTION=1` и снижение движения, уже запрошенное
  платформой, остаются приоритетными. При ошибке чтения, неизвестном
  значении или потере portal приложение сохраняет последнее решение.
- GPUI headless, Linux x86_64, три изолированные D-Bus-сессии без дисплея:
  штатный startup hook принял выключение и повторное включение Reduced
  Motion. Неизвестное значение, отказ чтения и потеря сервиса не отменили
  последнее решение. Явная настройка и флаг платформы удержали режим без
  чтения portal. Два unit-теста и Linux Cargo lock прошли, версии
  зависимостей не менялись.
- Linux-подписка не меняет поведение Windows/macOS. Не проверялись
  реальные панели настроек, screen reader и визуальная анимация окна.

## 2026-12-16 · P04.1 · IN_PROGRESS — панель навигации и Reduced Motion

- В `window.rs`, `toolbar.rs` и `theme.rs` добавлены кнопки 36 px с
  радиусом 10 px, иконками 18 px, подсказками, доступными именами и
  различимым фокусом. Шесть SVG Phosphor Regular встроены при сборке из
  `assets/icons/`; в каталоге сохранены исходная MIT-лицензия и точная
  ревизия. Стили сайта и изоляция Servo не изменены.
- `AETHER_THEME=system/light/dark` выбирает палитру при старте.
  `AETHER_REDUCE_MOTION=1` делает индикатор загрузки статичным;
  GPUI при этом не меняет движение на страницах Servo.
- Linux x86_64 / omarchy: fmt, clippy (`-D warnings`), build, 39 тестов
  workspace и `git diff --check` — PASS. Проверены рендер шести SVG на 1×/2×,
  выбор темы, контраст текста и фокуса, подписи и Reduced Motion.
  Сборка без `native-ui` прошла с существующим предупреждением о `PathBuf`.
- `window_smoke` и `toolbar_smoke` — PASS. Второй пример использует
  настоящее окно GPUI и отдельный Servo: внутри окна проверены Esc/Ctrl+L,
  Tab/Shift+Tab, Enter/Space, закрытие/восстановление и возврат фокуса.
  В двух 5-секундных запусках Aether (светлый без Reduced Motion,
  графитовый с Reduced Motion) показано по девять кадров Servo. Сохраняется
  предупреждение xkbcommon об отсутствующем xcompose.
- Ручная проверка внешнего вида, физической клавиатуры и скринридера,
  системный источник Reduced Motion, другие платформы и CI не проверены.
  Коммитов и публикаций нет; следующий шаг — проверка доступности и тем в
  графическом сеансе.

### Дополнительная проверка Linux и завершения окна

- Aether один раз при старте асинхронно читает Linux Reduced Motion через
  XDG Settings Portal, не меняя системные настройки. При отсутствии ключа
  сохраняется обычное поведение; `AETHER_REDUCE_MOTION=1` имеет приоритет.
  `ashpd` той же версии уже используется GPUI; в lockfile добавилась только
  связь с пакетом Aether. Портал omarchy ответил, что ключ недоступен, поэтому
  фактическое системное переключение не подтверждено.
- После этой правки fmt, clippy, build, 40 тестов workspace, сборка без
  native-ui и diff --check прошли. В тесте `toolbar_smoke` успешно завершены
  проверки клавиатуры; один прогон вывел панику GPUI/WGPU после проверок,
  другой завершился SIGABRT во время выхода. Базовый `window_smoke` в
  контрольном прогоне завершился штатно. Причина ещё не локализована;
  стабильно чистое завершение `toolbar_smoke` не подтверждено.
- Повторная серия до правки размеров: по три штатных выхода для
  `window_smoke`, `toolbar_smoke --close-after-frame` (первый кадр Servo,
  без клавиатуры) и полного `toolbar_smoke`. Это не исключает редкий сбой.
- Новый замер раскрыл выход веб-области за окно: область 947×470 px
  начиналась на y=60 px в окне 947×470 px. Убрана полная высота дочерней
  области; теперь GPUI отводит остаток после панели и служебных строк.
  На следующем запуске проверки геометрии и клавиатуры прошли, но процесс
  завершился SIGKILL после сообщения о результате; причина не подтверждена.
- Длинный адрес отображается с многоточием, полное значение сохраняется
  как доступное значение поля. Для самой области Servo задана
  роль WebView; отдельный мост доступности содержимого не добавлялся.
- Повтор после исправления высоты: `toolbar_smoke --close-after-frame`
  в светлой и графитовой темах и полный `toolbar_smoke` со светлой темой
  завершились за 0,88–1,08 с с кодом 0. Геометрия после кадра и клавиатура
  проверены; графитовый прогон использовал явный Reduced Motion. Вписывание
  в окно проверено программно, не по снимку. Повторно fmt, clippy, build,
  40 тестов, diff --check и сборка без native-ui прошли. Редкий сбой при
  выходе не воспроизвёлся, но не отмечен устранённым.

## 2026-12-16 · P02.6 · IN_PROGRESS — память и потоки при изменении размера

В `scripts/dev/drm_engine_usage.py` добавлены счётчики только для созданного
скриптом процесса `resize`. В каждом цикле опроса сохраняются максимумы
`VmRSS`, `VmHWM` и `Threads` из Linux procfs. Скрипт различает отсутствующее
значение и ноль. Проверены независимые максимумы, единицы, пропуски,
завершение процесса и недоступный procfs. Прошли все шесть тестов
`python3 -B scripts/dev/test_drm_engine_usage.py`, три теста `test_evidence.py`
и `check-deps.sh` (Servo 0.9.0).

Linux x86_64, пример в профиле dev на базе `d4ac0ef`, 30 циклов по инструкции
в README. Программный и аппаратный прогоны выполнены последовательно на одном
бинарнике (SHA-256 до и после совпал). В обоих случаях 90 кадров и код выхода 0.

| Контекст Servo | Чтения status | Пик выборки VmRSS | Макс. VmHWM | Пик выборки Threads | DRM render |
| --- | ---: | ---: | ---: | ---: | ---: |
| Программный | 80 | 203596 kB | 203596 kB | 49 | 156,777 мс |
| Intel Iris Xe, Mesa (TGL GT2) | 73 | 215688 kB | 215688 kB | 49 | 89,911 мс |

DRM render — наблюдаемое время занятости между чтениями счётчиков (78 и 72
выборки fdinfo), а не время кадра или вывода на экран. Это один короткий
замер вне окна GPUI. Он не измеряет память всего браузера или GPU, не исключает
кратких всплесков между чтениями и не подтверждает отсутствие утечек.

## 2026-12-16 · P02.3 · Linux lifecycle evidence · IN_PROGRESS

Проверка локального Servo на Linux x86_64 / omarchy; исходники движка,
протокол и настройки изоляции не менялись.

- Пример `resize --cycles 30` в программном режиме и отдельно с
  `AETHER_GPU=1` получил по 90 кадров. Каждый цикл включал создание WebView,
  размеры 320×180 (1×), 640×360 (2×) и 480×270 (1,5×), двойное закрытие
  и отсутствие оставшихся событий и кадров. Оба прогона вывели
  `shutdown complete` и завершились кодом 0. GPU сообщил
  `Mesa Intel(R) Iris(R) Xe Graphics (TGL GT2)`.
- `scripts/dev/webview-smoke.py` с настоящим `aether-engine-host` и
  `AETHER_GPU=0` / `AETHER_GPU=1` подтвердил handshake AE01, кадры
  640×360 и 320×180, навигацию на локальную /about и код выхода 0.
- Это короткие проверки жизненного цикла Servo, а не проверка отсутствия
  утечек или исправления редкого сбоя выхода GPUI/WGPU. Вывод Servo всё ещё
  читается в RAM. Прямой импорт GPUI, синхронизация, загрузка GPU и
  физическая задержка до показа в P02.3 не подтверждены.
- `drm_engine_usage.py` (с существующим примером `resize --cycles 30`)
  получил 88 чтений Linux DRM в программном режиме и 77 при аппаратном
  контексте. В этом прогоне наблюдаемое время занятости render составило
  соответственно 136,980 и 113,611 мс, по 90 кадров и код 0 в обоих
  режимах. Счётчик читается только у дочернего процесса и объединяется по
  клиентам без двойного подсчёта дескрипторов. Результат не доказывает
  выигрыша в скорости и не учитывает активность до первого и после
  последнего чтения. Три unit-теста парсинга, дубликатов и немонотонных
  счётчиков — PASS; зависимости, CI и настройки системы не менялись.
