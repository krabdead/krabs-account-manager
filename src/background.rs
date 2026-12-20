//! Lower / mute background Roblox clients using documented Windows APIs only (no injection, no memory access).

use windows::core::Interface;
use windows::Win32::Media::Audio::{
    eMultimedia, eRender, IAudioSessionControl2, IAudioSessionManager2, IMMDeviceEnumerator, ISimpleAudioVolume,
    MMDeviceEnumerator,
};
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED};
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
use windows_sys::Win32::System::Threading::*;

/// Priority class for a background (low) or foreground (normal) client.
fn priority_class(low: bool) -> u32 {
    if low { BELOW_NORMAL_PRIORITY_CLASS } else { NORMAL_PRIORITY_CLASS }
}

/// True if the process behind handle `h` is RobloxPlayerBeta.exe (same check as grid.rs).
unsafe fn is_roblox_process(h: HANDLE) -> bool {
    let mut buf = [0u16; 1024];
    let mut len = buf.len() as u32;
    if QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut len) == 0 {
        return false;
    }
    let path = String::from_utf16_lossy(&buf[..len as usize]);
    path.rsplit(['\\', '/']).next().unwrap_or("").eq_ignore_ascii_case("RobloxPlayerBeta.exe")
}

/// Below-normal priority + EcoQoS when `low`, normal priority + EcoQoS cleared otherwise.
pub fn set_low_priority(pid: u32, low: bool) -> Result<(), String> {
    unsafe {
        let h = OpenProcess(PROCESS_SET_INFORMATION | PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return Err(format!("OpenProcess({pid}) failed"));
        }
        let res = if !is_roblox_process(h) {
            Err("not a Roblox client".to_string())
        } else if SetPriorityClass(h, priority_class(low)) == 0 {
            Err("SetPriorityClass failed".to_string())
        } else {
            // EcoQoS is best effort: older Windows lacks it, priority alone already worked.
            let state = PROCESS_POWER_THROTTLING_STATE {
                Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
                ControlMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
                StateMask: if low { PROCESS_POWER_THROTTLING_EXECUTION_SPEED } else { 0 },
            };
            SetProcessInformation(
                h,
                ProcessPowerThrottling,
                &state as *const _ as *const _,
                std::mem::size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32,
            );
            Ok(())
        };
        CloseHandle(h);
        res
    }
}

/// Mutes/unmutes the process's audio sessions. Returns how many sessions were changed
/// (0 = no audio session yet, caller may retry later).
pub fn set_muted(pid: u32, muted: bool) -> Result<usize, String> {
    unsafe {
        // S_OK / S_FALSE both need a matching CoUninitialize; RPC_E_CHANGED_MODE (Err) means already inited differently.
        let inited = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
        let res = mute_sessions(pid, muted).map_err(|e| e.to_string());
        if inited {
            CoUninitialize();
        }
        res
    }
}

unsafe fn mute_sessions(pid: u32, muted: bool) -> windows::core::Result<usize> {
    let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
    let dev = en.GetDefaultAudioEndpoint(eRender, eMultimedia)?;
    let mgr: IAudioSessionManager2 = dev.Activate(CLSCTX_ALL, None)?;
    let sessions = mgr.GetSessionEnumerator()?;
    let mut changed = 0;
    for i in 0..sessions.GetCount()? {
        let Ok(ctl) = sessions.GetSession(i) else { continue };
        let Ok(ctl2) = ctl.cast::<IAudioSessionControl2>() else { continue };
        if ctl2.GetProcessId() != Ok(pid) {
            continue;
        }
        if let Ok(vol) = ctl.cast::<ISimpleAudioVolume>() {
            if vol.SetMute(muted, std::ptr::null()).is_ok() {
                changed += 1;
            }
        }
    }
    Ok(changed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn priority_choice() {
        assert_eq!(priority_class(true), BELOW_NORMAL_PRIORITY_CLASS);
        assert_eq!(priority_class(false), NORMAL_PRIORITY_CLASS);
    }
}
