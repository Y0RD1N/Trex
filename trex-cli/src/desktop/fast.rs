//! Opt-in Windows capture. Only the final frame is encoded and returned.
//! No persistent recorder, image backlog or capture between tool calls.
use super::*;
use fast_image_resize::{
    images::{Image, ImageRef},
    FilterType, PixelType, ResizeAlg, ResizeOptions, Resizer,
};
use image::RgbaImage;
use std::sync::mpsc::{self, TryRecvError};
use std::thread::JoinHandle;

const INTERVAL: Duration = Duration::from_millis(16);
const STABLE: Duration = Duration::from_millis(24);
const QUIET: Duration = Duration::from_millis(160);
const LIMIT: Duration = Duration::from_millis(280);

fn resize(src: RgbaImage, (width, height): (u32, u32), resizer: &mut Resizer) -> Result<RgbaImage> {
    if src.dimensions() == (width, height) {
        return Ok(src);
    }
    // xcap gives opaque RGBA. Preserve text quality and the same pixel grid as frame().
    let input = ImageRef::new(src.width(), src.height(), src.as_raw(), PixelType::U8x4)?;
    let mut output = Image::new(width, height, PixelType::U8x4);
    let options = ResizeOptions::new()
        .resize_alg(ResizeAlg::Convolution(FilterType::CatmullRom))
        .use_alpha(false);
    resizer.resize(&input, &mut output, &options)?;
    RgbaImage::from_raw(width, height, output.into_vec()).context("invalid resized desktop")
}

fn read(
    monitor: &xcap::Monitor,
    [x, y, w, h]: [u32; 4],
    feed: Option<&gpu::Feed>,
    backend: &mut &'static str,
) -> Result<RgbaImage> {
    windows::ensure_interactive()?;
    if let Some(feed) = feed {
        if let Ok((pixels, name)) = feed.read(monitor, [x, y, w, h]) {
            *backend = name;
            return Ok(pixels);
        }
    }
    *backend = "gdi";
    let image = monitor.capture_region(x, y, w, h)?;
    ensure!(
        image.dimensions() == (w, h),
        "screen resized during capture"
    );
    Ok(image)
}

pub(super) fn screenshot(
    selected: Option<u32>,
    region: Option<[u32; 4]>,
    edge: u32,
    feed: Option<&gpu::Feed>,
    backend: &mut &'static str,
) -> Result<(Framed, i32, i32, u32)> {
    let monitor = xcap::Monitor::all()?
        .into_iter()
        .find(|m| {
            selected.map_or_else(
                || m.is_primary().unwrap_or(false),
                |id| m.id().ok() == Some(id),
            )
        })
        .context("selected monitor unavailable; use desktop_monitors")?;
    let (x, y, id) = (monitor.x()?, monitor.y()?, monitor.id()?);
    let screen = (monitor.width()?, monitor.height()?);
    ensure!(
        u64::from(screen.0) * u64::from(screen.1) <= 16_000_000,
        "desktop dimensions unsupported"
    );
    let (region, width, height) = frame_layout(screen, region, edge)?;
    let pixels = resize(
        read(&monitor, region, feed, backend)?,
        (width, height),
        &mut Resizer::new(),
    )?;
    windows::validate_monitor(id, x, y, screen.0, screen.1)?;
    Ok((
        Framed {
            png: png(&pixels)?,
            pixels,
            width,
            height,
            region,
            screen,
        },
        x,
        y,
        id,
    ))
}

pub(super) struct Sample {
    pub pixels: RgbaImage,
    pub focus: Option<(usize, u32)>,
    pub stable: bool,
    pub frames: usize,
    pub elapsed: Duration,
}

// A quiet frame immediately after a click can still belong to the previous UI.
// Allow delayed paints, and bound the wait for animated windows.
fn ready(elapsed: Duration, quiet: Duration, changed: bool) -> bool {
    quiet >= STABLE
        && if changed {
            elapsed >= STABLE
        } else {
            elapsed >= QUIET
        }
}

fn observe(
    o: &Observation,
    done: mpsc::Receiver<Instant>,
    cancel: &CancellationToken,
) -> Result<Sample> {
    let _dpi = windows::DpiScope::enter()?;
    let monitor = xcap::Monitor::all()?
        .into_iter()
        .find(|m| m.id().ok() == Some(o.monitor))
        .context("monitor disconnected during observation")?;
    let mut resizer = Resizer::new();
    let mut last: Option<RgbaImage> = None;
    let mut quiet_since = Instant::now();
    let mut completed = None;
    let mut frames = 0;
    loop {
        ensure!(!cancel.is_cancelled(), "desktop observation cancelled");
        if completed.is_none() {
            match done.try_recv() {
                Ok(at) => {
                    completed = Some(at);
                    quiet_since = at;
                }
                Err(TryRecvError::Empty) => (),
                Err(TryRecvError::Disconnected) => bail!("desktop input stopped"),
            }
        }
        let start = Instant::now();
        let focus = windows::focus();
        ensure!(
            (
                monitor.x()?,
                monitor.y()?,
                monitor.width()?,
                monitor.height()?
            ) == (o.origin_x, o.origin_y, o.screen.0, o.screen.1),
            "screen changed during input"
        );
        let pixels = resize(
            read(&monitor, o.region, o.feed.as_ref(), &mut "gdi")?,
            (o.width, o.height),
            &mut resizer,
        )?;
        frames += 1;
        if last
            .as_ref()
            .is_none_or(|p| changed_box(p, &pixels).is_some())
        {
            quiet_since = start;
        }
        if let Some(at) = completed {
            let elapsed = start.duration_since(at);
            let changed = o
                .frame
                .as_deref()
                .is_none_or(|p| changed_box(p, &pixels).is_some());
            let stable = ready(elapsed, start.duration_since(quiet_since), changed);
            if stable || elapsed >= LIMIT {
                ensure!(
                    focus == windows::focus(),
                    "foreground changed during observation"
                );
                windows::validate_monitor(
                    o.monitor, o.origin_x, o.origin_y, o.screen.0, o.screen.1,
                )?;
                return Ok(Sample {
                    pixels,
                    focus,
                    stable,
                    frames,
                    elapsed: at.elapsed(),
                });
            }
        }
        last = Some(pixels);
        if let Some(delay) = INTERVAL.checked_sub(start.elapsed()) {
            std::thread::sleep(delay);
        }
    }
}

// Overlap sampling with batches and drags. The end signal is checked BEFORE
// starting a capture, so a frame in flight at the last input cannot be returned.
pub(super) struct Stream {
    done: Option<mpsc::Sender<Instant>>,
    worker: Option<JoinHandle<Result<Sample>>>,
}

impl Stream {
    pub fn start(o: &Observation, cancel: &CancellationToken, overlap: bool) -> Result<Self> {
        if !overlap {
            return Ok(Self {
                done: None,
                worker: None,
            });
        }
        let (tx, rx) = mpsc::channel();
        let (o, cancel) = (o.clone(), cancel.clone());
        let worker = std::thread::Builder::new()
            .name("trex-desktop-frame".into())
            .spawn(move || observe(&o, rx, &cancel))?;
        Ok(Self {
            done: Some(tx),
            worker: Some(worker),
        })
    }

    pub fn finish(mut self, o: &Observation, cancel: &CancellationToken) -> Result<Sample> {
        let at = Instant::now();
        if let Some(worker) = self.worker.take() {
            if let Some(tx) = self.done.take() {
                let _ = tx.send(at);
            }
            return worker
                .join()
                .map_err(|_| anyhow::anyhow!("capture worker failed"))?;
        }
        let (tx, rx) = mpsc::channel();
        tx.send(at)?;
        observe(o, rx, cancel)
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        self.done.take();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waits_for_paint_and_stability() {
        let ms = Duration::from_millis;
        assert!(!ready(ms(18), ms(18), true));
        assert!(!ready(ms(60), ms(6), true));
        assert!(ready(ms(60), ms(30), true));
        assert!(!ready(ms(60), ms(60), false));
        assert!(ready(ms(180), ms(180), false));
    }

    #[test]
    fn scaling_is_consistent_for_regions_and_opaque_pixels() {
        let screen = (3840, 2160);
        let (region, w, h) = frame_layout(screen, Some([400, 200, 1600, 900]), 768).unwrap();
        assert_eq!((w, h), (768, 432));
        assert_eq!(frame_point(384, 216, w, h, region).unwrap(), (1201, 651));
        let color = image::Rgba([12, 44, 100, 255]);
        let input = RgbaImage::from_pixel(1600, 900, color);
        let pixels = resize(input, (w, h), &mut Resizer::new()).unwrap();
        assert_eq!(pixels.dimensions(), (w, h));
        assert!(pixels.pixels().all(|p| *p == color));
        assert!(frame_layout(screen, Some([3800, 0, 100, 90]), 768).is_err());
    }
}
