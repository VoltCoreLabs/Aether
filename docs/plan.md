# Aether — нативный desktop-браузер на Rust (GPUI + Servo)

> Статус: P00.2 выполнена, сборки GPUI и Servo разделены. Редакция: 2026-12-12.
> Этот файл является основным техническим заданием, дорожной картой и инструкцией для AI-агента, работающего непосредственно в репозитории. Все пункты с `[ ]` — запланированные работы, а не утверждение о наличии реализации.
> Язык документации проекта — русский; имена типов, функций, файлов, веток и коммитов — английский. Название продукта — **Aether**. Репозиторий — [VoltCoreLabs/Aether](https://github.com/VoltCoreLabs/Aether).

## 0. Правила работы AI-агента (обязательные)

1. Перед изменениями прочитай этот файл, `AGENTS.md` (если есть), README, ADR, `docs/status.md`, Cargo manifests и существующие тесты. Проверь `git status`, не удаляй и не перезаписывай чужие изменения. Если репозиторий не пуст — адаптируй план к фактическому состоянию, не создавай параллельную архитектуру.
2. Начинай с первого незавершённого пункта, зависимости которого выполнены. Идентификаторы задач (`P00.1`, `P01.2` и т. п.) сохраняй. За одну итерацию реализуй одну небольшую проверяемую задачу или её логически цельную часть. Не пытайся написать весь браузер одним ответом или создать десятки пустых crates.
3. Перед реализацией обозначь цель, какие файлы будут изменены, тесты и критерий готовности. Изучи реальный API выбранных ревизий Servo/GPUI и примеры upstream. Не придумывай методы, features, версии, runner labels, хеши Actions, команды bootstrap или успешные результаты сборки.
4. Реализуй рабочий код, а не только объяснение. Сначала добавь тесты или воспроизводимый сценарий проверки, затем реализацию. Для сложной интеграции допустим исследовательский spike с измеримым результатом и ADR. Mock-движок разрешён только для тестов/UI-прототипов, явно маркируется и не попадает в production-сборку как запасной движок.
5. После каждой задачи запусти применимые проверки. Не меняй тесты только ради зелёного CI, не добавляй глобальные `allow`, `continue-on-error` или отключение проверок безопасности ради прохождения пайплайна. `todo!()` и `unimplemented!()` не допускаются в доступном пользователю функционале. Не отмечай завершённым то, что не проверено; пропуск теста требует причины, issue и срока пересмотра.
6. В конце итерации обнови `docs/status.md`: ID, статус (`TODO`, `IN_PROGRESS`, `BLOCKED`, `DONE`), изменённые файлы, команды, фактические результаты, ОС/архитектура, известные ограничения и следующий пункт. Отмечай `[x]` в этом плане только при выполнении критериев. Не теряй незавершённые задачи при редактировании плана. Если окружение не позволяет запустить GPU-тест, явно запиши `NOT RUN`, а не `PASS`.
7. После успешных локальных проверок и записи результатов публикуй ветку задачи в VoltCoreLabs/Aether и открывай PR. Объединяй в main только после успешного CI для последней версии PR. Отсутствие результата CI не считать успехом. Не совершай публикацию релиза, удаление веток, изменение настроек GitHub, включение платных runners или использование реальных signing credentials без отдельного разрешения владельца. Подготовить код workflow, инструкции и локальные тесты можно самостоятельно. Не используй пользовательские секреты в тестах и не добавляй их в git.
8. При блокере: локализуй проблему, приложи минимальный reproducer, логи без секретов, ссылки на upstream, возможные варианты решения. Не скрывай его заменой Servo на WebView2, Chromium, CEF, Wry, Tauri или Electron. Не переходи к зависимым задачам, пока критический блокер не устранён; независимые задачи допустимы.
9. Порядок приоритетов: безопасность и корректность → работоспособность → производительность → поддерживаемость → внешний вид. Не ослабляй sandbox/TLS/origin isolation ради совместимости.
10. После завершения P00–P02 проведи архитектурный review и обнови план на основании измерений. Значительные изменения стека, публичного API, модели процессов, лицензии и форматов профиля оформляй ADR; продуктовые решения, требующие выбора владельца, оставляй явно открытыми.

## 1. Цель и границы продукта

Создать самостоятельный desktop-браузер на Rust с нативным GPU-ускоренным UI на GPUI, встраиваемым Servo и управлением вкладками в духе Zen Browser / Arc. Это не HTML-оболочка вокруг системного браузера. Все обычные элементы chrome (область интерфейса браузера, не Google Chrome) рисуются GPUI. Веб-страницы рендерит Servo. Допустимы C/C++ и системные компоненты внутри зависимостей Servo; требование Rust относится к собственному коду приложения.

### 1.1 Целевые платформы

Desktop в первой стабильной версии: Windows, Linux, macOS. Базовые релизные цели после успешного platform spike:

| ОС | Rust target | Статус цели | Дистрибутив |
|---|---|---|---|
| Windows | x86_64-pc-windows-msvc | обязательная | подписанный EXE/MSI, portable ZIP при необходимости |
| Linux | x86_64-unknown-linux-gnu | обязательная | AppImage и tar.gz; DEB после проверки совместимости |
| macOS | aarch64-apple-darwin | обязательная | подписанный и notarized DMG / APP |
| macOS | x86_64-apple-darwin | обязательная при подтверждённой поддержке upstream и доступности тестовой машины | отдельный DMG / APP |
| Linux | aarch64-unknown-linux-gnu | дополнительная, отдельный gate | AppImage/tar.gz после проверки |
| Windows | aarch64-pc-windows-msvc | дополнительная, отдельный gate | EXE/MSI после проверки |

Linux: X11 и Wayland, Ubuntu/Debian как базовое окружение сборки, smoke на Arch/CachyOS с Hyprland, дополнительно Fedora/KDE/GNOME. Версии минимально поддерживаемых ОС, glibc, драйверов, архитектур и GPU определить на P00 и зафиксировать в `docs/platform-support.md`; не обещать совместимость с неподтверждёнными системами. AUR, RPM и Flatpak — после базовых пакетов; Flatpak sandbox не заменяет изоляцию веб-контента. Android/iOS, BSD и WASM не входят в первый desktop-релиз.

### 1.2 Функции первой стабильной версии

- Навигация: URL/поиск, autocomplete, назад/вперёд, reload/stop, история переходов, редиректы, HTTPS-индикатор, ошибки сети, zoom, find in page, контекстные меню.
- Вкладки: вертикальный sidebar, обычные/pinned/essentials, папки, workspaces, drag-and-drop, быстрый поиск, закрытые вкладки, несколько окон, восстановление сессии, lazy loading, выгрузка вкладок, индикаторы состояния и звука.
- Zen-подобный UX: компактный режим, плавающая адресная строка, разделение страницы на несколько WebView, Glance, темы, настройка ширины и расположения sidebar, анимации, горячие клавиши.
- Browser services: история, закладки, загрузки, профили, приватный режим, разрешения, настройки, очистка данных сайта, импорт/экспорт, блокировка рекламы/трекеров в пределах подтверждённых возможностей.
- Интеграция ОС: clipboard, file picker, IME, accessibility, fullscreen, системные диалоги, обработка внешних HTTP(S) ссылок, default browser, install/uninstall, обновления.
- Media: воспроизведение поддерживаемых форматов, аудио/видео, MSE/WebRTC и DRM только при фактически подтверждённой реализации и лицензиях; отсутствующие возможности отражать в compatibility matrix. Не заявлять поддержку Netflix, Widevine, Discord Calls и т. п. без тестов.
- Security: изоляция недоверенного контента, профилей и внутренних страниц; проверка TLS; минимальные полномочия; подписанные релизы и обновления; оперативное получение security fixes Servo.

Полная совместимость Chrome/Firefox, полноценный WebExtensions API, облачная синхронизация, password manager с autofill, DRM и мобильные версии — отдельные последующие этапы. Пользовательские функции, невозможные на зафиксированном Servo, должны иметь честный статус unsupported, а не имитацию работы. Если критическая функция или безопасность недостижимы, выпуск stable блокируется.

## 2. Стек и правила выбора зависимостей

| Компонент | Технология / решение |
|---|---|
| Язык и сборка | Rust, Cargo workspace, точный toolchain, committed Cargo.lock |
| Native UI | GPUI, при необходимости проверенные gpui_platform / gpui-component и upstream API |
| Web engine | Servo/libservo из официального репозитория или официальной публикации |
| Внутренности движка | WebRender, SpiderMonkey, Stylo, media backend Servo; не интегрировать повторно |
| Иконки интерфейса | [Phosphor Icons](https://phosphoricons.com/) — локальные SVG в `assets/icons/`, без загрузки из сети. Фавиконки сайтов не заменять. |
| Rendering | offscreen Servo + platform texture bridge; CPU fallback для диагностики |
| Async | Tokio для фоновых I/O задач; GPUI executor для UI; thread affinity движка отдельно |
| Storage | SQLite + rusqlite, WAL для постоянного профиля, транзакции, migrations, FTS5 при необходимости |
| Data | serde, serde_json, toml, uuid, url, thiserror, anyhow на границах приложения |
| Logging | tracing + tracing-subscriber, структурированные логи с redaction |
| System integration | keyring, directories/аналог, проверенный native dialog backend, raw-window-handle при необходимости |
| Тесты | cargo test / cargo-nextest, proptest, insta по необходимости, Criterion, cargo-llvm-cov, cargo-fuzz |
| Security | cargo-audit, cargo-deny, Gitleaks, CodeQL Rust при доступной поддержке либо подтверждённый Rust SAST, dependency review, SBOM |
| Infrastructure | GitHub, GitHub Actions, GitHub Releases, Dependabot, GitHub Issues/Projects |

Движок — последняя стабильная версия Servo на crates.io. Проверять актуальность перед push (`sh scripts/dev/check-deps.sh`); при обновлении повторять проверки и фиксировать новый lockfile, не откатывать движок ради UI. У desktop и apps/engine-host независимые Cargo workspace и lockfile (ADR-001). Сборка, аудит и тесты должны охватывать оба.

Закреплять Servo, GPUI и тесно связанные crates на совместимых точных версиях/revisions. Не использовать плавающие `git branch = "main"` для production. Проверить Rust edition, MSRV, конфликт `links`/native libs, версии `raw-window-handle`, GPU backend, лицензии, дублируемые тяжёлые зависимости. Не копировать вслепую API старых примеров. Точные версии определить в P00 по реальной успешной сборке. Не подключать собственный HTTP-клиент для загрузки самих веб-страниц: это зона Servo. Он допустим для обновлений, пользовательских search suggestions и других сервисов с отдельными политиками приватности.

## 3. Архитектура проекта

Модульный монолит для UI и доверенной логики с отдельными процессами там, где нужна изоляция. Разделение crates не эквивалентно границе безопасности. В production недоверенный контент не должен выполняться с правами UI/основного процесса. С самого начала предусмотреть заменяемый transport между core и engine host; не дублировать механизмы изоляции Servo без необходимости.

```mermaid
flowchart TD
  UI[GPUI Browser UI] --> CORE[Browser Core: commands / state / events]
  CORE --> DOMAIN[Domain models]
  CORE --> SERVICES[Browser Services]
  SERVICES --> STORAGE[SQLite / OS keychain / files]
  CORE --> API[Browser Engine API]
  API --> IPC[Engine transport / IPC]
  IPC --> HOST[Servo embedder / engine host]
  HOST --> SERVO[Servo constellation / content processes]
  SERVO --> RENDER[WebRender / offscreen surfaces]
  RENDER --> BRIDGE[Platform Render Bridge]
  BRIDGE --> UI
```

Схема целевая: на раннем POC допускается in-process transport для локальных тестовых страниц. Топология GPU, сетевого процесса, контента и engine host уточняется после проверки возможностей Servo; не считать «одна вкладка = один sandboxed процесс» установленным фактом.

### 3.1 Целевая структура репозитория (создавать постепенно)

```text
Aether/
├── AGENTS.md
├── README.md
├── CONTRIBUTING.md
├── SECURITY.md
├── LICENSE                 # только после выбора владельцем
├── THIRD_PARTY_NOTICES.md
├── CHANGELOG.md
├── Cargo.toml
├── Cargo.lock
├── rust-toolchain.toml
├── rustfmt.toml
├── clippy.toml
├── deny.toml
├── .gitignore
├── .editorconfig
├── .cargo/config.toml
├── .github/
│   ├── CODEOWNERS
│   ├── dependabot.yml
│   ├── pull_request_template.md
│   ├── ISSUE_TEMPLATE/
│   ├── release.yml          # категории release notes, не workflow
│   └── workflows/
│       ├── ci.yml
│       ├── security.yml
│       ├── build-reusable.yml
│       ├── nightly.yml
│       ├── compatibility.yml
│       ├── dependency-update.yml
│       ├── release-candidate.yml
│       ├── release.yml
│       └── performance.yml
├── apps/
│   ├── desktop/src/main.rs
│   └── engine-host/src/main.rs  # если подтверждено ADR о topology
├── crates/
│   ├── browser-domain/
│   ├── browser-core/
│   ├── browser-ui/
│   ├── browser-engine/
│   ├── engine-servo/
│   ├── render-bridge/
│   ├── browser-ipc/
│   ├── browser-storage/
│   ├── browser-services/
│   ├── browser-platform/
│   ├── browser-security/
│   ├── browser-updater/
│   └── browser-extensions/    # после стабильного ядра
├── xtask/                    # Rust CLI для bootstrap/build/package/test
├── assets/{icons,fonts,themes,resources}/
├── migrations/
├── tests/{fixtures,integration,e2e,security,compatibility}/
├── benches/
├── fuzz/
├── scripts/{ci,dev}/
├── packaging/{windows,linux,macos}/
└── docs/
    ├── plan.md
    ├── status.md
    ├── platform-support.md
    ├── compatibility.md
    ├── testing.md
    ├── release.md
    ├── threat-model.md
    ├── architecture/
    └── adr/
```

| Crate | Ответственность / граница |
|---|---|
| browser-domain | Чистые модели, IDs, invariants; без GPUI/Servo/SQLite |
| browser-core | Reducer/state, команды, координация сервисов, жизненный цикл |
| browser-ui | GPUI components, theme, input, actions, отображение state |
| browser-engine | Независимый от конкретного движка контракт, capabilities, typed errors/events |
| engine-servo | Единственная основная область прямых зависимостей от libservo и адаптеры callbacks |
| render-bridge | Offscreen surfaces, frame lifecycle, GPU interop, CPU diagnostics |
| browser-ipc | Версионированный протокол, ограничения размера, handshake и проверка сообщений |
| browser-storage | Repository API, SQLite worker, migrations, snapshots |
| browser-services | History, bookmarks, downloads, search, sessions, profiles |
| browser-platform | OS-specific integrations, пути, DPI, filesystem/keychain wrappers |
| browser-security | Policies, permissions, isolation boundary checks, audit/redaction |
| browser-updater | Проверка manifest, доверия, скачивание, staging, rollback |
| browser-extensions | Extension permission/runtime API; поздний этап |

Не допускать циклических зависимостей. Использовать узкие интерфейсы на границах, но не абстрагировать каждую функцию. Общие модели не должны хранить `WebView`, GPU handles или GPUI `Entity`. `desktop` — composition root. OS-specific `unsafe` ограничивать модулями с объяснением safety invariants, review и тестами; не объявлять `Send`/`Sync` вручную для обхода ограничений движка.

### 3.2 Управление состоянием, команды и события

Основной state принадлежит одному владельцу (UI/app executor), изменения через typed actions/reducer. UI читает state и отправляет команды; callbacks Servo преобразуются в `EngineEvent`, а core — в доменные изменения. Избегать глобального `Arc<Mutex<Everything>>`, блокировки UI на I/O и reentrant callbacks. Идентификаторы `WindowId`, `ProfileId`, `WorkspaceId`, `TabId`, `PaneId`, `NavigationId`, `EngineGeneration` — типизированные newtypes, не индексы массива. Сопоставлять события с tab + generation/navigation, отбрасывать устаревшие события после close/reload/crash. Bounded queues и coalescing кадров, mouse move, resize; критические события не теряются. Таймауты запросов, cancellation и orderly shutdown.

```rust
// Концептуальные собственные типы, не API Servo; уточнить в P03.
struct Tab {
    id: TabId,
    profile_id: ProfileId,
    scope: TabScope,              // workspace или profile-wide
    kind: TabKind,               // Normal / Pinned / Essential
    lifecycle: TabLifecycle,     // Unloaded / Starting / Live / Crashed
    load_state: LoadState,       // Idle / Loading / Complete / Failed
    url: url::Url,
    pinned_url: Option<url::Url>,
    title: String,
    last_active_at: Timestamp,
    zoom: f32,
    muted: bool,
}
```

Приватность определяется типом профиля/сессии, а не произвольным флагом внутри вкладки. Glance — отдельный transient view/режим, видимость и фоновое состояние ортогональны lifecycle. WebView handle хранится в engine registry, не в сериализуемом Tab. Не сериализовать GPU pointers, cookies, passwords или raw session tokens в доменную БД.

Команды: CreateTab, CloseTab, ActivateTab, DuplicateTab, RestoreClosedTab, MoveTab, PinTab, UnpinTab, SetEssential, UnloadTab, Navigate, Back, Forward, Reload, Stop, SetZoom, CreateWorkspace, SwitchWorkspace, CreateWindow, CloseWindow, SetSplit, SetFocus, GrantPermission, StartDownload, CancelDownload. События: TabCreated/Closed/Activated, NavigationStarted/Committed/Finished/Failed, TitleChanged, UrlChanged, HistoryChanged, FaviconChanged, FrameReady, CursorChanged, MediaStateChanged, PermissionRequested, NewViewRequested, DownloadProgress, EngineCrashed. Это внутренний контракт, не обещание, что все callbacks доступны upstream.

Порядок открытия вкладки: domain creates metadata → UI shows loading state → engine creates view asynchronously → maps handle → sends events → state commit → UI notify. При ошибке движка вкладка получает error state и retry, при закрытии очищаются mappings и pending callbacks. Запрещены dangling IDs и ссылки на удалённый профиль. Session restore создаёт метаданные всех вкладок, но только активные WebViews.

### 3.3 GPUI + Servo: главный технический риск

GPUI владеет окнами, layout, UI event loop. Servo владеет DOM, CSS, JS, сетью и рендером страниц. Изучить реальный embedding API (`ServoBuilder`, `WebViewBuilder`, delegates, event-loop waker, rendering context и аналоги в закреплённой ревизии). Точные сигнатуры брать из исходников, не из псевдокода данного плана.

1. Собрать чистый servoshell и GPUI sample отдельно на целевых ОС. Записать версию Rust, native build dependencies, команды и логи. Проверить ресурсы Servo, SpiderMonkey/GStreamer, сертификаты и динамические библиотеки в пакете.
2. Минимальный embedder: local HTTP fixture, один WebView, callbacks заголовка/URL/loading, корректный shutdown. Проверить offscreen rendering на закреплённой версии.
3. В GPUI сделать настоящий `WebContent` custom element: bounds, clip, focus, scale factor, painting hook или согласованный platform adapter. Для диагностики читать RGBA кадр в CPU, передавать его без бесконтрольного накопления, учитывать row stride, цветовое пространство, alpha, ориентацию текстуры. Не выдавать snapshot за интерактивный сайт.
4. Интеграция циклов: waker будит нужный executor, Servo обрабатывается в потоке, которому принадлежит движок/GL-контекст, новый кадр планирует перерисовку GPUI. Не spin-loop, не busy polling и не перенос `!Send` объектов в `tokio::spawn`. Frame events объединять, фоновые вкладки не перерисовывать без нужды.
5. Input router: mouse move/down/up, wheel и touchpad, keyboard down/up, text/IME composition, focus, pointer capture, drag/drop, clipboard, cursor, selection, context menus. UI shortcuts и browser focus имеют приоритет по явным правилам. Координаты: logical GPUI → bounds web pane → device pixels с DPI. Проверить fractional scaling и смену монитора.
6. Render bridge: отдельно исследовать Windows GL/ANGLE ↔ backend GPUI, Linux EGL/GL ↔ backend GPUI (возможные DMA-BUF/external memory), macOS GL ↔ Metal (возможные IOSurface). Это кандидаты, не гарантированно рабочие пути. Проверить реальные форматы, экспорт/импорт, fence/sync, lifetime/ownership, resize, buffer reuse и потерю устройства. При отдельном процессе предусмотреть передачу OS handles через безопасный IPC. Не публиковать raw pointers между процессами. Если нужен форк GPUI/Servo, минимизировать патчи и оформить upstream issue/ADR.
7. Цель: zero/low-copy GPU path с измерениями, double/triple buffering при необходимости; CPU readback оставить как диагностику или явно ограниченный fallback. Один 1920×1080 RGBA кадр ≈ 8,29 MB; при 60 FPS одна передача ≈ 498 MB/s, плюс загрузка на GPU и sync stalls. Это оценка, а не benchmark.
8. Проверить две/четыре одновременно видимые поверхности, скрытые вкладки, focus, z-order, clip, transient Glance, resize и fullscreen. Если выбран нативный child-surface POC, отдельно проверить наложения и clipping: он может не удовлетворить Zen-подобному дизайну.

Gate G1: живая локальная страница внутри GPUI с кликами, скроллом, вводом, изменением размеров и чистым закрытием. G2: зафиксированы измерения frame time/latency/RAM, рабочий графический путь и ограничения каждой обязательной платформы. Нельзя объявить стабильный рендеринг по одному скриншоту или одной машине.

## 4. UX и интерфейс в стиле Zen

### 4.1 Главный экран

```text
┌───────────────────────────────────────────────────────────────┐
│ Window controls                              Browser actions │
├───────────────────┬───────────────────────────────────────────┤
│ ←  →  ↻  ⋯       │                                           │
│ 🔒 URL / Search   │                                           │
│                   │                                           │
│ ESSENTIALS        │                                           │
│ [icon] [icon]     │           Servo Web Content               │
│ PINNED            │                                           │
│ ▾ Documentation  │                                           │
│   Rust Book       │                                           │
│   Servo           │                                           │
│ ────────────────  │                                           │
│ + New Tab         │                                           │
│ ▣ Active tab   ×  │                                           │
│ ○ Other tab       │                                           │
│                   │                                           │
│ ⚙  [workspaces] + │                                           │
└───────────────────┴───────────────────────────────────────────┘
```

Native chrome: minimal, premium, light/dark/system, настраиваемые акценты, умеренные тени и прозрачность только если производительность и платформа позволяют. Стабильный контраст, reduced motion, keyboard navigation, accessibility tree/labels, scale/HiDPI. Design tokens для spacing, radius, colors, typography, focus, animation durations. Компоненты: Button, IconButton, Input, Tooltip, Menu, Popover, Dialog, Tabs, Tree, Toast, Divider, Toggle, Select, Slider, ResizablePane, CommandPalette. Не изобретать собственный UI toolkit поверх GPUI. Использовать проверенные primitives; писать дополнительные только при нужде.

### 4.2 Sidebar, вкладки, пространства

- Sidebar слева по умолчанию, опционально справа; регулируемая ширина, collapsed rail, Compact Mode с автоскрытием и клавиатурным доступом. Переключение не должно сбрасывать page state.
- Essentials: глобальны внутри одного профиля, видны во всех его workspaces; не переносятся между профилями автоматически. Сетка фавиконок, индикатор загрузки/звука, tooltip, keyboard focus. Pinned: принадлежат конкретному workspace, имеют закреплённый URL; поведение при навигации и reset описать в UX spec. Normal: упорядоченный список обычных вкладок.
- Folders: вложенная структура с collapse, rename, delete, move; не допускать циклов и недоступных orphan tabs. Политика удаления: явно предложить переместить содержимое или закрыть его. Drag-and-drop с preview, reorder, переносом в folder/workspace/window; разные профили — только через явно подтверждённое новое открытие URL без переноса cookies/session.
- Workspaces: имя, цвет, icon, tabs, active tab, sidebar config, split layout. Workspaces не изолируют cookies; только подтверждённая профильная изоляция. Переключение меняет видимый набор без создания всех скрытых WebViews. На удаление активного workspace — детерминированный fallback.
- Tab row: favicon, title, loading, audio/mute, close, crash/unloaded badge, context menu, hover preview (без записи чувствительных страниц в persistent cache). MRU Ctrl+Tab, Ctrl+Shift+Tab; Ctrl+T, Ctrl+W, Ctrl+Shift+T, Ctrl+L, Ctrl+R/F5, Alt+Left/Right; на macOS native Cmd bindings. Конфликты с input/web content проверять.
- Omnibox: URL vs search, Unicode/IDN handling, suggestions из локальной истории и закладок, удалённые подсказки только с opt-in, не отправлять private/internal URLs или каждое нажатие без согласия. `javascript:`, `file:`, `data:` и внешние схемы обрабатываются отдельной безопасной политикой. Отображать настоящий origin, не полагаться на заголовок сайта для security indicator.
- Glance: временное WebView для предпросмотра ссылки, close/promote/open in tab; не терять navigation context без понятного поведения; focus trap и Escape. Не считать его безопасной песочницей сам по себе.
- Split View: рекурсивное дерево `Pane::Leaf(TabId)` / `Pane::Split { axis, ratio, children }`, в MVP 2–4 видимые панели; независимый resize, focus, URL активной панели, close/unsplit/swap. Не рисовать один WebView в двух панелях без подтверждённой поддержки. При смене workspace сохранять layout. Проверить, что закрытие одной панели корректно схлопывает дерево.
- Multi-window: единый core в профиле, определённая ownership вкладки, move between windows; не создавать дублирующие view без команды. Синхронизация изменений state, а не автоматическое зеркалирование всех вкладок. Profile-specific windows, private windows отдельно.
- Встроенные страницы: new tab, settings, history, downloads, bookmarks, about/version, crash/error; по умолчанию GPUI, а не привилегированный JS на обычном сайте. Если появится `browser://`, нужен отдельный audited trust boundary.

### 4.3 Настройки

Разделы: General, Appearance, Tabs & Workspaces, Search, Privacy & Security, Site Permissions, Downloads, Performance, Profiles, Shortcuts, Accessibility, Updates, About. Настройки валидировать, иметь defaults и migration. Reset к defaults не должен очищать профиль без отдельного подтверждения. Изменения темы/sidebars применять без рестарта. Диагностический экран показывает версии engine, app, OS, GPU backend и features, но не секреты.

## 5. Хранение данных и сервисы

Хранить пользовательские данные в стандартных путях ОС (LocalAppData/соответствующий app data на Windows, XDG data/config/cache на Linux, Application Support/Caches на macOS). Не писать в рабочую папку или папку установки. Пример логической структуры:

```text
BrowserData/
  settings.toml
  profiles/<uuid>/
    browser.sqlite
    engine-data/
    cache/
    favicons/
    sessions/
  logs/
  crash-reports/
  updates/
  themes/
```

Профиль имеет собственные SQLite/engine-data, cache и политики. Изолировать cookies/localStorage/IndexedDB/cache/service workers/credentials согласно реальному API Servo; при невозможности доказать изоляцию — отдельный engine instance/process и обязательные тесты, либо блокировка функции. Workspace не является профилем. Private session не пишет историю, favicons, session snapshot, suggestions, crash reports с URL и persistent engine storage; закрытие последнего окна удаляет ephemeral storage. Явно скачанные пользователем файлы остаются. Не обещать отсутствие любых следов на уровне ОС или внешних сервисов.

SQLite: `profiles` (при необходимости отдельная глобальная БД/registry), `workspaces`, `windows`, `tabs`, `tab_folders`, `tab_sessions`, `history`, `bookmarks`, `bookmark_folders`, `downloads`, `permissions`, `settings`, `search_engines`, `shortcuts`; `extensions` позднее. Указать foreign keys, uniqueness, order keys, timestamps, profile scope. Использовать параметризованные queries, `foreign_keys=ON`, busy timeout, WAL на локальном диске, транзакции для reorder/close/session snapshot. I/O через worker, не UI thread. Версионированные миграции, резервная копия до необратимой миграции, crash-safe atomic save, single-writer/lock профиля, восстановление после повреждений без безмолвной потери данных. Проверить старые схемы на fixtures. Не использовать SQLite для хранения DOM или ручного дубля cookies/IndexedDB. Secrets только через OS keychain, никогда plaintext в SQLite, git или логах. При недоступном keychain — безопасное отключение функции, не plaintext fallback.

Services:
- History: фиксировать committed navigations с дедупликацией, поиск, удаление записи/диапазона/всего, очистка кеша сайта отдельно, private exclusion. FTS5 только если включена и проверена.
- Bookmarks: дерево папок, reorder, duplicate handling, HTML import/export с sanitization, поиск, привязка к профилю.
- Downloads: использовать подтверждённый механизм Servo с корректным auth/cookies/redirects; не скачивать повторно сторонним клиентом без проверки семантики. File picker, safe filename, collision policy, `.part`, progress/cancel/error, resume только при поддержке Range/validators. Никакого auto-execute, предупреждения об опасных типах, OS quarantine/MOTW по платформе. Защита от path traversal/symlinks.
- Permissions: привязка к origin и profile, запросы с реальным origin, allow once/deny/allow persist где уместно, revoke, timeout/close default deny. Камера/микрофон/location/clipboard/notifications/fullscreen согласно capabilities. Popup policy и user gesture. Запрос не может быть выдан за chrome диалог сайтом.
- Media: звуковой индикатор, mute per-view (если поддерживается), play/pause, fullscreen, hardware decode только подтверждённый. Проверить open codecs, H.264/AAC и licensing отдельно. Не обещать DRM.
- Content blocker: изучить `adblock` (adblock-rust) и реальный interception API Servo; проверять полноту фильтрации всех типов запросов, private profiles, обновление/подпись списков, исключения сайта, cosmetic rules без нарушения origin security. Не логировать URL без нужды.
- Sessions: debounce сохранения, транзакционный snapshot, восстановление после crash, закрытые вкладки, окна, folders, split layout. Сохранять URL и доступную историю, не обещать восстановление JS/form state после выгрузки.
- Password/autofill: отдельный security review после базового браузера, origin binding, user gesture/consent, OS secret store, phishing/iframe handling. Не включать в stable как непроверенный эксперимент.

## 6. Производительность и наблюдаемость

Цели первоначальные, baseline на P02 определит реальные budgets. Измерять release builds на документированных CPU/GPU/RAM/OS, одинаковых fixtures, cold/warm runs; p50/p95/p99, не только среднее.

| Метрика | Начальная цель |
|---|---|
| UI frame time | p95 ≤ 16,7 ms для 60 Hz на reference machine |
| 120 Hz UI | стремиться к p95 ≤ 8,33 ms, отдельная проверка |
| Переключение уже живой вкладки | p95 ≤ 100 ms до видимого кадра |
| CPU в простое | без busy-loop; измерить baseline, затем budget |
| Startup | измерять cold/warm отдельно; lazy restore 100 вкладок |
| Memory | RSS/working set всего дерева процессов, GPU memory отдельно |
| Frame transfer | измерить копии/синхронизацию, целевой low-copy |
| Soak | 1–8 часов тестового browsing без crash и необъяснимого роста RAM |

Lifecycle: metadata-only → starting → live → background → suspend при поддержке → unload → recreate. Visibility и audio отдельно. В MVP lazy restore и выгрузка уничтожением WebView с явным предупреждением о потерях state; suspend/freeze только при реальной поддержке. Не выгружать видимые/Split, playing media, активную загрузку и потенциально несохранённые формы (если сигнал недоступен — осторожная политика и пользовательское подтверждение). Default таймеры как эксперимент: background throttle 5 мин, unload 30 мин; пользователь может отключить. Memory-pressure LRU, лимиты очередей, favicon cache, virtualized tab list, minimize background rendering. Не делать периодический ререндер всех вкладок.

Инструменты: tracing spans, Criterion, perf/flamegraph, Tracy при необходимости, ETW/WPA на Windows, Instruments на macOS. Debug overlay FPS/frame time/queue sizes без чувствительных данных. Логи ротировать, редактировать URLs с credentials/query, токены, формы, clipboard; telemetry/crash upload только explicit opt-in, локальные отчёты по умолчанию. Performance CI сравнивает baseline на стабильном runner; noisy GitHub-hosted numbers — диагностические, не ложный hard gate.

## 7. Security-by-design

У браузера особая модель угроз: веб-сайт — недоверенный исполняемый код. Rust снижает ряд рисков memory safety, но не гарантирует безопасность SpiderMonkey, графических драйверов, FFI, IPC и логики origin. Разделить исследовательский POC для локальных fixtures и production. До проверки песочницы не рекомендовать приложение для работы с реальными аккаунтами, банковскими сервисами и персональными данными.

### 7.1 Threat model и архитектура изоляции

Создать `docs/threat-model.md` с активами (cookies, credentials, история, файлы, clipboard, IPC, updater keys), атакующими (malicious page/extension, compromised renderer, hostile download, supply-chain compromise, malicious PR), trust boundaries и mitigations. Для каждой ОС составить матрицу фактических Servo capabilities: content-process isolation, site/origin isolation, sandbox restrictions, GPU/network process rights, startup/shutdown. Изучить исходники Servo и его sandbox implementation на pinned revision; наличие дочернего процесса не доказывает sandbox. Если штатный sandbox или нужная изоляция отсутствуют (особенно проверить Windows), требуется отдельное решение с security review, а не переименование процесса. Linux namespaces/seccomp, Windows restricted token/AppContainer/job objects, macOS sandbox profiles — только кандидаты, применять после проверки модели процессов и требований upstream. Не выдавать контейнер пакета за site isolation.

Production release gate: документированная и протестированная изоляция недоверенного контента, IPC security, корректная TLS и origin policy, отсутствие известных критических/неприемлемых security issues, проверка обновлений. Наличие sandbox само по себе не доказательство безопасности уровня Chrome/Firefox. Если gate не достигнут, допускаются только явно маркированные experimental/nightly сборки с ограничениями использования; stable запрещён.

### 7.2 Обязательные требования

- SOP, CORS, CSP, secure contexts, cookie policies, mixed content, TLS certificate validation — проверять возможности движка и не обходить их в embedder. TLS ошибки показывать честно; не добавлять автоматическое игнорирование сертификатов. Не использовать insecure test prefs в release.
- Browser chrome и privileged pages не доступны обычному web JS. Не добавлять универсальный bridge `eval`, `execute_command`, чтение произвольного файла или shell. UI security prompts вне контроля сайта.
- IPC: typed messages, protocol version, authenticated/OS-restricted channel, endpoint ownership, allowlist операций, проверка origin/profile/tab/generation, ограничения размеров/частоты, invalid-message behavior, crash/timeout handling. Проверять все недоверенные данные. Не доверять утверждениям renderer о пользователе, пути, origin или разрешении без проверки у авторитетного источника.
- File access: least privilege, path validation, safe downloads, защита от symlink/traversal, external protocol allowlist + confirmation. Не разрешать веб-контенту произвольные пути профиля.
- Password/permissions/privacy: OS keystore, default deny, origin-bound decisions, revoke, private data isolation, редактирование логов, safe clipboard behavior. Не сохранять данные из приватных сессий.
- Engine update policy: мониторинг upstream advisory и release notes, фиксированные ревизии, приоритет security patches, regression matrix, возможность срочного hotfix. Не объявлять обновления Servo автоматически безопасными.
- Supply chain: `Cargo.lock`, review новых crates, RustSec, лицензии, SBOM, checksums, подпись, provenance. Не скачивать исполняемые скрипты без проверки происхождения/хеша. Изолировать release credentials от PR.
- `unsafe`: отдельные комментарии `SAFETY`, tests, review, минимум FFI boundary, запрет blanket unsafe Send/Sync. `#![forbid(unsafe_code)]` в чистых domain crates, где возможно.
- `SECURITY.md`: приватный канал vulnerability reports, supported versions, responsible disclosure. Не публиковать неустранённые эксплуатационные детали и пользовательские данные.

## 8. GitHub: организация репозитория

Основной remote — GitHub, не GitLab. Владелец выбирает public/private и лицензию; по умолчанию проектировать как потенциально открытый, но не публиковать без разрешения. Проверить обязательства лицензий Servo (в том числе MPL-2.0 для соответствующих файлов), GPUI и транзитивных зависимостей, ресурсов, шрифтов и мультимедиа. Не копировать код Zen/Firefox, бренд, логотипы или темы без соблюдения лицензий. Вести `THIRD_PARTY_NOTICES.md`, SBOM и тексты требуемых лицензий в пакетах. Выбор MIT/Apache-2.0 для собственного кода возможен только после review и решения владельца.

### 8.1 Ветки и pull requests

- `main` — защищённая, всегда собираемая основная ветка; не обязательный релиз при каждом merge.
- Каждая задача — отдельная ветка от актуальной `main`: `<type>/<id>-<slug>`, например `build/p00.2-dependencies`. Не смешивать разные ID. Публиковать ветку обычным push, не переписывать опубликованную историю. `release/*` — только если нужна стабилизация или отдельный поддерживаемый release line. `hotfix/*` — от стабильного тега при необходимости изолировать исправление от накопившихся изменений; затем перенести fix в main.
- Каждый коммит обязательно начинается с типа: `type(scope): description` или `type: description`. Тип отражает изменение: `feat` — функция, `fix` — исправление, `docs` — документация, `test` — тесты, `build` — сборка и зависимости; также `ci`, `refactor`, `perf`, `style`, `chore`, `revert`. Примеры Conventional Commits (`feat(tabs): ...`, `fix(engine): ...`, `perf(render): ...`, `chore(deps): ...`, `ci: ...`). Один PR на задачу. Только merge commit с типизированным заголовком: все исходные коммиты и SHA сохраняются. Squash и rebase merge запрещены. Breaking change отмечать `!` или `BREAKING CHANGE`. PR привязан к ID задачи/issue, описывает тесты, screenshot для UI, platform impact и security impact.
- Ruleset/branch protection для main: PR, required checks, запрет force-push/delete, актуальность base или merge queue, resolution of conversations. Review и CODEOWNERS в команде; при solo-разработке настроить реально достижимый review policy, не создавать невозможный self-approval. Restricted bypass, review для workflow/security/updater changes. Защитить release tags `v*` от изменения/удаления и создания неавторизованным лицом. Если доступен merge queue, CI должен поддерживать `merge_group`.
- Обязательные checks должны иметь стабильные имена: `quality`, `core-tests`, `security-pr`, `platform-matrix`, `ci-gate`. Не фильтровать весь обязательный workflow по paths; для docs-only оптимизации итоговый gate всё равно должен отработать и объяснить допустимые пропуски.
- Issues: bug, feature, compatibility, security (ссылка на private reporting). GitHub Projects: Backlog → Ready → In Progress → Review → Done, labels `engine`, `gpu`, `ui`, `security`, `windows`, `linux`, `macos`, `ci`, `blocked`, `good first issue`. Milestones соответствуют P00–P12.
- Dependabot: отдельные группы Cargo и GitHub Actions; обновления pinned git dependencies через отдельный ручной/плановый workflow с review. Не automerge engine/GPU/security dependency updates без матрицы тестов.

### 8.2 Первоначальные настройки GitHub (владелец или авторизованный агент)

- [ ] Создать remote и добавить его как `origin`; проверить, что нет секретов/личных профилей в истории до первой публикации.
- [ ] Добавить README, CONTRIBUTING, SECURITY, issue/PR templates, CODEOWNERS, .gitignore для target, build artifacts, profiles, logs, certs и .env. Не игнорировать Cargo.lock.
- [ ] Actions default permissions read-only, ограничить approved actions, требовать full commit SHA там, где доступно.
- [ ] Настроить rulesets, required checks и review policy после первого успешного CI; включить secret scanning/push protection, dependency graph и доступные security features.
- [ ] Создать environments `nightly`, `beta`, `production-signing`, `production-release` с ограничением refs и approval, если поддерживается планом GitHub. Раздельные permissions и credentials. Если required reviewer недоступен для текущего плана/solo, задокументировать альтернативную явную ручную release authorization; не считать environment защищённым без проверки настроек.
- [ ] Включить budget/usage monitoring и ограничить retention. Стандартные GitHub-hosted runners для публичного репозитория бесплатны по compute согласно текущей документации; private repository имеет квоты/тарифы, storage/cache, larger runners, внешние signing services и собственные GPU-машины могут создавать расходы. Не считать инфраструктуру безусловно бесплатной.

## 9. GitHub Actions — production CI/CD и DevSecOps

CI создаётся в P00, растёт вместе с реализацией и является частью Definition of Done. Здесь задан контракт workflows, а не готовый проверенный YAML: агент должен создать реальные `.yml`, сверить runner labels, action versions/full SHAs и протестировать их в фактическом репозитории. Не добавлять placeholder SHA, фиктивные jobs или несуществующие команды xtask. Все требуемые скрипты реализуются до включения соответствующего gate.

### 9.1 Общая схема

```mermaid
flowchart TD
  PR[Pull request / merge group / push main] --> Q[Format / clippy / workflow lint]
  PR --> SEC[Secrets / RustSec / license / SAST]
  PR --> UT[Unit / integration / coverage]
  Q --> B[Native build + test matrix]
  UT --> B
  SEC --> G[CI gate]
  B --> G
  G --> MAIN[Protected main]
  MAIN --> N[Nightly + extended tests]
  MAIN --> R[Manual or scheduled release candidate]
  R --> V[Version / changelog / exact commit]
  V --> M[Release build + platform test matrix]
  M --> PKG[Package / sign / notarize]
  PKG --> SM[Install / launch / uninstall smoke]
  SM --> A[SBOM / checksums / attestations]
  A --> AP[Approval + release gate]
  AP --> GH[GitHub Releases]
  GH --> UP[Signed channel manifest / updater]
```

### 9.2 Matrix платформ и runners

Примеры GitHub-hosted labels сверены с документацией на дату плана; перед реализацией проверить актуальность, тариф, architecture и disk/RAM. Native builds предпочтительны из-за SpiderMonkey/GStreamer/GPUI и OS-specific graphics. Cross-compile сам по себе не доказывает работоспособность. Минимальный CI на всех поддерживаемых архитектурах, пока ARM Windows/Linux в experimental — отдельные не блокирующие PR jobs с явным статусом.

| Matrix id | Runner-кандидат | Target | Проверки |
|---|---|---|---|
| linux-x64 | ubuntu-24.04 | x86_64-unknown-linux-gnu | core, native engine build, X11/Xvfb smoke, package |
| windows-x64 | windows-2025 | x86_64-pc-windows-msvc | core, MSVC build, native smoke, MSI/EXE |
| macos-arm64 | macos-15 | aarch64-apple-darwin | core, native build, app bundle, smoke |
| macos-x64 | macos-15-intel | x86_64-apple-darwin | core, native build, app bundle, smoke при подтверждении поддержки |
| linux-arm64 | ubuntu-24.04-arm | aarch64-unknown-linux-gnu | experimental, native build/test |
| windows-arm64 | windows-11-arm (проверить доступность) | aarch64-pc-windows-msvc | experimental, native build/test |

На старте P00 определить рабочие labels и minimum OS baselines. На Linux собирать в достаточно старом совместимом окружении для целевого glibc (runner не обязательно совпадает с build container). macOS установить `MACOSX_DEPLOYMENT_TARGET` согласно реальным требованиям движка/GPUI, Windows определить поддерживаемые SDK/MSVC. Для каждого target CI проверяет architecture самого бинарника и bundled dylib/DLL/so, чтобы не выпустить ошибочный пакет. Не помечать Windows ARM64/macOS Intel поддерживаемыми, если не подтверждены upstream и native тестирование.

GPU/desktop integration: стандартный hosted runner может быть без реального GPU, display session, Wayland compositor, audio device, camera и соответствующего driver. Xvfb/Mesa software rendering — только один отдельный тестовый путь. Для real GPU, IME, accessibility, sleep/wake, mixed DPI, WebRTC и install GUI предусмотреть локальные или изолированные доверенные self-hosted/larger runners с отдельными labels. Никогда не выполнять код произвольных fork PR на машине с signing keys, личными данными или доступом к приватной сети. Не путать отсутствие окружения с пройденным тестом. Если hardware tests обязательны для stable и нет машины — release gate блокируется, пользователь должен предоставить инфраструктуру или сузить матрицу.

### 9.3 Список workflows и обязательства

| Workflow | Trigger | Jobs / результат |
|---|---|---|
| `ci.yml` | pull_request, push main, merge_group при включении | quality, core-tests, security-pr, platform matrix (обязательные targets текущей стадии), ci-gate |
| `build-reusable.yml` | workflow_call | setup + dependencies + native build + tests + logs + artifacts, inputs target/profile/test tier; без secrets по умолчанию |
| `security.yml` | PR/push main, schedule, workflow_dispatch | RustSec, license policy, Gitleaks, SAST/CodeQL при доступности Rust support, dependency review, findings |
| `nightly.yml` | schedule (например 02:00 UTC), workflow_dispatch | build exact main commit, extended tests, unsigned или отдельно подписанный experimental nightly, artifacts/release channel |
| `compatibility.yml` | schedule, workflow_dispatch, engine update / release candidate | pinned WPT subset, local web fixtures, browser site compatibility, cross-platform reports |
| `dependency-update.yml` | schedule / workflow_dispatch | проверка новых Servo/GPUI versions, обновление через PR только при полном тестировании; не merge автоматически |
| `performance.yml` | schedule, manual, при изменениях render/engine по политике | Criterion, frame timing, startup, memory, soak; baseline comparison и artifacts |
| `release-candidate.yml` | workflow_dispatch, schedule (опционально), release PR/tag workflow по выбранному дизайну | version proposal, changelog, exact SHA, protected build/release candidate checks, staging |
| `release.yml` | авторизованный workflow_dispatch или protected release tag | verify ref and version, reuse/build exact commit, tests, package, sign, smoke, SBOM, provenance, publish after gate |

На P00 реализовать `ci.yml` с реальными существующими проверками skeleton, затем расширять. Не объявлять ещё не реализованные проверки PASS через echo. Стадии required checks вести в docs. `ci-gate` выполняется через `if: always()` и проверяет `needs.*.result`: любой failure/cancelled обязательного job или неожиданный skip приводит к failure. Для экспериментальных targets использовать отдельные workflows/явные статусы, не ослаблять обязательную matrix. `fail-fast: false` позволяет увидеть ошибки всех ОС. PR concurrency group по PR/ref с cancel-in-progress, release concurrency по каналу с запретом параллельной публикации; не отменять уже запущенные release signing/publish jobs автоматически.

### 9.4 Jobs PR CI: детально

**quality** (быстрый, Linux): checkout exact PR merge SHA/merge group SHA, Rust toolchain from `rust-toolchain.toml`, `rustfmt`, `clippy`, manifest/lock verification, `actionlint`, shell lint (shellcheck для shell scripts), markdown/docs lint при выбранных правилах. Проверить cargo metadata и допустимость features. Пример команд после создания соответствующих crates:

```sh
cargo fmt --all -- --check
cargo check --locked --workspace --all-targets
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --doc --workspace
```

Команды адаптировать к platform-dependent features и реальному workspace. Не включать `--all-features` вслепую: взаимоисключающие GPU/platform/features могут требовать отдельных matrix entries. Для чистых crates проверять поддерживаемые feature combinations; Clippy на каждом обязательном native target, чтобы видеть `cfg` code. Upstream warnings решать точечно (фикс ревизии, upstream fix), не отключать lint проекта.

**core-tests**: unit/domain, storage SQLite temporary directories, core commands/events, profile isolation, mock engine adapter; `cargo nextest run --locked ...` или `cargo test --locked ...` с явным scope. Rust doctests отдельной командой (nextest не заменяет их автоматически). Coverage через cargo-llvm-cov для собственного domain/core/storage, baseline и целевой threshold, например 80% line coverage этих crates после появления полноценного тестового набора. Security-critical branches покрывать обязательными сценариями, а не только процентом. JUnit/LCOV reports, logs и test artifacts, без личных данных. Проверить, что тесты реально исполнялись, а не 0 tests из-за feature selection.

**security-pr**: `cargo audit` по lockfile, `cargo deny check` с зафиксированной license/advisory/sources policy, Gitleaks (PR diff + scheduled full history), dependency review при доступности, workflow policy checks, SAST при реальной поддержке Rust. CodeQL настроить только по официальной документации поддерживаемых языков/метода сборки; если недоступен, выбрать и зафиксировать проверенный Rust analyzer, не имитировать CodeQL. Не выставлять blanket allowlist на vulnerabilities; исключения только документированные с severity, rationale, mitigation, owner, expiry. Critical/high exploitable issues, leaked secrets, forbidden licenses/sources и security regression — hard failure. В scheduled job проверять актуальность advisory database и уметь различать scanner infrastructure failure и отсутствие находок.

**platform-matrix**: native bootstrap → `cargo check` → clippy platform code → `cargo build --locked` → test binary / engine integration → smoke. Build/test profile на PR оптимизировать после измерений (debug может быть огромным); release builds на nightly/candidate. Если test suite engine требует специальные resource paths, bootstrap их и проверить manifest; запускать fixture server локально с timeout и гарантированным shutdown. Сохранять ldd/otool/dumpbin diagnostics при packaging failures; не зависеть от dev machine paths.

**ci-gate**: собрать явный итог всех required jobs и matrix, в summary указать OS, target, toolchain, engine commit, test counts, coverage, security status, skipped reasons. Rulesets require stable check name(s). Тест `ci-gate` с намеренно проваленной matrix job должен доказать, что PR нельзя merge. Release gate ещё строже.

### 9.5 Setup, ресурсы, кеширование

- Toolchain exact version из репозитория; bootstrap scripts per OS с проверкой versions и hashes источников. Linux native system deps (pkg-config, compilers, GL/EGL, X11/Wayland, font/audio/SSL/GStreamer и др.) брать из актуального Servo Book/GPUI README и подтвердить сборкой. Windows: MSVC, SDK, Python/native build tools, GStreamer SDK/runtime и дополнительные deps из pinned upstream. macOS: Xcode/SDK, native deps и media resources. Не обещать точный список до P00.
- Cargo registry/git cache и sccache при наличии эффекта; cache keys учитывают OS, architecture, toolchain, target, profile, engine/GPUI commit, Cargo.lock и relevant features. Не переиспользовать PR-generated executable caches в signing/release; не кешировать keys, profiles, secrets. Сначала измерить disk usage; Servo/SpiderMonkey могут не помещаться в стандартный runner. Не кешировать весь `target/` без измерения; сохранять selective objects, registry, build logs, sccache. Удалять только безопасные temporary directories, контролировать retention/timeouts.
- CPU/RAM/disk monitoring и ограничение `CARGO_BUILD_JOBS` если OOM; release build LTO/strip/codegen-units выбирать после benchmark, не автоматически максимальный LTO. При нехватке runner ресурсов описать варианты: approved larger runner, dedicated ephemeral self-hosted, upstream prebuilt artifacts с проверкой происхождения (если поддерживается), оптимизация build. Не скрывать невозможность сборки.
- `xtask` — общие команды `doctor`, `bootstrap`, `check`, `test`, `smoke`, `package`, `verify-package`, `manifest` (реализовывать по мере необходимости). `cargo xtask` alias добавить только после реализации; одинаковые локальные и CI команды. Параметры `--target`, `--profile`, `--out-dir`, `--test-tier` валидировать. Документировать точные команды PowerShell/Bash.
- Artifacts: PR logs/JUnit/coverage/screenshots (например 7–14 дней), nightly binaries (например 14–30 дней), production release assets долговременно. Установить реальные retention values по repo policy. Названия содержат version/commit/target; checksum, build metadata, engine revision. Не публиковать пользовательские crash dumps.

### 9.6 Безопасность Actions

- Default `permissions: contents: read`, `persist-credentials: false` для checkout в jobs без записи. Job-level минимальные permissions: `contents: write` только publish, `id-token: write`/`attestations: write` только trusted attest job, `security-events: write` только нужному scanner. Не использовать `write-all`.
- Все внешние `uses:` фиксировать на проверенный полный SHA с комментарием версии; Dependabot обновляет через review. Не использовать mutable tags для production. Проверять composite/reusable workflows и transitive actions. GitHub policy с SHA pinning включить при доступности.
- Fork PR: событие `pull_request`, read-only token, без production secrets и доступа к trusted runners. Не использовать `pull_request_target` для checkout/исполнения непроверенного PR-кода. Не передавать PR title/body/branch или issue text напрямую в shell interpolation — передать через env и безопасно обработать.
- Signing/release: только protected ref/approved environment, ephemeral runner, checkout/verify expected exact SHA, trusted scripts, artifact digest checks, no untrusted caches/artifacts. Проверить source workflow run, commit, matrix completeness и attestation. Не запускать произвольные артефакты из `workflow_run` с повышенными правами.
- Секреты (имена примерные, значения никогда в git): `WINDOWS_SIGNING_*` или OIDC cloud signer, `APPLE_CERTIFICATE`, `APPLE_CERTIFICATE_PASSWORD`, `APPLE_NOTARY_*`, `UPDATE_SIGNING_*` или отдельный signing service. Предпочтение короткоживущим OIDC credentials. Временный keychain/сертификаты удалять всегда. Не выводить секреты в logs/artifacts. Публичный updater verification key допускается в исходниках, приватный — нет.
- Release provenance: SHA256, SBOM CycloneDX/SPDX, GitHub artifact attestations при доступности (проверить возможности плана, тип репозитория и актуальные action names), подпись update manifest. При недоступной attestation — документированный независимый механизм signing/provenance, а не фиктивный success. Проверять provenance перед публикацией. Отдельно OS code signing и updater signature — не взаимозаменяемы.
- Validate `actionlint` и security policy на каждый PR. Workflow changes требуют review владельца/назначенного codeowner. Проверки бюджета, timeout, cache trust и secrets — часть security review.

### 9.7 Выпуск релизов: по кнопке, по времени и hotfix

Не публиковать stable после каждого merge. Версионирование SemVer, один источник версии (workspace package metadata или отдельный строго проверяемый release manifest). Версия binary metadata, Cargo packages, installer, release tag и update manifest совпадает. Lockfile обновляется и проверяется при version bump. Conventional Commits/PR labels — вход для предложения версии, а не магическое понимание смысла правок:

- `fix` → patch, `feat` → minor, breaking → major с учётом выбранной политики `0.x`; `docs/chore/ci/test` сами по себе не требуют пользовательского релиза. Перемещение кнопки — patch, если это улучшение существующего UI, либо minor если фактически добавлена существенная новая возможность. Владелец подтверждает спорный bump.
- Накопление: изменения с предыдущего опубликованного stable тега до выбранного SHA анализируются вместе, максимальная категория определяет предлагаемую версию. Не присваивать разные версии отдельным merge commits без релиза.
- Режим **manual**: `workflow_dispatch` с каналом (`beta`/`stable`), bump (`auto`, `patch`, `minor`, `major`), ожидаемым SHA и dry-run/plan; valid allowlist и version monotonicity. Создать release PR с version/changelog, merge в protected main после CI, зафиксировать точный SHA. Авторизованный workflow создаёт protected tag или использует уже созданный trusted tag. Схема должна быть единой и идемпотентной.
- Режим **scheduled**: например weekly cron в UTC, выключен до готовности релизного процесса. Проверить новые user-facing commits, предложить release PR/candidate; если изменений нет — no release. Nightly ежедневно может собирать main без изменения stable SemVer, с отдельным build ID/commit. Stable auto-publication только если владелец явно включил и все gates/approval policy выполнены. GitHub schedule может задержаться; это не точный таймер. Не создавать повторный tag/release на rerun.
- Режим **hotfix**: `hotfix/*` от предыдущего stable тега, минимальный fix, patch version, обязательные security/CI/matrix/release gates, ускоренный review вместо отключения тестов. Если main содержит накопленные features, не выпускать их случайно. После релиза перенести исправление в main и разрешить конфликт версий.
- Каналы: `nightly` (experimental), `beta` (prerelease, например `0.5.0-beta.1`), `stable`. User opt-in для prerelease; stable updater никогда не устанавливает nightly/beta автоматически. При переходе channel проверить совместимость схем профиля и policy downgrade.
- GitHub Releases: draft → upload all required signed assets → verify checksums, attestation, package smoke, exact target set → publish. Если хоть одна обязательная платформа отсутствует, stable draft не публикуется. Не заменять опубликованные assets тем же номером версии; выпустить новый patch. Concurrent release locks, preexisting tags/version checks. Immutable releases при доступности и соответствии процессу.

Важно: push/tag, созданный стандартным `GITHUB_TOKEN`, обычно не запускает новые workflows по обычному событию. Поэтому не строить release pipeline на неподтверждённой цепочке «бот создал тег → tag workflow сам запустился». Использовать единый trusted workflow с `workflow_call`/`workflow_dispatch` или отдельно авторизованное событие через подходящий GitHub App с минимальными правами; протестировать реальный сценарий и отсутствие бесконечных циклов.

### 9.8 Packaging и подпись

| Платформа | Требования |
|---|---|
| Windows | MSVC native release, ресурсы Servo, DLL/media runtime, MSI/EXE (WiX/NSIS или выбранный tool), version metadata, Authenticode + timestamp, installer/uninstaller, start menu и HTTP(S) association с согласием пользователя |
| Linux | AppImage/tar.gz, `.desktop`, icons, resources, проверка `ldd`, glibc baseline, dependency bundle policy, Wayland/X11, update strategy; DEB/RPM/Flatpak/AUR после отдельного теста. Проверить лицензии распространяемых libraries |
| macOS | APP bundle с Info.plist, resources, dylib/rpath, соответствующий arch; подписать nested executables/libraries, Hardened Runtime с минимально необходимыми и обоснованными entitlements, notarization + staple, DMG, `codesign`/`spctl` verification |

После упаковки запускать именно распакованный/установленный артефакт в чистом окружении, а не dev binary. Проверить открытие локальной страницы, JS/CSS, resize, загрузку ресурсов, профиль, запуск второго экземпляра, uninstall/update preservation; на release обязательна проверка подписей. Для системных signing/notarization нужны учётные данные/сертификаты владельца, возможно платные; отсутствие credentials — блокер stable, не повод выпускать unsigned stable. Nightly unsigned допускается только с явной маркировкой и без рекомендаций отключать системную защиту.

Release assets naming convention: `browser-<version>-<target>.<ext>`, `SHA256SUMS`, `sbom-<target>.json`, `release-manifest.json`, `release-notes`, provenance/signatures. Manifest подписывается после получения окончательных подписанных файлов; hash от финального артефакта, не от промежуточного unsigned binary.

### 9.9 Автообновление

GitHub Releases — источник версионированных пакетов; updater получает channel manifest через HTTPS по доверенному endpoint (на первом этапе GitHub Releases или статический официальный URL). Не доверять произвольным `latest` URLs/metadata без проверки подписи. Manifest содержит schema_version, channel, version, build/commit, target, asset URL, size, SHA256, min OS, release notes, key id, срок действия/политику freshness; подпись покрывает все поля. Предпочесть проверенный update framework (TUF-подобная модель или библиотека с доказанной схемой) вместо самодельной криптографии; учесть replay/downgrade/freeze, key rotation/revocation и compromise recovery. Публичные root keys встроены, offline root/online signing roles по threat model. Не хранить секреты подписи в клиенте.

Flow: check → verify metadata signature/freshness/channel/target/version → download to temp с size limits → verify hash + signature/OS trust → staging → пользовательское согласие/auto-update preference → atomic install / helper при закрытии → restart → health check → rollback при безопасной возможности. На Windows отдельный trusted updater helper/installer, Linux package manager для системных пакетов (не переписывать DEB/RPM/AUR установку произвольно), macOS корректная замена APP с проверкой подписи. Rollback не должен запускать неподписанный/известно уязвимый бинарник и не должен повреждать профиль после migration: backup/forward compatibility, explicit policy. Обрабатывать offline, cancel, interrupted download, disk full, неверную подпись, stale manifest, wrong target, version mismatch. Уведомлять о critical security updates; не принуждать к неподтверждённой сборке. Безопасный updater — отдельный release gate.

## 10. Стратегия тестирования

Тесты начинаются в P00, добавляются одновременно с каждой задачей. Не полагаться на ручное открытие одного сайта. Использовать детерминированные локальные HTTP/HTTPS fixtures, контролируемые тестовые сертификаты и origins/ports; запрет insecure prefs в production. Внешние реальные сайты — compatibility smoke с отдельным статусом, не основной источник детерминированного PR gate. Не использовать настоящие аккаунты/персональные данные в CI.

| Уровень | Что проверяем | Где |
|---|---|---|
| Unit | URL parsing, domain invariants, reducer, tab ordering, permissions, manifest validation | каждый PR, все applicable targets |
| Property-based | случайные sequences create/move/close/restore, folder acyclicity, split tree, IPC codecs | PR / extended nightly |
| Integration | SQLite migrations, crash restore, downloads, engine adapter, lifecycle, localhost web server | PR native matrix |
| GPUI component | focus, keyboard actions, tab tree, dialogs, theme state, pointer/resize | GPUI test-support API выбранной ревизии |
| Engine integration | настоящие HTML/CSS/JS, DOM changes, title/redirect events, resize, multiple WebViews | PR smoke, nightly full |
| E2E UI | пользовательские сценарии через реальное окно/OS automation или test-only harness | native runners; Xvfb для X11 smoke, hardware отдельно |
| Visual regression | стабильные fixtures, размеры, темы, DPI, clipping, split layout | platform-specific snapshots, controlled fonts/tolerance |
| Web standards | pinned Web Platform Tests subset, Servo upstream regression tests | nightly, engine update, candidate |
| Security | origin/profile isolation, TLS invalid cert, malformed IPC, traversal, private persistence, updater tamper | PR subset, nightly full, release hard gate |
| Fuzz | URL/IPC/manifest/import parsers и critical state transitions | scheduled, corpus retention |
| Performance | Criterion, startup, switching tabs, frame pacing, memory pressure | scheduled, controlled runner release |
| Packaging | install, runtime libraries/resources, launch, upgrade, uninstall, signature | nightly subset, release all supported targets |
| Soak/crash | 1–8h navigation, engine process crash/restart, repeated create/destroy, memory leaks | nightly/weekly, release |

### 10.1 Обязательные конкретные тест-кейсы

- `TAB-01` создание 100 metadata-only tabs, активируется одна, нет 100 WebView; `TAB-02` close active корректно выбирает MRU/fallback; `TAB-03` delayed engine event после close не возрождает вкладку; `TAB-04` restore recently closed, state после restart; `TAB-05` reorder folder, move workspace, запрет циклов.
- `WORK-01` essentials доступны в workspaces одного профиля и не утекли в другой; `WORK-02` switch workspace сохраняет активную вкладку и pane layout; `WORK-03` удаление workspace с содержимым без silent data loss.
- `NAV-01` URL/search distinction, Unicode, encoded input, invalid URL; `NAV-02` redirects/title/history; `NAV-03` back/forward/reload/stop; `NAV-04` target=_blank/new view and popup denial; `NAV-05` local page with JS DOM mutation, CSS styles, forms, iframe.
- `RENDER-01` first nonempty frame; `RENDER-02` mouse/keyboard/scroll reaches content; `RENDER-03` resize, clipping and fractional DPI; `RENDER-04` two distinct views independently focus/scroll; `RENDER-05` GPU/context reset recovery or explicit error; `RENDER-06` no unbounded pending frames, background render stopped where possible.
- `UI-01` Ctrl/Cmd+L/T/W, Escape, tab search; `UI-02` keyboard-only navigation, focus ring, screen-reader labels; `UI-03` light/dark/reduced motion; `UI-04` compact sidebar, drag/drop, width constraints; `UI-05` Glance close/promote and Split close/resize.
- `STORE-01` migration from previous schema, rollback on failure; `STORE-02` atomic session snapshot under simulated crash; `STORE-03` locked DB/busy/disk full handled; `STORE-04` profile separation and private session no persistent browser/engine artifacts; `STORE-05` corrupted DB recovery with clear diagnostics, no silent overwrite.
- `SEC-01` invalid HTTPS cert blocked; `SEC-02` cross-origin access denied per standards; `SEC-03` renderer cannot read arbitrary files or invoke privileged IPC; `SEC-04` invalid/oversized IPC message rejected; `SEC-05` sandbox restrictions verified from content process on each stable OS; `SEC-06` permissions origin-bound, default deny, revoke; `SEC-07` private mode no history/favicons/logged URLs; `SEC-08` malicious download filename/traversal; `SEC-09` ordinary site cannot impersonate trusted permission UI or access privileged internal actions.
- `UPD-01` correct signed manifest accepted; `UPD-02` modified manifest or asset rejected; `UPD-03` stale/replayed/downgrade/wrong arch/channel rejected by policy; `UPD-04` interruption/cancel/disk full; `UPD-05` failed install recovery and profile preserved; `UPD-06` key rotation/revocation test with test-only keys; `UPD-07` installed vN upgrades to signed vN+1 on all required targets.
- `PKG-01` clean system install/launch without checkout; `PKG-02` all resources/media libs present; `PKG-03` version/arch/signature/provenance match; `PKG-04` uninstall does not delete profile unless explicit; `PKG-05` default browser/external URL handling verified.

### 10.2 Fixtures, automation and reporting

`tests/fixtures/web/`: static HTML, JS events, slow response, redirects, download, popup, iframe cross-origin, CSS animation, canvas, storage, media (licensed/open test samples), malicious-looking filename and TLS failure tests. Test-only local servers bind to loopback with ephemeral ports, clean temp dirs, bounded waits on actual state instead of arbitrary sleeps. Never enable privileged test hooks in release; compile-time feature and verify absence in package.

GPUI UI tests use actual supported test context/macros (verify API), OS automation where needed. Playwright/Selenium/CDP cannot be assumed to support Servo: if WebDriver protocol is available and suitable, verify and use; otherwise implement a narrow test harness and OS UI automation, not a production remote-control backdoor. Visual comparisons tolerate platform font/render differences and use separate golden per environment. No blanket snapshots of unstable dynamic sites.

WPT: pin upstream commit and test subset; record pass/fail/timeout/skip and compare against Servo baseline for same revision, do not claim 100% compatibility. New regressions require issue/triage; security-relevant regressions block release. Real sites matrix (examples: Wikipedia, GitHub public page, Rust docs, search engine, a modern SPA, open video/audio page) records tested URL, revision, OS, core flow, failure symptoms and known issues. Login/DRM and sensitive scenarios only with controlled test accounts outside untrusted PR; no scraping personal data or making external network a required PR dependency.

Flaky tests: collect first failure, logs, screenshot; at most documented retry for diagnostics, do not turn recurrent failure into PASS. Quarantine requires issue/owner/expiry and cannot remove critical release coverage. Coverage reports count own code separately from upstream. Performance baselines per OS/hardware; only reproducible regressions above agreed thresholds are hard gates. Nightly failures create visible issue/alert for owner (if configured and authorized) and block promotion until resolved.

## 11. Roadmap: последовательность реализации для AI-агента

Выполнять по ID. Каждый подпункт — самостоятельная небольшая задача; при необходимости разбить на `Pxx.y.a`, не теряя исходный критерий. Безопасность, тесты, документация и CI не откладываются до конца. В таблице зависимостей «Pxx» означает выполненные применимые критерии предыдущего этапа, а не только наличие файлов. Независимые части можно вести параллельно, если нет конфликтов.

| Этап | Зависимости | Milestone / результат |
|---|---|---|
| P00 | — | Репозиторий, toolchain, upstream build, CI baseline |
| P01 | P00 | Интерактивный GPUI + Servo POC |
| P02 | P01 | Render bridge, multi-view, platform validation |
| P03 | P01–P02 (core может раньше) | Browser core + базовая навигация |
| P04 | P03 | Native UI + вертикальные вкладки |
| P05 | P03–P04 | Persistent profiles, history, bookmarks, sessions |
| P06 | P02, P04–P05 | Zen-style workspaces, folders, split, glance |
| P07 | P03–P05 | Полноценные browser services и OS integration |
| P08 | P01–P07 | Production isolation/security verification |
| P09 | P02–P08 | Performance, compatibility, hardening |
| P10 | P00–P09 | Packaging, updater, production release CI |
| P11 | P10 | Public beta → stable при выполнении gates |
| P12 | P11 | Расширения и долгосрочное развитие |

### P00 — Bootstrap / архитектурное исследование

**Цель:** воспроизводимый workspace и подтверждённая совместимость зависимостей, не начинать с красивого UI.

- [x] **P00.1** Инвентаризировать репозиторий. Если пуст — создать минимальный Cargo workspace с `apps/desktop`, одним pure Rust crate для domain smoke и root configs; README, AGENTS.md (короткие постоянные правила + ссылка на plan.md), docs/status.md. Инициализировать git только если отсутствует. Не добавлять пустые crates будущих фаз.
- [x] **P00.2** Изучить актуальные Servo Book, embedding examples, source, GPUI docs/README и native build instructions. Выбрать совместимые exact revisions + Rust toolchain, зафиксировать Cargo.lock, ADR-001, dependency matrix. Проверить license notices. Вести список native dependencies/OS.
- [x] **P00.3** Собрать upstream Servo/servoshell отдельно, запустить на локальном fixture. Собрать минимальное GPUI окно отдельно. Повторить на обязательных targets или записать реальный blocker. При отсутствии машины — CI native build как минимум, hardware check остаётся NOT RUN.
- [x] **P00.4** Проверить Cargo dependency graph совместного приложения: native library conflicts, feature flags, toolchain, resource paths, disk/RAM; создать минимальное приложение, связывающее реальные зависимости. Не переходить к feature-разработке при несовместимых версиях.
  - Проверено: GPUI запускает отдельный Servo host. Два графа Cargo устранили конфликт нативных библиотек. Измерения Windows — в [журнале](status.md).
- [x] **P00.5** Создать threat model v0 и ADR-002 engine ownership/event loop/process topology; выяснить фактическую доступность sandbox и API isolation для каждой ОС. Отдельно отметить разницу локального POC и production.
  - Threat model и ADR сверены с текущими pipe/API в Aether и исходником Servo 0.9.0. В upstream sandbox profile/multiprocess path есть для Linux x64 и macOS; Windows path не поддерживает Servo sandbox. Aether не включает sandbox ни на одной ОС; runtime enforcement остаётся NOT RUN и относится к P08.
- [ ] **P00.6** Создать CI `ci.yml`: format, clippy, unit test, actionlint, matrix native baseline, stable ci-gate. Добавить security baseline, Gitleaks/deny/audit с проверенной политикой. Скрипты/xtask bootstrap для ОС по фактическим командам. Проверить failed job и gate. Подготовить инструкции владельцу для GitHub remote/rulesets/secrets; не создавать remote без разрешения.
  - CI и failure probe подтверждены [run #49222593892](https://github.com/VoltCoreLabs/Aether/actions/runs/49222593892). Подготовлены [bootstrap инструкции](development-setup.md) и [чеклист владельца](ci-owner-setup.md); read-only audit показал, что `main` пока не защищён. Осталось включение required check `ci-gate` владельцем и проверка фактической блокировки.
- [ ] **P00.7** Зафиксировать platform matrix, minimum OS/runtime и критерии обязательных/experimental targets. Создать GitHub issues/milestones при наличии разрешения, либо локальный backlog в status.md.
  - Матрица обновлена по Actions run 49153573940 (все четыре native targets PASS) и локальным Windows/Linux отчётам. Минимальные версии ОС/runtime, аппаратная графика и sandbox ещё не проверены; список оставшихся проверок — в status.md и platform-support.md.

**Критерий:** чистый checkout воспроизводимо собирает минимальное приложение; pinned revisions; upstream samples запущены/ограничения явно задокументированы; CI с настоящим тестом и корректным failure gate; нет фиктивных результатов. Если CI remote ещё отсутствует, статус соответствующей части BLOCKED до первого реального run.

### P01 — Servo embedding proof of concept (G1)

- [x] **P01.1** Создать `browser-engine` и `engine-servo` только с необходимыми API. Минимальный embedder на pinned libservo, один WebView, локальный HTTP fixture с CSS/JS/form. Собрать lifecycle create/load/close/shutdown.
  - Проверено в [#10](https://github.com/VoltCoreLabs/Aether/pull/10): HTTP, CSS, JS, форма, кадр и завершение Servo.
- [x] **P01.2** Интегрировать waker, правильный поток и event scheduling с GPUI. Тест без busy-loop и deadlock при close. Реализовать basic title/URL/load/error events.
  - Проверены сигнальное пробуждение Servo, события URL/title/load, обработка кадра и остановка host. `window_smoke` закрывает окно из next-frame callback, получает `on_window_closed` и выходит через event loop.
- [x] **P01.3** Создать `render-bridge` с диагностическим CPU path и GPUI custom WebContent element. Показывать реальные изменяющиеся кадры, не статический screenshot.
  - Проверено: два разных кадра Servo, в видимом окне Windows получены повторные WebContent presented. Поток пока 320×180.
  - Root `cargo run` по умолчанию выбирает desktop, собирает engine-host отдельным workspace и показывает локальную стартовую страницу Servo. Для удалённых сайтов остаются отдельные security blockers G3.
- [x] **P01.4** Input router: mouse move/down/up, scroll, keyboard, text, focus, cursor. Тест local link click, text input, scroll/JS mutation. Координаты и scale factor.
  - Проверено в настоящем Servo WebView синтетическим integration example и физическим wheel вводом в GPUI окне. Исправлена инверсия знака scroll delta; fixture больше не вызывает конкурирующий ручной scrollBy.
  - Servo cursor events передаются в GPUI CursorStyle; GPUI focus/blur преобразуются в команды Servo. Link click, text input, scroll/JS mutation и scale проверены в настоящем WebView через тестовый канал. Осталось проверить физический ввод в окне GPUI.
- [x] **P01.5** Resize/repaint, окно, basic HiDPI, clean shutdown и no dangling callbacks. Тест многократного open/close.
  - Локально на Linux x86_64 проверена связка GPUI → Servo: кадр изменился с 320×180 на размер WebContent 627×731; отдельный smoke передал масштабы 1×, 2× и 1.5× в трёх циклах open/close. Servo host вернул кадры 640×360 и 320×180 по командам изменения размера.
- [x] **P01.6** Добавить native CI engine smoke и fixture server, артефакты логов/screenshots, проверку package resources на уровне dev build. Записать воспроизводимый demo и ограничения.
  - Проверено в [Actions run 49223557992](https://github.com/VoltCoreLabs/Aether/actions/runs/49223557992): staged fixture без дерева исходников, локальная страница, два разных PNG, чистое завершение; артефакт с engine.log и PNG сохранён. Demo и ограничения записаны в README.
  - В [#16](https://github.com/VoltCoreLabs/Aether/pull/16) локально проверены два PNG и запуск вне дерева исходников. Осталось проверить артефакты Linux CI и слияние.

**Критерий G1:** окно GPUI показывает живой локальный сайт через Servo, навигация/клики/прокрутка/ввод/resize работают, процесс завершается чисто; smoke автоматизирован. Внешний browsing не считается безопасным до G3.

### P02 — GPU/render integration (G2)

- [x] **P02.1** Измерить CPU readback: 720p/1080p/QHD, frame time, copy bandwidth, CPU usage и синтетическую задержку до CPU-кадра на 720p; задокументировать reference machines и baseline.
  - Windows x64: [опорный замер CPU-пути](readback.md) для трёх размеров. Linux x86_64: воспроизводимая проверка синтетической задержки до CPU-кадра в 720p. Загрузка GPU для `SoftwareRenderingContext` неприменима; загрузка аппаратного GPU и задержка до показа кадра измеряются в P02.3.
- [x] **P02.2** Исследовать внешние textures/surfaces GPUI для каждого backend (upstream API/небольшой fork), выбрать реалистичную стратегию, ADR-003 с alternatives, limitations и PoC.
  - GPUI 0.3.0 API проверен для D3D11, WGPU и Apple. Выбран узкий backend-specific fork renderer; CPU-путь остаётся baseline. Windows DXGI PoC подтверждает только межпроцессный транспорт, не интеграцию Servo→GPUI. Детали и ограничения — в [ADR-003](architecture/ADR-003.md). Реальный GPUI import входит в P02.3.
- [ ] **P02.3** Реализовать/проверить GPU bridge на reference Linux или Windows (выбрать по фактическому окружению; default Linux x64 при равных условиях), synchronization, frame ownership, resize и resource cleanup. Сравнить с CPU baseline, измерить загрузку GPU и задержку до показа кадра.
  - Windows: AETHER_GPU=1 включает внеэкранный GL-контекст Servo. Проверено на RTX 5070. Прямой импорт текстур в GPUI и восстановление устройства остаются открыты.
- [ ] **P02.4** Реализовать соответствующие адаптеры остальных обязательных ОС, включая macOS; проверять native GPU. Если нет low-copy пути — измерить fallback, ограничить его и задокументировать; не утверждать zero-copy.
  - В CPU-пути исключена промежуточная копия RGBA (14 745 600 байт на QHD-кадр). cargo test --locked --example fixture проверяет формат и границы, evidence.py получил два разных кадра. Это не GPU zero-copy.
- [ ] **P02.5** Multi-WebView: две/четыре поверхности, правильные boundaries/focus, inactive views не рендерятся без нужды. Handle context loss/resize, HiDPI, fullscreen, monitor switch, clip, overlays.
  - В apps/engine-host команда cargo run --locked -p engine-servo --example multi_view проверила шесть активаций в группах из двух и четырёх WebView: фокус только у активного, цвет центрального пикселя соответствует странице. Добавлен запуск на Linux CI, actionlint прошёл. Потеря контекста и смена монитора не проверены.
- [ ] **P02.6** Render stress/soak и CI test tiers. Создать documented hardware check procedure, performance report и architecture review. Зафиксировать go/no-go для GPUI + Servo на каждой ОС.
  - Проверены 30 циклов открытия, изменения размера и закрытия Servo на Windows. Для длительного прогона: resize --cycles N (1–1000), по умолчанию 3.

P02.3: [аппаратный тест обмена текстурами](../tools/gpu-probe/README.md) прошёл на Windows. В браузере сохраняется CPU-передача.

**Критерий G2:** стабильный интерактивный render path на обязательных платформах, измеренные бюджеты и известные ограничения; split из двух живых страниц, no unbounded frame queue. Если G2 не выполнен, не вкладывать месяцы в production UI поверх непроверенной интеграции.

**Проверка P02.6:** CI сравнивает пиксели двух кадров одного размера. При resize отсчёт начинается заново; дубли не считаются анимацией.

### P03 — Browser Core и навигация

- [x] **P03.1** Domain IDs и модели Tab/Profile/Workspace/Window; invariants, reducer, command/event contract, typed errors. Unit/property tests.
  - Модели и reducer проверены на replay, MRU, изоляцию окон/профилей, границы ID и атомарность ошибочных команд; результаты в `docs/status.md`.
- [ ] **P03.2** Engine registry, TabId ↔ engine view mapping, generation, navigation ID, pending requests, ownership. Mock adapter только в test build; настоящий Servo integration tests.
  - Реестр TabId ↔ ViewId проверяет владельца и поколение. cargo test --locked -p browser-domain подтвердил отклонение повторных, устаревших и отменённых ответов. В GPUI каждый пакет выделенного потока AE01 сверяется с привязкой и поколением процесса. Штатный EOF настоящего Servo проверен через `toolbar_smoke --disconnect-after-frame`; идентификаторы навигаций в IPC и перезапуск остаются открытыми.
- [ ] **P03.3** Create/activate/close/duplicate tabs, MRU, close fallback, recently closed. Race tests: close during load, stale callbacks, engine crash.
  - RestoreClosedTab восстановлена в исходном окне с прежним ID. GPUI close/restore скрывает и показывает тот же Servo WebView, сохраняя DOM; полноценные несколько активных вкладок, duplicate page и race handling остаются открытыми.
  - В модели реализованы CloseTab, возврат к последней активной вкладке и история 20 закрытых ID на окно. Проверены повтор событий и изоляция окон. Дублирование страниц и интеграция с Servo остаются открыты.
- [ ] **P03.4** Omnibox parsing, search engine URL encoding, back/forward/reload/stop, title, loading, favicon (подтвердить API), redirects, error page, zoom. TLS/security indicator из trusted engine information; no fabricated lock.
  - Три теста omnibox проверяют URL, IDN, IPv6, кодирование поиска и отклонение специальных схем. В GPUI добавлена адресная строка, локальный переход через Servo и title/loading events; удалённый main-frame запрещён, search остаётся отключён до G3. Это частичный прогресс, критерий P03.4 остаётся открытым.
  - Назад/вперёд/обновить подключены через Servo и IPC; UI-кнопки и Alt+стрелки, Ctrl/⌘+R, F5 проверяются отдельно. Omnibox и оставшиеся пункты пока не завершены.
- [ ] **P03.5** New-window/target=_blank/popups, window manager baseline, focus handling. Policies default deny where unsupported. Local fixtures for navigation.
- [ ] **P03.6** Integration CI на всех подтверждённых обязательных ОС, API docs и lifecycle tests. Shutdown closes engine and workers, no profile data race.

**Критерий:** минимальный многовкладочный браузер с настоящими страницами, предсказуемыми командами и обработкой ошибок; core покрыт тестами.

### P04 — GPUI design system и вертикальный sidebar

- [ ] **P04.1** Theme tokens, system/light/dark, типографика и иконки Phosphor, accessibility defaults, reduced motion. UI component tests.
- [ ] **P04.2** Main window layout: native controls, navigation, URL bar, web content, sidebar resizing, no overlap with web input.
  - build.rs создаёт ICO из исходного PNG. В EXE проверены RT_ICON, RT_GROUP_ICON и семь размеров 16–256, Windows извлекла значок 32×32. Добавлена проверка в CI.
- [ ] **P04.3** Vertical normal tabs, close/activate/new, favicon/loading/audio/unloaded/crash state, context menu, keyboard focus. Virtualize long tab list при необходимости.
- [ ] **P04.4** Pinned и Essentials (профильный scope), reorder, keyboard/tooltip. Invariants tests, без смешивания profile isolation и workspace.
- [ ] **P04.5** Omnibox UI, command palette, keyboard shortcuts, recently closed, settings shell, new tab и error screens. Только реальные функции; неподдерживаемые — ясно disabled/hidden с пояснением.
- [ ] **P04.6** Polish: transitions, scroll behavior, compact rail prototype, visual snapshots light/dark, DPI, keyboard/accessibility smoke. Реальный GPU profiling, не ухудшать scrolling.

**Критерий:** красивый рабочий Zen-style sidebar и native интерфейс; пользователь может управлять живыми вкладками без обращения к тестовым hooks.

### P05 — Storage, профили, сессии

- [ ] **P05.1** Platform paths, profile registry, profile lock, SQLite worker, migration framework, typed repos и fixtures.
- [ ] **P05.2** Persist tabs/windows/order/settings; atomic session snapshot, lazy session restore, recently closed; crash simulation. Не хранить WebView handles.
- [ ] **P05.3** History committed events, search, delete, GPUI page; bookmarks folders/import/export; tests for duplicate and invalid input.
- [ ] **P05.4** Profiles, switching/new windows; проверка разделения engine storage/cookies/cache с двумя локальными origins. Если upstream API недостаточен, отдельный instance/process по ADR.
- [ ] **P05.5** Private session: ephemeral data, no persistent history/logs/favicons/snapshots; cleanup and isolation tests. No real data before security gate.
- [ ] **P05.6** Migrations from old versions, backup/restore, disk full/busy/corruption tests, UI error handling; document storage schema and privacy policy.

**Критерий:** после рестарта сохраняются обычные данные и сессия; изоляция профилей и отсутствие заявленных persistent traces private mode подтверждены тестами.

### P06 — Zen-like advanced tabs

- [ ] **P06.1** Workspaces (create, rename, delete, switch, ordering, themes), workspace-specific active tab/last state, Essentials global per profile.
- [ ] **P06.2** Tab folders/tree, collapse, reorder/move, context menus, nested structure, no cycles/orphans. Persistence migration and property tests.
- [ ] **P06.3** Drag-and-drop between tabs/folders/workspaces/windows, preview/autoscroll, multi-select, keyboard equivalent, cross-profile policy.
- [ ] **P06.4** Compact Mode / sidebar auto-hide/rail, floating address bar, configurable side/width, focus and accessibility.
- [ ] **P06.5** Split pane tree, two panes first then grid/recursive split, resize, independent WebViews/focus, persist layout, close/unsplit/swap, tests.
- [ ] **P06.6** Glance temporary webview, popup policy, close/promote/open, Escape, overlay input routing, no lingering view/resources.
- [ ] **P06.7** Tab search/MRU, hover preview, multi-window state sync, workspace themes, UX polish and end-to-end scenarios.

**Критерий:** workspaces, folders, Essentials, split и compact работают с реальными WebViews и восстанавливаются после restart; переключения не инициируют ненужную перезагрузку.

### P07 — Browser services и OS integration

- [ ] **P07.1** Downloads/upload, file picker, safe path and filenames, progress/cancel/resume where supported, download page.
- [ ] **P07.2** Permissions UI and store, origin binding, allow once/deny/revoke, popup/external protocols, JavaScript dialogs, fullscreen.
- [ ] **P07.3** Clipboard, select/copy/paste, IME composition, context menus, find-in-page, keyboard/trackpad, accessibility bridge to actual web content. Verify upstream capabilities and document gaps.
- [ ] **P07.4** Audio/video backend, media controls, mute/indicator, codecs, fullscreen, hardware decode and WebRTC capability checks. No unlicensed distribution.
- [ ] **P07.5** Search settings, site data controls, privacy settings, content blocking spike and tests if engine supports interception.
- [ ] **P07.6** OS default browser/external URL registration, notifications, app data paths, multi-instance behavior, file associations and user consent.
- [ ] **P07.7** DevTools support in bounds of Servo capabilities, diagnostics page and local crash reporting; complete settings UX, user-facing compatibility/errors.

**Критерий:** поддерживаемые everyday browsing flows проходят integration/E2E tests; неподдерживаемые web capabilities перечислены и не имитируются.

### P08 — Изоляция, security verification (G3)

**Задачи проектирования этой фазы начинаются ещё в P00.** Не ждать P08 для исправления выявленной уязвимости.

- [ ] **P08.1** Актуализировать threat model и actual process graph per OS. Проверить штатные Servo multiprocess/sandbox capabilities. ADR-004: production engine host/IPC/sandbox topology, isolation boundaries, tradeoffs.
- [ ] **P08.2** Реализовать нужный engine transport/host, validated versioned IPC, endpoint permissions, resource limits, cancellation/crash detection, restart behavior. Не запускать web content с полномочиями chrome.
- [ ] **P08.3** Проверить и при необходимости реализовать platform-specific sandbox; тесты от лица content process для запрещённых файлов/процессов/IPC. Проверить site isolation, origin policy и profile separation. Если критическая изоляция недостижима на платформе — BLOCKED и upstream work, не downgrade требований.
- [ ] **P08.4** Проверить TLS, redirects, mixed content, internal page boundaries, permissions, downloads, private mode, logs/secret redaction. Tests SEC-01..09.
- [ ] **P08.5** Fuzz harnesses IPC/manifest/import; security CI, dependency and license review, external advisory process; audit all local unsafe/FFI and authentication boundaries.
- [ ] **P08.6** Независимый security review перед public stable (владелец/квалифицированный reviewer), fix critical issues, документированные residual risks и disclosure policy.

**Критерий G3:** все обязательные OS-specific security tests passed, известные критические блокеры закрыты, review зафиксирован. Без G3 только явно экспериментальные сборки; не заявлять безопасный daily driver.

### P09 — Performance, compatibility и reliability

- [ ] **P09.1** Lazy session loading, tab visibility, suspend/unload policies и LRU; memory pressure, exclusions for audio/forms/download, metadata-only tabs. Проверить 100 вкладок, отсутствие unbounded queues.
- [ ] **P09.2** Profile GPU/render scheduling, startup, switching, SQLite I/O, animations; optimize measured hotspots, not speculative rewrites. Establish target budgets from reference machines.
- [ ] **P09.3** 1–8h soak, process crash/restart, repeated create/destroy, resize/monitor changes; memory and handle leaks, crash-safe session recovery.
- [ ] **P09.4** WPT pinned subset and Servo baseline; compatibility matrix with real sites; file issues/upstream reports, regression threshold. Avoid automatic unsupported hacks or spoofing security signals.
- [ ] **P09.5** Visual/accessibility/hardware test matrix, X11/Wayland/Windows/macOS, driver and DPI differences; collect evidence for every supported target.
- [ ] **P09.6** Scheduled performance/compatibility workflows, reports, flaky test process; review release blockers and telemetry opt-in design.

**Критерий:** reproducible benchmark reports, no unexplained crashes/leaks in agreed scenarios, all critical regressions fixed, documented limitations and tested platform matrix.

### P10 — Packaging, GitHub production pipeline и автообновления (G4)

- [ ] **P10.1** Реализовать xtask/package tooling и native installers for Windows, Linux, macOS (separate architectures); include Servo resources/media runtimes, licenses, metadata, icons. Test exact packaged binary clean environment.
- [ ] **P10.2** Complete reusable build, nightly, security, compatibility, performance and release-candidate workflows according to section 9. Verify real runners and full SHA pinning, matrix failure behavior, artifact naming/cache trust and permissions. Run actual GitHub Actions on all supported targets.
- [ ] **P10.3** Implement version/changelog/release plan generation, manual dispatch, scheduled candidate, hotfix branch flow. Test on non-production dry run with dummy repo/channel. Validate exact commit, no accidental stable, idempotency.
- [ ] **P10.4** Windows Authenticode, macOS Developer ID/notarization, Linux signed checksums/update assets, SBOM/provenance. Configure protected environments and owner-approved signing credentials; test with non-production keys first. Stable signing blocked if credentials absent.
- [ ] **P10.5** Implement updater with signed channel metadata, verify signature/hash/target/channel/version/freshness, staging/rollback/recovery, key rotation; platform-specific install, no arbitrary code execution. UPD-01..07.
- [ ] **P10.6** `release.yml`: protected exact ref, native release matrix, all required security/tests, signing, install/launch/upgrade/uninstall tests, SBOM/attestation/checksums, draft upload and verification, owner approval, publish, signed channel manifest. No publish from untrusted PR. Validate deliberate failure: missing target, bad signature, wrong SHA, failed smoke → no publication.
- [ ] **P10.7** End-to-end test vN → vN+1 on each platform from real staging release, stable/beta/nightly policy, downgrade/failure handling, profile preservation. Write runbooks for signing-key compromise, failed release, rollback and hotfix.

**Критерий G4:** реальные CI runs, verified signed artifacts, updater E2E, reproducible release process and documented approvals; all required targets pass. Не считать написанный YAML доказательством работы CI.

### P11 — Beta и stable

- [ ] **P11.1** Release checklist review; explicit experimental/beta limitations, onboarding, docs, privacy/security information, issue templates, bug report diagnostics without secrets.
- [ ] **P11.2** Publish authorized prerelease only after appropriate isolation/security review; gather reproducible feedback, triage compatibility, crashes and UX. No collection of telemetry without consent.
- [ ] **P11.3** Fix beta regressions, repeat full matrix, hardware, security, WPT, updater and package tests. Audit license notices and source obligations.
- [ ] **P11.4** Verify G1–G4 plus Definition of Done for stable, approvals, support/update process, documented unsupported features. Publish stable only with owner authorization.
- [ ] **P11.5** Maintain support: security updates, monitoring upstream, regression tests, dependency review, release notes, stable/nightly split and hotfix process.

### P12 — Расширения и будущие функции

- [ ] **P12.1** Design declarative themes and constrained customization; permissions and update policy.
- [ ] **P12.2** Own extension manifest/runtime spike with isolation, content scripts, storage, messaging, user consent, uninstall cleanup; no universal privileged API.
- [ ] **P12.3** Partial WebExtensions API by priority (tabs, bookmarks, downloads, storage, web request, messaging), test real extensions individually; full Chrome/Firefox marketplace compatibility is not promised.
- [ ] **P12.4** Password manager/autofill after threat model and security audit, OS keystore and origin-safe UI. Optional E2E encrypted sync of bookmarks/history/workspaces as separate product/backend ADR; no server needed in current plan.
- [ ] **P12.5** Additional packaging/architectures, upstream patches, internationalization, deeper DevTools, optional mobile feasibility spike only after desktop stability.

## 12. Версии приложения (предлагаемые milestones)

| Версия | Содержание (после успешной проверки) |
|---|---|
| 0.0.1 | Интерактивный локальный GPUI + Servo POC |
| 0.0.2 | Render bridge и input/resize |
| 0.1.0 | Базовая навигация и многовкладочный core |
| 0.2.0 | Vertical sidebar, native UI |
| 0.3.0 | Sessions, history, bookmarks, profiles |
| 0.4.0 | Workspaces, folders, compact |
| 0.5.0 | Split, Glance, multi-window |
| 0.6.0 | Browser services, media, OS integration |
| 0.7.0 | Performance and reliability milestones |
| 0.8.0 | Security and release pipeline milestones |
| 0.9.0-beta.N | Beta after applicable security gates |
| 1.0.0 | Stable only after all release criteria |
| 1.x | Extensions, sync, optional features |

Версии условны: выпуск не обязателен на каждом milestone, security нельзя откладывать до 0.8.0. Время реализации заранее не фиксировать: самые неопределённые работы — GPU interop, sandbox, web compatibility и native packaging. Сначала подтвердить G1/G2 и feasibility изоляции, затем пересчитать scope.

## 13. Definition of Done

### Для каждой задачи / PR

- [ ] Реализация соответствует ID и scope, нет случайного рефакторинга или скрытых смен стека.
- [ ] Тесты соответствуют изменённому поведению; проверены happy path, ошибки и граничные случаи.
- [ ] Format, clippy, build, unit/integration и применимые platform/security checks реально выполнены; результаты записаны.
- [ ] Нет новых секретов, неподтверждённых unsafe, обходов TLS/sandbox, скрытых mock paths в release.
- [ ] Документация, migrations, compatibility notes и status обновлены; блокеры не скрыты.
- [ ] PR scope review выполнен по политике репозитория; required checks green.

### Для stable release (не сокращать)

- [ ] G1 interactive render, G2 measured multi-platform render, G3 verified security/isolation, G4 signed release/update pipeline.
- [ ] Все обязательные платформы собраны из одного exact commit, протестированы и подписаны; experimental targets не выдаются за stable.
- [ ] Все required unit/integration/E2E/security/package/update tests passed; hardware/manual checks приложены; нет критических непроверенных сценариев.
- [ ] Нет известных неприемлемых security issues, regression blockers или нарушений лицензий. Security review завершён.
- [ ] Compatibility limitations и min OS/GPU опубликованы; отсутствующие функции не рекламируются как рабочие.
- [ ] Artifacts verified, SHA256, SBOM, provenance, update manifest signature, OS signatures/notarization.
- [ ] Install/launch/upgrade/uninstall and rollback policy verified, user profile preserved; release authorization granted.
- [ ] Release notes, docs, support/security contact, hotfix procedure и канал обновлений готовы.

## 14. Шаблон `docs/status.md` и первая команда агенту

```markdown
# Development status

Current task: P00.1
Status: TODO
Last verified commit: none

## Iteration log
- Task ID:
- Status: TODO / IN_PROGRESS / BLOCKED / DONE
- Scope and changed files:
- Commands executed:
- Test/build results (PASS / FAIL / NOT RUN, counts, OS/arch):
- Actual dependency revisions:
- Risks / blockers / decisions (ADR):
- Next task:

## Platform evidence
| Target | Build | Tests | GPU | Sandbox | Package | Notes |
|---|---|---|---|---|---|---|
| windows-x64 | NOT RUN | NOT RUN | NOT RUN | NOT RUN | NOT RUN | |
| linux-x64 | NOT RUN | NOT RUN | NOT RUN | NOT RUN | NOT RUN | |
| macos-arm64 | NOT RUN | NOT RUN | NOT RUN | NOT RUN | NOT RUN | |
| macos-x64 | NOT RUN | NOT RUN | NOT RUN | NOT RUN | NOT RUN | conditional |
```

Исходный запрос для P00.1 (выполнен). Для продолжения сверяйся с `docs/status.md`:

> Прочитай `docs/plan.md` полностью и воспринимай его как техническое задание и roadmap. Проверь текущее состояние репозитория, затем начни с первой незавершённой задачи P00.1. Выполняй задачи постепенно, по зависимостям, с реальным кодом и тестами. Не пытайся реализовать весь проект за один проход. Не выдумывай API Servo/GPUI и не заменяй выбранный стек. После каждой логической задачи запускай применимые проверки, обновляй `docs/status.md` и отмечай выполненные пункты в `plan.md` только при фактической готовности. Если возникнет блокер — документируй его и не имитируй решение. Не публикуй репозиторий или релизы и не используй реальные signing credentials без моего разрешения. Сейчас выполни P00.1 и сообщи, что изменено, какие тесты реально прошли и какой следующий пункт.

## 15. Официальные источники и порядок проверки

Эти ссылки — исходные ориентиры, проверенные для архитектурных и CI решений на дату плана; точные API/версии/SHAs должны быть заново сверены с закреплёнными ревизиями при реализации.

- Servo: https://github.com/servo/servo ; https://book.servo.org/ ; https://book.servo.org/embedding/overview.html ; https://book.servo.org/design-documentation/architecture.html
- Servo embedding source: https://github.com/servo/servo/tree/main/components/servo ; reference shell в репозитории Servo. Проверить расположение и сигнатуры на выбранном commit.
- GPUI: https://github.com/zed-industries/gpui ; https://github.com/zed-industries/zed/tree/main/crates/gpui ; https://docs.rs/gpui/latest/gpui/ . Выбрать один совместимый источник и не смешивать несовместимые ревизии.
- Zen UX: https://zen-browser.app/ ; https://github.com/zen-browser/desktop — референс поведения, не готовый GPUI код.
- WPT: https://github.com/web-platform-tests/wpt ; https://wpt.fyi/ — upstream standards tests и результаты, не доказательство конкретной сборки.
- GitHub Actions workflow syntax: https://docs.github.com/en/actions/reference/workflows-and-actions/workflow-syntax
- GitHub runner labels/architectures: https://docs.github.com/en/actions/reference/runners/github-hosted-runners
- GitHub Actions secure use: https://docs.github.com/en/actions/reference/security/secure-use
- GitHub artifact attestations: https://docs.github.com/en/actions/how-tos/secure-your-work/use-artifact-attestations/use-artifact-attestations
- GitHub deployment environments: https://docs.github.com/en/actions/how-tos/deploy/configure-and-manage-deployments/manage-environments
- GitHub billing: https://docs.github.com/en/actions/concepts/billing-and-usage
- RustSec: https://rustsec.org/ ; cargo-deny: https://github.com/EmbarkStudios/cargo-deny ; nextest: https://nexte.st/ ; cargo-llvm-cov: https://github.com/taiki-e/cargo-llvm-cov
- TUF: https://theupdateframework.io/ — модель безопасной доставки обновлений.

**Ключевое ограничение:** это технический план, а не уже реализованный браузер или протестированный GitHub Actions pipeline. Репозиторий, реальные версии зависимостей, GPU bridge, sandbox, platform runners, signing credentials и compatibility tests должны быть подтверждены в ходе задач. Не начинать публичный stable release до устранения этих неопределённостей.
