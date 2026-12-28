//! New versions. In the packaged app for macOS Sparkle looks for them, asks
//! and installs them; the framework is only in the bundle and is loaded at run
//! time, so that `cargo run` and the tests do without it. Other systems get a
//! link to the releases.

pub const RELEASES: &str = "https://github.com/w512/Foldarion/releases";

#[cfg(target_os = "macos")]
pub use sparkle::Updater;

#[cfg(target_os = "macos")]
mod sparkle {
    use objc2::rc::Retained;
    use objc2::runtime::{AnyClass, AnyObject, Bool};
    use objc2::{MainThreadMarker, class, msg_send, sel};
    use objc2_foundation::NSString;
    use std::ptr;

    pub struct Updater {
        /// SPUStandardUpdaterController, which owns the updater.
        controller: Retained<AnyObject>,
    }

    /// Loads the framework of the bundle. `None` if this is not the packaged
    /// app, `Some(false)` if macOS refuses the framework.
    pub fn load() -> Option<bool> {
        // SAFETY: documented methods of NSBundle, with their signatures.
        unsafe {
            let bundle: Retained<AnyObject> = msg_send![class!(NSBundle), mainBundle];
            let key = NSString::from_str("SUFeedURL");
            let feed: Option<Retained<AnyObject>> =
                msg_send![&*bundle, objectForInfoDictionaryKey: &*key];
            feed?;
            let folder: Option<Retained<NSString>> = msg_send![&*bundle, privateFrameworksPath];
            let path = NSString::from_str(&format!("{}/Sparkle.framework", folder?));
            let framework: Option<Retained<AnyObject>> =
                msg_send![class!(NSBundle), bundleWithPath: &*path];
            let Some(framework) = framework else {
                return Some(false);
            };
            let no_error = ptr::null_mut::<*mut AnyObject>();
            Some(msg_send![&*framework, loadAndReturnError: no_error])
        }
    }

    impl Updater {
        /// `None` if this is not the packaged app or Sparkle does not start.
        pub fn start() -> Option<Self> {
            MainThreadMarker::new()?;
            if !load()? {
                eprintln!("Cannot load Sparkle");
                return None;
            }
            // SAFETY: the documented signatures of Sparkle 2, on the main
            // thread. `alloc` and `init…` hand over the ownership.
            unsafe {
                let class = AnyClass::get(c"SPUStandardUpdaterController")?;
                let none = ptr::null::<AnyObject>();
                let new: *mut AnyObject = msg_send![class, alloc];
                let controller: *mut AnyObject = msg_send![new,
                    initWithStartingUpdater: Bool::NO,
                    updaterDelegate: none,
                    userDriverDelegate: none];
                let this = Self {
                    controller: Retained::from_raw(controller)?,
                };
                let no_error = ptr::null_mut::<*mut AnyObject>();
                let started: bool = msg_send![&*this.updater(), startUpdater: no_error];
                if !started {
                    eprintln!("Cannot start Sparkle");
                    return None;
                }
                Some(this)
            }
        }

        fn updater(&self) -> Retained<AnyObject> {
            // SAFETY: a documented property that is never nil.
            unsafe { msg_send![&*self.controller, updater] }
        }

        /// Looks for a new version and shows what came of it.
        pub fn check(&self) {
            let none = ptr::null::<AnyObject>();
            // SAFETY: a documented method without arguments. It opens windows,
            // so it must not run while GPUI is still handling the menu.
            let _: () = unsafe {
                msg_send![&*self.updater(),
                    performSelectorOnMainThread: sel!(checkForUpdates),
                    withObject: none,
                    waitUntilDone: Bool::NO]
            };
        }

        /// Whether it also looks once a day by itself. Sparkle keeps the choice.
        pub fn automatic(&self) -> bool {
            // SAFETY: a documented property.
            unsafe { msg_send![&*self.updater(), automaticallyChecksForUpdates] }
        }

        pub fn set_automatic(&self, on: bool) {
            // SAFETY: a documented property.
            let _: () = unsafe {
                msg_send![&*self.updater(), setAutomaticallyChecksForUpdates: Bool::new(on)]
            };
        }
    }
}

/// For the check of a finished package: whether Sparkle loads in it.
pub fn probe() -> &'static str {
    #[cfg(target_os = "macos")]
    return match sparkle::load() {
        Some(true) => "ok",
        Some(false) => "FAIL",
        None => "not packaged",
    };
    #[cfg(not(target_os = "macos"))]
    "not packaged"
}
