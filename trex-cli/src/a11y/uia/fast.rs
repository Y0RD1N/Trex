use super::*;
use serde_json::json;
use std::collections::BTreeMap;
use std::hash::{BuildHasher, RandomState};
use std::sync::Arc;
use windows::Win32::UI::WindowsAndMessaging::{GetAncestor, GA_ROOT};

struct Baseline {
    captured: Instant,
    before: Before,
    native: HashMap<isize, (String, usize, &'static str, String)>,
}

#[derive(Default)]
struct Profile {
    roles: HashSet<&'static str>,
    paths: BTreeMap<String, usize>,
}

#[derive(Default)]
pub(super) struct Metrics {
    pub reads: u32,
    pub reused: u32,
    pub patches: u32,
    pub hints: u32,
    pub wakes: u32,
    pub read: Duration,
    pub verify: Duration,
    pub action: Duration,
}

impl Metrics {
    pub(super) fn report(&self, total: Duration) -> Value {
        let ms = |duration: Duration| (duration.as_secs_f64() * 10000.0).round() / 10.0;
        json!({
            "engineMs":ms(total), "readMs":ms(self.read), "actionMs":ms(self.action),
            "verifyMs":ms(self.verify), "otherMs":ms(total.saturating_sub(self.read + self.action + self.verify)),
            "reads":self.reads, "reuse":self.reused, "partial":self.patches, "hints":self.hints, "wakes":self.wakes
        })
    }
}

#[derive(Default)]
pub(super) struct Session {
    seed: RandomState,
    conditions: HashMap<&'static str, IUIAutomationCondition>,
    watch: Option<events::Watch>,
    baseline: Option<Baseline>,
    profiles: HashMap<(String, String), Profile>,
    pub metrics: Metrics,
    pub last: Value,
    pub revision: u64,
}

impl Session {
    pub(super) fn fingerprint(&self, text: &str) -> String {
        format!("{:016x}", self.seed.hash_one(text))
    }

    pub(super) fn signature(&self, node: &Node) -> Signature {
        Signature { value: node.value.as_deref().map(|value| self.fingerprint(value)), states: node.states.clone() }
    }

    pub(super) fn signal(&self) -> Option<Arc<events::Signal>> {
        self.watch.as_ref().map(|watch| watch.signal.clone())
    }

    pub(super) fn begin_read(&mut self) -> Option<u64> {
        self.baseline = None;
        self.watch.as_ref().map(|watch| watch.signal.reset())
    }
}

impl UiaEngine {
    pub(super) fn observe(&mut self, window: isize) -> Option<Arc<events::Signal>> {
        let session = self.fast.as_mut()?;
        let identity = window_identity(window);
        if identity.as_ref().map(|facts| &facts.0) != session.watch.as_ref().map(|watch| &watch.identity) {
            session.baseline = None;
            session.watch = identity.and_then(|(key, pid, _)| events::Watch::start(window, key, pid));
        }
        session.watch.as_ref().map(|watch| watch.signal.clone())
    }

    pub(super) fn remember_baseline(&mut self, window: isize, revision: u64, started: Instant, walk: &Walk) {
        if walk.truncated || walk.depth_limited { return; }
        self.learn_structure(window, walk);
        let Some(session) = self.fast.as_mut() else { return };
        let Some(watch) = &session.watch else { return };
        if window_identity(window).is_none_or(|facts| facts.0 != watch.identity) { return; }
        let mut before = Before { window, fingerprinted: true, read_time: started.elapsed(), title: None, entries: HashMap::new(), texts: HashMap::new(), windows: HashSet::new() };
        let mut native = HashMap::new();
        for entry in &walk.entries {
            if entry.referenced {
                let key = session.fingerprint(&entry.key);
                let group = before.entries.entry(key.clone()).or_default();
                if matches!(entry.node.role, "edit" | "checkbox" | "slider") && !entry.node.states.contains(&"password") {
                    if let Ok(hwnd) = unsafe { entry.element.CachedNativeWindowHandle() } {
                        if !hwnd.is_invalid() && hwnd.0 as isize != window {
                            native.insert(hwnd.0 as isize, (key, group.len(), entry.node.role, session.fingerprint(&entry.node.name)));
                        }
                    }
                }
                group.push_back(session.signature(&entry.node));
            } else if let Some(name) = static_text(&entry.node) {
                *before.texts.entry(session.fingerprint(&name)).or_default() += 1;
            }
        }
        if watch.signal.revision() == revision {
            session.baseline = Some(Baseline { captured: started, before, native });
        }
    }

    pub(super) fn take_baseline(&mut self, window: isize) -> Option<Before> {
        let session = self.fast.as_mut()?;
        let mut cache = session.baseline.take()?;
        if cache.before.window != window || cache.captured.elapsed() > Duration::from_millis(800) { return None; }
        let signal = &session.watch.as_ref()?.signal;
        let (revision, dirty) = signal.dirty();
        if let Some(handle) = dirty {
            let (key, index, role, name) = cache.native.get(&handle)?;
            if unsafe { GetAncestor(HWND(handle as _), GA_ROOT) }.0 as isize != window { return None; }
            let element = unsafe { self.automation.ElementFromHandleBuildCache(HWND(handle as _), &self.single) }.ok()?;
            let current = describe(&element);
            if !current.referenced || current.node.role != *role || session.fingerprint(&current.node.name) != *name
                || current.node.states.contains(&"password") || signal.revision() != revision { return None; }
            *cache.before.entries.get_mut(key)?.get_mut(*index)? = session.signature(&current.node);
            session.metrics.patches += 1;
        }
        session.metrics.reused += 1;
        Some(cache.before)
    }

    pub(super) fn learn_structure(&mut self, window: isize, walk: &Walk) {
        if self.fast.is_none() { return; }
        let Some(facts) = window_facts(window) else { return };
        let key = (self.process_name(facts.2), class_name(window));
        let session = self.fast.as_mut().unwrap();
        if session.profiles.len() >= 32 && !session.profiles.contains_key(&key) {
            session.profiles.clear();
        }
        let profile = session.profiles.entry(key).or_default();
        let mut path = Vec::new();
        for entry in &walk.entries {
            path.truncate(entry.node.depth);
            path.push(entry.node.role);
            if !entry.referenced || entry.node.states.contains(&"password") { continue; }
            profile.roles.insert(entry.node.role);
            let route = path.join("/");
            if profile.paths.len() < 64 || profile.paths.contains_key(&route) {
                *profile.paths.entry(route).or_default() += 1;
            }
        }
    }

    pub(super) fn learned_filter(&mut self, info: &WindowInfo, requested: Option<&str>) -> Option<IUIAutomationCondition> {
        let role = requested?;
        let session = self.fast.as_mut()?;
        let profile = session.profiles.get(&(info.app.clone(), class_name(info.hwnd)))?;
        if !profile.roles.contains(role) { return None; }
        let kind = ROLES.iter().find(|(_, label)| *label == role)?.0;
        session.metrics.hints += 1;
        self.role_filter(kind).ok()
    }

    pub(super) fn hints(&self, info: &WindowInfo) -> String {
        let Some(profile) = self.fast.as_ref().and_then(|session| session.profiles.get(&(info.app.clone(), class_name(info.hwnd)))) else { return String::new() };
        let mut paths: Vec<_> = profile.paths.iter().collect();
        paths.sort_by_key(|(_, count)| std::cmp::Reverse(**count));
        format!("\nRecent role paths (hints only): {}", paths.into_iter().take(8).map(|(path, _)| path.as_str()).collect::<Vec<_>>().join(", "))
    }
}

fn direct(tool: &str, args: &Value) -> bool {
    super::super::DIRECT_ACTIONS.contains(&tool) && (args.get("role").is_some() || args.get("name").is_some())
}

fn selector(args: &Value) -> Result<(UIA_CONTROLTYPE_ID, &str), ToolError> {
    let invalid = || ToolError::new("INVALID_ARGS", "Use ref_id alone or window_id with an exact role and non-empty name.");
    if args.get("ref_id").is_some() || args.get("app").is_some() || !args["window_id"].is_string() {
        return Err(invalid());
    }
    let role = args["role"].as_str().ok_or_else(invalid)?;
    let kind = ROLES.iter().find(|(_, label)| *label == role).ok_or_else(invalid)?.0;
    let name = args["name"].as_str().filter(|text| !text.trim().is_empty() && !text.contains('\0')).ok_or_else(invalid)?;
    Ok((kind, name))
}

impl UiaEngine {
    pub(super) fn prepare_direct_steps(&self, steps: &mut [Value], guard: Option<&str>) -> Result<(), ToolError> {
        for step in steps {
            if !direct(step["tool"].as_str().unwrap_or_default(), step) { continue; }
            let guard = guard.filter(|_| self.fast.is_some()).ok_or_else(|| ToolError::new("INVALID_ARGS", "Direct steps require fast mode and guard_window."))?;
            if step.get("window_id").is_none() {
                step["window_id"] = json!(guard);
            }
            selector(step)?;
            if step["window_id"].as_str().is_none_or(|id| !id.eq_ignore_ascii_case(guard)) {
                return Err(ToolError::new("WINDOW_CHANGED", "Direct step outside guard_window."));
            }
        }
        Ok(())
    }

    fn role_filter(&mut self, kind: UIA_CONTROLTYPE_ID) -> Result<IUIAutomationCondition, ToolError> {
        let session = self.fast.as_mut().ok_or_else(|| ToolError::new("INVALID_ARGS", "Direct targets require fast mode."))?;
        let key = role(kind);
        if let Some(condition) = session.conditions.get(key) { return Ok(condition.clone()); }
        let condition = unsafe {
            let filter = self.automation.CreatePropertyCondition(UIA_ControlTypePropertyId, &VARIANT::from(kind.0)).map_err(failure)?;
            self.automation.CreateAndCondition(&self.view, &filter).map_err(failure)?
        };
        session.conditions.insert(key, condition.clone());
        Ok(condition)
    }

    fn exact(&mut self, info: &WindowInfo, kind: UIA_CONTROLTYPE_ID, name: &str) -> Result<IUIAutomationElement, ToolError> {
        let root = self.element(info)?;
        if self.wake_chromium(info.hwnd) {
            let _ = unsafe { root.BuildUpdatedCache(&self.places) };
            sleep(CHROMIUM_WARMUP);
        }
        let role = self.role_filter(kind)?;
        unsafe {
            let named = self.automation.CreatePropertyCondition(UIA_NamePropertyId, &VARIANT::from(BSTR::from(name))).map_err(failure)?;
            let filter = self.automation.CreateAndCondition(&role, &named).map_err(failure)?;
            let results = root.FindAllBuildCache(TreeScope_Descendants, &filter, &self.single).map_err(failure)?;
            match results.Length().map_err(failure)? {
                0 => return Err(ToolError::new("NOT_FOUND", "No exact match. Inspect the window.")),
                1 => (),
                _ => return Err(ToolError::new("AMBIGUOUS", "Multiple controls match. Inspect the window and use a fresh ref.")),
            }
            let element = results.GetElement(0).map_err(failure)?;
            if element.CurrentControlType().map_err(failure)? != kind || element.CurrentName().map_err(failure)?.to_string() != name {
                return Err(ToolError::new("STALE_REF", "The matching control changed before the action."));
            }
            if element.CurrentIsPassword().map_err(failure)?.as_bool() {
                return Err(ToolError::new("PASSWORD", "Password controls cannot be targeted directly."));
            }
            if !element.CurrentIsEnabled().map_err(failure)?.as_bool() {
                return Err(ToolError::new("DISABLED", "The matching control is disabled."));
            }
            Ok(element)
        }
    }

    pub(super) fn execute_step(&mut self, tool: &str, args: &Value, cancel: &AtomicBool) -> ToolResult {
        if self.fast.is_some() && matches!(tool, "scroll" | "window" | "press" | "launch") && (args.get("role").is_some() || args.get("name").is_some()) {
            return Err(ToolError::new("INVALID_ARGS", "This operation does not support direct selectors."));
        }
        if !direct(tool, args) {
            return self.dispatch(tool, args, cancel);
        }
        if self.fast.is_none() {
            return Err(ToolError::new("INVALID_ARGS", "Direct targets require fast mode."));
        }
        let (kind, name) = selector(args)?;
        let info = self.resolve_window(args)?;
        let identity = window_identity(info.hwnd).ok_or_else(|| ToolError::new("WINDOW_CHANGED", "Cannot confirm window identity."))?.0;
        self.check_guard_window(&info, &identity, None)?;
        if user_active(foreground(), info.hwnd, self.idle_ms()) {
            self.guard(info.hwnd)?;
            self.check_guard_window(&info, &identity, None)?;
        }
        let started = Instant::now();
        let element = self.exact(&info, kind, name);
        self.record_read(started);
        let element = element?;
        self.check_guard_window(&info, &identity, None)?;
        if cancel.load(Ordering::SeqCst) {
            return Err(ToolError::new("CANCELLED", "Cancelled before dispatch."));
        }
        let mut resolved = args.clone();
        resolved["ref_id"] = json!("@direct");
        self.refs.insert("@direct".into(), Target { window: info.hwnd, element });
        let result = self.dispatch(tool, &resolved, cancel);
        self.refs.remove("@direct");
        result
    }
}
