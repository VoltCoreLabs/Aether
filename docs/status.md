# Aether — состояние разработки

Следующий пункт: **P00.2 · TODO** — проверить примеры и требования GPUI и Servo, подобрать совместимые ревизии и точный Rust toolchain, оформить ADR-001 и матрицу зависимостей.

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
