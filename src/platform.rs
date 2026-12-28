//! Small Windows adapters shared by the app and its headless commands.
use std::{
    ffi::{OsStr, OsString},
    fs::{self, File},
    io,
    os::windows::{
        ffi::{OsStrExt, OsStringExt},
        fs::{MetadataExt, OpenOptionsExt},
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::{Path, PathBuf},
    ptr::{null, null_mut},
    sync::OnceLock,
};
use windows_sys::Win32::{
    Foundation::{FILETIME, HANDLE, INVALID_HANDLE_VALUE, LocalFree, SYSTEMTIME},
    Security::{
        Authorization::{
            ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
            SDDL_REVISION_1,
        },
        Cryptography::{BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom},
        GetTokenInformation, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER, TokenUser,
    },
    Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, CreateDirectoryW, FILE_ATTRIBUTE_REPARSE_POINT,
        FILE_FLAG_OPEN_REPARSE_POINT, GetFileInformationByHandle,
    },
    System::{
        Console::{ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_OUTPUT_HANDLE},
        Pipes::PeekNamedPipe,
        SystemInformation::GetSystemDirectoryW,
        Threading::{GetCurrentProcess, OpenProcessToken},
        Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTimeEx},
    },
};

pub(crate) fn console() {
    // The GUI subsystem skips console creation. Leave pipelines and file
    // redirection intact. Only attach for a CLI call without a console.
    // SAFETY: process-local Windows calls without borrowed buffers.
    unsafe {
        let out = GetStdHandle(STD_OUTPUT_HANDLE);
        if out.is_null() || out == INVALID_HANDLE_VALUE {
            AttachConsole(ATTACH_PARENT_PROCESS);
        }
    }
}

pub(crate) fn system_dir() -> Option<&'static Path> {
    static DIR: OnceLock<Option<PathBuf>> = OnceLock::new();
    DIR.get_or_init(|| {
        let mut dir = [0u16; 1024];
        // SAFETY: length in UTF-16 units, checked before slicing.
        let n = unsafe { GetSystemDirectoryW(dir.as_mut_ptr(), dir.len() as u32) } as usize;
        if n == 0 || n >= dir.len() {
            return None;
        }
        let path = PathBuf::from(OsString::from_wide(&dir[..n]));
        path.is_absolute().then_some(path)
    })
    .as_deref()
}
pub(crate) fn system_volume() -> Option<&'static str> {
    let prefix = system_dir()?.to_str()?.get(..2)?;
    prefix.ends_with(':').then_some(prefix)
}

pub(crate) fn timestamp(ms: i64, local: bool) -> Option<SYSTEMTIME> {
    let ticks = u64::try_from(ms.checked_add(11_644_473_600_000)?)
        .ok()?
        .checked_mul(10_000)?;
    let file = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    let mut utc = SYSTEMTIME::default();
    let mut result = SYSTEMTIME::default();
    // SAFETY: all input and output structs live through the synchronous calls.
    // A null timezone selects the Windows dynamic zone for the given instant.
    unsafe {
        if FileTimeToSystemTime(&file, &mut utc) == 0 {
            return None;
        }
        if !local {
            return Some(utc);
        }
        (SystemTimeToTzSpecificLocalTimeEx(null(), &utc, &mut result) != 0).then_some(result)
    }
}

pub(crate) fn random(bytes: &mut [u8]) -> io::Result<()> {
    let n = u32::try_from(bytes.len()).map_err(|_| io::ErrorKind::InvalidInput)?;
    // SAFETY: the system-preferred provider takes a null algorithm handle.
    if unsafe {
        BCryptGenRandom(
            null_mut(),
            bytes.as_mut_ptr(),
            n,
            BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        )
    } < 0
    {
        return Err(io::Error::other("Windows random source unavailable"));
    }
    Ok(())
}

pub(crate) fn wide(value: &OsStr) -> Vec<u16> {
    value.encode_wide().chain(Some(0)).collect()
}

/// Only the process's Windows account identity is used. No elevation is needed.
pub(crate) fn account() -> io::Result<&'static str> {
    static SID: OnceLock<String> = OnceLock::new();
    if let Some(sid) = SID.get() {
        return Ok(sid);
    }
    // SAFETY: GetCurrentProcess returns the current process pseudo-handle.
    let sid = process_account(unsafe { GetCurrentProcess() })?;
    Ok(SID.get_or_init(|| sid))
}

pub(crate) fn process_account(process: HANDLE) -> io::Result<String> {
    let mut token = null_mut();
    // SAFETY: OpenProcessToken initializes the handle on success. The handle
    // owns the token until the user SID has been copied to a Rust string.
    if unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) } == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: a newly opened token returned above has a single owner.
    let token = unsafe { OwnedHandle::from_raw_handle(token) };
    let mut data = [0usize; 128];
    let mut n = 0;
    // SAFETY: TOKEN_USER has pointer alignment. The buffer also has ample
    // space for a SID, and failure on an insufficient buffer is checked.
    if unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            TokenUser,
            data.as_mut_ptr().cast(),
            size_of_val(&data) as u32,
            &mut n,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    let mut text = null_mut();
    // SAFETY: the returned SID points inside data, kept alive for this call.
    unsafe {
        let user = &*data.as_ptr().cast::<TOKEN_USER>();
        if ConvertSidToStringSidW(user.User.Sid, &mut text) == 0 {
            return Err(io::Error::last_os_error());
        }
        // The system allocates a NUL-terminated string on success.
        let mut len = 0;
        while *text.add(len) != 0 {
            len += 1;
        }
        let sid = String::from_utf16_lossy(std::slice::from_raw_parts(text, len));
        LocalFree(text.cast());
        Ok(sid)
    }
}

/// Apply a protected ACL at creation time. Directory entries inherit it.
pub(crate) fn private_security<T>(
    folder: bool,
    create: impl FnOnce(&SECURITY_ATTRIBUTES) -> io::Result<T>,
) -> io::Result<T> {
    let flags = if folder { "OICI" } else { "" };
    let sddl = wide(OsStr::new(&format!("D:P(A;{flags};FA;;;{})", account()?)));
    let mut descriptor = null_mut();
    // SAFETY: sddl is NUL-terminated. Windows allocates the descriptor and
    // the closure uses it synchronously, before the matching LocalFree.
    if unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            SDDL_REVISION_1,
            &mut descriptor,
            null_mut(),
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    let result = create(&SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor,
        bInheritHandle: 0,
    });
    // SAFETY: the descriptor allocated above is no longer in use.
    unsafe {
        LocalFree(descriptor);
    }
    result
}

pub(crate) fn check_dir(path: &Path) -> io::Result<()> {
    let m = fs::symlink_metadata(path)?;
    if !m.is_dir() || m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(())
}

pub(crate) fn ensure_dir(path: &Path) -> io::Result<()> {
    if !path.try_exists()? {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
            check_dir(parent)?;
        }
        let name = wide(path.as_os_str());
        private_security(true, |attributes| {
            // SAFETY: name is terminated and attributes outlive CreateDirectoryW.
            if unsafe { CreateDirectoryW(name.as_ptr(), attributes) } == 0 {
                let e = io::Error::last_os_error();
                if e.kind() != io::ErrorKind::AlreadyExists {
                    return Err(e);
                }
            }
            Ok(())
        })?;
    }
    check_dir(path)
}

/// Open the entry itself and reject reparse points and aliases to other
/// files. create=true never truncates an existing file.
pub(crate) fn open_file(path: &Path, create: bool) -> io::Result<File> {
    let f = File::options()
        .read(true)
        .write(create)
        .create(create)
        .truncate(false)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: the owned file descriptor and output are valid for this call.
    if unsafe { GetFileInformationByHandle(f.as_raw_handle(), &mut info) } == 0 {
        return Err(io::Error::last_os_error());
    }
    if !f.metadata()?.is_file()
        || info.nNumberOfLinks != 1
        || info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0
    {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(f)
}

/// Single-reader pipes only. Read at most this many bytes, so a slow child
/// cannot hold up another machine's sampler.
pub(crate) fn available(pipe: &impl AsRawHandle) -> io::Result<usize> {
    let mut bytes = 0;
    // SAFETY: no data buffer requested. bytes receives the queued length.
    if unsafe {
        PeekNamedPipe(
            pipe.as_raw_handle(),
            null_mut(),
            0,
            null_mut(),
            &mut bytes,
            null_mut(),
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(bytes as usize)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn windows_timestamps_paths_and_session_randomness() {
        let epoch = timestamp(0, false).unwrap();
        assert_eq!((epoch.wYear, epoch.wMonth, epoch.wDay), (1970, 1, 1));
        assert!(timestamp(i64::MAX, true).is_none());
        assert!(account().unwrap().starts_with("S-1-"));
        assert!(system_volume().unwrap().ends_with(':'));
        let mut bytes = [0; 32];
        random(&mut bytes).unwrap();
        assert_ne!(bytes, [0; 32]);
    }
}
