use super::*;
use std::cell::OnceCell;
use std::sync::{Arc, Condvar, Mutex};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::WindowsAndMessaging::*;

thread_local! {
    static LISTENER: OnceCell<(isize, Arc<Signal>)> = const { OnceCell::new() };
}

#[derive(Default)]
struct State {
    revision: u64,
    dirty: Option<isize>,
    last_value: Option<(isize, u64)>,
}

#[derive(Default)]
pub(super) struct Signal {
    state: Mutex<State>,
    changed: Condvar,
}

unsafe extern "system" fn notify(_: HWINEVENTHOOK, event: u32, hwnd: HWND, _: i32, child: i32, _: u32, _: u32) {
    if hwnd.is_invalid() { return; }
    LISTENER.with(|listener| {
        let Some((window, signal)) = listener.get() else { return };
        let handle = hwnd.0 as isize;
        if handle != *window && unsafe { GetAncestor(hwnd, GA_ROOT) }.0 as isize != *window
            && unsafe { GetAncestor(hwnd, GA_ROOTOWNER) }.0 as isize != *window { return; }
        let Ok(mut state) = signal.state.lock() else { return };
        state.revision += 1;
        let local = child == 0 && handle != *window && matches!(event, EVENT_OBJECT_VALUECHANGE | EVENT_OBJECT_STATECHANGE);
        state.dirty = Some(if local && state.dirty.is_none_or(|previous| previous == handle) { handle } else { 0 });
        if event == EVENT_OBJECT_VALUECHANGE {
            state.last_value = Some((handle, state.revision));
        }
        signal.changed.notify_all();
    });
}

impl Signal {
    pub(super) fn revision(&self) -> u64 {
        self.state.lock().unwrap().revision
    }

    pub(super) fn reset(&self) -> u64 {
        let mut state = self.state.lock().unwrap();
        state.dirty = None;
        state.revision
    }

    pub(super) fn dirty(&self) -> (u64, Option<isize>) {
        let state = self.state.lock().unwrap();
        (state.revision, state.dirty)
    }

    pub(super) fn wait(&self, revision: u64, timeout: Duration) -> bool {
        let state = self.state.lock().unwrap();
        let (state, _) = self.changed.wait_timeout_while(state, timeout, |state| state.revision == revision).unwrap();
        state.revision != revision
    }

    pub(super) fn value_changed(&self, handle: isize, revision: u64, timeout: Duration) -> bool {
        let pending = |state: &State| !state.last_value.is_some_and(|(target, seen)| target == handle && seen > revision);
        let state = self.state.lock().unwrap();
        let (state, _) = self.changed.wait_timeout_while(state, timeout, |state| pending(state)).unwrap();
        !pending(&state)
    }
}

pub(super) struct Watch {
    pub identity: String,
    pub signal: Arc<Signal>,
    thread: u32,
}

impl Watch {
    pub(super) fn start(window: isize, identity: String, pid: u32) -> Option<Self> {
        let (ready, started) = mpsc::sync_channel(0);
        let signal = Arc::new(Signal::default());
        let listener = signal.clone();
        std::thread::Builder::new().name("trex-a11y-events".into()).spawn(move || unsafe {
            LISTENER.with(|slot| { let _ = slot.set((window, listener)); });
            let mut message = MSG::default();
            let _ = PeekMessageW(&mut message, None, 0, 0, PM_NOREMOVE);
            let hook = SetWinEventHook(EVENT_OBJECT_CREATE, EVENT_OBJECT_END, None, Some(notify), pid, 0, WINEVENT_OUTOFCONTEXT);
            if hook.is_invalid() { return; }
            if ready.send(GetCurrentThreadId()).is_ok() {
                while GetMessageW(&mut message, None, 0, 0).0 > 0 {
                    DispatchMessageW(&message);
                }
            }
            let _ = UnhookWinEvent(hook);
        }).ok()?;
        let thread = started.recv_timeout(Duration::from_millis(100)).ok()?;
        Some(Self { identity, signal, thread })
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        let _ = unsafe { PostThreadMessageW(self.thread, WM_QUIT, WPARAM(0), LPARAM(0)) };
    }
}
