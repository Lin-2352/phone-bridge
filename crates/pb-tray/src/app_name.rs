//! The product name people see (window titles, tray, toasts, messages).
//! Crate names, wire/IPC identifiers, window class names and data folders
//! keep their historical names on purpose.

pub const APP_NAME: &str = "Relay";

/// The name apps list for the virtual camera (a display string only: Windows
/// finds the camera by its class id, not by this name).
pub const CAMERA_NAME: &str = "Relay Camera";

/// What older builds called the camera; still recognised so a leftover
/// device from one of them is swept.
pub const LEGACY_CAMERA_NAME: &str = "Phone Bridge Camera";

/// Name of the Start menu and Send to shortcuts (the toast header shows it).
pub const LINK_NAME: &str = "Relay.lnk";

/// What older builds called those shortcuts; removed when the new one is made.
pub const LEGACY_LINK_NAME: &str = "Phone Bridge.lnk";

/// The "Start with Windows" Run value older builds wrote (renamed to [`APP_NAME`] at start).
pub const LEGACY_RUN_NAME: &str = "Phone Bridge";

#[cfg(test)]
mod tests {
    /// One string from this exe's version resource (`\StringFileInfo\040904B0\<key>`).
    #[cfg(windows)]
    #[allow(unsafe_code)]
    fn version_string(key: &str) -> Option<String> {
        use windows::core::PCWSTR;
        use windows::Win32::Storage::FileSystem::{
            GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW,
        };
        let w = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
        let exe = w(&std::env::current_exe().ok()?.to_string_lossy());
        let sub = w(&format!(r"\StringFileInfo\040904B0\{key}"));
        // SAFETY: the buffer is the size Windows asked for; the pointer VerQueryValueW returns points
        // into it and is read before the buffer is dropped.
        unsafe {
            let n = GetFileVersionInfoSizeW(PCWSTR(exe.as_ptr()), None);
            if n == 0 {
                return None;
            }
            let mut buf = vec![0u8; n as usize];
            GetFileVersionInfoW(PCWSTR(exe.as_ptr()), None, n, buf.as_mut_ptr() as *mut _).ok()?;
            let mut p = std::ptr::null_mut();
            let mut len = 0u32;
            if !VerQueryValueW(
                buf.as_ptr() as *const _,
                PCWSTR(sub.as_ptr()),
                &mut p,
                &mut len,
            )
            .as_bool()
            {
                return None;
            }
            let s = std::slice::from_raw_parts(p as *const u16, len as usize);
            let end = s.iter().position(|&c| c == 0).unwrap_or(s.len());
            Some(String::from_utf16_lossy(&s[..end]))
        }
    }

    /// R11.4: the feature is called History everywhere a person reads it (the code may still say
    /// timeline). Scans the non-test part of every source file for a string literal saying "Timeline".
    #[test]
    fn the_feature_is_called_history_on_screen() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut found = Vec::new();
        let mut stack = vec![dir];
        while let Some(d) = stack.pop() {
            for e in std::fs::read_dir(d).unwrap() {
                let p = e.unwrap().path();
                if p.is_dir() {
                    stack.push(p);
                    continue;
                }
                if p.extension().is_none_or(|x| x != "rs") {
                    continue;
                }
                let text = std::fs::read_to_string(&p).unwrap();
                let body = text.split("#[cfg(test)]\nmod tests").next().unwrap_or("");
                let body = body.split("#[cfg(test)]\r\nmod tests").next().unwrap_or("");
                for (i, l) in body.lines().enumerate() {
                    let code = l.split("//").next().unwrap_or("");
                    let mut parts = code.split('"');
                    parts.next();
                    let in_literal = parts
                        .step_by(2)
                        .any(|lit| lit.contains(concat!("Time", "line")));
                    if in_literal {
                        found.push(format!("{}:{}: {}", p.display(), i + 1, l.trim()));
                    }
                }
            }
        }
        assert!(found.is_empty(), "say History: {found:#?}");
    }

    /// COMPONENTS C9: one word for one thing. Words the glossary replaced never come back on screen.
    #[test]
    fn only_glossary_words_on_screen() {
        let banned = [
            concat!("Don't ", "allow"),
            concat!("No device ", "paired"),
            concat!("Could ", "not "),
            concat!("Pair ", "device"),
            concat!("Pair a ", "device"),
            concat!("Pair a new ", "device"),
            concat!("Stop phone ", "camera"),
            concat!("No devices ", "paired"),
            concat!("Add another ", "device"),
            concat!("pair a new ", "device"),
        ];
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut found = Vec::new();
        let mut stack = vec![dir];
        while let Some(d) = stack.pop() {
            for e in std::fs::read_dir(d).unwrap() {
                let p = e.unwrap().path();
                if p.is_dir() {
                    stack.push(p);
                    continue;
                }
                if p.extension().is_none_or(|x| x != "rs")
                    || p.to_string_lossy().ends_with("_tests.rs")
                {
                    continue;
                }
                let text = std::fs::read_to_string(&p).unwrap().replace("\r\n", "\n");
                let body = text.split("#[cfg(test)]\nmod tests").next().unwrap_or("");
                for (i, l) in body.lines().enumerate() {
                    let code = l.split("//").next().unwrap_or("");
                    // Matching another crate's error text is not screen text.
                    if code.contains(".contains(") {
                        continue;
                    }
                    let mut parts = code.split('"');
                    parts.next();
                    let lits: Vec<&str> = parts.step_by(2).collect();
                    // Any case: "could not" inside a sentence is the same word as "Could not".
                    for b in banned {
                        let b_low = b.to_lowercase();
                        if lits.iter().any(|lit| lit.to_lowercase().contains(&b_low)) {
                            found.push(format!("{}:{}: {b}", p.display(), i + 1));
                        }
                    }
                }
            }
        }
        assert!(found.is_empty(), "say it the glossary's way: {found:#?}");
    }

    /// COMPONENTS C8.1: sizes are formatted by `transfers::fmt_bytes` only (there were three formats).
    #[test]
    fn one_size_format() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut found = Vec::new();
        let mut stack = vec![dir];
        while let Some(d) = stack.pop() {
            for e in std::fs::read_dir(d).unwrap() {
                let p = e.unwrap().path();
                if p.is_dir() {
                    stack.push(p);
                    continue;
                }
                if p.extension().is_none_or(|x| x != "rs")
                    || p.ends_with("transfers.rs")
                    || p.to_string_lossy().ends_with("_tests.rs")
                {
                    continue;
                }
                let text = std::fs::read_to_string(&p).unwrap().replace("\r\n", "\n");
                let body = text.split("#[cfg(test)]\nmod tests").next().unwrap_or("");
                for (i, l) in body.lines().enumerate() {
                    let code = l.split("//").next().unwrap_or("");
                    if [" KB\"", " MB\"", " GB\""].iter().any(|u| code.contains(u)) {
                        found.push(format!("{}:{}: {}", p.display(), i + 1, l.trim()));
                    }
                }
            }
        }
        assert!(found.is_empty(), "format sizes with fmt_bytes: {found:#?}");
    }

    /// REL-2: Relay.exe's Properties > Details say Relay and its version.
    #[cfg(windows)]
    #[test]
    fn the_exe_names_itself_relay_in_its_properties() {
        assert_eq!(
            version_string("ProductName").as_deref(),
            Some(super::APP_NAME)
        );
        assert_eq!(
            version_string("FileDescription").as_deref(),
            Some(super::APP_NAME)
        );
        assert_eq!(
            version_string("ProductVersion").as_deref(),
            Some(env!("CARGO_PKG_VERSION"))
        );
    }

    /// Every user-visible string says "Relay". The old name stays only where
    /// it is an identity on disk or in the registry (listed here).
    #[test]
    fn no_user_visible_string_still_says_phone_bridge() {
        let allowed = [
            ".join(\"Phone Bridge\")",   // the old save folder in migration tests
            "Downloads\\\\Phone Bridge", // a test string for the old save folder
            "LEGACY_",                   // migration of old names
            "RUN_KEY",                   // registry value name
            "an older build",            // the test of the legacy camera name
        ];
        // Every source file, in every folder (pages/ was skipped while this read one folder).
        let mut todo = vec![std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src")];
        let mut files = Vec::new();
        while let Some(d) = todo.pop() {
            for e in std::fs::read_dir(d).unwrap() {
                let p = e.unwrap().path();
                if p.is_dir() {
                    todo.push(p);
                } else {
                    files.push(p);
                }
            }
        }
        // Path::ends_with compares whole components, so "/" works on Windows too.
        assert!(files.iter().any(|p| p.ends_with("pages/home.rs")));
        for p in files {
            if p.extension().is_none_or(|x| x != "rs") || p.ends_with("app_name.rs") {
                continue;
            }
            let text = std::fs::read_to_string(&p).unwrap();
            let lines: Vec<&str> = text.lines().collect();
            for (i, l) in lines.iter().enumerate() {
                let near_run = i > 0 && lines[i - 1].contains("RUN_KEY");
                if l.contains("Phone Bridge")
                    && !l.trim_start().starts_with("//")
                    && !near_run
                    && !allowed.iter().any(|a| l.contains(a))
                {
                    panic!("{}:{}: {}", p.display(), i + 1, l.trim());
                }
            }
        }
    }
}
