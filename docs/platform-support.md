# Поддержка платформ — P00.7

Статус: targets нативной сборки подтверждены CI; runtime support и GPU minimum
ещё не определены. Зелёная компиляция не означает стабильную поддержку.

## Цели и свидетельства

| Target | CI build/test | Runtime/GPU/sandbox | Политика сейчас |
|---|---|---|---|
| Windows x86_64 MSVC | PASS: PR #3 native smoke, #4 pair check | Локальный Windows 11; sandbox не проверен | Обязательная цель разработки, не stable |
| Linux x86_64 GNU | PASS: native fixture под Xvfb/Mesa software | Реальный GPU, sandbox, минимальный glibc не измерены | Обязательная цель разработки, не stable |
| macOS arm64 | PASS: native CI | Runtime Metal, sandbox и deployment target не измерены | Обязательная цель разработки, не stable |
| macOS x86_64 | PASS: native CI на macos-15-intel | Runtime Metal, sandbox и deployment target не измерены | Исследовательская цель; поддержка не обещана |

Evidence: [Actions run 49102965572](https://github.com/VoltCoreLabs/Aether/actions/runs/49102965572)
для P00.3; [run 49105872222](https://github.com/VoltCoreLabs/Aether/actions/runs/49105872222)
для P00.4. Проверки — native examples и локальная fixture, не полная browser UX.

## Минимальные требования

Пока **не заданы**: версии Windows/macOS, Linux glibc baseline, минимальные
GPU/драйверы и обязательные графические API. Нельзя объявлять OS version,
hardware acceleration или sandbox availability поддержанными без измерений.
Windows проверялся на текущем локальном Windows 11/SDK 10.0.26100 и CI
windows-2025; это не устанавливает minimum OS. Linux software Mesa/Xvfb не
подтверждает аппаратный GPU. macOS CI compile не подтверждает запуск на Metal.

## Критерии повышения статуса

Перед beta зафиксировать актуальные runner image/SDK и min OS; собрать один
точный commit на target; проверить запуск, fixture, resize/input, engine
shutdown, package install/upgrade/uninstall; получить GPU и sandbox evidence
на каждой обязательной OS. Отдельно решить, остаётся ли Intel macOS
экспериментальной. Until then release matrix: NOT READY.
