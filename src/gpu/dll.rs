//! The four GPU entry points, loaded from their DLLs the first time a device is made.
//!
//! Linking them normally put d3d11, dxgi, d2d1, dwrite and dcomp in the exe's import table,
//! so Windows loaded them at start-up even for screens that never use the GPU: the order
//! form's first frame went from 102 to 204 ms (measured, interleaved runs). Everything else
//! is called through the COM objects these return, which need no import.

use std::ffi::c_void;
use windows::core::{Interface, GUID, HRESULT};
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

/// `name` from `dll`, loaded now if it is not yet (it stays loaded: Windows counts it).
unsafe fn proc(dll: &str, name: &str) -> Option<unsafe extern "system" fn() -> isize> {
    let wide: Vec<u16> = dll.encode_utf16().chain(Some(0)).collect();
    let module = LoadLibraryW(wide.as_ptr());
    if module.is_null() {
        return None;
    }
    let cname: Vec<u8> = name.bytes().chain(Some(0)).collect();
    GetProcAddress(module, cname.as_ptr())
}

fn missing(what: &str) -> windows::core::Error {
    windows::core::Error::new(HRESULT(0x8007007Fu32 as i32), format!("{what} not found"))
}

/// `D3D11CreateDevice` from d3d11.dll.
#[allow(clippy::too_many_arguments)]
pub unsafe fn d3d11_create_device(adapter: *mut c_void, driver: i32, flags: u32, levels: &[i32], sdk: u32, device: *mut *mut c_void, level: *mut i32, context: *mut *mut c_void) -> windows::core::Result<()> {
    type F = unsafe extern "system" fn(*mut c_void, i32, *mut c_void, u32, *const i32, u32, u32, *mut *mut c_void, *mut i32, *mut *mut c_void) -> HRESULT;
    let f: F = std::mem::transmute(proc("d3d11.dll", "D3D11CreateDevice").ok_or_else(|| missing("D3D11CreateDevice"))?);
    f(adapter, driver, std::ptr::null_mut(), flags, levels.as_ptr(), levels.len() as u32, sdk, device, level, context).ok()
}

/// `D2D1CreateFactory` from d2d1.dll, for the factory interface `T`.
pub unsafe fn d2d1_create_factory<T: Interface>(kind: u32, options: *const c_void) -> windows::core::Result<T> {
    type F = unsafe extern "system" fn(u32, *const GUID, *const c_void, *mut *mut c_void) -> HRESULT;
    let f: F = std::mem::transmute(proc("d2d1.dll", "D2D1CreateFactory").ok_or_else(|| missing("D2D1CreateFactory"))?);
    let mut out = std::ptr::null_mut();
    f(kind, &T::IID, options, &mut out).ok()?;
    Ok(T::from_raw(out))
}

/// `DWriteCreateFactory` from dwrite.dll.
pub unsafe fn dwrite_create_factory<T: Interface>(kind: i32) -> windows::core::Result<T> {
    type F = unsafe extern "system" fn(i32, *const GUID, *mut *mut c_void) -> HRESULT;
    let f: F = std::mem::transmute(proc("dwrite.dll", "DWriteCreateFactory").ok_or_else(|| missing("DWriteCreateFactory"))?);
    let mut out = std::ptr::null_mut();
    f(kind, &T::IID, &mut out).ok()?;
    Ok(T::from_raw(out))
}

/// `DCompositionCreateDevice` from dcomp.dll.
pub unsafe fn dcomp_create_device<T: Interface>(dxgi_device: *mut c_void) -> windows::core::Result<T> {
    type F = unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT;
    let f: F = std::mem::transmute(proc("dcomp.dll", "DCompositionCreateDevice").ok_or_else(|| missing("DCompositionCreateDevice"))?);
    let mut out = std::ptr::null_mut();
    f(dxgi_device, &T::IID, &mut out).ok()?;
    Ok(T::from_raw(out))
}
