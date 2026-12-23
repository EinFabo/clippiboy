//! Enumeration of audio endpoints (inputs and outputs) and of processes that
//! currently hold an audio session.

#[cfg(windows)]
use crate::audio::SeenSession;
use crate::model::{AudioDevice, AudioProcess, DeviceKind};

#[cfg(windows)]
mod win {
    use super::*;
    use std::collections::HashMap;
    use windows::core::Interface;
    use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
    use windows::Win32::Foundation::{CloseHandle, FILETIME};
    use windows::Win32::Media::Audio::{
        eCapture, eMultimedia, eRender, AudioSessionStateActive, EDataFlow, IAudioSessionControl2,
        IAudioSessionEnumerator, IAudioSessionManager2, IMMDevice, IMMDeviceEnumerator,
        MMDeviceEnumerator, DEVICE_STATE_ACTIVE,
    };
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_MULTITHREADED, STGM_READ,
    };
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    use windows::Win32::System::ProcessStatus::GetModuleBaseNameW;
    use windows::Win32::System::Threading::{
        GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_VM_READ,
    };

    /// Initialize COM per thread; an already-initialized thread is fine.
    pub fn ensure_com() {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
    }

    fn friendly_name(device: &IMMDevice) -> String {
        unsafe {
            device
                .OpenPropertyStore(STGM_READ)
                .and_then(|store| store.GetValue(&PKEY_Device_FriendlyName))
                .map(|value| value.to_string())
                .unwrap_or_else(|_| "Unknown device".to_string())
        }
    }

    fn device_id(device: &IMMDevice) -> String {
        unsafe {
            device
                .GetId()
                .ok()
                .and_then(|id| crate::winutil::take_co_string(id))
                .unwrap_or_default()
        }
    }

    fn collect(flow: EDataFlow, kind: DeviceKind) -> windows::core::Result<Vec<AudioDevice>> {
        unsafe {
            let enumerator: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let default_id = enumerator
                .GetDefaultAudioEndpoint(flow, eMultimedia)
                .map(|d| device_id(&d))
                .unwrap_or_default();

            let collection = enumerator.EnumAudioEndpoints(flow, DEVICE_STATE_ACTIVE)?;
            let count = collection.GetCount()?;
            let mut out = Vec::with_capacity(count as usize);
            for index in 0..count {
                let device = collection.Item(index)?;
                let id = device_id(&device);
                out.push(AudioDevice {
                    is_default: !id.is_empty() && id == default_id,
                    name: friendly_name(&device),
                    id,
                    kind: kind.clone(),
                });
            }
            Ok(out)
        }
    }

    pub fn list_devices() -> Vec<AudioDevice> {
        ensure_com();
        let mut devices = collect(eRender, DeviceKind::Output).unwrap_or_default();
        devices.extend(collect(eCapture, DeviceKind::Input).unwrap_or_default());
        devices
    }

    fn process_name(pid: u32) -> Option<String> {
        unsafe {
            let handle = OpenProcess(
                PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_VM_READ,
                false,
                pid,
            )
            .ok()?;
            let mut buf = [0u16; 260];
            let len = GetModuleBaseNameW(handle, None, &mut buf);
            let _ = windows::Win32::Foundation::CloseHandle(handle);
            if len == 0 {
                return None;
            }
            Some(String::from_utf16_lossy(&buf[..len as usize]))
        }
    }

    /// Every process on the machine as pid -> (parent pid, exe name).
    ///
    /// Needed because `INCLUDE_TARGET_PROCESS_TREE` covers a process *and its
    /// children*: without knowing who descends from whom, tapping a parent and a
    /// child separately records the child twice, and an application that holds
    /// several sessions gets torn apart across sources.
    pub fn process_tree() -> HashMap<u32, (u32, String)> {
        static CREATED: std::sync::Mutex<Option<crate::audio::CreatedCache>> =
            std::sync::Mutex::new(None);
        let mut out = process_snapshot();
        let created = {
            let mut cache = CREATED
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            crate::audio::creation_times(&out, cache.get_or_insert_with(HashMap::new), created_at)
        };
        crate::audio::cut_reused_parents(&mut out, &created);
        out
    }

    /// Every process as pid -> (parent pid, exe name), the parent links as
    /// Windows reports them — [`process_tree`] without its check of them.
    pub fn process_snapshot() -> HashMap<u32, (u32, String)> {
        let mut out = HashMap::new();
        unsafe {
            let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
                return out;
            };
            let mut entry = PROCESSENTRY32W {
                dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
                ..Default::default()
            };
            if Process32FirstW(snapshot, &mut entry).is_ok() {
                loop {
                    let end = entry
                        .szExeFile
                        .iter()
                        .position(|c| *c == 0)
                        .unwrap_or(entry.szExeFile.len());
                    out.insert(
                        entry.th32ProcessID,
                        (
                            entry.th32ParentProcessID,
                            String::from_utf16_lossy(&entry.szExeFile[..end]),
                        ),
                    );
                    if Process32NextW(snapshot, &mut entry).is_err() {
                        break;
                    }
                }
            }
            let _ = CloseHandle(snapshot);
        }
        out
    }

    /// When the process was created, in 100 ns ticks since 1601 — `None` when
    /// it will not be opened (System, protected processes, some anti-cheat).
    fn created_at(pid: u32) -> Option<u64> {
        unsafe {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
            let mut created = FILETIME::default();
            let (mut exited, mut kernel, mut user) = (
                FILETIME::default(),
                FILETIME::default(),
                FILETIME::default(),
            );
            let read = GetProcessTimes(handle, &mut created, &mut exited, &mut kernel, &mut user);
            let _ = CloseHandle(handle);
            read.ok()?;
            Some(u64::from(created.dwHighDateTime) << 32 | u64::from(created.dwLowDateTime))
        }
    }

    /// The sessions on `device_id` — empty string for the default output device.
    fn sessions_of(device_id: &str) -> Option<IAudioSessionEnumerator> {
        ensure_com();
        unsafe {
            let enumerator =
                CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL)
                    .ok()?;
            let device = if device_id.is_empty() {
                enumerator.GetDefaultAudioEndpoint(eRender, eMultimedia)
            } else {
                let wide: Vec<u16> = device_id.encode_utf16().chain(std::iter::once(0)).collect();
                enumerator.GetDevice(windows::core::PCWSTR(wide.as_ptr()))
            };
            device
                .ok()?
                .Activate::<IAudioSessionManager2>(CLSCTX_ALL, None)
                .ok()?
                .GetSessionEnumerator()
                .ok()
        }
    }

    /// The sessions on `device_id` as (pid, is it actually rendering right now).
    ///
    /// The state is what tells a device an application really plays on from one
    /// it merely opened a stream on and left lying: a session that holds a
    /// stream without running reports `Inactive`.
    pub fn session_states(device_id: &str) -> Vec<(u32, bool)> {
        let Some(sessions) = sessions_of(device_id) else {
            return Vec::new();
        };
        unsafe {
            let count = sessions.GetCount().unwrap_or(0);
            let mut out: Vec<(u32, bool)> = Vec::new();
            for index in 0..count {
                let Ok(control) = sessions.GetSession(index) else {
                    continue;
                };
                let active = control
                    .GetState()
                    .map(|state| state == AudioSessionStateActive)
                    .unwrap_or(false);
                let Ok(control2) = control.cast::<IAudioSessionControl2>() else {
                    continue;
                };
                let Ok(pid) = control2.GetProcessId() else {
                    continue;
                };
                if pid == 0 {
                    continue;
                }
                match out.iter_mut().find(|(seen, _)| *seen == pid) {
                    // One process can hold several sessions on one device —
                    // playing on any of them counts.
                    Some(entry) => entry.1 |= active,
                    None => out.push((pid, active)),
                }
            }
            out
        }
    }

    /// The PIDs holding an audio session on `device_id`.
    ///
    /// Deliberately without process names: `GetProcessId` needs no handle on the
    /// process at all, so unlike [`list_processes`] this also sees games running
    /// as administrator. That matters here — this list decides what the
    /// leftovers track is built from, and a missing entry means missing audio.
    pub fn session_pids(device_id: &str) -> Vec<u32> {
        let Some(sessions) = sessions_of(device_id) else {
            return Vec::new();
        };
        unsafe {
            let count = sessions.GetCount().unwrap_or(0);
            let mut out: Vec<u32> = Vec::new();
            for index in 0..count {
                let Ok(control) = sessions.GetSession(index) else {
                    continue;
                };
                let Ok(control2) = control.cast::<IAudioSessionControl2>() else {
                    continue;
                };
                let Ok(pid) = control2.GetProcessId() else {
                    continue;
                };
                if pid != 0 && !out.contains(&pid) {
                    out.push(pid);
                }
            }
            out
        }
    }

    /// Every process holding an audio session on any active output device.
    ///
    /// Not only the default one: Discord is often set to a headset or a chat
    /// channel of its own (a GoXLR's "Chat"), and an application that plays
    /// there would otherwise be missing from the picker altogether.
    pub fn list_processes() -> Vec<AudioProcess> {
        ensure_com();
        let mut devices: Vec<String> = collect(eRender, DeviceKind::Output)
            .unwrap_or_default()
            .into_iter()
            .map(|device| device.id)
            .filter(|id| !id.is_empty())
            .collect();
        if devices.is_empty() {
            devices.push(String::new());
        }
        // The snapshot names what `process_name` cannot open — a game behind
        // anti-cheat. Its "PID 1234" stand-in was stored as the exe and could
        // never be found again.
        let tree = process_tree();
        let mut seen: Vec<SeenSession> = Vec::new();
        for device in &devices {
            let Some(sessions) = sessions_of(device) else {
                continue;
            };
            collect_sessions(&sessions, &mut seen);
        }
        crate::audio::group_apps(&seen, &tree, std::process::id())
    }

    fn collect_sessions(sessions: &IAudioSessionEnumerator, seen: &mut Vec<SeenSession>) {
        unsafe {
            let count = sessions.GetCount().unwrap_or(0);
            for index in 0..count {
                let Ok(control) = sessions.GetSession(index) else {
                    continue;
                };
                let active = control
                    .GetState()
                    .map(|state| state == AudioSessionStateActive)
                    .unwrap_or(false);
                let Ok(control2) = control.cast::<IAudioSessionControl2>() else {
                    continue;
                };
                let Ok(pid) = control2.GetProcessId() else {
                    continue;
                };
                if pid == 0 {
                    continue;
                }
                if let Some(known) = seen.iter_mut().find(|s| s.pid == pid) {
                    known.active |= active;
                    continue;
                }
                let display = control2
                    .GetDisplayName()
                    .ok()
                    .and_then(|s| crate::winutil::take_co_string(s))
                    .filter(|s| !s.is_empty());
                seen.push(SeenSession {
                    pid,
                    active,
                    display,
                    exe: process_name(pid),
                });
            }
        }
    }
}

#[cfg(windows)]
pub fn list_devices() -> Vec<AudioDevice> {
    win::list_devices()
}

/// The PIDs playing on this output device right now — `""` for the default one.
#[cfg(windows)]
pub fn session_pids(device_id: &str) -> Vec<u32> {
    win::session_pids(device_id)
}

#[cfg(not(windows))]
pub fn session_pids(device_id: &str) -> Vec<u32> {
    let _ = device_id;
    Vec::new()
}

/// The ids of the default devices as (output, input), from one enumeration —
/// two calls could straddle a change and name a pair that never existed. A half
/// is empty when Windows reports no default of that kind.
pub fn default_ids() -> (String, String) {
    let devices = list_devices();
    let pick = |wanted: DeviceKind| {
        devices
            .iter()
            .find(|device| device.kind == wanted && device.is_default)
            .map(|device| device.id.clone())
            .unwrap_or_default()
    };
    (pick(DeviceKind::Output), pick(DeviceKind::Input))
}

/// The id of the default output device — the catch-all everything lands on
/// unless it was routed somewhere on purpose.
pub fn default_output_id() -> String {
    default_ids().0
}

/// The sessions on this output device as (pid, is it rendering right now).
#[cfg(windows)]
pub fn session_states(device_id: &str) -> Vec<(u32, bool)> {
    win::session_states(device_id)
}

#[cfg(not(windows))]
pub fn session_states(device_id: &str) -> Vec<(u32, bool)> {
    let _ = device_id;
    Vec::new()
}

/// Every process as pid -> (parent pid, exe name).
#[cfg(windows)]
pub fn process_tree() -> std::collections::HashMap<u32, (u32, String)> {
    win::process_tree()
}

#[cfg(not(windows))]
pub fn process_tree() -> std::collections::HashMap<u32, (u32, String)> {
    std::collections::HashMap::new()
}

/// Every process as pid -> (parent pid, exe name), the parent links unchecked
/// — for a look at the names alone, which needs no process opened.
#[cfg(windows)]
pub fn process_snapshot() -> std::collections::HashMap<u32, (u32, String)> {
    win::process_snapshot()
}

#[cfg(not(windows))]
pub fn process_snapshot() -> std::collections::HashMap<u32, (u32, String)> {
    std::collections::HashMap::new()
}

#[cfg(windows)]
pub fn list_processes() -> Vec<AudioProcess> {
    win::list_processes()
}

// Non-Windows: empty lists so `cargo test` runs everywhere.
#[cfg(not(windows))]
pub fn list_devices() -> Vec<AudioDevice> {
    let _ = DeviceKind::Output;
    Vec::new()
}

#[cfg(not(windows))]
pub fn list_processes() -> Vec<AudioProcess> {
    Vec::new()
}

/// Does Windows keep desktop apps from the microphone? Privacy & security →
/// Microphone: the switch for every app (`ConsentStore\microphone`, per user
/// or for the whole machine) or the one for desktop apps (`NonPackaged`).
/// Capture still opens then and delivers silence — a mic track of nothing,
/// with no error anywhere.
#[cfg(windows)]
pub fn microphone_blocked() -> bool {
    use windows::core::HSTRING;
    use windows::Win32::System::Registry::{
        RegGetValueW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ,
    };
    const STORE: &str = r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\microphone";
    let denied = |root: HKEY, key: &str| {
        let key = HSTRING::from(key);
        let name = HSTRING::from("Value");
        let mut buf = [0u16; 16];
        let mut size = (buf.len() * 2) as u32;
        let found = unsafe {
            RegGetValueW(
                root,
                &key,
                &name,
                RRF_RT_REG_SZ,
                None,
                Some(buf.as_mut_ptr() as *mut _),
                Some(&mut size),
            )
        };
        if found.is_err() {
            return false;
        }
        let len = (size as usize / 2).saturating_sub(1).min(buf.len());
        String::from_utf16_lossy(&buf[..len]).eq_ignore_ascii_case("Deny")
    };
    denied(HKEY_LOCAL_MACHINE, STORE)
        || denied(HKEY_CURRENT_USER, STORE)
        || denied(HKEY_CURRENT_USER, &format!(r"{STORE}\NonPackaged"))
}

#[cfg(not(windows))]
pub fn microphone_blocked() -> bool {
    false
}
