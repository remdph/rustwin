//! What the part of Windows that talks with the graphics cards counts.

use windows::Win32::Foundation::{HANDLE, LUID};
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIFactory1};

windows_core::link!("gdi32.dll" "system" fn D3DKMTQueryStatistics(query: *mut Query) -> i32);

/// What one of the screens of a card has got from a program.
const OF_PROGRAM: u32 = 8;

#[repr(C)]
struct Query {
    kind: u32,
    card: LUID,
    process: HANDLE,
    data: [u32; 194],
    which: u32,
    rest: u32,
}

/// What a program has given to one of the screens of a card.
pub fn query(card: LUID, process: HANDLE, which: u32) -> Option<[u32; 194]> {
    const { assert!(size_of::<Query>() == 808 && std::mem::offset_of!(Query, data) == 24) };
    let mut query = Query { kind: OF_PROGRAM, card, process, data: [0; 194], which, rest: 0 };
    (unsafe { D3DKMTQueryStatistics(&mut query) } == 0).then_some(query.data)
}

/// The cards of this computer, without the one that the processor pretends to be.
pub fn adapters() -> Vec<LUID> {
    let Ok(factory) = (unsafe { CreateDXGIFactory1::<IDXGIFactory1>() }) else { return Vec::new() };
    let mut found = Vec::new();
    for i in 0.. {
        let Ok(card) = (unsafe { factory.EnumAdapters1(i) }) else { break };
        if let Ok(about) = unsafe { card.GetDesc1() }
            && about.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 == 0
        {
            found.push(about.AdapterLuid);
        }
    }
    found
}
