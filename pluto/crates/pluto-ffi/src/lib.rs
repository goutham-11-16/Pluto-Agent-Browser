//! C-ABI & Android JNI bridge for Pluto.
//!
//! Used by:
//! - Android & Android TV (`app.pluto.browser.nativebridge.PlutoNative` via `cargo-ndk`)
//! - Optional Swift/macOS or C#/WinUI hosts calling the exact same Rust core library.

use std::ffi::{CStr, CString, c_char, c_void};
use std::sync::{Mutex, OnceLock};

use pluto_core::{
    GeneratorOptions, PlutoEngine, ResourceType, ShieldsMode, json_escape, pluto_protection,
    pluto_vault,
};

fn global_engine() -> &'static Mutex<PlutoEngine> {
    static ENGINE: OnceLock<Mutex<PlutoEngine>> = OnceLock::new();
    ENGINE.get_or_init(|| Mutex::new(PlutoEngine::new(None)))
}

fn cstr_to_str<'a>(ptr: *const c_char) -> &'a str {
    if ptr.is_null() {
        return "";
    }
    // SAFETY: Caller guarantees null-terminated UTF-8 C string for duration of call.
    unsafe { CStr::from_ptr(ptr) }.to_str().unwrap_or("")
}

fn into_c_string(s: String) -> *mut c_char {
    CString::new(s)
        .unwrap_or_else(|_| CString::new("").unwrap())
        .into_raw()
}

/// Allocate an isolated PlutoEngine handle (caller releases via `pluto_engine_free`).
#[unsafe(no_mangle)]
pub extern "C" fn pluto_engine_new() -> *mut c_void {
    let boxed = Box::new(Mutex::new(PlutoEngine::new(None)));
    Box::into_raw(boxed) as *mut c_void
}

/// Free a previously allocated PlutoEngine handle.
///
/// # Safety
/// `handle` must be null or a live pointer returned by `pluto_engine_new`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pluto_engine_free(handle: *mut c_void) {
    if !handle.is_null() {
        // SAFETY: Pointer originated from `Box::into_raw` in `pluto_engine_new`.
        drop(unsafe { Box::from_raw(handle as *mut Mutex<PlutoEngine>) });
    }
}

/// Free any UTF-8 C string returned by `pluto_*` functions.
///
/// # Safety
/// `ptr` must be null or a pointer previously returned by this library.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pluto_string_free(ptr: *mut c_char) {
    if !ptr.is_null() {
        // SAFETY: Pointer originated from `CString::into_raw`.
        drop(unsafe { CString::from_raw(ptr) });
    }
}

/// Check a network request against Brave-compatible Shields rules. Returns JSON verdict.
#[unsafe(no_mangle)]
pub extern "C" fn pluto_check_request(
    handle: *mut c_void,
    url: *const c_char,
    source_url: *const c_char,
    resource_type: *const c_char,
) -> *mut c_char {
    let lock = if handle.is_null() {
        global_engine()
    } else {
        // SAFETY: Caller passed a live handle from `pluto_engine_new`.
        unsafe { &*(handle as *const Mutex<PlutoEngine>) }
    };
    let rtype = ResourceType::parse(cstr_to_str(resource_type)).unwrap_or(ResourceType::Other);
    let mut engine = lock.lock().unwrap_or_else(|e| e.into_inner());
    let res = engine.shields.intercept_request(
        cstr_to_str(url),
        cstr_to_str(source_url),
        rtype,
    );
    let json = format!(
        "{{\"blocked\":{},\"category\":\"{}\",\"rule\":\"{}\",\"totalBlocked\":{}}}",
        res.matched,
        res.category,
        json_escape(res.matched_rule.as_deref().unwrap_or("")),
        engine.shields.stats.total_blocked()
    );
    into_c_string(json)
}

/// Return cosmetic CSS stylesheet hiding ad slots and cookie banners for `url`.
#[unsafe(no_mangle)]
pub extern "C" fn pluto_cosmetic_css(handle: *mut c_void, url: *const c_char) -> *mut c_char {
    let lock = if handle.is_null() {
        global_engine()
    } else {
        unsafe { &*(handle as *const Mutex<PlutoEngine>) }
    };
    let engine = lock.lock().unwrap_or_else(|e| e.into_inner());
    into_c_string(engine.shields.cosmetic_css_for_url(cstr_to_str(url)))
}

/// Inspect a URL for HTTPS upgrade, tracking params, and phishing/homograph risk.
#[unsafe(no_mangle)]
pub extern "C" fn pluto_inspect_url(handle: *mut c_void, url: *const c_char) -> *mut c_char {
    let lock = if handle.is_null() {
        global_engine()
    } else {
        unsafe { &*(handle as *const Mutex<PlutoEngine>) }
    };
    let engine = lock.lock().unwrap_or_else(|e| e.into_inner());
    let res = pluto_protection::inspect_url(cstr_to_str(url), engine.settings.protection);
    let json = format!(
        "{{\"url\":\"{}\",\"upgradedHttps\":{},\"strippedParams\":{},\"threat\":\"{:?}\",\"reason\":\"{}\"}}",
        json_escape(&res.sanitized_url),
        res.upgraded_https,
        res.stripped_params,
        res.threat,
        json_escape(res.reason.as_deref().unwrap_or(""))
    );
    into_c_string(json)
}

/// Resolve omnibox text into a navigable URL or search query.
#[unsafe(no_mangle)]
pub extern "C" fn pluto_resolve_omnibox(handle: *mut c_void, input: *const c_char) -> *mut c_char {
    let lock = if handle.is_null() {
        global_engine()
    } else {
        unsafe { &*(handle as *const Mutex<PlutoEngine>) }
    };
    let engine = lock.lock().unwrap_or_else(|e| e.into_inner());
    into_c_string(engine.resolve_omnibox(cstr_to_str(input)))
}

/// Set Shields mode (`off`, `standard`, `aggressive`).
#[unsafe(no_mangle)]
pub extern "C" fn pluto_set_shields_mode(handle: *mut c_void, mode: *const c_char) {
    let lock = if handle.is_null() {
        global_engine()
    } else {
        unsafe { &*(handle as *const Mutex<PlutoEngine>) }
    };
    let mut engine = lock.lock().unwrap_or_else(|e| e.into_inner());
    engine.set_shields_mode(ShieldsMode::parse(cstr_to_str(mode)));
}

/// Return complete JSON snapshot of tabs, stats, theme, and settings.
#[unsafe(no_mangle)]
pub extern "C" fn pluto_state_json(handle: *mut c_void) -> *mut c_char {
    let lock = if handle.is_null() {
        global_engine()
    } else {
        unsafe { &*(handle as *const Mutex<PlutoEngine>) }
    };
    let engine = lock.lock().unwrap_or_else(|e| e.into_inner());
    into_c_string(engine.state_json())
}

/// Generate a strong CSPRNG password of length `length` (clamped 8..=128).
#[unsafe(no_mangle)]
pub extern "C" fn pluto_generate_password(length: u32) -> *mut c_char {
    let opts = GeneratorOptions {
        length: length as usize,
        ..Default::default()
    };
    let pw = pluto_vault::generate_password(opts).unwrap_or_default();
    into_c_string(pw)
}

/// Minimal Android JNI bindings (zero `jni` crate dependency).
#[cfg(target_os = "android")]
mod android_jni {
    use super::*;
    use std::ffi::c_void;

    #[repr(C)]
    pub struct JniNativeInterface {
        _reserved: [*const c_void; 167],
        new_string_utf: Option<unsafe extern "system" fn(*mut *const JniNativeInterface, *const c_char) -> *mut c_void>,
        _reserved2: [*const c_void; 1],
        get_string_utf_chars: Option<unsafe extern "system" fn(*mut *const JniNativeInterface, *mut c_void, *mut u8) -> *const c_char>,
        release_string_utf_chars: Option<unsafe extern "system" fn(*mut *const JniNativeInterface, *mut c_void, *const c_char)>,
    }

    type JniEnv = *mut *const JniNativeInterface;

    unsafe fn read_jstring(env: JniEnv, js: *mut c_void) -> String {
        if env.is_null() || js.is_null() {
            return String::new();
        }
        unsafe {
            let tbl = &**env;
            let Some(get_fn) = tbl.get_string_utf_chars else { return String::new() };
            let ptr = get_fn(env, js, std::ptr::null_mut());
            if ptr.is_null() {
                return String::new();
            }
            let s = CStr::from_ptr(ptr).to_string_lossy().into_owned();
            if let Some(rel_fn) = tbl.release_string_utf_chars {
                rel_fn(env, js, ptr);
            }
            s
        }
    }

    unsafe fn make_jstring(env: JniEnv, s: &str) -> *mut c_void {
        if env.is_null() {
            return std::ptr::null_mut();
        }
        let Ok(cstr) = CString::new(s) else { return std::ptr::null_mut() };
        unsafe {
            let tbl = &**env;
            match tbl.new_string_utf {
                Some(new_fn) => new_fn(env, cstr.as_ptr()),
                None => std::ptr::null_mut(),
            }
        }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "system" fn Java_app_pluto_browser_nativebridge_PlutoNative_shouldBlockRequest(
        env: JniEnv,
        _class: *mut c_void,
        url: *mut c_void,
        source_url: *mut c_void,
        resource_type: *mut c_void,
    ) -> u8 {
        let u = unsafe { read_jstring(env, url) };
        let src = unsafe { read_jstring(env, source_url) };
        let rt = ResourceType::parse(&unsafe { read_jstring(env, resource_type) })
            .unwrap_or(ResourceType::Other);
        let mut engine = global_engine().lock().unwrap_or_else(|e| e.into_inner());
        u8::from(engine.shields.intercept_request(&u, &src, rt).matched)
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "system" fn Java_app_pluto_browser_nativebridge_PlutoNative_cosmeticCss(
        env: JniEnv,
        _class: *mut c_void,
        url: *mut c_void,
    ) -> *mut c_void {
        let u = unsafe { read_jstring(env, url) };
        let engine = global_engine().lock().unwrap_or_else(|e| e.into_inner());
        unsafe { make_jstring(env, &engine.shields.cosmetic_css_for_url(&u)) }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "system" fn Java_app_pluto_browser_nativebridge_PlutoNative_inspectUrl(
        env: JniEnv,
        _class: *mut c_void,
        url: *mut c_void,
    ) -> *mut c_void {
        let u = unsafe { read_jstring(env, url) };
        let engine = global_engine().lock().unwrap_or_else(|e| e.into_inner());
        let res = pluto_protection::inspect_url(&u, engine.settings.protection);
        unsafe { make_jstring(env, &res.sanitized_url) }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "system" fn Java_app_pluto_browser_nativebridge_PlutoNative_statsJson(
        env: JniEnv,
        _class: *mut c_void,
    ) -> *mut c_void {
        let engine = global_engine().lock().unwrap_or_else(|e| e.into_inner());
        unsafe { make_jstring(env, &engine.shields.stats.to_json()) }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "system" fn Java_app_pluto_browser_nativebridge_PlutoNative_generatePassword(
        env: JniEnv,
        _class: *mut c_void,
        length: i32,
    ) -> *mut c_void {
        let pw = pluto_vault::generate_password(GeneratorOptions {
            length: length.clamp(8, 128) as usize,
            ..Default::default()
        })
        .unwrap_or_default();
        unsafe { make_jstring(env, &pw) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn c_abi_blocks_ads_and_generates_password() {
        let handle = pluto_engine_new();
        let url = CString::new("https://pagead2.googlesyndication.com/pagead/js/adsbygoogle.js").unwrap();
        let src = CString::new("https://news.example.com").unwrap();
        let rt = CString::new("script").unwrap();
        let out_ptr = pluto_check_request(handle, url.as_ptr(), src.as_ptr(), rt.as_ptr());
        let out = unsafe { CStr::from_ptr(out_ptr) }.to_str().unwrap().to_string();
        unsafe { pluto_string_free(out_ptr) };
        assert!(out.contains("\"blocked\":true"));

        let pw_ptr = pluto_generate_password(22);
        let pw = unsafe { CStr::from_ptr(pw_ptr) }.to_str().unwrap().to_string();
        unsafe { pluto_string_free(pw_ptr) };
        assert_eq!(pw.len(), 22);

        unsafe { pluto_engine_free(handle) };
    }
}
