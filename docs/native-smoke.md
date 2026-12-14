# P00.3 — нативные проверки

## Два приложения Aether

Из корня в Bash (на Windows — Git Bash):

```bash
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0
bash scripts/dev/native-build.sh x86_64-pc-windows-msvc
cargo run --locked -p aether --example window_smoke --features native-ui
(cd apps/engine-host && cargo run --locked --example fixture)
```

Первый аргумент — ожидаемый host из `rustc -vV`. Проверка выполняется для обоих
компиляторов. Сборка запускает тесты, но не открывает окно. Вторая команда
проверяет вызов render, следующий кадр GPUI, закрытие окна из frame callback и
обработку `on_window_closed` с выходом через event loop. Запуск завершается
ошибкой, если кадр или событие закрытия не получены. Третья загружает встроенный
HTML без сети, проверяет смену заголовка из JS и пиксели программного буфера.
Это **раздельные** проверки. Они не подтверждают передачу текстуры в окно GPUI.

## Отдельная сборка upstream на Windows x64

Внешний checkout [Servo v0.9.0](https://github.com/servo/servo/tree/d3c09dcb1e33f1106af961a2bb2e9db953b1edf8)
не входит в репозиторий. Для воспроизведения нужны uv, Rust 1.99.1, Visual Studio
с C++ и Windows SDK. Запускать из x64 Developer PowerShell в checkout Servo.
Не менять глобальный PATH. Значение LIBCLANG_PATH — каталог с libclang.dll.

- MSVC 14.50: у libclang 18.1.1 ошибка STL1000. Для bindgen использован
  [libclang.runtime.win-x64 23.1.5](https://www.nuget.org/packages/libclang.runtime.win-x64/23.1.5)
  после `dotnet nuget verify --all`; DLL находится в `runtimes/win-x64/native`.
- Пакеты [Servo MSVC dependencies](https://github.com/servo/servo-build-deps/releases/tag/msvc-deps)
  распакованы без системной установки: для каждого MSI выполнить
  `msiexec /a "<путь к MSI>" TARGETDIR="<корень Servo>\target\dependencies" /qn /norestart`.
  Дождаться выхода 0. Нужны и runtime, и devel. В
  `target/dependencies/gstreamer/1.0/msvc_x86_64` проверить
  `bin/ffi-7.dll`, `lib/pkgconfig/gobject-2.0.pc` и `bin/gst-inspect-1.0.exe --version`.

Локально измеренные SHA-256 файлов из релиза Servo (это не подписи издателя):

| Файл | SHA-256 |
|---|---|
| gstreamer-1.0-msvc-x86_64-1.22.8.msi | `37f9973fe5c720ce1f1602e7e599336384b9ff3e4878817987dd6b77265f17bb` |
| gstreamer-1.0-devel-msvc-x86_64-1.22.8.msi | `2d0cf6e89cf88d94e670cd81087c002408161d1c8843c00d3f27d33ce254c523` |

```powershell
$env:RUSTUP_TOOLCHAIN = '1.99.1'
$env:CARGO_PROFILE_DEV_DEBUG = '0'
$env:CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER = 'link.exe'
$env:CC_x86_64_pc_windows_msvc = 'cl.exe'
$env:CXX_x86_64_pc_windows_msvc = 'cl.exe'
# Указать каталог своей локальной распаковки NuGet:
$env:LIBCLANG_PATH = 'D:\tools\clang23\runtimes\win-x64\native'
.\mach build --dev -j 6
```

Из корня Aether в отдельном PowerShell:

```powershell
.\scripts\dev\servoshell-smoke.ps1 -ServoRoot 'D:\path\to\servo'
```

Сценарий запускает только локальный `tests/fixtures/smoke.html`, проверяет
завершение процесса, размер PNG и цвета текста и фона. PNG и логи каждого
запуска остаются в отдельном подкаталоге `target/aether-smoke-*` upstream.

## Что проверяет CI

`.github/workflows/native-smoke.yml` собирает оба примера и запускает тесты
на стандартных GitHub-hosted runners. На Linux отдельно проверяет fixture
в Xvfb с программным рендерингом. Ветка macOS Intel исследовательская.
В workflow нет публикации, пользовательских секретов или сборки отдельного
upstream servoshell. Локальная проверка YAML не заменяет запуск CI.
