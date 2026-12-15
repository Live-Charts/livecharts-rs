//! The library's font: Open Sans 3.003, the oracle's font files (oracle/fonts, SIL Open Font License 1.1,
//! oracle/fonts/OFL.txt), bundled in the binary. The built-in text backend measures with it and the painter draws
//! with it, so a chart laid out by the library is painted with the font it was measured with.

/// The family every text resolves to (the oracle's `FontFiles.Family`).
pub const FAMILY: &str = "Open Sans";

/// Regular, bold, italic, bold italic (the oracle's order).
pub static FILES: [&[u8]; 4] = [
    include_bytes!("../../../oracle/fonts/OpenSans-Regular.ttf"),
    include_bytes!("../../../oracle/fonts/OpenSans-Bold.ttf"),
    include_bytes!("../../../oracle/fonts/OpenSans-Italic.ttf"),
    include_bytes!("../../../oracle/fonts/OpenSans-BoldItalic.ttf"),
];
