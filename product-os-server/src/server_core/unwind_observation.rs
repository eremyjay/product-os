//! Keep diagnostic callbacks from aborting an existing unwind.
extern crate std as real_std;
#[allow(unused_imports)]
use self::real_std::{
    borrow::ToOwned,
    boxed::Box,
    format,
    string::{String, ToString},
    vec,
    vec::Vec,
};

pub fn observe_safely(observe: impl FnOnce()) {
    if let Err(payload) = real_std::panic::catch_unwind(real_std::panic::AssertUnwindSafe(observe))
    {
        // A user supplied payload may panic on drop. Release ordinary payloads
        // and retain only a second panic if its destructor also panics.
        if let Err(second) =
            real_std::panic::catch_unwind(real_std::panic::AssertUnwindSafe(|| {
                drop(payload);
            }))
        {
            core::mem::forget(second);
        }
    }
}

pub fn emit(trace: &product_os_log_trace::LogTrace, event: &product_os_log_trace::Event<'_>) {
    observe_safely(|| {
        let _ = trace.emit(event);
    });
}
