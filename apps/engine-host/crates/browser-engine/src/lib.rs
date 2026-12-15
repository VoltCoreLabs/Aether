pub trait BrowserEngine {
    fn open_local(&mut self, port: std::num::NonZeroU16);
    fn tick(&mut self);
    fn title(&self) -> Option<String>;
    fn take_frame(&self) -> Option<Vec<u8>>;
    fn hide(&self);
    fn show(&self);
    fn close(&mut self);
    fn shutdown(self);
}
