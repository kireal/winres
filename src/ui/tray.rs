//! Windows equivalent of hiding the monitor without ending its session.
//! The notification icon and window subclass only exist while WinRes is
//! hidden. No extra thread, timer, IPC listener or background service.
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::ptr::null;
use windows_sys::{
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM},
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Shell::{
                DefSubclassProc, NIF_ICON, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIM_ADD, NIM_DELETE,
                NIM_SETVERSION, NIN_SELECT, NOTIFYICON_VERSION_4, NOTIFYICONDATAW,
                RemoveWindowSubclass, SetWindowSubclass, Shell_NotifyIconW,
            },
            WindowsAndMessaging::{
                AppendMenuW, CreatePopupMenu, DestroyMenu, GetCursorPos, ICON_SMALL, IsIconic,
                IsWindowVisible, LoadIconW, MF_SEPARATOR, MF_STRING, PostMessageW,
                RegisterWindowMessageW, SW_HIDE, SW_RESTORE, SW_SHOW, SendMessageW,
                SetForegroundWindow, SetMenuDefaultItem, ShowWindow, TPM_RETURNCMD,
                TPM_RIGHTBUTTON, TrackPopupMenu, WM_APP, WM_CLOSE, WM_CONTEXTMENU, WM_GETICON,
                WM_LBUTTONUP, WM_NCDESTROY, WM_NULL, WM_RBUTTONUP,
            },
        },
    },
    core::w,
};

const ICON: u32 = 1;
const CALLBACK: u32 = WM_APP + 0x327;
const OPEN: usize = 1;
const QUIT: usize = 2;
const KEY_SELECT: u32 = NIN_SELECT | 1;

fn data(hwnd: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: ICON,
        ..Default::default()
    }
}

fn add(hwnd: HWND) -> bool {
    let mut icon = data(hwnd);
    icon.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP;
    icon.uCallbackMessage = CALLBACK;
    for (cell, c) in icon
        .szTip
        .iter_mut()
        .zip("WinRes  •  Click to open, right-click to quit".encode_utf16())
    {
        *cell = c;
    }
    // SAFETY: the icon is borrowed from the live window or loaded as a
    // shared resource from this EXE. Neither icon is owned by this function.
    unsafe {
        icon.hIcon = SendMessageW(hwnd, WM_GETICON, ICON_SMALL as usize, 0) as _;
        if icon.hIcon.is_null() {
            icon.hIcon = LoadIconW(GetModuleHandleW(null()), 1usize as _);
        }
        if icon.hIcon.is_null() || Shell_NotifyIconW(NIM_ADD, &icon) == 0 {
            return false;
        }
        icon.Anonymous.uVersion = NOTIFYICON_VERSION_4;
        // Older shells may only send the legacy mouse messages.
        Shell_NotifyIconW(NIM_SETVERSION, &icon);
    }
    true
}

fn remove(hwnd: HWND) {
    // SAFETY: remove only our subclass and icon for this window.
    unsafe {
        RemoveWindowSubclass(hwnd, Some(callback), ICON as usize);
        Shell_NotifyIconW(NIM_DELETE, &data(hwnd));
    }
}

fn restore(hwnd: HWND) {
    remove(hwnd);
    // SAFETY: this runs on the owner thread of the root window.
    unsafe {
        let show = if IsIconic(hwnd) != 0 {
            SW_RESTORE
        } else {
            SW_SHOW
        };
        ShowWindow(hwnd, show);
        SetForegroundWindow(hwnd);
    }
}

fn menu(hwnd: HWND, at: WPARAM) {
    // SAFETY: the temporary popup is owned by this stack frame. No Rust
    // references cross the nested message loop in TrackPopupMenu.
    unsafe {
        let menu = CreatePopupMenu();
        if menu.is_null() {
            restore(hwnd);
            return;
        }
        AppendMenuW(menu, MF_STRING, OPEN, w!("Open WinRes"));
        AppendMenuW(menu, MF_SEPARATOR, 0, null());
        AppendMenuW(menu, MF_STRING, QUIT, w!("Quit WinRes"));
        SetMenuDefaultItem(menu, OPEN as u32, 0);
        let mut pt = POINT {
            x: at as i16 as i32,
            y: (at >> 16) as i16 as i32,
        };
        if at == ICON as usize || (pt.x == -1 && pt.y == -1) {
            GetCursorPos(&mut pt);
        }
        SetForegroundWindow(hwnd);
        let choice = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON,
            pt.x,
            pt.y,
            0,
            hwnd,
            null(),
        );
        DestroyMenu(menu);
        PostMessageW(hwnd, WM_NULL, 0, 0);
        match choice as usize {
            OPEN => restore(hwnd),
            QUIT => {
                PostMessageW(hwnd, WM_CLOSE, 0, 0);
            }
            _ => {}
        }
    }
}

unsafe extern "system" fn callback(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    _: usize,
    taskbar_created: usize,
) -> LRESULT {
    if msg == CALLBACK {
        match lp as u16 as u32 {
            NIN_SELECT | KEY_SELECT | WM_LBUTTONUP => restore(hwnd),
            WM_CONTEXTMENU | WM_RBUTTONUP => menu(hwnd, wp),
            _ => {}
        }
        return 0;
    }
    if msg == WM_NCDESTROY {
        remove(hwnd);
    } else if msg == taskbar_created as u32 && !add(hwnd) {
        // If Explorer restarts, never leave an unreachable hidden app.
        restore(hwnd);
    }
    // SAFETY: forward the parameters received from the subclass chain.
    unsafe { DefSubclassProc(hwnd, msg, wp, lp) }
}

pub(super) fn restore_hidden(frame: &eframe::Frame) -> bool {
    let Ok(handle) = frame.window_handle() else {
        return false;
    };
    let RawWindowHandle::Win32(window) = handle.as_raw() else {
        return false;
    };
    let hwnd = window.hwnd.get() as HWND;
    // Only the primary GUI window owns the control pipe. It stays visible
    // even behind other windows and becomes hidden when sent to the tray.
    // SAFETY: the window handle is borrowed from this frame on the UI thread.
    if unsafe { IsWindowVisible(hwnd) } != 0 {
        return false;
    }
    restore(hwnd);
    true
}

pub(super) fn hide(frame: &eframe::Frame) -> bool {
    let Ok(handle) = frame.window_handle() else {
        return false;
    };
    let RawWindowHandle::Win32(window) = handle.as_raw() else {
        return false;
    };
    let hwnd = window.hwnd.get() as HWND;
    // SAFETY: egui logic owns this native window on its UI thread. The
    // callback receives only integers, never a pointer to the app or frame.
    unsafe {
        let created = RegisterWindowMessageW(w!("TaskbarCreated"));
        if created == 0
            || SetWindowSubclass(hwnd, Some(callback), ICON as usize, created as usize) == 0
        {
            return false;
        }
        if !add(hwnd) {
            remove(hwnd);
            return false;
        }
        ShowWindow(hwnd, SW_HIDE);
    }
    true
}
