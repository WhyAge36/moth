//! Developer aid (feature `screenshot`): render a window to a PNG a few
//! seconds after it opens, then quit. Window corners and shadow are drawn
//! by the OS and do not appear in the image.

use iced::{Task, window};

/// With `<PREFIX>_SCREENSHOT=<path>` set, waits `<PREFIX>_SCREENSHOT_DELAY`
/// seconds (6 by default), saves window `id` to the path and exits.
pub fn after_open<M: Send + 'static>(id: window::Id, prefix: &str) -> Task<M> {
    let Some(path) = std::env::var_os(format!("{prefix}_SCREENSHOT")) else {
        return Task::none();
    };
    let delay: u64 = std::env::var(format!("{prefix}_SCREENSHOT_DELAY"))
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(6);
    let name = prefix.to_lowercase();
    Task::perform(
        // Wait on another thread: a blocking sleep here would stall the
        // app's runtime, and with it animation frames.
        async move {
            let (done, wait) = iced::futures::channel::oneshot::channel();
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_secs(delay));
                let _ = done.send(());
            });
            let _ = wait.await;
        },
        |()| (),
    )
    .then(move |()| window::screenshot(id))
    .then(move |shot| {
        if let Err(e) = save(&path, &shot) {
            eprintln!("{name}: screenshot failed: {e}");
        }
        iced::exit()
    })
}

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
