use std::{future::Future, io, time::Duration};

pub(crate) struct Executor(Option<tokio::runtime::Runtime>);

impl Executor {
    fn runtime(&self) -> &tokio::runtime::Runtime {
        self.0.as_ref().expect("executor runtime is active")
    }
}

impl Drop for Executor {
    fn drop(&mut self) {
        if let Some(rt) = self.0.take() {
            // Bound blocking-pool teardown so closing the desktop window never hangs
            // waiting on long-running SQLite or HTTP blocking reads (which causes
            // desktop compositors like KWin to kill the process with SIGABRT).
            rt.shutdown_timeout(Duration::from_millis(300));
        }
    }
}

impl iced::Executor for Executor {
    fn new() -> io::Result<Self> {
        quickagent_bridge::memory_trim::runtime_builder()
            .build()
            .map(|rt| Self(Some(rt)))
    }

    fn spawn(&self, future: impl Future<Output = ()> + Send + 'static) {
        drop(self.runtime().spawn(future));
    }

    fn enter<T>(&self, f: impl FnOnce() -> T) -> T {
        let _guard = self.runtime().enter();
        f()
    }

    fn block_on<T>(&self, future: impl Future<Output = T>) -> T {
        self.runtime().block_on(future)
    }
}
