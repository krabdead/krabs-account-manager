//! System-wide hotkeys via RegisterHotKey on a dedicated message-loop thread.
use std::sync::mpsc;
use std::thread::JoinHandle;
use windows_sys::Win32::Foundation::GetLastError;
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hotkey {
    pub mods: u32,
    pub vk: u32,
}

const MODS: [(&str, u32); 5] = [
    ("ctrl", MOD_CONTROL),
    ("alt", MOD_ALT),
    ("shift", MOD_SHIFT),
    ("win", MOD_WIN),
    ("control", MOD_CONTROL),
];
const NAMED: [(&str, u32); 10] = [
    ("Left", VK_LEFT as u32),
    ("Right", VK_RIGHT as u32),
    ("Up", VK_UP as u32),
    ("Down", VK_DOWN as u32),
    ("PageUp", VK_PRIOR as u32),
    ("PageDown", VK_NEXT as u32),
    ("Home", VK_HOME as u32),
    ("End", VK_END as u32),
    ("Tab", VK_TAB as u32),
    ("Space", VK_SPACE as u32),
];

pub fn parse(s: &str) -> Result<Hotkey, String> {
    let (mut mods, mut vk) = (0u32, None);
    for part in s.split('+').map(str::trim) {
        let low = part.to_ascii_lowercase();
        if let Some((_, m)) = MODS.iter().find(|(n, _)| *n == low) {
            mods |= m;
            continue;
        }
        if vk.is_some() {
            return Err(format!("more than one key in '{s}'"));
        }
        let b = low.as_bytes();
        vk = if b.len() == 1 && b[0].is_ascii_alphanumeric() {
            Some(b[0].to_ascii_uppercase() as u32) // VK code == ASCII for A-Z, 0-9
        } else if let Some(n) = low.strip_prefix('f').and_then(|n| n.parse::<u32>().ok()).filter(|n| (1..=24).contains(n)) {
            Some(VK_F1 as u32 + n - 1)
        } else {
            NAMED.iter().find(|(n, _)| n.eq_ignore_ascii_case(&low)).map(|(_, v)| *v)
        };
        if vk.is_none() {
            return Err(format!("unknown key '{part}'"));
        }
    }
    if mods == 0 {
        return Err("needs at least one modifier".into());
    }
    Ok(Hotkey { mods, vk: vk.ok_or("missing key")? })
}

pub fn format(h: &Hotkey) -> String {
    let mut v: Vec<String> = [(MOD_CONTROL, "Ctrl"), (MOD_ALT, "Alt"), (MOD_SHIFT, "Shift"), (MOD_WIN, "Win")]
        .iter()
        .filter(|(m, _)| h.mods & m != 0)
        .map(|(_, n)| n.to_string())
        .collect();
    let k = if (0x30..=0x39).contains(&h.vk) || (0x41..=0x5A).contains(&h.vk) {
        (h.vk as u8 as char).to_string()
    } else if (VK_F1 as u32..=VK_F24 as u32).contains(&h.vk) {
        format!("F{}", h.vk - VK_F1 as u32 + 1)
    } else {
        NAMED.iter().find(|(_, v)| *v == h.vk).map_or(format!("0x{:X}", h.vk), |(n, _)| n.to_string())
    };
    v.push(k);
    v.join("+")
}

pub struct Hotkeys {
    thread_id: u32,
    join: Option<JoinHandle<()>>,
}

impl Hotkeys {
    pub fn start(
        bindings: Vec<(String, Hotkey)>,
        on_fire: impl Fn(String) + Send + 'static,
    ) -> Result<(Hotkeys, Vec<(String, String)>), String> {
        let (tx, rx) = mpsc::channel();
        let join = std::thread::Builder::new()
            .name("hotkeys".into())
            .spawn(move || unsafe {
                let mut msg: MSG = std::mem::zeroed();
                PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_NOREMOVE); // create the queue before announcing our id
                let (mut failed, mut ok) = (Vec::new(), Vec::new());
                for (i, (action, h)) in bindings.into_iter().enumerate() {
                    let id = i as i32 + 1;
                    if RegisterHotKey(std::ptr::null_mut(), id, h.mods | MOD_NOREPEAT, h.vk) != 0 {
                        ok.push((id, action));
                    } else {
                        let why = if GetLastError() == 1409 {
                            "already taken by another app".to_string()
                        } else {
                            format!("RegisterHotKey error {}", GetLastError())
                        };
                        failed.push((action, why));
                    }
                }
                let _ = tx.send((GetCurrentThreadId(), failed));
                while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                    if msg.message == WM_HOTKEY {
                        if let Some((_, a)) = ok.iter().find(|(id, _)| *id as usize == msg.wParam) {
                            on_fire(a.clone());
                        }
                    }
                }
                for (id, _) in &ok {
                    UnregisterHotKey(std::ptr::null_mut(), *id);
                }
            })
            .map_err(|e| e.to_string())?;
        let (thread_id, failed) = rx.recv().map_err(|_| "hotkey thread died".to_string())?;
        Ok((Hotkeys { thread_id, join: Some(join) }, failed))
    }

    pub fn stop(self) {}
}

impl Drop for Hotkeys {
    fn drop(&mut self) {
        if let Some(j) = self.join.take() {
            unsafe { PostThreadMessageW(self.thread_id, WM_QUIT, 0, 0) };
            let _ = j.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_format_roundtrip() {
        for s in ["Ctrl+Alt+Right", "Ctrl+Shift+F1", "Alt+1", "Ctrl+Alt+PageDown", "Ctrl+Win+Z", "Alt+F24"] {
            assert_eq!(format(&parse(s).unwrap()), s);
        }
        let h = parse("ctrl+ALT+right").unwrap();
        assert_eq!(h, Hotkey { mods: MOD_CONTROL | MOD_ALT, vk: VK_RIGHT as u32 });
    }

    #[test]
    fn parse_rejects() {
        for s in ["Right", "Ctrl+", "Ctrl+Foo", "Ctrl+F25", "Ctrl+A+B", "Ctrl+Alt", ""] {
            assert!(parse(s).is_err(), "{s}");
        }
    }

    #[test]
    fn start_stop_and_conflict() {
        let a = parse("Ctrl+Alt+Shift+F23").unwrap();
        let (h, failed) = Hotkeys::start(vec![("a".into(), a)], |_| {}).unwrap();
        assert!(failed.is_empty(), "{failed:?}");
        let (h2, failed2) = Hotkeys::start(vec![("b".into(), a)], |_| {}).unwrap();
        assert_eq!(failed2.len(), 1);
        h2.stop();
        h.stop();
        let (h3, failed3) = Hotkeys::start(vec![("a".into(), a)], |_| {}).unwrap();
        assert!(failed3.is_empty());
        h3.stop();
    }
}
