//! What the computer is doing: the processor, the memory, the graphics cards, and the frames of a game.

pub mod counters;
pub mod frames;
pub mod graphics;
mod pieces;
pub mod sensors;

use std::ffi::c_void;
use windows::Win32::System::ProcessStatus::{GetPerformanceInfo, PERFORMANCE_INFORMATION};

windows_core::link!("ntdll.dll" "system" fn NtQuerySystemInformation(class: u32, data: *mut c_void, length: u32, needed: *mut u32) -> i32);

const PROCESSOR_TIMES: u32 = 8;

/// What a logical processor has done, in tenths of a microsecond.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct ProcessorTimes {
    pub idle: i64,
    /// Includes the idle time.
    pub kernel: i64,
    pub user: i64,
    pub dpc: i64,
    pub interrupt: i64,
    interrupts: u32,
}
pub fn processor_times() -> Vec<ProcessorTimes> {
    let mut all = vec![ProcessorTimes::default(); 256];
    let mut got = 0;
    let size = size_of_val(&all[..]) as u32;
    let status = unsafe { NtQuerySystemInformation(PROCESSOR_TIMES, all.as_mut_ptr().cast(), size, &mut got) };
    all.truncate(if status < 0 { 0 } else { got as usize / size_of::<ProcessorTimes>() });
    all
}

/// Time each logical processor has worked, and all of it.
#[derive(Clone, Debug, Default)]
pub struct Times(Vec<(i64, i64)>);

impl Times {
    pub fn now() -> Self {
        Self(processor_times().iter().map(|t| (t.kernel + t.user - t.idle, t.kernel + t.user)).collect())
    }

    /// How busy each one was since an earlier moment, from 0 to 1.
    pub fn since(&self, before: &Self) -> Vec<f32> {
        let part = |(now, then): (&(i64, i64), &(i64, i64))| {
            let total = now.1 - then.1;
            if total <= 0 { 0.0 } else { ((now.0 - then.0) as f32 / total as f32).clamp(0.0, 1.0) }
        };
        self.0.iter().zip(&before.0).map(part).collect()
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Memory {
    pub total: u64,
    pub used: u64,
    /// Read before and kept in case it is needed again.
    pub cached: u64,
    pub committed: u64,
    pub limit: u64,
    pub paged: u64,
    pub fixed: u64,
    pub processes: u32,
    pub threads: u32,
    pub handles: u32,
}

impl Memory {
    pub fn now() -> Self {
        let mut p = PERFORMANCE_INFORMATION::default();
        let size = size_of::<PERFORMANCE_INFORMATION>() as u32;
        if unsafe { GetPerformanceInfo(&mut p, size) }.is_err() {
            return Self::default();
        }
        let bytes = |pages: usize| (pages * p.PageSize) as u64;
        Self {
            total: bytes(p.PhysicalTotal),
            used: bytes(p.PhysicalTotal - p.PhysicalAvailable),
            cached: bytes(p.SystemCache),
            committed: bytes(p.CommitTotal),
            limit: bytes(p.CommitLimit),
            paged: bytes(p.KernelPaged),
            fixed: bytes(p.KernelNonpaged),
            processes: p.ProcessCount,
            threads: p.ThreadCount,
            handles: p.HandleCount,
        }
    }
}
