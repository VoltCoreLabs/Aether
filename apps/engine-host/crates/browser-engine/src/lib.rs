pub trait BrowserEngine {
    fn open_local(&mut self, port: std::num::NonZeroU16);
    fn navigate(&self, url: url::Url) -> bool;
    fn tick(&mut self);
    fn title(&self) -> Option<String>;
    fn take_frame(&self) -> Option<Vec<u8>>;
    fn go_back(&self);
    fn go_forward(&self);
    fn reload(&self);
    fn can_go_back(&self) -> bool;
    fn can_go_forward(&self) -> bool;
    fn hide(&self);
    fn show(&self);
    fn close(&mut self);
    fn shutdown(self);
}
