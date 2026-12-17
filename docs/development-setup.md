# Настройка окружения разработки

## Общие требования

Версию Rust задаёт `rust-toolchain.toml`; установите rustup и выполните
`rustup show active-toolchain` из корня проекта. Перед публикацией ветки
запустите `sh scripts/dev/check-deps.sh`: версия Servo в lockfile должна
совпадать с последней stable версией crates.io.

Полный набор минимальных версий ОС не определён. Указанные ниже образы —
проверенные build targets CI, а не объявленная нижняя граница поддержки.

## Linux x86_64

Подготовленный вариант — Ubuntu 24.04, как в `.github/workflows/native-smoke.yml`.
Установить тот же список native build и software-rendering пакетов можно явно:

```bash
sudo bash scripts/dev/bootstrap-linux.sh --install
```

Список пакетов без установки:

```bash
bash scripts/dev/bootstrap-linux.sh --print
```

Режим `--install` разрешён только на Ubuntu 24.04 и требует root; на других
дистрибутивах перенесите пакетный список на их package manager. Workflow
использует Xvfb/Mesa software rendering, это не проверка физического GPU.

## Windows x86_64

CI target — `x86_64-pc-windows-msvc` на `windows-2025`. Для сборки нужны
rustup, PowerShell 7 (`pwsh`), Visual Studio Build Tools с workload
**Desktop development with C++**, компонент MSVC v143 **14.44 x64/x86**,
Windows SDK и доступный `libclang.dll` для bindgen.

Обычный `cargo run --locked` при необходимости вызывает
`scripts/dev/build-windows-engine.ps1`. Скрипт берёт закреплённый Rust
из workspace движка, выбирает установленный v143 14.44 через
`engine-cargo-v143.cmd` и копирует DLL ANGLE из точного результата Cargo
к исполняемому файлу. Он не меняет системные настройки, PATH или политику
исполнения PowerShell. Чтобы подготовить комплект явно, запустите скрипт из
корня checkout в PowerShell 7; `-Release` выбирает release вместо debug.
Готовый комплект требует системный [VC++ runtime x64](https://learn.microsoft.com/en-us/cpp/windows/latest-supported-vc-redist/),
но не Rust, Build Tools или PowerShell. Версия runner не задаёт минимум ОС.

Проверка host и native примеров:

```bash
bash scripts/dev/native-build.sh x86_64-pc-windows-msvc
```

## macOS

Автоматический CI не запускает сборки macOS. Для локальной проверки
используйте Xcode/Command Line Tools,
rustup с соответствующей архитектурой и shell из Terminal. Проверить выбранный
SDK и compiler можно командами `xcode-select -p`, `xcodebuild -version` и
`rustc -vV`. Минимальный deployment target пока не определён.

## Локальные проверки

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo build --workspace --locked
cargo test --workspace --locked
(cd apps/engine-host && cargo build --locked && cargo test --locked)
cargo run --locked -p aether --example window_smoke --features native-ui
```

Команды window smoke требуют доступной графической сессии. Инструкции fixture,
Servo evidence и ограничения проверки описаны в README и native-smoke.md.
