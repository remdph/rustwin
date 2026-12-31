//! Whether two programs come from the same hands: the supervisor only listens to the window that goes with it.

use rustwin_core::win::from_wide;
use std::path::Path;
use windows::Win32::Foundation::{HANDLE, HWND};
use windows::Win32::Security::Cryptography::{CERT_NAME_SIMPLE_DISPLAY_TYPE, CertGetNameStringW};
use windows::Win32::Security::WinTrust::*;
use windows::core::{HSTRING, PCWSTR};

/// The same program, or two that the same company has signed, as when only one of them is new.
pub fn goes_with(one: &Path, other: &Path) -> bool {
    let read = |path: &Path| std::fs::read(path).ok();
    match (read(one), read(other)) {
        (Some(a), Some(b)) if a == b => true,
        (Some(_), Some(_)) => signer(one).is_some_and(|name| signer(other) == Some(name)),
        _ => false,
    }
}

/// Who signed a program, when Windows trusts the signature and nothing has changed since.
fn signer(path: &Path) -> Option<String> {
    let name = HSTRING::from(path);
    let mut file = WINTRUST_FILE_INFO { cbStruct: size_of::<WINTRUST_FILE_INFO>() as u32, pcwszFilePath: PCWSTR(name.as_ptr()), ..Default::default() };
    let mut data = WINTRUST_DATA {
        cbStruct: size_of::<WINTRUST_DATA>() as u32,
        dwUIChoice: WTD_UI_NONE,
        fdwRevocationChecks: WTD_REVOKE_NONE,
        dwUnionChoice: WTD_CHOICE_FILE,
        dwStateAction: WTD_STATEACTION_VERIFY,
        // Without asking the network: it is asked for many times.
        dwProvFlags: WTD_CACHE_ONLY_URL_RETRIEVAL,
        ..Default::default()
    };
    data.Anonymous.pFile = &mut file;
    let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
    // Nobody is there to answer.
    let nobody = HWND(-1isize as *mut _);
    unsafe {
        let trusted = WinVerifyTrust(nobody, &mut action, (&raw mut data).cast()) == 0;
        let found = if trusted { name_in(data.hWVTStateData) } else { None };
        data.dwStateAction = WTD_STATEACTION_CLOSE;
        WinVerifyTrust(nobody, &mut action, (&raw mut data).cast());
        found
    }
}

unsafe fn name_in(state: HANDLE) -> Option<String> {
    unsafe {
        let provider = WTHelperProvDataFromStateData(state);
        if provider.is_null() {
            return None;
        }
        let signer = WTHelperGetProvSignerFromChain(provider, 0, false, 0);
        if signer.is_null() || (*signer).csCertChain == 0 || (*signer).pasCertChain.is_null() {
            return None;
        }
        // The first one is that of who signed, and the others those of who vouches for it.
        let mut name = [0u16; 256];
        CertGetNameStringW((*(*signer).pasCertChain).pCert, CERT_NAME_SIMPLE_DISPLAY_TYPE, 0, None, Some(&mut name));
        Some(from_wide(&name)).filter(|n| !n.is_empty())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_those_of_the_same_hands_go_together() {
        let own = std::env::current_exe().unwrap();
        let windows = std::path::PathBuf::from(std::env::var("SystemRoot").unwrap());
        // It is signed inside, unlike most of those of Windows.
        let explorer = windows.join("explorer.exe");
        assert!(goes_with(&own, &own) && signer(&own).is_none());
        assert!(signer(&explorer).is_some_and(|n| n.contains("Microsoft")), "{:?}", signer(&explorer));
        assert!(!goes_with(&own, &explorer) && !goes_with(&own, Path::new(r"C:\nothing.exe")));
        // Changing one byte is enough.
        let mut data = std::fs::read(&explorer).unwrap();
        let middle = data.len() / 2;
        data[middle] ^= 1;
        let changed = std::env::temp_dir().join(format!("rustwin-trust-{}.exe", std::process::id()));
        std::fs::write(&changed, data).unwrap();
        let believed = signer(&changed);
        std::fs::remove_file(&changed).unwrap();
        assert_eq!(believed, None);
    }
}
