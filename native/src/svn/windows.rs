//! SVN for Windows uses the active ANSI code page for --targets and some CLI arguments.
use std::ptr::{null, null_mut};
use windows_sys::Win32::Globalization::{CP_ACP, MultiByteToWideChar, WideCharToMultiByte};

pub fn decode(bytes: &[u8]) -> Option<String> {
    let count = i32::try_from(bytes.len()).ok()?;
    let mut wide = vec![0u16; bytes.len()];
    // SAFETY: both buffers contain count elements and are valid for this call.
    let written =
        unsafe { MultiByteToWideChar(CP_ACP, 0, bytes.as_ptr(), count, wide.as_mut_ptr(), count) };
    (written > 0).then(|| String::from_utf16_lossy(&wide[..written as usize]))
}

pub fn encode(text: &str) -> Option<Vec<u8>> {
    let wide: Vec<_> = text.encode_utf16().collect();
    let count = i32::try_from(wide.len()).ok()?;
    let mut bytes = vec![0u8; wide.len() * 4];
    let capacity = i32::try_from(bytes.len()).ok()?;
    // SAFETY: input and output lengths are measured in UTF-16 units and bytes respectively.
    let written = unsafe {
        WideCharToMultiByte(
            CP_ACP,
            0,
            wide.as_ptr(),
            count,
            bytes.as_mut_ptr(),
            capacity,
            null(),
            null_mut(),
        )
    };
    bytes.truncate(written as usize);
    // Reject best-fit substitutions too: they could address another file.
    (decode(&bytes).as_deref() == Some(text)).then_some(bytes)
}
