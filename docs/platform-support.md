# Поддержка платформ — P00.7

Статус на 14.12.2026: нативная сборка всех четырёх CI targets подтверждена;
minimum OS/glibc и GPU requirements не определены. Зелёная компиляция не
означает стабильную поддержку.

## Цели и свидетельства

| Target | CI build/test | Runtime/GPU/sandbox | Политика сейчас |
|---|---|---|---|
| Windows x86_64 MSVC | PASS: PR #17, native examples и pair-smoke | Локальная VM/машина Windows 11; sandbox не проверен | Обязательная цель разработки, не stable |
| Linux x86_64 GNU | PASS: PR #17, native examples, software fixture и staged frames под Xvfb/Mesa | Arch Linux rolling: glibc 2.44, kernel 7.3.7; реальный GPU, sandbox и минимум не проверены | Обязательная цель разработки, не stable |
| macOS arm64 | PASS: PR #17 native examples | Runtime Metal, sandbox и deployment target не измерены | Обязательная цель разработки, не stable |
| macOS x86_64 | PASS: PR #17 native examples на macos-15-intel | Runtime Metal, sandbox и deployment target не измерены | Экспериментальная цель; поддержка не обещана |

Evidence: [Actions run 49153573940](https://github.com/VoltCoreLabs/Aether/actions/runs/49153573940)
на SHA `7bf55576fb0ebabc7a5b898d4d000d4996398ff1`: все четыре native jobs,
lint, security и `ci-gate` завершились PASS. Linux fixture использует software
rendering под Xvfb. Это сборка и smoke проверки, не полный browser UX или GPU gate.

## Минимальные требования

Пока **не заданы**: версии Windows/macOS, Linux glibc baseline, минимальные
GPU/драйверы и обязательные графические API. Нельзя объявлять OS version,
hardware acceleration или sandbox availability поддержанными без измерений.
Windows проверялся локально на Windows 11/SDK 10.0.26100 и CI `windows-2025`;
Linux build smoke проверялся на Arch rolling/glibc 2.44 и CI `ubuntu-24.04`;
macOS CI использует `macos-15` и `macos-15-intel`. Эти runner/runtime версии
не являются minimum OS. Linux software Mesa/Xvfb не подтверждает аппаратный
GPU. macOS CI compile не подтверждает запуск на Metal.

## Критерии повышения статуса

Перед beta зафиксировать актуальные runner image/SDK и min OS; проверить на
самых старых заявленных версиях запуск, fixture, resize/input, engine shutdown,
package install/upgrade/uninstall; получить GPU и sandbox evidence на каждой
обязательной OS. Отдельно решить, остаётся ли Intel macOS экспериментальной.
До завершения этих проверок release matrix: NOT READY.
