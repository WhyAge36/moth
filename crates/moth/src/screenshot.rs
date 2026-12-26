//! Developer aid (feature `screenshot`): with `MOTH_SCREENSHOT=<path>`, render
//! the window to a PNG a few seconds after it opens, then quit. Window corners
//! and shadow are drawn by the OS and do not appear in the image.

use iced::{Task, window};

use crate::Msg;

#[cfg(not(feature = "screenshot"))]
pub fn after_open(_id: window::Id) -> Task<Msg> {
    Task::none()
}

/// With `MOTH_SCREENSHOT_COMPOSE` set, open a reply (or, with `forward`, a
/// forward of the newest mail with attachments) at startup and capture that
/// window instead of the main one.
pub fn compose() -> bool {
    cfg!(feature = "screenshot") && std::env::var_os("MOTH_SCREENSHOT_COMPOSE").is_some()
}

/// With `MOTH_SCREENSHOT_TOAST` set, show a toast at startup.
pub fn toast() -> bool {
    cfg!(feature = "screenshot") && std::env::var_os("MOTH_SCREENSHOT_TOAST").is_some()
}

/// With `MOTH_SCREENSHOT_SENT` set, start in the Sent folder.
pub fn sent() -> bool {
    cfg!(feature = "screenshot") && std::env::var_os("MOTH_SCREENSHOT_SENT").is_some()
}

/// `MOTH_SCREENSHOT_COMPOSE=complete:<text>`: a new mail with `<text>` typed
/// into To, to show address completion.
pub fn complete() -> Option<String> {
    if !compose() {
        return None;
    }
    std::env::var("MOTH_SCREENSHOT_COMPOSE")
        .ok()?
        .strip_prefix("complete:")
        .map(str::to_owned)
}

pub fn forward() -> bool {
    compose() && std::env::var("MOTH_SCREENSHOT_COMPOSE").is_ok_and(|v| v == "forward")
}

#[cfg(feature = "screenshot")]
pub fn after_open(id: window::Id) -> Task<Msg> {
    let Some(path) = std::env::var_os("MOTH_SCREENSHOT") else {
        return Task::none();
    };
    let delay: u64 = std::env::var("MOTH_SCREENSHOT_DELAY")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(6);
    Task::perform(
        async move { std::thread::sleep(std::time::Duration::from_secs(delay)) },
        |()| (),
    )
    .then(move |()| window::screenshot(id))
    .then(move |shot| {
        if let Err(e) = save(&path, &shot) {
            eprintln!("moth: screenshot failed: {e}");
        }
        iced::exit()
    })
}

#[cfg(feature = "screenshot")]
fn save(
    path: &std::ffi::OsStr,
    shot: &window::Screenshot,
) -> Result<(), Box<dyn std::error::Error>> {
    let file = std::io::BufWriter::new(std::fs::File::create(path)?);
    let mut encoder = png::Encoder::new(file, shot.size.width, shot.size.height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.write_header()?.write_image_data(&shot.rgba)?;
    Ok(())
}
