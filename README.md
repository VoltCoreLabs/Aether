# Aether

Проект нативного браузера на Rust для Windows, Linux и macOS. В планах — интерфейс на GPUI с иконками Phosphor, вертикальные вкладки и рендеринг страниц через Servo.

Сейчас доступна только консольная проверка связи приложения с доменной библиотекой. Она создаёт идентификатор вкладки и завершает работу. Сеть и GPU не используются.

## Запуск

Нужны Rust через rustup и системный линкер (на Windows — MSVC и Windows SDK). Команды из корня проекта:

```sh
cargo run --locked -p aether
```

Ожидаемый вывод: `Aether 0.1.0-dev | domain smoke: TabId(1)`.

## Проверки

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo build --workspace --locked
cargo test --workspace --locked
```

## Работа с Git

Одна задача — одна ветка от `main` и один PR. У каждого коммита обязателен тип, например `feat(tabs): add tab selection` или `fix(tabs): restore focus`. Публикуем коммиты как есть, объединяем через merge commit без squash и rebase. Подробности — в §8 плана.

[План](docs/plan.md) · [Результаты и следующий шаг](docs/status.md)
