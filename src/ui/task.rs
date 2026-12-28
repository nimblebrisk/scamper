//! Slow work that mustn't hold up the window.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use directories::UserDirs;
use eframe::egui::Context;
use rfd::FileDialog;

use crate::core::lock;

/// Something running in the background that ends with a `T`.
pub struct Task<T>(Arc<Mutex<Option<T>>>);

impl<T: Send + 'static> Task<T> {
    pub fn new(ctx: &Context, work: impl FnOnce() -> T + Send + 'static) -> Self {
        let slot = Arc::new(Mutex::new(None));
        let (ctx, result) = (ctx.clone(), slot.clone());
        std::thread::spawn(move || {
            let done = work();
            *lock(&result) = Some(done);
            ctx.request_repaint();
        });
        Self(slot)
    }
}

/// Take a task's result once it's ready, and forget the task.
pub fn finish<T>(task: &mut Option<Task<T>>) -> Option<T> {
    let done = lock(&task.as_ref()?.0).take()?;
    *task = None;
    Some(done)
}

/// Open the window for choosing in one of the person's own folders. Without
/// this, Windows may begin somewhere like its System32 folder.
pub fn start_in(dialog: FileDialog, folder: fn(&UserDirs) -> Option<&Path>) -> FileDialog {
    match UserDirs::new().as_ref().and_then(folder).filter(|f| f.is_dir()) {
        Some(folder) => dialog.set_directory(folder),
        None => dialog,
    }
}

/// Show the system's window for choosing a file or folder. `None` means the
/// person changed their mind.
pub fn choose(ctx: &Context, ask: impl FnOnce(FileDialog) -> Option<PathBuf> + Send + 'static) -> Task<Option<PathBuf>> {
    // macOS only allows this on the main thread, where it keeps the app alive itself.
    if cfg!(target_os = "macos") {
        let choice = ask(FileDialog::new());
        ctx.request_repaint();
        return Task(Arc::new(Mutex::new(Some(choice))));
    }
    Task::new(ctx, || ask(FileDialog::new()))
}
