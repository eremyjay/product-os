mod automation_ws;
mod stitch;

pub use automation_ws::{
    parse_screenshot_payload, ScreenshotCapture, ScreenshotCaptureDiagnostics,
    ScreenshotChunkCapture, ScreenshotMode,
};
