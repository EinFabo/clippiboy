//! What this process holds in memory, for the log.
//!
//! A backlog of raw camera pictures once took 8 GB and the log did not show
//! it: it named the rings, which were fine. Now the whole process is named.

/// Minutes are enough for the slow picture …
const EVERY_LOOKS: u32 = 12;
/// … and growth is said at once.
const GROWN_MB: u64 = 256;

/// The process's memory in MiB.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Memory {
    /// Committed and the process's own: what a leak grows.
    pub private_mb: u64,
    /// In RAM right now.
    pub working_set_mb: u64,
}

/// Decides when the five-second look is worth a line.
#[derive(Default)]
pub struct Watch {
    said_mb: Option<u64>,
    looks: u32,
}

impl Watch {
    pub fn line(&mut self, now: Memory) -> Option<String> {
        self.looks += 1;
        let grown = self
            .said_mb
            .map_or(0, |said| now.private_mb.saturating_sub(said));
        if self.said_mb.is_some() && self.looks < EVERY_LOOKS && grown < GROWN_MB {
            return None;
        }
        self.looks = 0;
        self.said_mb = Some(now.private_mb);
        Some(format!(
            "memory: {} MB private, {} MB in RAM",
            now.private_mb, now.working_set_mb
        ))
    }
}

#[cfg(windows)]
pub fn read() -> Option<Memory> {
    use windows::Win32::System::ProcessStatus::{
        GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
    };
    use windows::Win32::System::Threading::GetCurrentProcess;
    let mut counters = PROCESS_MEMORY_COUNTERS_EX::default();
    let size = std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
    counters.cb = size;
    unsafe {
        GetProcessMemoryInfo(
            GetCurrentProcess(),
            &mut counters as *mut _ as *mut PROCESS_MEMORY_COUNTERS,
            size,
        )
    }
    .ok()?;
    Some(Memory {
        private_mb: counters.PrivateUsage as u64 >> 20,
        working_set_mb: counters.WorkingSetSize as u64 >> 20,
    })
}

#[cfg(not(windows))]
pub fn read() -> Option<Memory> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(private_mb: u64) -> Memory {
        Memory {
            private_mb,
            working_set_mb: 1,
        }
    }

    #[test]
    fn steady_memory_is_said_once_a_minute_and_growth_at_once() {
        let mut watch = Watch::default();
        assert!(watch.line(at(400)).is_some(), "the first look");
        for _ in 0..11 {
            assert_eq!(watch.line(at(410)), None);
        }
        assert!(watch.line(at(410)).is_some(), "a minute later");
        assert_eq!(watch.line(at(600)), None);
        assert!(watch.line(at(666)).is_some(), "256 MB more");
        assert_eq!(watch.line(at(300)), None, "less is no news");
    }

    #[cfg(windows)]
    #[test]
    fn windows_answers() {
        assert!(read().is_some_and(|m| m.private_mb > 0 && m.working_set_mb > 0));
    }
}
