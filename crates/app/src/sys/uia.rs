//! UI Automation from the context thread (spikes/context/src/uia.rs, trimmed): the focused
//! element with one cache request (so classification is one cross-process call), the tier
//! classifier (SPEC §4.1 with the M0 rules: ARIA role for Chromium, `readonly`, a Document
//! only while focused), and the text before the caret for the verify step.
//! Rules: never `GetVisibleRanges`; never called while a game is in front (apps.rs decides
//! first); a password field is classified and never read.
//! Privacy: the text read lives in a local `String` for one comparison and is dropped.

use std::time::Instant;

use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx};
use windows::Win32::System::Variant::{VARIANT, VT_BOOL, VariantClear};
use windows::Win32::UI::Accessibility::*;
use windows::core::{Interface, Result};

pub struct Uia {
    pub auto: IUIAutomation,
    pub cache: IUIAutomationCacheRequest,
    pub timeouts: Option<(u32, u32)>,
}

/// The classification of one element.
#[derive(Debug, Clone, Default)]
pub struct Classification {
    pub pid: u32,
    pub control: i32,
    pub class: String,
    pub framework: String,
    pub focusable: bool,
    pub enabled: bool,
    pub has_focus: bool,
    pub password: bool,
    pub readonly: Option<bool>,
    pub text_pattern: bool,
    pub text_pattern2: bool,
    pub value_pattern: bool,
    pub aria_role: String,
    pub aria_readonly: bool,
    pub tier: u8,
    pub tier_why: &'static str,
    pub fetch_ms: f64,
}

impl Classification {
    /// A Chromium address bar (the omnibox), or in a web browser (`exe`) a combobox-like edit
    /// (a browser whose address bar is web UI; a site's search box): nothing is corrected
    /// there. In other Chromium apps (Electron: Antigravity, VS Code, Slack) a combobox is a
    /// message box with @-mentions, corrected like any text.
    pub fn url_bar(&self, exe: &str) -> bool {
        self.class.contains("Omnibox") || (self.framework == "Chrome" && self.aria_role == "combobox" && is_browser(exe))
    }
}

/// A web browser's executable (file name, any case).
pub fn is_browser(exe: &str) -> bool {
    const BROWSERS: &[&str] = &["chrome.exe", "msedge.exe", "brave.exe", "vivaldi.exe", "opera.exe", "opera_gx.exe", "chromium.exe", "arc.exe", "thorium.exe", "yandex.exe", "browser.exe"];
    let name = exe.rsplit(['\\', '/']).next().unwrap_or(exe).to_ascii_lowercase();
    BROWSERS.contains(&name.as_str())
}

unsafe fn variant_bool(v: &VARIANT) -> Option<bool> {
    unsafe {
        let inner = &v.Anonymous.Anonymous;
        if inner.vt == VT_BOOL { Some(inner.Anonymous.boolVal.0 != 0) } else { None }
    }
}

fn ms(t0: Instant) -> f64 {
    (t0.elapsed().as_secs_f64() * 1e5).round() / 100.0
}

impl Uia {
    /// COM MTA + CUIAutomation8 with connection/transaction timeouts, and the cache request.
    pub fn new(connection_ms: u32, transaction_ms: u32) -> Result<Uia> {
        unsafe {
            let hr = CoInitializeEx(None, COINIT_MULTITHREADED);
            if hr.is_err() && hr.0 != 0x8001_0106u32 as i32 {
                hr.ok()?;
            }
            let auto: IUIAutomation = CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)?;
            let timeouts = match auto.cast::<IUIAutomation2>() {
                Ok(a2) => {
                    let c = a2.SetConnectionTimeout(connection_ms).is_ok();
                    let t = a2.SetTransactionTimeout(transaction_ms).is_ok();
                    (c && t).then_some((connection_ms, transaction_ms))
                }
                Err(_) => None,
            };
            let cache = auto.CreateCacheRequest()?;
            for p in [
                UIA_ControlTypePropertyId,
                UIA_IsPasswordPropertyId,
                UIA_IsKeyboardFocusablePropertyId,
                UIA_IsEnabledPropertyId,
                UIA_HasKeyboardFocusPropertyId,
                UIA_FrameworkIdPropertyId,
                UIA_ProcessIdPropertyId,
                UIA_ClassNamePropertyId,
                UIA_IsTextPatternAvailablePropertyId,
                UIA_IsTextPattern2AvailablePropertyId,
                UIA_IsValuePatternAvailablePropertyId,
                UIA_ValueIsReadOnlyPropertyId,
                UIA_AriaRolePropertyId,
                UIA_AriaPropertiesPropertyId,
            ] {
                cache.AddProperty(p)?;
            }
            for p in [UIA_TextPatternId, UIA_TextPattern2Id, UIA_ValuePatternId] {
                cache.AddPattern(p)?;
            }
            cache.SetTreeScope(TreeScope_Element)?;
            Ok(Uia { auto, cache, timeouts })
        }
    }

    /// The focused element with the cache filled: (element, ms).
    pub fn focused(&self) -> (Result<IUIAutomationElement>, f64) {
        let t0 = Instant::now();
        let r = unsafe { self.auto.GetFocusedElementBuildCache(&self.cache) };
        (r, ms(t0))
    }

    /// Classify a cached element.
    pub fn classify(&self, el: &IUIAutomationElement, fetch_ms: f64) -> Classification {
        unsafe {
            let pid = el.CachedProcessId().unwrap_or(0) as u32;
            let control = el.CachedControlType().map(|c| c.0).unwrap_or(0);
            let class = el.CachedClassName().map(|b| b.to_string()).unwrap_or_default();
            let framework = el.CachedFrameworkId().map(|b| b.to_string()).unwrap_or_default();
            let focusable = el.CachedIsKeyboardFocusable().map(|b| b.as_bool()).unwrap_or(false);
            let enabled = el.CachedIsEnabled().map(|b| b.as_bool()).unwrap_or(true);
            let has_focus = el.CachedHasKeyboardFocus().map(|b| b.as_bool()).unwrap_or(false);
            let password = el.CachedIsPassword().map(|b| b.as_bool()).unwrap_or(false);
            let avail = |p| -> bool {
                let mut v = el.GetCachedPropertyValue(p).unwrap_or_default();
                let b = variant_bool(&v).unwrap_or(false);
                let _ = VariantClear(&mut v);
                b
            };
            let text_pattern = avail(UIA_IsTextPatternAvailablePropertyId);
            let text_pattern2 = avail(UIA_IsTextPattern2AvailablePropertyId);
            let value_pattern = avail(UIA_IsValuePatternAvailablePropertyId);
            let readonly = if value_pattern { el.GetCachedPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId).ok().and_then(|vp| vp.CachedIsReadOnly().ok()).map(|b| b.as_bool()) } else { None };
            let aria_role = el.CachedAriaRole().map(|b| b.to_string()).unwrap_or_default();
            let aria_props = el.CachedAriaProperties().map(|b| b.to_string()).unwrap_or_default();
            let aria_readonly = aria_props.contains("readonly=true");
            let is_doc = control == UIA_DocumentControlTypeId.0;
            let edit_like = control == UIA_EditControlTypeId.0 || is_doc || control == UIA_ComboBoxControlTypeId.0;
            let custom_text = text_pattern && focusable && matches!(control, 50025 | 50026 | 50033 | 50020);
            // Chromium maps a multiline contenteditable/textarea to Document and may still report
            // ValuePattern.IsReadOnly = true; its ARIA role "textbox" is the truth there.
            let aria_textbox = aria_role == "textbox" || aria_role == "searchbox" || aria_role == "combobox";
            let (tier, tier_why) = if password {
                (0, "password")
            } else if aria_readonly {
                (0, "aria readonly")
            } else if is_doc && aria_role == "document" {
                (0, "the page itself")
            } else if readonly == Some(true) && !aria_textbox {
                (0, "read-only")
            } else if !enabled {
                (0, "disabled")
            } else if is_doc && !has_focus {
                (0, "document without focus")
            } else if text_pattern && (edit_like || custom_text) {
                (1, "editable + TextPattern")
            } else if edit_like || (value_pattern && readonly == Some(false)) {
                (2, "editable, no TextPattern")
            } else {
                (0, "not a text field")
            };
            Classification { pid, control, class, framework, focusable, enabled, has_focus, password, readonly, text_pattern, text_pattern2, value_pattern, aria_role, aria_readonly, tier, tier_why, fetch_ms }
        }
    }

    /// Up to `n` UTF-16 units before the caret (TextPattern2's caret range, else the end of
    /// the selection). `None` when the element exposes no text.
    pub fn text_before_caret(&self, el: &IUIAutomationElement, class: &Classification, n: i32) -> Option<String> {
        unsafe {
            let c = self.caret_range(el, class)?;
            let before = c.Clone().ok()?;
            let _ = before.MoveEndpointByUnit(TextPatternRangeEndpoint_Start, TextUnit_Character, -n);
            // (the whole range: it is n characters long, but a line break is one character and
            // two UTF-16 units, so GetText(n) would cut off its end: the very word being checked)
            let b = before.GetText(-1).ok()?.to_string();
            let skip = b.chars().count().saturating_sub(n.max(0) as usize);
            Some(b.chars().skip(skip).collect())
        }
    }

    /// The caret on screen, (left, top, bottom) in physical pixels: the right edge of the
    /// character before it (a collapsed range has no rectangle in most apps). Never the text.
    pub fn caret_rect(&self, el: &IUIAutomationElement, class: &Classification) -> Option<(i32, i32, i32)> {
        unsafe {
            let c = self.caret_range(el, class)?;
            let back = c.Clone().ok()?;
            let _ = back.MoveEndpointByUnit(TextPatternRangeEndpoint_Start, TextUnit_Character, -1);
            let last_rect = |r: &IUIAutomationTextRange| -> Option<(f64, f64, f64, f64)> {
                let sa = r.GetBoundingRectangles().ok()?;
                if sa.is_null() {
                    return None;
                }
                let n = (*sa).rgsabound[0].cElements as usize;
                let data = (*sa).pvData as *const f64;
                let out = (n >= 4 && !data.is_null()).then(|| {
                    let v = std::slice::from_raw_parts(data, n);
                    let k = (n / 4 - 1) * 4;
                    (v[k], v[k + 1], v[k + 2], v[k + 3])
                });
                let _ = windows::Win32::System::Ole::SafeArrayDestroy(sa);
                out
            };
            let (l, t, w, h) = match last_rect(&back) {
                Some((l, t, w, h)) if h > 0.0 => (l + w, t, w, h),
                _ => {
                    let (l, t, w, h) = last_rect(&c).filter(|r| r.3 > 0.0)?;
                    (l, t, w, h)
                }
            };
            let _ = w;
            Some((l.round() as i32, t.round() as i32, (t + h).round() as i32))
        }
    }

    /// The degenerate range at the caret (TextPattern2), else the end of the selection.
    fn caret_range(&self, el: &IUIAutomationElement, class: &Classification) -> Option<IUIAutomationTextRange> {
        if class.password || !class.text_pattern {
            return None;
        }
        unsafe {
            let tp = el.GetCachedPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId).ok()?;
            let mut caret: Option<IUIAutomationTextRange> = None;
            if class.text_pattern2
                && let Ok(tp2) = el.GetCachedPatternAs::<IUIAutomationTextPattern2>(UIA_TextPattern2Id)
            {
                let mut active = windows::core::BOOL(0);
                if let Ok(range) = tp2.GetCaretRange(&mut active) {
                    caret = Some(range);
                }
            }
            if caret.is_none()
                && let Ok(sel) = tp.GetSelection()
                && sel.Length().unwrap_or(0) > 0
                && let Ok(range) = sel.GetElement(0)
            {
                // collapse to the end: the caret is the active end of a selection
                let _ = range.MoveEndpointByRange(TextPatternRangeEndpoint_Start, &range, TextPatternRangeEndpoint_End);
                caret = Some(range);
            }
            caret
        }
    }
}

#[cfg(test)]
mod url_bar_tests {
    use super::*;

    #[test]
    fn a_combobox_is_an_address_bar_only_in_a_browser() {
        let c = Classification { framework: "Chrome".into(), aria_role: "combobox".into(), ..Default::default() };
        assert!(c.url_bar("chrome.exe"));
        assert!(c.url_bar(r"C:\Program Files\Vivaldi\Application\VIVALDI.EXE"));
        assert!(!c.url_bar("Antigravity.exe"));
        assert!(!c.url_bar("Code.exe"));
        let omnibox = Classification { class: "OmniboxViewViews".into(), framework: "Chrome".into(), ..Default::default() };
        assert!(omnibox.url_bar("anything.exe"));
        let textbox = Classification { framework: "Chrome".into(), aria_role: "textbox".into(), ..Default::default() };
        assert!(!textbox.url_bar("chrome.exe"));
    }
}
