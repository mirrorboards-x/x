//! The browser's clock: `Date.now()` for the wall-clock time and `performance.now()` for the
//! monotonic one. `std::time` compiles for wasm32-unknown-unknown and panics when called, which
//! is why a browser's time comes only from here.

use std::time::Duration;

use wasm_bindgen::{JsCast as _, JsValue};
use x_ports::clock::{Clock, UnixTime};

/// The wall-clock time of the browser and a monotonic time since the clock was made.
pub struct BrowserClock {
    start_milliseconds: f64,
}

impl BrowserClock {
    pub fn new() -> Self {
        Self {
            start_milliseconds: performance_now_milliseconds(),
        }
    }
}

impl Default for BrowserClock {
    fn default() -> Self {
        Self::new()
    }
}

impl Clock for BrowserClock {
    fn now(&self) -> UnixTime {
        // Whole milliseconds since 1970; a clock set before 1970 reads as 1970, as natively.
        let milliseconds = js_sys::Date::now().max(0.0);
        let seconds = (milliseconds / 1_000.0).floor();
        let below_a_second = milliseconds - seconds * 1_000.0;

        UnixTime {
            seconds: seconds as i64,
            nanoseconds: ((below_a_second * 1_000_000.0) as u32).min(999_999_999),
        }
    }

    fn monotonic(&self) -> Duration {
        let elapsed = performance_now_milliseconds() - self.start_milliseconds;

        Duration::from_secs_f64(elapsed.max(0.0) / 1_000.0)
    }
}

/// `performance.now()` of the window, the worker or Node this code runs in.
pub(crate) fn performance_now_milliseconds() -> f64 {
    // Every window, worker and Node has `performance`; without it there is no monotonic time.
    js_sys::Reflect::get(&js_sys::global(), &JsValue::from_str("performance"))
        .ok()
        .and_then(|value| value.dyn_into::<web_sys::Performance>().ok())
        .expect("the global scope gives performance.now()")
        .now()
}
