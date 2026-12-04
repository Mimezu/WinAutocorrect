//! UI Automation from a COM MTA thread: the focused element with a cache request, the tier
//! classification (SPEC §4.1), text before the caret (length only), visible words (counts only),
//! the UIA rungs of the caret ladder and the font attributes. Every call is timed.
//!
//! Privacy: text returned by UIA lives in a local `Vec<u16>` / `BSTR` for the duration of a
//! count and is dropped. Nothing here prints, logs or stores text.

use std::collections::HashMap;
use std::time::Instant;
use windows::Win32::Foundation::{HWND, RECT};
use windows::core::BOOL;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, SAFEARRAY};
use windows::Win32::System::Ole::{SafeArrayAccessData, SafeArrayDestroy, SafeArrayGetLBound, SafeArrayGetUBound, SafeArrayUnaccessData};
use windows::Win32::System::Variant::{VARIANT, VT_BOOL, VT_BSTR, VT_EMPTY, VT_I4, VT_R4, VT_R8, VT_UNKNOWN, VariantClear};
use windows::Win32::UI::Accessibility::*;
use windows::Win32::Foundation::{VARIANT_FALSE, VARIANT_TRUE};
use windows::core::{Interface, Result};

use crate::caret::{CaretRect, CaretSource};
use crate::sys::{ms, process_name};
use crate::words::{WordStats, stats_blocks};

/// Password managers: classification only, never a text read (SPEC §2 rule 5).
pub const PASSWORD_MANAGERS: &[&str] = &["enpass.exe", "keepass.exe", "1password.exe", "bitwarden.exe"];
/// Game profiles (Tier 3) by executable.
pub const GAMES: &[&str] = &["wow.exe", "wowclassic.exe", "wowt.exe"];

/// How many UTF-16 units we try to read back from the caret.
pub const BEFORE_N: i32 = 200;

pub struct Uia {
    pub auto: IUIAutomation,
    pub cache: IUIAutomationCacheRequest,
    /// The timeouts we set (connection, transaction), ms; None when IUIAutomation2 is missing.
    pub timeouts: Option<(u32, u32)>,
    not_supported: usize,
    mixed: usize,
}

/// The classification of one element (SPEC §4.1, 01 §3.2).
#[derive(Debug, Clone)]
pub struct Classification {
    pub pid: u32,
    pub process: String,
    pub control: i32,
    pub control_name: &'static str,
    pub class: String,
    pub framework: String,
    pub hwnd: HWND,
    pub rect: RECT,
    pub focusable: bool,
    pub enabled: bool,
    pub has_focus: bool,
    pub password: bool,
    /// `ValuePattern.IsReadOnly` when the pattern exists.
    pub readonly: Option<bool>,
    pub text_pattern: bool,
    pub text_pattern2: bool,
    pub value_pattern: bool,
    pub tier: u8,
    pub tier_why: &'static str,
    /// Time of the cached fetch that produced all of the above.
    pub fetch_ms: f64,
    /// `AriaRole` (Chromium: "textbox", "document", ...), empty elsewhere.
    pub aria_role: String,
    /// From `AriaProperties`: readonly=true present / multiline=true present.
    pub aria_readonly: bool,
    pub aria_multiline: bool,
    pub localized: String,
}

impl Classification {
    pub fn patterns(&self) -> String {
        let mut v = Vec::new();
        if self.text_pattern {
            v.push("Text");
        }
        if self.text_pattern2 {
            v.push("Text2");
        }
        if self.value_pattern {
            v.push("Value");
        }
        if v.is_empty() { "-".into() } else { v.join("+") }
    }
    /// A password field or a password manager: never read text.
    pub fn no_text(&self) -> bool {
        self.password || PASSWORD_MANAGERS.contains(&self.process.to_ascii_lowercase().as_str())
    }
}

/// The text/caret read of one element. Counts and timings only.
#[derive(Debug, Clone, Default)]
pub struct TextRead {
    /// `TextPattern2.GetCaretRange` → `isActive`; None when the pattern is missing or the call failed.
    pub caret_active: Option<bool>,
    pub caret_range_ms: f64,
    /// Where the caret range came from: "caret2", "selection" or "-".
    pub caret_from: &'static str,
    /// UTF-16 units actually read before the caret (≤ BEFORE_N).
    pub before_chars: Option<usize>,
    pub before_ms: f64,
    pub visible: Option<WordStats>,
    pub visible_ranges: usize,
    /// `GetVisibleRanges` alone.
    pub visible_ranges_ms: f64,
    /// `GetVisibleRanges` + one `GetText` per range.
    pub visible_ms: f64,
    /// The visible ranges merged into one range and read with one `GetText`.
    pub visible_merged: Option<WordStats>,
    pub merged_ms: f64,
    /// `DocumentRange.GetText(20000)`: UTF-16 units returned, and its time.
    pub doc_chars: Option<usize>,
    pub doc_ms: f64,
    pub caret_rect: Option<CaretRect>,
    pub caret_rect_ms: f64,
    pub font_name: Option<String>,
    pub font_size: Option<f64>,
    pub font_ms: f64,
    pub error: Option<String>,
}

/// Read a SAFEARRAY of doubles and destroy it.
unsafe fn take_doubles(sa: *mut SAFEARRAY) -> Vec<f64> {
    if sa.is_null() {
        return Vec::new();
    }
    unsafe {
        let lb = SafeArrayGetLBound(sa, 1).unwrap_or(0);
        let ub = SafeArrayGetUBound(sa, 1).unwrap_or(-1);
        let n = (ub - lb + 1).max(0) as usize;
        let mut out = Vec::with_capacity(n);
        let mut p: *mut core::ffi::c_void = core::ptr::null_mut();
        if n > 0 && SafeArrayAccessData(sa, &mut p).is_ok() {
            out.extend_from_slice(std::slice::from_raw_parts(p as *const f64, n));
            let _ = SafeArrayUnaccessData(sa);
        }
        let _ = SafeArrayDestroy(sa);
        out
    }
}

/// Rects (left, top, width, height) from a UIA bounding-rectangles array, as integers.
fn rects_from(d: &[f64]) -> Vec<(i32, i32, i32, i32)> {
    d.chunks_exact(4).map(|c| (c[0].round() as i32, c[1].round() as i32, c[2].round() as i32, c[3].round() as i32)).collect()
}

pub fn control_name(id: i32) -> &'static str {
    match id {
        50000 => "Button",
        50001 => "Calendar",
        50002 => "CheckBox",
        50003 => "ComboBox",
        50004 => "Edit",
        50005 => "Hyperlink",
        50006 => "Image",
        50007 => "ListItem",
        50008 => "List",
        50009 => "Menu",
        50010 => "MenuBar",
        50011 => "MenuItem",
        50012 => "ProgressBar",
        50013 => "RadioButton",
        50014 => "ScrollBar",
        50015 => "Slider",
        50016 => "Spinner",
        50017 => "StatusBar",
        50018 => "Tab",
        50019 => "TabItem",
        50020 => "Text",
        50021 => "ToolBar",
        50022 => "ToolTip",
        50023 => "Tree",
        50024 => "TreeItem",
        50025 => "Custom",
        50026 => "Group",
        50027 => "Thumb",
        50028 => "DataGrid",
        50029 => "DataItem",
        50030 => "Document",
        50031 => "SplitButton",
        50032 => "Window",
        50033 => "Pane",
        50034 => "Header",
        50035 => "HeaderItem",
        50036 => "Table",
        50037 => "TitleBar",
        50038 => "Separator",
        50039 => "SemanticZoom",
        50040 => "AppBar",
        0 => "?",
        _ => "Other",
    }
}

/// A VT_I4 VARIANT (writes through the ManuallyDrop union field; nothing to drop in a zeroed VARIANT).
pub fn variant_i4(value: i32) -> VARIANT {
    let mut v = VARIANT::default();
    unsafe {
        let inner = &mut *v.Anonymous.Anonymous;
        inner.vt = VT_I4;
        inner.Anonymous.lVal = value;
    }
    v
}

/// A VT_BOOL VARIANT.
pub fn variant_bool_v(value: bool) -> VARIANT {
    let mut v = VARIANT::default();
    unsafe {
        let inner = &mut *v.Anonymous.Anonymous;
        inner.vt = VT_BOOL;
        inner.Anonymous.boolVal = if value { VARIANT_TRUE } else { VARIANT_FALSE };
    }
    v
}

unsafe fn variant_bool(v: &VARIANT) -> Option<bool> {
    unsafe {
        let inner = &v.Anonymous.Anonymous;
        if inner.vt == VT_BOOL { Some(inner.Anonymous.boolVal.0 != 0) } else { None }
    }
}

impl Uia {
    /// COM MTA + CUIAutomation8 with connection/transaction timeouts, and the cache request that
    /// fetches everything the classifier needs in one cross-process call.
    pub fn new(connection_ms: u32, transaction_ms: u32) -> Result<Uia> {
        unsafe {
            let hr = CoInitializeEx(None, COINIT_MULTITHREADED);
            if hr.is_err() && hr.0 != 0x8001_0106u32 as i32 {
                // RPC_E_CHANGED_MODE: already an STA, still usable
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
                UIA_NativeWindowHandlePropertyId,
                UIA_BoundingRectanglePropertyId,
                UIA_ClassNamePropertyId,
                UIA_IsTextPatternAvailablePropertyId,
                UIA_IsTextPattern2AvailablePropertyId,
                UIA_IsValuePatternAvailablePropertyId,
                UIA_ValueIsReadOnlyPropertyId,
                UIA_AriaRolePropertyId,
                UIA_AriaPropertiesPropertyId,
                UIA_LocalizedControlTypePropertyId,
            ] {
                cache.AddProperty(p)?;
            }
            for p in [UIA_TextPatternId, UIA_TextPattern2Id, UIA_ValuePatternId] {
                cache.AddPattern(p)?;
            }
            cache.SetTreeScope(TreeScope_Element)?;
            let not_supported = auto.ReservedNotSupportedValue().map(|u| u.as_raw() as usize).unwrap_or(0);
            let mixed = auto.ReservedMixedAttributeValue().map(|u| u.as_raw() as usize).unwrap_or(0);
            Ok(Uia { auto, cache, timeouts, not_supported, mixed })
        }
    }

    /// The focused element with the cache filled: (element, ms).
    pub fn focused(&self) -> (Result<IUIAutomationElement>, f64) {
        let t0 = Instant::now();
        let r = unsafe { self.auto.GetFocusedElementBuildCache(&self.cache) };
        (r, ms(t0))
    }

    /// The element for a window handle with the cache filled: (element, ms).
    pub fn from_handle(&self, hwnd: HWND) -> (Result<IUIAutomationElement>, f64) {
        let t0 = Instant::now();
        let r = unsafe { self.auto.ElementFromHandleBuildCache(hwnd, &self.cache) };
        (r, ms(t0))
    }

    /// The first descendant that is an Edit or Document with TextPattern (cache filled): (element, ms).
    pub fn find_text_element(&self, root: &IUIAutomationElement) -> (Result<IUIAutomationElement>, f64) {
        let t0 = Instant::now();
        let r = unsafe {
            (|| -> Result<IUIAutomationElement> {
                let yes = variant_bool_v(true);
                let has_text = self.auto.CreatePropertyCondition(UIA_IsTextPatternAvailablePropertyId, &yes)?;
                let edit = variant_i4(UIA_EditControlTypeId.0);
                let doc = variant_i4(UIA_DocumentControlTypeId.0);
                let is_edit = self.auto.CreatePropertyCondition(UIA_ControlTypePropertyId, &edit)?;
                let is_doc = self.auto.CreatePropertyCondition(UIA_ControlTypePropertyId, &doc)?;
                let either = self.auto.CreateOrCondition(&is_edit, &is_doc)?;
                let cond = self.auto.CreateAndCondition(&has_text, &either)?;
                root.FindFirstBuildCache(TreeScope_Descendants, &cond, &self.cache)
            })()
        };
        (r, ms(t0))
    }

    /// Classify a cached element. `fetch_ms` is the time of the fetch that filled its cache.
    pub fn classify(&self, el: &IUIAutomationElement, fetch_ms: f64) -> Classification {
        unsafe {
            let pid = el.CachedProcessId().unwrap_or(0) as u32;
            let process = process_name(pid);
            let control = el.CachedControlType().map(|c| c.0).unwrap_or(0);
            let class = el.CachedClassName().map(|b| b.to_string()).unwrap_or_default();
            let framework = el.CachedFrameworkId().map(|b| b.to_string()).unwrap_or_default();
            let hwnd = el.CachedNativeWindowHandle().unwrap_or_default();
            let rect = el.CachedBoundingRectangle().unwrap_or_default();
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
            let readonly = if value_pattern {
                el.GetCachedPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId).ok().and_then(|vp| vp.CachedIsReadOnly().ok()).map(|b| b.as_bool())
            } else {
                None
            };
            let aria_role = el.CachedAriaRole().map(|b| b.to_string()).unwrap_or_default();
            let aria_props = el.CachedAriaProperties().map(|b| b.to_string()).unwrap_or_default();
            let aria_readonly = aria_props.contains("readonly=true");
            let aria_multiline = aria_props.contains("multiline=true");
            let localized = el.CachedLocalizedControlType().map(|b| b.to_string()).unwrap_or_default();
            let lower = process.to_ascii_lowercase();
            let edit_like = control == UIA_EditControlTypeId.0 || control == UIA_DocumentControlTypeId.0 || control == UIA_ComboBoxControlTypeId.0;
            let custom_text = text_pattern && focusable && matches!(control, 50025 | 50026 | 50033 | 50020);
            // Chromium maps a multiline contenteditable/textarea to Document and may still report
            // ValuePattern.IsReadOnly = true; its ARIA role "textbox" is the truth there.
            let aria_textbox = aria_role == "textbox" || aria_role == "searchbox" || aria_role == "combobox";
            let (tier, tier_why) = if password {
                (0, "password")
            } else if PASSWORD_MANAGERS.contains(&lower.as_str()) {
                (0, "password manager")
            } else if GAMES.contains(&lower.as_str()) {
                (3, "game profile")
            } else if aria_readonly {
                (0, "aria readonly")
            } else if readonly == Some(true) && !aria_textbox {
                (0, "read-only")
            } else if !enabled {
                (0, "disabled")
            } else if text_pattern && (edit_like || custom_text) {
                (1, "editable + TextPattern")
            } else if edit_like || (value_pattern && readonly == Some(false)) {
                (2, "editable, no TextPattern")
            } else {
                (0, "not a text field")
            };
            Classification {
                pid,
                process,
                control,
                control_name: control_name(control),
                class,
                framework,
                hwnd,
                rect,
                focusable,
                enabled,
                has_focus,
                password,
                readonly,
                text_pattern,
                text_pattern2,
                value_pattern,
                tier,
                tier_why,
                fetch_ms,
                aria_role,
                aria_readonly,
                aria_multiline,
                localized,
            }
        }
    }

    /// Text before the caret, visible words, UIA caret rect and font for a cached element.
    /// Skips everything when the classification says no text (password / password manager).
    /// `want_visible`: read `GetVisibleRanges` too (the expensive part).
    pub fn read_text(&self, el: &IUIAutomationElement, class: &Classification, want_visible: bool) -> TextRead {
        let mut r = TextRead::default();
        if class.no_text() {
            r.caret_from = "skipped";
            return r;
        }
        if !class.text_pattern {
            r.caret_from = "-";
            return r;
        }
        unsafe {
            let Ok(tp) = el.GetCachedPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId) else {
                r.error = Some("TextPattern cached fetch failed".into());
                return r;
            };
            // 1. the caret range: TextPattern2.GetCaretRange, else the selection's end
            let t0 = Instant::now();
            let mut caret: Option<IUIAutomationTextRange> = None;
            if class.text_pattern2 {
                if let Ok(tp2) = el.GetCachedPatternAs::<IUIAutomationTextPattern2>(UIA_TextPattern2Id) {
                    let mut active = BOOL(0);
                    match tp2.GetCaretRange(&mut active) {
                        Ok(range) => {
                            r.caret_active = Some(active.as_bool());
                            r.caret_from = "caret2";
                            caret = Some(range);
                        }
                        Err(e) => r.error = Some(format!("GetCaretRange: {}", e.code())),
                    }
                }
            }
            if caret.is_none() {
                if let Ok(sel) = tp.GetSelection() {
                    if sel.Length().unwrap_or(0) > 0 {
                        if let Ok(range) = sel.GetElement(0) {
                            // collapse to the end: the caret is the active end of a selection
                            let _ = range.MoveEndpointByRange(TextPatternRangeEndpoint_Start, &range, TextPatternRangeEndpoint_End);
                            r.caret_from = "selection";
                            caret = Some(range);
                        }
                    }
                }
            }
            r.caret_range_ms = ms(t0);

            // 2. N characters before the caret: length only
            if let Some(c) = &caret {
                let t0 = Instant::now();
                if let Ok(before) = c.Clone() {
                    let _moved = before.MoveEndpointByUnit(TextPatternRangeEndpoint_Start, TextUnit_Character, -BEFORE_N);
                    match before.GetText(BEFORE_N) {
                        Ok(b) => r.before_chars = Some(b.len()),
                        Err(e) => r.error = Some(format!("GetText(before): {}", e.code())),
                    }
                }
                r.before_ms = ms(t0);

                // 3. the caret rect: degenerate range, else the previous character's right edge
                let t0 = Instant::now();
                let direct = c.GetBoundingRectangles().map(|sa| take_doubles(sa)).unwrap_or_default();
                let rects = rects_from(&direct);
                if let Some(&(x, y, w, h)) = rects.last() {
                    let cr = CaretRect { x, y, w, h, source: CaretSource::UiaCaret };
                    if cr.plausible() {
                        r.caret_rect = Some(cr);
                    }
                }
                if r.caret_rect.is_none() {
                    if let Ok(prev) = c.Clone() {
                        if prev.MoveEndpointByUnit(TextPatternRangeEndpoint_Start, TextUnit_Character, -1).unwrap_or(0) != 0 {
                            let d = prev.GetBoundingRectangles().map(|sa| take_doubles(sa)).unwrap_or_default();
                            if let Some(&(x, y, w, h)) = rects_from(&d).last() {
                                let cr = CaretRect { x: x + w, y, w: 0, h, source: CaretSource::UiaPrevChar };
                                if cr.plausible() {
                                    r.caret_rect = Some(cr);
                                }
                            }
                        }
                    }
                }
                r.caret_rect_ms = ms(t0);

                // 4. font name and size of the character before the caret
                let t0 = Instant::now();
                if let Ok(prev) = c.Clone() {
                    let _ = prev.MoveEndpointByUnit(TextPatternRangeEndpoint_Start, TextUnit_Character, -1);
                    if let Ok(mut v) = prev.GetAttributeValue(UIA_FontNameAttributeId) {
                        r.font_name = self.attr_string(&v);
                        let _ = VariantClear(&mut v);
                    }
                    if let Ok(mut v) = prev.GetAttributeValue(UIA_FontSizeAttributeId) {
                        r.font_size = self.attr_f64(&v);
                        let _ = VariantClear(&mut v);
                    }
                }
                r.font_ms = ms(t0);
            }

            // 5. visible text: word counts and the hashed set only. Three strategies, all timed:
            //    (a) GetVisibleRanges + one GetText per range (one cross-process call each),
            //    (b) the same ranges merged first..last and read with one GetText,
            //    (c) DocumentRange.GetText(20k) as a reference for "whole document" cost.
            if want_visible {
                let t0 = Instant::now();
                match tp.GetVisibleRanges() {
                    Ok(arr) => {
                        r.visible_ranges_ms = ms(t0);
                        let n = arr.Length().unwrap_or(0).max(0);
                        r.visible_ranges = n as usize;
                        let mut blocks: Vec<Vec<u16>> = Vec::with_capacity(n as usize);
                        let mut first: Option<IUIAutomationTextRange> = None;
                        let mut last: Option<IUIAutomationTextRange> = None;
                        for i in 0..n {
                            if let Ok(range) = arr.GetElement(i) {
                                if let Ok(b) = range.GetText(100_000) {
                                    blocks.push(b.to_vec());
                                }
                                if first.is_none() {
                                    first = Some(range.clone());
                                }
                                last = Some(range);
                            }
                        }
                        r.visible_ms = ms(t0);
                        r.visible = Some(stats_blocks(&blocks));
                        drop(blocks);
                        // (b) merged
                        if let (Some(f), Some(l)) = (first, last) {
                            let t1 = Instant::now();
                            if let Ok(m) = f.Clone() {
                                if m.MoveEndpointByRange(TextPatternRangeEndpoint_End, &l, TextPatternRangeEndpoint_End).is_ok() {
                                    if let Ok(b) = m.GetText(200_000) {
                                        let one = vec![b.to_vec()];
                                        r.visible_merged = Some(stats_blocks(&one));
                                    }
                                }
                            }
                            r.merged_ms = ms(t1);
                        }
                        // every BSTR and block is dropped here; no text survives
                    }
                    Err(e) => {
                        r.visible_ms = ms(t0);
                        r.error = Some(format!("GetVisibleRanges: {}", e.code()));
                    }
                }
                // (c) the document, capped
                let t2 = Instant::now();
                if let Ok(doc) = tp.DocumentRange() {
                    if let Ok(b) = doc.GetText(20_000) {
                        r.doc_chars = Some(b.len());
                    }
                }
                r.doc_ms = ms(t2);
            }
        }
        r
    }

    /// A text attribute as a string: a font name is not user content. "mixed"/"n/a" for the
    /// reserved values.
    unsafe fn attr_string(&self, v: &VARIANT) -> Option<String> {
        unsafe {
            let inner = &v.Anonymous.Anonymous;
            match inner.vt {
                VT_BSTR => Some(inner.Anonymous.bstrVal.to_string()),
                VT_UNKNOWN => Some(self.reserved_name(inner.Anonymous.punkVal.as_ref().map(|u| u.as_raw() as usize).unwrap_or(0)).into()),
                VT_EMPTY => None,
                _ => Some(format!("vt{}", inner.vt.0)),
            }
        }
    }

    unsafe fn attr_f64(&self, v: &VARIANT) -> Option<f64> {
        unsafe {
            let inner = &v.Anonymous.Anonymous;
            match inner.vt {
                VT_R8 => Some(inner.Anonymous.dblVal),
                VT_R4 => Some(inner.Anonymous.fltVal as f64),
                VT_I4 => Some(inner.Anonymous.lVal as f64),
                _ => None,
            }
        }
    }

    fn reserved_name(&self, raw: usize) -> &'static str {
        if raw != 0 && raw == self.mixed {
            "mixed"
        } else if raw != 0 && raw == self.not_supported {
            "n/a"
        } else {
            "unknown"
        }
    }
}

/// Cold/warm bookkeeping: the first read of a process is cold.
#[derive(Default)]
pub struct Warmth {
    seen: HashMap<u32, usize>,
}

impl Warmth {
    /// Returns true when this is the first read of `pid`; counts the read.
    pub fn touch(&mut self, pid: u32) -> bool {
        let n = self.seen.entry(pid).or_insert(0);
        *n += 1;
        *n == 1
    }
}
