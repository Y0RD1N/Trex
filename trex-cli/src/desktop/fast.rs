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
/// Sin cambios apreciables durante este tiempo, la pantalla se da por asentada.
/// Un resaltado bajo el puntero se pinta antes que el desplazamiento o el texto
/// que lo sigue: con menos margen se entregaba la pantalla a medias.
const QUIET: Duration = Duration::from_millis(120);
/// Si la entrada todavía no ha cambiado nada apreciable, margen para que el programa pinte.
const NO_CHANGE: Duration = Duration::from_millis(240);
/// Lo más que espera el modo automático (vídeos, páginas que cargan).
const LIMIT: Duration = Duration::from_millis(800);
/// Píxeles de pantalla que puede variar un indicador de carga o un cursor de texto
/// sin que cuente como un cambio de contenido.
const MINOR: u64 = 288;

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
    /// Lo que seguía cambiando al entregar la imagen, en sus píxeles.
    pub moving: Option<[u32; 4]>,
    pub frames: usize,
    pub elapsed: Duration,
}

/// Cuánto esperar tras una entrada. `settleMs` es un máximo: se entrega antes si la
/// pantalla ya cambió y lleva quieta (también los indicadores de carga) un tercio
/// de lo pedido. Quien pide una espera larga cuenta con una respuesta lenta.
#[derive(Clone, Copy)]
pub(super) struct Wait {
    limit: Duration,
    asked: bool,
}
impl Wait {
    pub fn new(settle: Option<u64>) -> Self {
        Self {
            limit: settle.map_or(LIMIT, Duration::from_millis),
            asked: settle.is_some(),
        }
    }
    /// `quiet`: sin cambios apreciables. `still`: sin ningún cambio visible.
    fn ready(self, elapsed: Duration, quiet: Duration, still: Duration, changed: bool) -> bool {
        if elapsed >= self.limit {
            true
        } else if self.asked {
            changed && still >= (self.limit / 3).max(QUIET)
        } else {
            quiet >= QUIET && (changed || elapsed >= NO_CHANGE)
        }
    }
}

/// Sigue los fotogramas de una zona y decide cuándo la pantalla se ha asentado.
struct Tracker {
    wait: Wait,
    /// Cambios de hasta estos píxeles de imagen son un indicador o un cursor.
    minor: u32,
    /// Lo que el modelo vio antes de la entrada.
    before: Option<Arc<RgbaImage>>,
    /// El fotograma del último cambio apreciable. Comparar con él, y no con el
    /// anterior, suma los cambios pequeños: un texto que aparece letra a letra.
    anchor: Option<Arc<RgbaImage>>,
    last: Option<Arc<RgbaImage>>,
    focus: Option<(usize, u32)>,
    quiet_since: Instant,
    still_since: Instant,
    moving: Option<[u32; 4]>,
}
impl Tracker {
    fn new(o: &Observation, wait: Wait, now: Instant) -> Self {
        let (w, full) = (u64::from(o.width), u64::from(o.region[2].max(1)));
        Self {
            wait,
            minor: (MINOR * w * w / (full * full)).max(8) as u32,
            before: o.frame.clone(),
            anchor: o.frame.clone(),
            last: None,
            focus: o.focus,
            quiet_since: now,
            still_since: now,
            moving: None,
        }
    }
    /// La última entrada acaba de enviarse: lo quieto que estuviera antes no cuenta.
    fn completed(&mut self, at: Instant) {
        self.quiet_since = at;
        self.still_since = at;
    }
    fn push(&mut self, at: Instant, pixels: &Arc<RgbaImage>, focus: Option<(usize, u32)>) {
        let previous = self.last.as_ref().or(self.before.as_ref());
        if let Some((area, _)) = previous.and_then(|p| changed_area(p, pixels)) {
            self.still_since = at;
            self.moving = Some(area);
        }
        let shifted = self
            .anchor
            .as_ref()
            .is_none_or(|p| changed_area(p, pixels).is_some_and(|(_, count)| count > self.minor));
        // Al activar una ventana el foco pasa por estados intermedios.
        if shifted || focus != self.focus {
            self.quiet_since = at;
            self.still_since = at;
            self.focus = focus;
            self.anchor = Some(pixels.clone());
        }
        self.last = Some(pixels.clone());
    }
    /// Si ya se puede entregar el último fotograma, y si la pantalla está asentada.
    fn ready(&self, now: Instant, completed: Instant) -> Option<bool> {
        let quiet = now.saturating_duration_since(self.quiet_since);
        let still = now.saturating_duration_since(self.still_since);
        let changed = match (&self.before, &self.last) {
            (Some(before), Some(last)) => {
                changed_area(before, last).is_some_and(|(_, count)| count > self.minor)
            }
            _ => true,
        };
        self.wait
            .ready(now.saturating_duration_since(completed), quiet, still, changed)
            .then(|| quiet >= QUIET.min(self.wait.limit / 3))
    }
    fn moving(&self, now: Instant) -> Option<[u32; 4]> {
        self.moving
            .filter(|_| now.saturating_duration_since(self.still_since) < QUIET)
    }
}

fn observe(
    o: &Observation,
    wait: Wait,
    done: mpsc::Receiver<Instant>,
    cancel: &CancellationToken,
) -> Result<Sample> {
    let _dpi = windows::DpiScope::enter()?;
    let monitor = xcap::Monitor::all()?
        .into_iter()
        .find(|m| m.id().ok() == Some(o.monitor))
        .context("monitor disconnected during observation")?;
    let mut resizer = Resizer::new();
    let mut tracker = Tracker::new(o, wait, Instant::now());
    let mut completed = None;
    let mut frames = 0;
    loop {
        ensure!(!cancel.is_cancelled(), "desktop observation cancelled");
        if completed.is_none() {
            match done.try_recv() {
                Ok(at) => {
                    completed = Some(at);
                    tracker.completed(at);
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
        let pixels = Arc::new(resize(
            read(&monitor, o.region, o.feed.as_ref(), &mut "gdi")?,
            (o.width, o.height),
            &mut resizer,
        )?);
        frames += 1;
        tracker.push(start, &pixels, focus);
        if let Some(at) = completed {
            if let Some(stable) = tracker.ready(start, at) {
                // Si la ventana activa cambia justo ahora, la imagen es de la anterior.
                if focus == windows::focus() || start.saturating_duration_since(at) >= wait.limit {
                    windows::validate_monitor(
                        o.monitor, o.origin_x, o.origin_y, o.screen.0, o.screen.1,
                    )?;
                    let moving = tracker.moving(start);
                    drop(tracker);
                    return Ok(Sample {
                        pixels: Arc::try_unwrap(pixels).unwrap_or_else(|shared| (*shared).clone()),
                        focus,
                        stable,
                        moving,
                        frames,
                        elapsed: at.elapsed(),
                    });
                }
            }
        }
        if let Some(delay) = INTERVAL.checked_sub(start.elapsed()) {
            std::thread::sleep(delay);
        }
    }
}

// Overlap sampling with batches and drags. The end signal is checked BEFORE
// starting a capture, so a frame in flight at the last input cannot be returned.
pub(super) struct Stream {
    wait: Wait,
    done: Option<mpsc::Sender<Instant>>,
    worker: Option<JoinHandle<Result<Sample>>>,
}

impl Stream {
    pub fn start(
        o: &Observation,
        wait: Wait,
        cancel: &CancellationToken,
        overlap: bool,
    ) -> Result<Self> {
        if !overlap {
            return Ok(Self {
                wait,
                done: None,
                worker: None,
            });
        }
        let (tx, rx) = mpsc::channel();
        let (o, cancel) = (o.clone(), cancel.clone());
        let worker = std::thread::Builder::new()
            .name("trex-desktop-frame".into())
            .spawn(move || observe(&o, wait, rx, &cancel))?;
        Ok(Self {
            wait,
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
        observe(o, self.wait, rx, cancel)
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

    const W: u32 = 1280;
    const H: u32 = 800;
    const WINDOW: Option<(usize, u32)> = Some((1, 1));

    fn blank() -> RgbaImage {
        RgbaImage::from_pixel(W, H, image::Rgba([20, 20, 20, 255]))
    }
    fn paint(image: &mut RgbaImage, [x, y, w, h]: [u32; 4], level: u8) {
        for row in y..y + h {
            for col in x..x + w {
                image.put_pixel(col, row, image::Rgba([level, level, level, 255]));
            }
        }
    }
    fn observation() -> Observation {
        Observation {
            token: "o1".into(),
            width: W,
            height: H,
            region: [0, 0, 1920, 1200],
            screen: (1920, 1200),
            uses: 1,
            origin_x: 0,
            origin_y: 0,
            captured_at: Instant::now(),
            generation: 0,
            monitor: 0,
            feed: None,
            focus: WINDOW,
            frame: Some(Arc::new(blank())),
        }
    }
    /// Reproduce una pantalla cada 16 ms desde la entrada y devuelve cuándo se
    /// entrega la imagen, si se da por asentada y qué seguía moviéndose.
    fn replay(
        settle: Option<u64>,
        screen: impl Fn(u64, &mut RgbaImage) -> Option<(usize, u32)>,
    ) -> (u64, bool, Option<[u32; 4]>) {
        let at = Instant::now();
        let mut tracker = Tracker::new(&observation(), Wait::new(settle), at);
        tracker.completed(at);
        for ms in (0..5000).step_by(16) {
            let now = at + Duration::from_millis(ms);
            let mut image = blank();
            let focus = screen(ms, &mut image);
            tracker.push(now, &Arc::new(image), focus);
            if let Some(stable) = tracker.ready(now, at) {
                return (ms, stable, tracker.moving(now));
            }
        }
        panic!("never delivered");
    }
    /// El indicador de carga de una pestaña, en otra posición cada 80 ms.
    fn spinner(ms: u64, image: &mut RgbaImage) {
        paint(image, [952 + (ms / 80 % 3) as u32 * 4, 10, 4, 12], 200);
    }

    #[test]
    fn a_hover_highlight_is_not_the_end_of_a_scroll() {
        let (ms, stable, moving) = replay(None, |ms, image| {
            if ms >= 16 { paint(image, [219, 540, 1000, 33], 80); }
            if ms >= 100 { paint(image, [219, 204, 1014, 530], 140); }
            WINDOW
        });
        assert!((220..300).contains(&ms) && stable && moving.is_none(), "{ms}");
    }

    #[test]
    fn text_that_appears_letter_by_letter_is_awaited() {
        // Cada letra es un cambio pequeño; la última sale a los 600 ms.
        let (ms, stable, _) = replay(None, |ms, image| {
            paint(image, [260, 45, (ms.min(600) / 30) as u32 * 7 + 1, 9], 200);
            WINDOW
        });
        assert!((600..800).contains(&ms) && stable, "{ms}");
    }

    #[test]
    fn a_loading_indicator_does_not_exhaust_the_wait_and_is_reported() {
        let (ms, stable, moving) = replay(None, |ms, image| {
            if ms >= 48 { paint(image, [0, 70, W, 600], 250); }
            spinner(ms, image);
            WINDOW
        });
        assert!((160..260).contains(&ms) && stable, "{ms}");
        assert!(moving.is_some_and(|[x, y, w, h]| x >= 952 && y >= 10 && w <= 12 && h <= 12));
    }

    #[test]
    fn continuous_motion_and_no_change_are_bounded() {
        let (ms, stable, moving) = replay(None, |ms, image| {
            paint(image, [100, 100, 600, 400], (ms / 16 % 2) as u8 * 200);
            WINDOW
        });
        assert!((800..832).contains(&ms) && !stable && moving.is_some(), "{ms}");
        let (ms, stable, moving) = replay(None, |_, _| WINDOW);
        assert!((240..272).contains(&ms) && stable && moving.is_none(), "{ms}");
    }

    #[test]
    fn activating_another_window_restarts_the_wait() {
        let (ms, stable, _) = replay(None, |ms, image| {
            if ms >= 32 { paint(image, [0, 0, W, 700], 250); }
            match ms { 0..=31 => WINDOW, 32..=127 => None, _ => Some((2, 2)) }
        });
        assert!((248..300).contains(&ms) && stable, "{ms}");
    }

    #[test]
    fn settle_is_a_maximum_that_still_waits_for_slow_answers() {
        // Un menú que se abre enseguida no agota la espera pedida.
        let menu = |ms: u64, image: &mut RgbaImage| {
            if ms >= 48 { paint(image, [300, 200, 200, 300], 250); }
            WINDOW
        };
        let (ms, stable, _) = replay(Some(900), menu);
        assert!((348..400).contains(&ms) && stable, "{ms}");
        // Los resultados llegan tras 770 ms en los que solo gira el indicador.
        let (ms, _, _) = replay(Some(1800), |ms, image| {
            if ms >= 280 { paint(image, [0, 70, W, 100], 250); }
            if ms >= 1050 { paint(image, [215, 200, 1000, 500], 120); }
            if ms < 1100 { spinner(ms, image); }
            WINDOW
        });
        assert!((1650..1800).contains(&ms), "{ms}");
        // Sin cambios apreciables se respeta lo pedido, y 0 captura enseguida.
        assert!((512..544).contains(&replay(Some(500), |_, _| WINDOW).0));
        assert_eq!(replay(Some(0), menu).0, 0);
        // Una espera corta que llega a su tope no pide volver a mirar.
        let (ms, stable, _) = replay(Some(130), menu);
        assert!((130..150).contains(&ms) && stable, "{ms}");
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
