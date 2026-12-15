//! What the engine needs from its host: text measurement and the real-time clock. The questions are the ones the
//! spike's .NET browser engine asks the page (JsTextBackend's lvc_js_* imports): the default family, font metrics
//! at 2048 px, advances per code point at 512 px. The wasm package answers them with the browser's canvas, the
//! conformance runner with the oracle's text table (references/text.json), native hosts with their font system.
//!
//! The engine owns its host ([`crate::Engine::set_host`]); each chart's text backend ([`crate::text::Text`]) shares
//! it. The clock is read once per engine call ([`crate::motion::Clock::read`]).

/// The host's side of text and time.
pub trait Host {
    /// The family of SKTypeface.Default.
    fn default_family(&self) -> String;
    /// [ascent, descent, leading, capHeight, xHeight] at 2048 px, positive, for a family (UTF-16), weight and slant.
    fn font_metrics(&self, family: &[u16], weight: i32, slant: i32) -> [f32; 5];
    /// One advance per code point of `text` at 512 px (HarfBuzz's scale in SKShaper), kerning on the pair's first.
    fn shape(&self, family: &[u16], weight: i32, slant: i32, text: &[u16]) -> Vec<i32>;
    /// Real time in milliseconds (performance.now in a browser); only read while the clock is not controlled.
    fn now_ms(&self) -> f64;
    /// Whether a font family exists (SKTypeface.FromFamilyName falls back to the default family when not).
    fn has_family(&self, family: &[u16]) -> bool;
    /// The local date and time as DateTime ticks (DateTime.Now: 100 ns since 0001-01-01, the local time zone):
    /// the expressions' `now()`.
    fn now_ticks(&self) -> i64;
}

/// A fixed fake font (every advance 285 at 512 px), so unit tests can lay text out without a host; no font family
/// but the default; the system clock.
pub struct FakeHost;

impl Host for FakeHost {
    fn default_family(&self) -> String {
        "Helvetica".into()
    }
    fn font_metrics(&self, _family: &[u16], _weight: i32, _slant: i32) -> [f32; 5] {
        [1577.0, 471.0, 0.0, 1469.0, 1071.0]
    }
    fn shape(&self, _family: &[u16], _weight: i32, _slant: i32, text: &[u16]) -> Vec<i32> {
        char::decode_utf16(text.iter().copied()).map(|_| 285).collect()
    }
    fn now_ms(&self) -> f64 {
        0.0
    }
    fn has_family(&self, _family: &[u16]) -> bool {
        false
    }
    fn now_ticks(&self) -> i64 {
        system_ticks()
    }
}

/// The system clock in UTC as DateTime ticks (no time zone tables in the engine), 0 where there is none (wasm).
pub fn system_ticks() -> i64 {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
        // 0001-01-01 to 1970-01-01 is 621355968000000000 ticks
        621_355_968_000_000_000 + (since.as_nanos() / 100) as i64
    }
    #[cfg(target_arch = "wasm32")]
    0
}
