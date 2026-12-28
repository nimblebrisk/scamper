//! Quitting on macOS. Cmd+Q, the Dock and logging out all end the app without
//! asking its window to close, so there's no chance to show what's happening.

use std::sync::OnceLock;

use objc2::ffi::class_addMethod;
use objc2::runtime::{AnyClass, AnyObject, Imp, Sel};
use objc2::{MainThreadMarker, sel};
use objc2_app_kit::NSApplication;

type Ask = Box<dyn Fn() -> bool + Send + Sync>;

/// `NSTerminateCancel` and `NSTerminateNow`.
const CANCEL: usize = 0;
const NOW: usize = 1;

static ASK: OnceLock<Ask> = OnceLock::new();

/// Call `ask` whenever macOS wants the app to quit. If it returns true, the quit
/// is called off, and the app is expected to close by itself.
pub fn before_quit(ask: impl Fn() -> bool + Send + Sync + 'static) {
    let Some(main) = MainThreadMarker::new() else { return };
    let app = NSApplication::sharedApplication(main);
    let Some(delegate) = app.delegate() else { return };
    if ASK.set(Box::new(ask)).is_err() {
        return;
    }
    // winit owns the app's delegate and doesn't answer this question, so add the answer.
    let object: &AnyObject = delegate.as_ref();
    let class: *const AnyClass = object.class();
    type Method = unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject) -> usize;
    // SAFETY: the class is registered and lives forever. The function has the signature
    // of `applicationShouldTerminate:`, which "Q@:@" describes: it returns an unsigned
    // 64-bit number, and takes the object, the selector and the application.
    unsafe {
        let method = std::mem::transmute::<Method, Imp>(should_terminate);
        class_addMethod(class.cast_mut(), sel!(applicationShouldTerminate:), method, c"Q@:@".as_ptr());
    }
    // Set it again, in case AppKit remembers which questions its delegate answers.
    app.setDelegate(Some(&delegate));
}

unsafe extern "C-unwind" fn should_terminate(_: *mut AnyObject, _: Sel, _: *mut AnyObject) -> usize {
    if !ASK.get().is_some_and(|ask| ask()) {
        return NOW;
    }
    // Bring the window back if it's hidden or in the Dock, so the message can be seen.
    if let Some(main) = MainThreadMarker::new() {
        let app = NSApplication::sharedApplication(main);
        app.unhide(None);
        for window in app.windows() {
            if window.isMiniaturized() {
                window.deminiaturize(None);
            }
        }
    }
    CANCEL
}
