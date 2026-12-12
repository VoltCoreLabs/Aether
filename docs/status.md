# Aether — состояние разработки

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

## 2026-12-12 · P00.1 · DONE

Исходно присутствовал только `docs/plan.md`. Созданы Git (main), приватный репозиторий VoltCoreLabs/Aether и remote origin. В плане закреплены название и Phosphor для интерфейса (P04.1).

- Файлы: Cargo.toml, Cargo.lock, rust-toolchain.toml, rustfmt.toml, .editorconfig, .gitattributes, .gitignore, apps/desktop, crates/browser-domain, README.md, AGENTS.md, docs/plan.md и docs/status.md.
- Windows x86_64-pc-windows-msvc, rustc 1.99.1. Канал stable временный. Внешних crates нет.
- `cargo generate-lockfile`, `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, `cargo build --workspace --locked` — PASS.
- `cargo test --workspace --locked` — PASS, 3/3: нулевой ID отклоняется, значения до u64::MAX сохраняются, разные ID различимы.
- `cargo run --locked -p aether` — PASS: `Aether 0.1.0-dev | domain smoke: TabId(1)`.
- Linux и macOS, GPU, sandbox, упаковка, CI — NOT RUN. GPUI и Servo ещё не подключены; результат не подтверждает совместимость стека.
