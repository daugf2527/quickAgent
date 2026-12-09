use std::{future::Future, io};

pub(crate) struct Executor(tokio::runtime::Runtime);

impl iced::Executor for Executor {
    fn new() -> io::Result<Self> {
        quickagent_bridge::memory_trim::runtime_builder()
            .build()
            .map(Self)
    }

    fn spawn(&self, future: impl Future<Output = ()> + Send + 'static) {
        drop(self.0.spawn(future));
    }

    fn enter<T>(&self, f: impl FnOnce() -> T) -> T {
        let _guard = self.0.enter();
        f()
    }

    fn block_on<T>(&self, future: impl Future<Output = T>) -> T {
        self.0.block_on(future)
    }
}
