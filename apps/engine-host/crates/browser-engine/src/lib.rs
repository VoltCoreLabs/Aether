//! Интерфейс движка для одного локального WebView.
//!
//! Хост запускает сервер страницы до вызова [`BrowserEngine::open_local`]
//! и сам останавливает его после [`BrowserEngine::shutdown`]. Сервер и потоки
//! ввода-вывода хоста не принадлежат этому интерфейсу.
//!
//! # Один шаг цикла событий
//!
//! Открытие страницы не означает, что первый кадр готов. Владелец движка
//! продолжает обрабатывать события, даже если на этом шаге кадра нет.
//!
//! ```
//! use browser_engine::BrowserEngine;
//! use std::num::NonZeroU16;
//!
//! fn start(engine: &mut impl BrowserEngine, port: NonZeroU16) {
//!     engine.open_local(port);
//! }
//!
//! fn on_wake(engine: &mut impl BrowserEngine) -> Option<Vec<u8>> {
//!     engine.tick();
//!     engine.take_frame()
//! }
//! ```

/// Операции над текущим представлением страницы.
///
/// Ниже описано поведение адаптера Servo. В частности, отсутствие фокуса
/// не означает, что представление скрыто через [`Self::hide`].
pub trait BrowserEngine {
    /// Закрывает прежний WebView и открывает видимый по адресу
    /// `http://127.0.0.1:<port>/` с новой историей.
    fn open_local(&mut self, port: std::num::NonZeroU16);

    /// Передаёт URL открытому WebView. `true` означает принятие запроса,
    /// а не завершение загрузки. Servo допускает только HTTP, адрес
    /// `127.0.0.1` и порт из [`Self::open_local`], без имени и пароля в URL.
    fn navigate(&self, url: url::Url) -> bool;

    /// Выполняет шаг цикла событий движка.
    fn tick(&mut self);

    /// Возвращает последний полученный заголовок текущего WebView, если он есть.
    fn title(&self) -> Option<String>;

    /// Забирает пиксели готового кадра видимого WebView. `None` также возможно
    /// при ошибке чтения. Скрытие не сбрасывает признак ожидающего кадра.
    fn take_frame(&self) -> Option<Vec<u8>>;

    /// Запрашивает один шаг назад, если WebView видим и переход доступен.
    fn go_back(&self);

    /// Запрашивает один шаг вперёд, если WebView видим и переход доступен.
    fn go_forward(&self);

    /// Запрашивает перезагрузку только видимого WebView.
    fn reload(&self);

    /// Проверяет наличие предыдущей записи даже у скрытого WebView.
    /// При отсутствии WebView возвращает `false`.
    fn can_go_back(&self) -> bool;

    /// Проверяет наличие следующей записи даже у скрытого WebView.
    /// При отсутствии WebView возвращает `false`.
    fn can_go_forward(&self) -> bool;

    /// Снимает фокус и скрывает WebView без закрытия страницы.
    fn hide(&self);

    /// Показывает существующий WebView и передаёт ему фокус.
    fn show(&self);

    /// Закрывает WebView и сбрасывает его состояние. Движок можно повторно
    /// использовать через [`Self::open_local`].
    fn close(&mut self);

    /// Закрывает текущий WebView и принимает движок во владение.
    /// В отличие от [`Self::close`], повторно использовать движок нельзя.
    ///
    /// ```compile_fail,E0382
    /// use browser_engine::BrowserEngine;
    ///
    /// fn invalid(mut engine: impl BrowserEngine) {
    ///     engine.shutdown();
    ///     engine.tick();
    /// }
    /// ```
    fn shutdown(self);
}
