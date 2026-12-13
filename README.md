# Aether

Проект нативного браузера на Rust для Windows, Linux и macOS. В планах — интерфейс на GPUI с иконками Phosphor, вертикальные вкладки и рендеринг страниц через Servo.

По умолчанию запускается окно Aether. Оно остаётся открытым, пока вы его не закроете. Отдельные [нативные проверки](docs/native-smoke.md) открывают окно GPUI и проверяют отрисовку локальной страницы в Servo. В самом окне GPUI страница пока не отображается.

## Запуск

Нужны Rust через rustup и системный линкер (на Windows — MSVC и Windows SDK). Команды из корня проекта:

```sh
cargo run --locked -p aether
```

Закройте окно крестиком или Alt+F4 в Windows. Автотест `window_smoke`, в отличие от приложения, намеренно закрывает окно после кадра. Для консольной проверки без окна: `cargo run --locked -p aether --no-default-features`.

## Проверки

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo build --workspace --locked
cargo test --workspace --locked
```

## Движок и UI

Два независимых Cargo workspace: GPUI в корне, Servo в `apps/engine-host`.
Для запуска интерфейса достаточно команды из раздела «Запуск».
Обычный `--workspace` не охватывает движок. Для расширенной проверки:

```sh
sh scripts/dev/check-deps.sh
cargo run --locked -p aether --example window_smoke
(cd apps/engine-host && cargo build --locked && cargo test --locked)
```

Скрипт проверяет оба графа и сравнивает Servo с текущей версией на crates.io.
Для локальной диагностики без сверки с реестром есть `--locked`.
В Windows используйте Git Bash. [Версии, нативные зависимости и причины разделения](docs/architecture/ADR-001.md).

Для диагностики связи двух собранных бинарников на Windows: соберите
`aether` и `aether-engine-host`, затем выполните
`./scripts/dev/pair-smoke.ps1`. Он проверит дочерний процесс Servo и запишет
размеры, SHA-256 и измерения в `target/pair-smoke.txt`. Это не отображает
страницу Servo в окне.

## Работа с Git

Одна задача — одна ветка от `main` и один PR. У каждого коммита обязателен тип, например `feat(tabs): add tab selection` или `fix(tabs): restore focus`. После успешных локальных проверок публикуем ветку и открываем PR. Слияние в main — только после успешного CI на последнем коммите. Публикуем коммиты как есть, объединяем через merge commit без squash и rebase. Подробности — в §8 плана.

[План](docs/plan.md) · [Результаты и следующий шаг](docs/status.md)
