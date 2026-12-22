//! Read-only perception scoped to the foreground and the requested physical region.
//! The voice bridge has a separate, explicitly browser-scoped tab selector.
//! Names, never ValuePattern contents. OCR is evidence for reading, never a click target.
use super::*;
use ::windows::{
    core::Interface,
    Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap},
    Media::Ocr::OcrEngine,
    Storage::Streams::DataWriter,
    Win32::{
        Foundation::{HWND, POINT},
        System::Com::*,
        UI::{
            Accessibility::*,
            WindowsAndMessaging::{GetAncestor, WindowFromPoint, GA_ROOT},
        },
    },
};
use serde::Serialize;
pub(super) mod tabs;

struct Apartment;
impl Apartment {
    fn enter() -> Result<Self> {
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        }
        Ok(Self)
    }
}
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Control {
    pub name: String,
    pub role: &'static str,
    pub x: u32,
    pub y: u32,
    #[serde(skip)]
    pub point: (i32, i32),
}

pub fn hit(window: usize, point: (i32, i32)) -> bool {
    unsafe {
        let hwnd = WindowFromPoint(POINT {
            x: point.0,
            y: point.1,
        });
        !hwnd.0.is_null() && GetAncestor(hwnd, GA_ROOT).0 as usize == window
    }
}

fn visible(o: &Observation, x: i32, y: i32) -> Option<(u32, u32)> {
    let [left, top, w, h] = o.region;
    let dx = u32::try_from(x.checked_sub(o.origin_x)?)
        .ok()?
        .checked_sub(left)?;
    let dy = u32::try_from(y.checked_sub(o.origin_y)?)
        .ok()?
        .checked_sub(top)?;
    if dx >= w || dy >= h {
        return None;
    }
    Some((
        (dx as u64 * o.width as u64 / w as u64) as u32,
        (dy as u64 * o.height as u64 / h as u64) as u32,
    ))
}

pub fn controls(o: &Observation, cancel: &CancellationToken) -> Result<Vec<Control>> {
    let (window, _) = o.focus.context("no foreground window")?;
    ensure!(windows::focus() == o.focus, "foreground changed");
    let _apartment = Apartment::enter()?;
    let mut found = Vec::new();
    unsafe {
        let automation: IUIAutomation =
            CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)?;
        let config = automation.cast::<IUIAutomation2>()?;
        config.SetConnectionTimeout(500)?;
        config.SetTransactionTimeout(750)?;
        let root = automation.ElementFromHandle(HWND(window as _))?;
        let request = automation.CreateCacheRequest()?;
        for prop in [
            UIA_NamePropertyId,
            UIA_ControlTypePropertyId,
            UIA_BoundingRectanglePropertyId,
            UIA_IsPasswordPropertyId,
            UIA_IsEnabledPropertyId,
            UIA_IsOffscreenPropertyId,
        ] {
            request.AddProperty(prop)?;
        }
        let list = root.FindAllBuildCache(
            TreeScope_Descendants,
            &automation.ControlViewCondition()?,
            &request,
        )?;
        let n = list.Length()?;
        ensure!(
            n <= 4000,
            "too many controls to verify an unambiguous target"
        );
        for i in 0..n {
            ensure!(!cancel.is_cancelled(), "cancelled during control lookup");
            let el = list.GetElement(i)?;
            if el.CachedIsPassword()?.as_bool()
                || !el.CachedIsEnabled()?.as_bool()
                || el.CachedIsOffscreen()?.as_bool()
            {
                continue;
            }
            #[allow(non_upper_case_globals)]
            let role = match el.CachedControlType()? {
                UIA_ButtonControlTypeId => "button",
                UIA_EditControlTypeId => "edit",
                UIA_HyperlinkControlTypeId => "link",
                UIA_CheckBoxControlTypeId => "checkbox",
                UIA_MenuItemControlTypeId => "menu",
                UIA_TabItemControlTypeId => "tab",
                UIA_ListItemControlTypeId => "item",
                UIA_ComboBoxControlTypeId => "combo",
                UIA_RadioButtonControlTypeId => "radio",
                UIA_TreeItemControlTypeId => "tree",
                _ => continue,
            };
            let rect = el.CachedBoundingRectangle()?;
            if rect.right <= rect.left || rect.bottom <= rect.top {
                continue;
            }
            let point = (
                rect.left.midpoint(rect.right),
                rect.top.midpoint(rect.bottom),
            );
            let Some((x, y)) = visible(o, point.0, point.1) else {
                continue;
            };
            if !hit(window, point) {
                continue;
            }
            let name = el.CachedName()?.to_string();
            let name = name.trim();
            if name.is_empty() || name.len() > 160 || name.chars().any(char::is_control) {
                continue;
            }
            found.push(Control {
                name: name.to_string(),
                role,
                x,
                y,
                point,
            });
        }
    }
    ensure!(windows::focus() == o.focus, "foreground changed");
    Ok(found)
}

pub fn ocr(image: &image::RgbaImage) -> Result<Vec<Control>> {
    let _apartment = Apartment::enter()?;
    let engine = OcrEngine::TryCreateFromUserProfileLanguages()?;
    let writer = DataWriter::new()?;
    let mut bgra = image.as_raw().clone();
    for p in bgra.chunks_exact_mut(4) {
        p.swap(0, 2);
        p[3] = 255;
    }
    writer.WriteBytes(&bgra)?;
    let bitmap = SoftwareBitmap::CreateCopyFromBuffer(
        &writer.DetachBuffer()?,
        BitmapPixelFormat::Bgra8,
        image.width() as i32,
        image.height() as i32,
    )?;
    let result = engine.RecognizeAsync(&bitmap)?.join()?;
    let mut lines = Vec::new();
    for line in result.Lines()?.into_iter().take(100) {
        let words = line.Words()?;
        if words.Size()? == 0 {
            continue;
        }
        let a = words.GetAt(0)?.BoundingRect()?;
        let b = words.GetAt(words.Size()? - 1)?.BoundingRect()?;
        let name = line
            .Text()?
            .to_string()
            .chars()
            .take(150)
            .collect::<String>();
        let (x, y) = (
            ((a.X + b.X + b.Width) / 2.) as u32,
            ((a.Y + b.Y + b.Height) / 2.) as u32,
        );
        if x < image.width() && y < image.height() {
            lines.push(Control {
                name,
                role: "text",
                x,
                y,
                point: (0, 0),
            });
        }
    }
    Ok(lines)
}

pub fn inspect(o: &Observation, kind: &str, cancel: &CancellationToken) -> Result<Value> {
    let mut entries = Vec::new();
    let mut missing = Vec::new();
    if kind != "text" {
        match controls(o, cancel) {
            Ok(items) => entries.extend(items.into_iter().take(96)),
            Err(_) => missing.push("uia"),
        }
    }
    if kind != "controls" {
        match ocr(o.frame.as_deref().context("no frame")?) {
            Ok(items) => entries.extend(items),
            Err(_) => missing.push("ocr"),
        }
    }
    ensure!(
        !cancel.is_cancelled() && windows::focus() == o.focus,
        "foreground changed or cancelled"
    );
    Ok(json!({"items":entries,"unavailable":missing}))
}

pub fn unique(items: &[Control], name: &str) -> Result<Option<(i32, i32)>> {
    let mut matches = items
        .iter()
        .filter(|item| item.role != "text" && item.name == name);
    let point = matches.next().map(|item| item.point);
    ensure!(matches.next().is_none(), "ambiguous control");
    Ok(point)
}

pub fn resolve(
    o: &Observation,
    name: &str,
    timeout: u64,
    cursor: Option<(i32, i32)>,
    cancel: &CancellationToken,
) -> Result<(i32, i32)> {
    let deadline = Instant::now() + Duration::from_millis(timeout);
    let mut previous = None;
    loop {
        let valid = || {
            !cancel.is_cancelled()
                && !windows::escape_pressed()
                && cursor.is_some()
                && cursor == windows::cursor()
                && windows::focus() == o.focus
                && o.captured_at.elapsed() < Duration::from_secs(30)
                && Instant::now() < deadline
        };
        ensure!(valid(), "control wait expired or interrupted");
        windows::ensure_interactive()?;
        let now = unique(&controls(o, cancel)?, name)?;
        if let Some(point) = now {
            if previous == now && valid() && hit(o.focus.unwrap().0, point) {
                windows::validate_monitor(
                    o.monitor, o.origin_x, o.origin_y, o.screen.0, o.screen.1,
                )?;
                return Ok(point);
            }
        }
        previous = now;
        std::thread::sleep(Duration::from_millis(if now.is_some() { 20 } else { 55 }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "reads the active desktop in memory without sending input"]
    fn inspect_display() -> Result<()> {
        let result = super::super::run(
            &Mutex::new(None),
            "desktop_screenshot",
            &json!({"inspect":"all","maxEdge":768}),
            &CancellationToken::new(),
            true,
            Some(gpu::Feed::default()),
        )?;
        let info = &result["structuredContent"];
        let entries = info["perception"]["items"].as_array().unwrap();
        let lines = entries.iter().filter(|x| x["role"] == "text").count();
        println!(
            "capture {}: {} UIA controls and {lines} lines, unavailable {}",
            info["captureBackend"],
            entries.len() - lines,
            info["perception"]["unavailable"]
        );
        ensure!(info["perception"]["unavailable"] == json!([]));
        let reference = super::super::run(
            &Mutex::new(None),
            "desktop_screenshot",
            &json!({"maxEdge":768}),
            &CancellationToken::new(),
            true,
            None,
        )?;
        let decode = |v: &Value| -> Result<image::RgbaImage> {
            Ok(image::load_from_memory(
                &STANDARD.decode(v["content"][1]["data"].as_str().unwrap())?,
            )?
            .to_rgba8())
        };
        let a = decode(&result)?;
        let b = decode(&reference)?;
        for (label, img) in [("GPU", &a), ("GDI", &b)] {
            let nonblack = img
                .pixels()
                .filter(|p| p[0] != 0 || p[1] != 0 || p[2] != 0)
                .count();
            println!(
                "{label}: dimensions {:?} nonblack {nonblack}, OCR lines {}",
                img.dimensions(),
                ocr(img)?.len()
            );
        }
        let delta = a
            .as_raw()
            .iter()
            .zip(b.as_raw())
            .map(|(x, y)| x.abs_diff(*y) as u64)
            .sum::<u64>() as f64
            / a.as_raw().len() as f64;
        println!("mean channel delta vs GDI: {delta:.2}");
        ensure!(delta < 22.);
        Ok(())
    }
    #[test]
    #[ignore = "needs the Windows OCR language pack"]
    fn read_synthetic_label() -> Result<()> {
        let mut img = image::RgbaImage::from_pixel(340, 96, image::Rgba([255, 255, 255, 255]));
        let letters = [
            [14u8, 17, 17, 31, 17, 17, 17],
            [30, 17, 17, 30, 17, 17, 30],
            [15, 16, 16, 16, 16, 16, 15],
            [14, 17, 1, 2, 4, 8, 31],
            [14, 17, 17, 17, 17, 17, 14],
            [14, 17, 1, 2, 4, 8, 31],
            [7, 8, 16, 30, 17, 17, 14],
        ];
        for (i, letter) in letters.iter().enumerate() {
            for y in 0..42 {
                for x in 0..30 {
                    if letter[y / 6] & (16 >> (x / 6)) != 0 {
                        img.put_pixel(
                            (26 + i * 39 + x) as u32,
                            24 + y as u32,
                            image::Rgba([0, 0, 0, 255]),
                        );
                    }
                }
            }
        }
        let lines = ocr(&img)?;
        ensure!(!lines.is_empty(), "synthetic OCR returned no lines");
        println!("synthetic OCR: {}", lines[0].name);
        Ok(())
    }
    #[test]
    fn targets_are_exact_unique_and_never_ocr() {
        let control = Control {
            name: "Buscar".into(),
            role: "edit",
            x: 10,
            y: 20,
            point: (30, 50),
        };
        assert_eq!(
            unique(&[control.clone()], "Buscar").unwrap(),
            Some((30, 50))
        );
        assert_eq!(unique(&[control.clone()], "Bus").unwrap(), None);
        assert!(unique(&[control.clone(), control.clone()], "Buscar").is_err());
        assert_eq!(
            unique(
                &[Control {
                    role: "text",
                    ..control
                }],
                "Buscar"
            )
            .unwrap(),
            None
        );
    }
}
