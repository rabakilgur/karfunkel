//! A small safe wrapper around libmpv, loaded at run time.

use std::{
    ffi::{CStr, CString, c_char, c_int, c_void},
    path::Path,
    ptr,
    sync::{Mutex, OnceLock, PoisonError},
};

use anyhow::{Context as _, Result, bail};
use windows::{Win32::System::LibraryLoader::SetDllDirectoryW, core::w};

mod ffi;
mod node;
mod render;

use ffi::Api;
pub use node::Node;
pub use render::SoftwareRenderer;

static API: OnceLock<Api> = OnceLock::new();

/// Loads `libmpv-2.dll` from `directory`. Later calls return at once.
///
/// The DLL is large, so call this early on a background thread.
pub fn load(directory: &Path) -> Result<()> {
    if API.get().is_none() {
        // Libraries inside libmpv look for optional DLLs by name. This keeps them from taking one out of the current directory, which can be the folder of the video.
        // SAFETY: the argument is a static string.
        unsafe { SetDllDirectoryW(w!("")) }?;
        let path = directory.join("libmpv-2.dll");
        let api = Api::load(&path).with_context(|| format!("could not load {}", path.display()))?;
        // Another thread may have been faster; its copy is just as good.
        let _ = API.set(api);
    }
    Ok(())
}

fn api() -> &'static Api {
    API.get().expect("mpv::load has to succeed first")
}

fn check(code: c_int) -> Result<()> {
    if code < 0 {
        bail!("{}", error_text(code));
    }
    Ok(())
}

fn error_text(code: c_int) -> String {
    // SAFETY: mpv returns a static string for every code, known or not.
    unsafe { CStr::from_ptr((api().error_string)(code)) }.to_string_lossy().into_owned()
}

/// Why playback of a file ended.
#[derive(Clone, Debug, PartialEq)]
pub enum EndReason {
    Finished,
    Stopped,
    Error(String),
    Other,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// Nothing happened before the timeout, or an event of no interest did.
    None,
    Shutdown,
    StartFile,
    FileLoaded,
    EndFile(EndReason),
    /// Playback resumed after a load or a seek.
    PlaybackRestart,
    VideoReconfig,
    /// mpv waits for `Mpv::continue_hook` with this number.
    Hook {
        name: String,
        id: u64,
    },
    /// An observed property changed. The value is `Node::None` while it is unavailable.
    Property {
        name: String,
        value: Node,
    },
    Log {
        level: String,
        prefix: String,
        text: String,
    },
}

/// One mpv instance. All methods may be called from any thread, but only one at a time waits in `wait_event`.
pub struct Mpv {
    handle: *mut c_void,
    /// Held during `wait_event`, because mpv puts every event into the same place.
    events: Mutex<()>,
}

// SAFETY: libmpv documents its client API as thread-safe, except for waiting for events, which `events` serialises.
unsafe impl Send for Mpv {}
// SAFETY: as above.
unsafe impl Sync for Mpv {}

impl Mpv {
    /// Creates and initializes an instance. `options` are set before initialization.
    pub fn new(options: &[(&str, &str)]) -> Result<Self> {
        // SAFETY: no preconditions; null is handled below.
        let handle = unsafe { (api().create)() };
        if handle.is_null() {
            bail!("mpv could not be created");
        }
        let mpv = Self { handle, events: Mutex::default() };
        for (name, value) in options {
            let (c_name, c_value) = (CString::new(*name)?, CString::new(*value)?);
            // SAFETY: the handle is live and both strings are terminated.
            check(unsafe { (api().set_option_string)(handle, c_name.as_ptr(), c_value.as_ptr()) })
                .with_context(|| format!("mpv option {name}={value}"))?;
        }
        // SAFETY: the handle is live and not yet initialized.
        check(unsafe { (api().initialize)(handle) })?;
        Ok(mpv)
    }

    /// Runs a command and waits for it.
    pub fn command(&self, args: &[&str]) -> Result<()> {
        with_args(args, |args| {
            // SAFETY: `args` is a null-terminated array of terminated strings.
            check(unsafe { (api().command)(self.handle, args) })
        })
        .with_context(|| format!("mpv command {args:?}"))
    }

    /// Queues a command. Failures only show up in mpv's log.
    pub fn command_async(&self, args: &[&str]) -> Result<()> {
        with_args(args, |args| {
            // SAFETY: as in `command`; mpv copies the arguments before returning.
            check(unsafe { (api().command_async)(self.handle, 0, args) })
        })
        .with_context(|| format!("mpv command {args:?}"))
    }

    /// Sets a property and waits for the result.
    pub fn set(&self, name: &str, value: impl Into<Node>) -> Result<()> {
        let (c_name, value) = (CString::new(name)?, value.into());
        value
            .with_raw(|raw| {
                // SAFETY: `raw` is a valid node for the duration of the call.
                check(unsafe { (api().set_property)(self.handle, c_name.as_ptr(), ffi::FORMAT_NODE, raw) })
            })
            .with_context(|| format!("mpv property {name}={value:?}"))
    }

    /// Queues a property change, so the UI never waits for mpv.
    pub fn set_async(&self, name: &str, value: impl Into<Node>) -> Result<()> {
        let (c_name, value) = (CString::new(name)?, value.into());
        value
            .with_raw(|raw| {
                // SAFETY: as in `set`; mpv copies the node before returning.
                check(unsafe { (api().set_property_async)(self.handle, 0, c_name.as_ptr(), ffi::FORMAT_NODE, raw) })
            })
            .with_context(|| format!("mpv property {name}={value:?}"))
    }

    /// Reads a property. `Node::None` means it is unavailable right now.
    pub fn get(&self, name: &str) -> Node {
        let Ok(c_name) = CString::new(name) else {
            return Node::None;
        };
        let mut raw = ffi::RawNode::default();
        // SAFETY: `raw` is a valid place for a node.
        let code = unsafe {
            (api().get_property)(self.handle, c_name.as_ptr(), ffi::FORMAT_NODE, ptr::from_mut(&mut raw).cast())
        };
        if code < 0 {
            return Node::None;
        }
        // SAFETY: mpv filled the node, and it is freed exactly once after the copy.
        unsafe {
            let node = Node::from_raw(&raw);
            (api().free_node_contents)(&mut raw);
            node
        }
    }

    /// Reports changes of a property as `Event::Property`, starting with its current value.
    pub fn observe(&self, name: &str) -> Result<()> {
        let c_name = CString::new(name)?;
        // SAFETY: the handle is live and the name terminated.
        check(unsafe { (api().observe_property)(self.handle, 0, c_name.as_ptr(), ffi::FORMAT_NODE) })
            .with_context(|| format!("observing mpv property {name}"))
    }

    /// Makes mpv stop at a point such as `on_load`, before it opens a file, and send `Event::Hook`.
    pub fn add_hook(&self, name: &str) -> Result<()> {
        let c_name = CString::new(name)?;
        // SAFETY: the handle is live and the name terminated.
        check(unsafe { (api().hook_add)(self.handle, 0, c_name.as_ptr(), 0) })
            .with_context(|| format!("mpv hook {name}"))
    }

    /// Lets mpv go on after a hook.
    pub fn continue_hook(&self, id: u64) -> Result<()> {
        // SAFETY: the handle is live; mpv refuses unknown numbers.
        check(unsafe { (api().hook_continue)(self.handle, id) })
    }

    /// Sends mpv's log messages of at least `level` as `Event::Log`.
    pub fn request_log(&self, level: &str) -> Result<()> {
        let level = CString::new(level)?;
        // SAFETY: the handle is live and the string terminated.
        check(unsafe { (api().request_log_messages)(self.handle, level.as_ptr()) })
    }

    /// Waits up to `timeout` seconds for the next event; a negative timeout waits forever. Another thread that is waiting has to finish first.
    pub fn wait_event(&self, timeout: f64) -> Event {
        let _guard = self.events.lock().unwrap_or_else(PoisonError::into_inner);
        // SAFETY: mpv returns a valid event that lives until the next call on this handle, which the guard holds off. Everything is copied out before returning.
        unsafe {
            let event = &*(api().wait_event)(self.handle, timeout);
            match event.id {
                ffi::EVENT_SHUTDOWN => Event::Shutdown,
                ffi::EVENT_START_FILE => Event::StartFile,
                ffi::EVENT_FILE_LOADED => Event::FileLoaded,
                ffi::EVENT_PLAYBACK_RESTART => Event::PlaybackRestart,
                ffi::EVENT_VIDEO_RECONFIG => Event::VideoReconfig,
                ffi::EVENT_END_FILE => {
                    let end = &*event.data.cast::<ffi::RawEndFile>();
                    Event::EndFile(match end.reason {
                        0 => EndReason::Finished,
                        2 | 3 => EndReason::Stopped,
                        4 => EndReason::Error(error_text(end.error)),
                        _ => EndReason::Other,
                    })
                }
                ffi::EVENT_PROPERTY_CHANGE => {
                    let property = &*event.data.cast::<ffi::RawProperty>();
                    let value = if property.format == ffi::FORMAT_NODE && !property.data.is_null() {
                        Node::from_raw(&*property.data.cast::<ffi::RawNode>())
                    } else {
                        Node::None
                    };
                    Event::Property { name: text(property.name), value }
                }
                ffi::EVENT_HOOK => {
                    let hook = &*event.data.cast::<ffi::RawHook>();
                    Event::Hook { name: text(hook.name), id: hook.id }
                }
                ffi::EVENT_LOG_MESSAGE => {
                    let log = &*event.data.cast::<ffi::RawLogMessage>();
                    Event::Log { level: text(log.level), prefix: text(log.prefix), text: text(log.text) }
                }
                _ => Event::None,
            }
        }
    }

    /// Makes a blocked `wait_event` return.
    pub fn wake(&self) {
        // SAFETY: the handle is live; mpv allows this from any thread.
        unsafe { (api().wakeup)(self.handle) }
    }
}

impl Drop for Mpv {
    fn drop(&mut self) {
        // SAFETY: the handle is live, and nothing can use it after drop.
        unsafe { (api().terminate_destroy)(self.handle) }
    }
}

/// Copies a C string; null becomes empty.
///
/// # Safety
/// `text` is null or points to a terminated string.
unsafe fn text(text: *const c_char) -> String {
    if text.is_null() {
        String::new()
    } else {
        // SAFETY: guaranteed by the caller.
        unsafe { CStr::from_ptr(text) }.to_string_lossy().into_owned()
    }
}

fn with_args<R>(args: &[&str], run: impl FnOnce(*mut *const c_char) -> Result<R>) -> Result<R> {
    let strings = args.iter().map(|arg| CString::new(*arg)).collect::<Result<Vec<_>, _>>()?;
    let mut pointers: Vec<_> = strings.iter().map(|arg| arg.as_ptr()).chain([ptr::null()]).collect();
    run(pointers.as_mut_ptr())
}
