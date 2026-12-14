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

CI target — `x86_64-pc-windows-msvc` на `windows-2025`. Нужны rustup с MSVC
target, Visual Studio Build Tools с workload **Desktop development with C++**,
MSVC linker и Windows SDK. Для скриптов проекта используйте Git Bash; для
`pair-smoke.ps1` — PowerShell. Локальный отчёт платформы в status.md фиксирует
версию проверенного Windows runtime, но не устанавливает minimum OS.

Проверка host и native примеров:

```bash
bash scripts/dev/native-build.sh x86_64-pc-windows-msvc
```

## macOS

CI targets — `aarch64-apple-darwin` на `macos-15` и исследовательский
`x86_64-apple-darwin` на `macos-15-intel`. Используйте Xcode/Command Line Tools,
rustup с соответствующей архитектурой и shell из Terminal. Проверить выбранный
SDK и compiler можно командами `xcode-select -p`, `xcodebuild -version` и
`rustc -vV`. Текущие runner images не задают minimum deployment target.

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
