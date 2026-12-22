//! The only cross-window input of the voice bridge. A single physical click on
//! an exposed browser tab, never a DOM tab, an OCR match or a hidden control.
use super::*;
use ::windows::{
    core::BSTR,
    Win32::{System::Variant::VARIANT, UI::WindowsAndMessaging::STATE_SYSTEM_SELECTED},
};

type Window = (usize, u32);
struct Tab {
    window: Window,
    point: (i32, i32),
    element: IUIAutomationElement,
}

fn request(input: &Value) -> Result<(&'static str, &str)> {
    let fields = ["observation", "browser", "target"];
    validate_fields(input, &fields, &fields)?;
    let exe = match input["browser"].as_str() {
        Some("Brave") => "brave.exe",
        Some("Chrome") => "chrome.exe",
        Some("Edge") => "msedge.exe",
        Some("Firefox") => "firefox.exe",
        _ => bail!("unsupported browser"),
    };
    let title = input["target"].as_str().context("missing tab name")?;
    ensure!(
        !title.trim().is_empty() && title.len() <= 160 && !title.chars().any(char::is_control),
        "invalid tab name"
    );
    Ok((exe, title))
}

// ARIA tabs are also TabItems. Reject all paths passing through a document.
// The center must hit the tab itself or a passive child, never its close button.
fn browser_tab(
    automation: &IUIAutomation,
    root: &IUIAutomationElement,
    tab: &IUIAutomationElement,
    (x, y): (i32, i32),
) -> Result<bool> {
    unsafe {
        let walker = automation.RawViewWalker()?;
        let mut current = automation.ElementFromPoint(POINT { x, y })?;
        let mut reached_tab = false;
        for _ in 0..32 {
            if automation.CompareElements(&current, root)?.as_bool() {
                return Ok(reached_tab);
            }
            let role = current.CurrentControlType()?;
            if role == UIA_DocumentControlTypeId {
                return Ok(false);
            }
            if !reached_tab {
                reached_tab = automation.CompareElements(&current, tab)?.as_bool();
                if !reached_tab && role != UIA_TextControlTypeId && role != UIA_ImageControlTypeId {
                    return Ok(false);
                }
            }
            current = walker.GetParentElement(&current)?;
        }
        Ok(false)
    }
}

fn candidates(
    automation: &IUIAutomation,
    observation: &Observation,
    exe: &str,
    title: &str,
    valid: &impl Fn() -> bool,
) -> Result<Vec<Tab>> {
    let mut found = Vec::new();
    unsafe {
        let query = automation.CreateAndCondition(
            &automation.CreatePropertyCondition(
                UIA_ControlTypePropertyId,
                &VARIANT::from(UIA_TabItemControlTypeId.0),
            )?,
            &automation
                .CreatePropertyCondition(UIA_NamePropertyId, &VARIANT::from(BSTR::from(title)))?,
        )?;
        for window in crate::a11y::visible_process_windows(exe) {
            ensure!(valid(), "desktop changed");
            let root = automation.ElementFromHandle(HWND(window.0 as _))?;
            let items = root.FindAll(TreeScope_Descendants, &query)?;
            let count = items.Length()?;
            ensure!(count <= 128, "too many matching tabs");
            for i in 0..count {
                ensure!(valid(), "desktop changed");
                let element = items.GetElement(i)?;
                if element.CurrentIsOffscreen()?.as_bool()
                    || element.CurrentIsPassword()?.as_bool()
                    || !element.CurrentIsEnabled()?.as_bool()
                    || element.CurrentName()?.to_string() != title
                {
                    continue;
                }
                let rect = element.CurrentBoundingRectangle()?;
                if rect.left >= rect.right || rect.top >= rect.bottom {
                    continue;
                }
                let point = (
                    rect.left.midpoint(rect.right),
                    rect.top.midpoint(rect.bottom),
                );
                if visible(observation, point.0, point.1).is_some()
                    && hit(window.0, point)
                    && browser_tab(automation, &root, &element, point)?
                {
                    found.push(Tab {
                        window,
                        point,
                        element,
                    });
                    if found.len() > 1 {
                        return Ok(found);
                    }
                }
            }
        }
    }
    Ok(found)
}

fn stable_target<T>(
    mut lookup: impl FnMut() -> Result<Vec<T>>,
    same: impl Fn(&T, &T) -> bool,
    valid: impl Fn() -> bool,
) -> std::result::Result<T, &'static str> {
    let mut read = || {
        if !valid() {
            return Err("changed");
        }
        let matches = lookup();
        if !valid() {
            return Err("changed");
        }
        let mut matches = matches.map_err(|_| "unavailable")?;
        match matches.len() {
            0 => Err("notVisible"),
            1 => Ok(matches.pop().unwrap()),
            _ => Err("ambiguous"),
        }
    };
    let first = read()?;
    std::thread::sleep(Duration::from_millis(25));
    let second = read()?;
    if same(&first, &second) {
        Ok(second)
    } else {
        Err("changed")
    }
}

fn selected(element: &IUIAutomationElement) -> bool {
    unsafe {
        if let Ok(item) = element
            .GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(UIA_SelectionItemPatternId)
        {
            return item.CurrentIsSelected().is_ok_and(|v| v.as_bool());
        }
        element
            .GetCurrentPatternAs::<IUIAutomationLegacyIAccessiblePattern>(
                UIA_LegacyIAccessiblePatternId,
            )
            .and_then(|item| item.CurrentState())
            .is_ok_and(|state| state & STATE_SYSTEM_SELECTED != 0)
    }
}

fn stopped(reason: &str) -> Value {
    json!({"isError":true,"content":[{"type":"text","text":"Tab selection stopped before input."}],
           "structuredContent":{"sent":0,"stopped":true,"reason":reason}})
}

// Input is FnOnce. Only the confirmation can be retried while Brave activates.
fn click_and_confirm(
    window: Window,
    click: impl FnOnce() -> Result<()>,
    focus: impl Fn() -> Option<Window>,
    mut is_selected: impl FnMut() -> bool,
    cancel: &CancellationToken,
) -> Result<Value> {
    if cancel.is_cancelled() {
        return Ok(stopped("changed"));
    }
    click().map_err(|_| DesktopUncertain)?;
    let until = Instant::now() + Duration::from_millis(800);
    while !cancel.is_cancelled() && Instant::now() < until {
        if focus() == Some(window) && is_selected() && focus() == Some(window) {
            return Ok(json!({"sent":1,"selected":true,"foreground":true}));
        }
        std::thread::sleep(Duration::from_millis(40));
    }
    Err(DesktopUncertain.into())
}

fn still_on_tab(
    automation: &IUIAutomation,
    tab: &Tab,
    title: &str,
    cursor: (i32, i32),
) -> Result<bool> {
    // Absolute SendInput coordinates can round to the neighboring pixel.
    if cursor.0.abs_diff(tab.point.0) > 1
        || cursor.1.abs_diff(tab.point.1) > 1
        || !hit(tab.window.0, cursor)
    {
        return Ok(false);
    }
    unsafe {
        let root = automation.ElementFromHandle(HWND(tab.window.0 as _))?;
        Ok(tab.element.CurrentName()?.to_string() == title
            && tab.element.CurrentIsEnabled()?.as_bool()
            && !tab.element.CurrentIsOffscreen()?.as_bool()
            && browser_tab(automation, &root, &tab.element, cursor)?)
    }
}

pub(in crate::desktop) fn select(
    state: &mut Option<Observation>,
    input: &Value,
    cancel: &CancellationToken,
) -> Result<Value> {
    let (exe, title) = request(input)?;
    let o = current_observation(state, input)?;
    let mut lease = DesktopLease::acquire()?;
    let _dpi = windows::DpiScope::enter()?;
    let cursor = windows::cursor();
    let deadline = Instant::now() + Duration::from_millis(2400);
    let valid = || {
        !cancel.is_cancelled()
            && !windows::escape_pressed()
            && o.focus.is_some()
            && windows::focus() == o.focus
            && o.captured_at.elapsed() < Duration::from_secs(30)
            && Instant::now() < deadline
            && windows::ensure_interactive().is_ok()
    };
    let still = || valid() && cursor.is_some() && windows::cursor() == cursor;
    let monitor_ok = || {
        windows::validate_monitor(o.monitor, o.origin_x, o.origin_y, o.screen.0, o.screen.1).is_ok()
    };
    *state = None;
    if lease.generation()? != o.generation || !monitor_ok() || !still() {
        return Ok(stopped("changed"));
    }
    let _apartment = Apartment::enter()?;
    let automation: IUIAutomation = unsafe {
        let uia: IUIAutomation = CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)?;
        let config = uia.cast::<IUIAutomation2>()?;
        config.SetConnectionTimeout(400)?;
        config.SetTransactionTimeout(500)?;
        uia
    };
    let tab = match stable_target(
        || candidates(&automation, &o, exe, title, &still),
        |a, b| {
            a.window == b.window
                && a.point == b.point
                && unsafe { automation.CompareElements(&a.element, &b.element) }
                    .is_ok_and(|v| v.as_bool())
        },
        still,
    ) {
        Ok(tab) => tab,
        Err(reason) => return Ok(stopped(reason)),
    };
    let mut enigo =
        Enigo::new(&Settings::default()).map_err(|_| anyhow::anyhow!("input unavailable"))?;
    if !monitor_ok() || !still() || !hit(tab.window.0, tab.point) {
        return Ok(stopped("changed"));
    }
    lease.advance()?;
    crate::aura::screen_act("clic", Some(tab.point));
    if !still() {
        return Ok(stopped("changed"));
    }
    windows::move_pointer(tab.point.0, tab.point.1)?;
    // Pointer motion can expose a tooltip or close button. Recheck before pressing.
    let Some(point) = windows::cursor() else {
        return Ok(stopped("changed"));
    };
    if !valid()
        || !still_on_tab(&automation, &tab, title, point).unwrap_or(false)
        || !valid()
        || windows::cursor() != Some(point)
        || !hit(tab.window.0, point)
    {
        return Ok(stopped("changed"));
    }
    click_and_confirm(
        tab.window,
        || Ok(enigo.button(Button::Left, Direction::Click)?),
        windows::focus,
        || selected(&tab.element),
        cancel,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn browser_is_a_process_allowlist_and_only_one_named_tab_is_valid() {
        let mut input = json!({"observation":"o3","target":"Netflix","browser":"Brave"});
        assert_eq!(request(&input).unwrap(), ("brave.exe", "Netflix"));
        for (name, exe) in [
            ("Chrome", "chrome.exe"),
            ("Edge", "msedge.exe"),
            ("Firefox", "firefox.exe"),
        ] {
            input["browser"] = json!(name);
            assert_eq!(request(&input).unwrap().0, exe);
        }
        for browser in ["Trex", "brave.exe", "Netflix - Brave", ""] {
            input["browser"] = json!(browser);
            assert!(request(&input).is_err());
        }
        input["browser"] = json!("Brave");
        input["x"] = json!(123);
        assert!(request(&input).is_err());
    }

    #[test]
    fn only_one_stable_visible_tab_can_receive_a_click() {
        let tab = ((21, 42), (340, 12));
        let other = ((31, 42), (340, 12));
        let resolve = |a, b| {
            let mut frames = [a, b].into_iter();
            stable_target(|| Ok(frames.next().unwrap()), PartialEq::eq, || true)
        };
        assert_eq!(resolve(vec![tab], vec![tab]), Ok(tab));
        assert_eq!(resolve(vec![], vec![tab]), Err("notVisible"));
        assert_eq!(resolve(vec![tab, other], vec![]), Err("ambiguous"));
        assert_eq!(resolve(vec![tab], vec![tab, other]), Err("ambiguous"));
        assert_eq!(resolve(vec![tab], vec![other]), Err("changed"));
        assert_eq!(resolve(vec![tab], vec![(tab.0, (310, 12))]), Err("changed"));
        assert_eq!(
            stable_target(|| Ok(vec![tab]), PartialEq::eq, || false),
            Err("changed")
        );
        assert_eq!(stopped("ambiguous")["structuredContent"]["sent"], 0);
    }

    #[test]
    fn brave_behind_trex_needs_one_click_and_both_focus_and_selection() {
        let trex = (1, 75);
        let brave = (2, 91);
        let focus = Cell::new(trex);
        let clicks = Cell::new(0);
        let checks = Cell::new(0);
        let response = click_and_confirm(
            brave,
            || {
                assert_eq!(focus.get(), trex);
                clicks.set(clicks.get() + 1);
                focus.set(brave);
                Ok(())
            },
            || Some(focus.get()),
            || {
                checks.set(checks.get() + 1);
                checks.get() == 2
            },
            &CancellationToken::new(),
        )
        .unwrap();
        assert_eq!(
            response,
            json!({"sent":1,"selected":true,"foreground":true})
        );
        assert_eq!(clicks.get(), 1);
        let cancel = CancellationToken::new();
        let failed =
            click_and_confirm(brave, || Ok(()), || Some(trex), || true, &cancel).unwrap_err();
        assert!(failed.is::<DesktopUncertain>());
        cancel.cancel();
        let stopped = click_and_confirm(
            brave,
            || panic!("cancelled"),
            || Some(brave),
            || true,
            &cancel,
        )
        .unwrap();
        assert_eq!(stopped["structuredContent"]["sent"], 0);
    }
}
