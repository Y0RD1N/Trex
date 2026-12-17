//! Opt-in local benchmark. No mouse/keyboard events, saved pixels, or provider calls.
use super::*;

#[test]
#[ignore = "reads the primary screen in memory; run only on an interactive test desktop"]
fn measure_observation_latency() -> Result<()> {
    for fast in [false, true] {
        println!("fast = {fast}");
        measure(fast)?;
    }
    Ok(())
}

fn measure(fast: bool) -> Result<()> {
    let _dpi = windows::DpiScope::enter()?;
    let mut lease = DesktopLease(tempfile::tempfile()?);
    let cancel = CancellationToken::new();
    let mut timings = Vec::new();
    for _ in 0..11 {
        let start = Instant::now();
        let (f, origin_x, origin_y, monitor) = if fast {
            fast::screenshot(None, None, SCREENSHOT_EDGE, None, &mut "gdi")?
        } else {
            let (image, x, y, id) = capture(None)?;
            (frame(image, None, SCREENSHOT_EDGE)?, x, y, id)
        };
        let initial = start.elapsed();
        // Simulate a small control changing without touching any application.
        let mut before = f.pixels;
        for y in 0..24.min(f.height) {
            for x in 0..80.min(f.width) {
                before.get_pixel_mut(x, y).0[0] ^= 128;
            }
        }
        let observation = Observation {
            token: String::new(),
            width: f.width,
            height: f.height,
            region: f.region,
            screen: f.screen,
            uses: OBSERVATION_USES,
            origin_x,
            origin_y,
            monitor,
            feed: None,
            captured_at: Instant::now(),
            generation: 0,
            focus: windows::focus(),
            frame: Some(Arc::new(before)),
        };
        let start = Instant::now();
        let (_, image, _) = if fast {
            let stream = fast::Stream::start(&observation, fast::Wait::new(None), &cancel, false)?;
            fast_after(
                stream,
                &observation,
                AfterCapture::Changed,
                &mut lease,
                &cancel,
                &mut None,
            )?
        } else {
            after_capture(
                &observation,
                AfterCapture::Changed,
                SETTLE_MS,
                &mut lease,
                &cancel,
                &mut None,
            )?
        };
        ensure!(image.is_some(), "did not detect the simulated change");
        timings.push([initial, start.elapsed()]);
        if fast && timings.len() == 1 {
            // Real worker, no real inputs. Verify a fresh frame after the batch,
            // cancellation and early shutdown while a grab is in progress.
            let stream = fast::Stream::start(&observation, fast::Wait::new(None), &cancel, true)?;
            std::thread::sleep(Duration::from_millis(70));
            let sample = stream.finish(&observation, &cancel)?;
            ensure!(sample.frames >= 2 && sample.elapsed >= Duration::from_millis(24));
            let stop = CancellationToken::new();
            let pending = fast::Stream::start(&observation, fast::Wait::new(None), &stop, true)?;
            stop.cancel();
            ensure!(pending.finish(&observation, &stop).is_err());
            drop(fast::Stream::start(&observation, fast::Wait::new(None), &cancel, true)?);
        }
    }
    for (index, label) in ["initial PNG", "after change"].iter().enumerate() {
        timings.sort_by_key(|times| times[index]);
        println!(
            "{label}: median {:?}, max {:?}",
            timings[5][index], timings[10][index]
        );
    }
    Ok(())
}
