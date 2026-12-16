# Настройки CI, требующие владельца репозитория

## Состояние, проверенное 14.12.2026

- `GET /repos/VoltCoreLabs/Aether/branches/main/protection` вернул 404
  `Branch not protected`.
- Список repository rulesets пуст.
- GitHub Actions включён; разрешены все actions.
- Рабочие workflows используют только `GITHUB_TOKEN` с `contents: read`;
  secrets не требуются.
- PR workflow требует job `ci-gate`. Job завершается failure, если хотя бы
  один из native, security или lint jobs не завершился success. Ручной
  failure probe проверен в
  [Actions run 49222593892](https://github.com/VoltCoreLabs/Aether/actions/runs/49222593892).

Текущая матрица `native` включает Linux и Windows. Оба результата
учитываются в `ci-gate` через общий результат `native`.

## Рекомендуемое правило для `main`

Владелец репозитория должен добавить ruleset для branch `main` в
[Settings → Rules → Rulesets](https://github.com/VoltCoreLabs/Aether/settings/rules):

1. Require a pull request before merging.
2. Require status check `ci-gate`.
3. Block force pushes and branch deletion.
4. Сохранить bypass только для необходимых администраторов и задокументировать
   его владельцу.

После сохранения ruleset владелец должен открыть тестовый PR, дождаться успешного
`ci-gate`, затем запустить workflow dispatch с `probe_required_job_failure=true`
и убедиться, что failed `ci-gate` блокирует merge. Удалять или ослаблять защиту
для этой проверки не требуется.

## Actions permissions

Сохранить `GITHUB_TOKEN` read-only. Secrets для текущих CI workflows не нужны.
Если позже появятся release signing или публикация артефактов, добавлять
отдельные минимальные secrets только после отдельного решения владельца.
