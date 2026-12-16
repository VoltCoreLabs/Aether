# browser-domain

`BrowserState` хранит профили, рабочие пространства, окна и вкладки.
`registry::Registry` связывает открытые вкладки с представлениями движка
и отслеживает незавершённые переходы. Эти объекты не управляют GPUI
или Servo: вызывающий код передаёт им команды и результат работы движка.

## Команда или событие?

Для нового действия вызовите `dispatch`. Метод **уже применил** возвращённые
события к модели. Передавайте их в `reduce` по порядку только при восстановлении
другого экземпляра из того же исходного состояния. Ошибка команды не меняет модель.

```rust
use browser_domain::{BrowserCommand, BrowserError, BrowserState, ProfileId};

let mut state = BrowserState::default();
let id = ProfileId::new(1).unwrap();
let create = BrowserCommand::CreateProfile {
    id,
    name: " Personal ".into(),
};
let events = state.dispatch(create.clone()).unwrap();
assert_eq!(state.profile(id).unwrap().name(), "Personal");

let mut replay = BrowserState::default();
for event in events {
    replay.reduce(event).unwrap();
}
assert_eq!(replay, state);

assert_eq!(state.dispatch(create), Err(BrowserError::DuplicateProfileId));
assert_eq!(state, replay);
```

## От открытия вкладки до перезапуска движка

Идентификаторы задаёт вызывающий код; ноль зарезервирован. Окно и его рабочее
пространство должны принадлежать одному профилю. Для `bind` нужна открытая
вкладка указанного окна. Сохраните возвращённую привязку и передавайте её
в `navigate`, а для завершения используйте токен конкретного перехода.
Новый переход заменяет предыдущий только в этой вкладке.

```rust
use browser_domain::{
    BrowserCommand, BrowserState, ProfileId, TabId, WindowId, WorkspaceId,
    registry::{Registry, ViewId},
};

let mut state = BrowserState::default();
let profile_id = ProfileId::new(1).unwrap();
let workspace_id = WorkspaceId::new(1).unwrap();
let window_id = WindowId::new(1).unwrap();
let tab_id = TabId::new(1).unwrap();
for command in [
    BrowserCommand::CreateProfile { id: profile_id, name: "Personal".into() },
    BrowserCommand::CreateWorkspace { id: workspace_id, profile_id, name: "Work".into() },
    BrowserCommand::OpenWindow { id: window_id, profile_id, workspace_id },
    BrowserCommand::OpenTab { id: tab_id, window_id },
] {
    state.dispatch(command).unwrap();
}

let mut registry = Registry::default();
let epoch = registry.engine_epoch();
let view = ViewId::new(1).unwrap();
let binding = registry.bind(&state, window_id, tab_id, view).unwrap();
let first = registry.navigate(binding).unwrap();
let latest = registry.navigate(binding).unwrap();
assert!(!registry.complete(first));
assert!(registry.complete(latest));
assert!(!registry.complete(latest));

let pending = registry.navigate(binding).unwrap();
assert_eq!(registry.invalidate_engine(epoch), Ok(true));
assert!(!registry.complete(pending));
let replacement = registry.bind(&state, window_id, tab_id, view).unwrap();
assert_eq!(registry.invalidate_engine(epoch), Ok(false));
assert_eq!(registry.for_tab(tab_id), Some(replacement));

state.dispatch(BrowserCommand::CloseTab { window_id, tab_id }).unwrap();
assert!(registry.detach(replacement));
assert_eq!(registry.lookup(view), None);
```

- **Перезапуск движка.** Используйте один реестр на весь срок работы
  с контролируемым движком. При запуске каждого процесса сохраняйте его
  `engine_epoch()`. При выходе передавайте в `invalidate_engine` именно
  сохранённое значение, а не текущую эпоху реестра. Тогда позднее сообщение
  от предыдущего процесса не затронет новый.
- **Закрытие вкладки.** `CloseTab` меняет только модель окна. Если представление
  освобождается, явно вызовите `detach`, как в примере. Если оно лишь скрыто
  для последующего восстановления, сохраните привязку. Для возврата вкладки
  передайте `RestoreClosedTab` с исходными `window_id` и `tab_id`.

Проверка примеров из корня проекта: `cargo test --locked -p browser-domain --doc`.
