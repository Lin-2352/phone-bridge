//! The "Start with Windows" entry: one per-user Run value named after the app. Older builds wrote it as
//! "Phone Bridge" (shown that way in Task Manager's Startup tab); these rules turn that into one entry
//! named "Relay" without losing the setting and without ever leaving two.

/// One registry change, done in the order given (a new entry is written before the old one is removed,
/// so a failed write never loses the setting).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunStep {
    /// Write the new value for this exe.
    WriteNew,
    /// Copy the old value's command line to the new name, unchanged.
    CopyOldToNew,
    DeleteNew,
    DeleteOld,
}

/// The steps for the switch set to `wanted`, with `old` and `new` saying which values exist now.
pub fn set_steps(old: bool, new: bool, wanted: bool) -> Vec<RunStep> {
    let mut v = Vec::new();
    if wanted {
        v.push(RunStep::WriteNew);
    } else if new {
        v.push(RunStep::DeleteNew);
    }
    if old {
        v.push(RunStep::DeleteOld);
    }
    v
}

/// The steps at start: an old entry that starts this exe becomes the new one; an old entry for another
/// copy (a test instance, another install) is left alone.
pub fn migrate_steps(old: bool, new: bool, old_starts_this_exe: bool) -> Vec<RunStep> {
    match (old, old_starts_this_exe) {
        (true, true) if new => vec![RunStep::DeleteOld],
        (true, true) => vec![RunStep::CopyOldToNew, RunStep::DeleteOld],
        _ => Vec::new(),
    }
}

/// Whether an old "Phone Bridge" entry is this exe's: only then does it count as "Start with Windows"
/// being on, and only then may this copy delete it (another install's entry is never touched).
pub fn old_is_mine(old: Option<&str>, exe: &std::path::Path) -> bool {
    old.is_some_and(|v| starts_exe(v, exe))
}

/// Whether "Start with Windows" is really on for `exe`: the entry starts this program, and Task Manager has not
/// turned it off (`approved` is the `StartupApproved\Run` value: an odd first byte is off).
pub fn is_on(value: Option<&str>, approved: Option<&[u8]>, exe: &std::path::Path) -> bool {
    value.is_some_and(|v| starts_exe(v, exe))
        && !approved.is_some_and(|a| a.first().is_some_and(|b| b & 1 == 1))
}

/// Whether an entry's quoted program is not there any more, so that it can be rewritten for this one. An unquoted
/// command line is left alone: where its program ends is a guess.
pub fn program_is_gone(value: &str, exists: impl Fn(&str) -> bool) -> bool {
    value
        .trim_start()
        .strip_prefix('"')
        .and_then(|rest| rest.split_once('"'))
        .is_some_and(|(program, _)| !program.is_empty() && !exists(program))
}

/// Whether the Run value's command line `value` starts `exe` (quoted or not, any case).
pub fn starts_exe(value: &str, exe: &std::path::Path) -> bool {
    let v = value.trim_start();
    let path = match v.strip_prefix('"') {
        Some(rest) => rest.split('"').next().unwrap_or(""),
        None => v.split(' ').next().unwrap_or(""),
    };
    let exe = exe.to_string_lossy();
    !path.is_empty() && path.eq_ignore_ascii_case(&exe)
}

#[cfg(test)]
mod tests {
    use super::*;
    use RunStep::*;

    #[test]
    fn an_old_entry_becomes_one_new_entry() {
        assert_eq!(migrate_steps(true, false, true), [CopyOldToNew, DeleteOld]);
        assert_eq!(
            migrate_steps(true, true, true),
            [DeleteOld],
            "never two entries"
        );
        assert_eq!(set_steps(true, false, true), [WriteNew, DeleteOld]);
    }

    #[test]
    fn off_removes_both() {
        assert_eq!(set_steps(true, true, false), [DeleteNew, DeleteOld]);
        assert_eq!(set_steps(false, true, false), [DeleteNew]);
        assert_eq!(set_steps(false, false, false), []);
    }

    #[test]
    fn an_old_entry_for_another_copy_is_left_alone() {
        assert_eq!(migrate_steps(true, false, false), []);
        assert_eq!(migrate_steps(false, false, true), []);
    }

    #[test]
    fn another_copys_old_entry_neither_counts_nor_is_deleted() {
        let exe = std::path::Path::new(r"C:\Apps\Relay\Relay.exe");
        assert!(old_is_mine(Some(r#""C:\Apps\Relay\Relay.exe""#), exe));
        assert!(!old_is_mine(Some(r#""D:\portable\Relay.exe""#), exe));
        assert!(!old_is_mine(None, exe));
    }

    #[test]
    fn the_old_entry_is_matched_to_its_exe() {
        let exe = std::path::Path::new(r"C:\Apps\Relay\Relay.exe");
        assert!(starts_exe(r#""C:\Apps\Relay\Relay.exe" --minimized"#, exe));
        assert!(starts_exe(r#""c:\apps\relay\relay.exe""#, exe));
        assert!(starts_exe(r"C:\Apps\Relay\Relay.exe --minimized", exe));
        assert!(!starts_exe(r#""D:\test\Relay.exe""#, exe));
        assert!(!starts_exe("", exe));
    }
    #[test]
    fn an_entry_for_another_folder_is_not_on() {
        let exe = std::path::Path::new(r"C:\Apps\Relay\Relay.exe");
        let mine = r#""C:\Apps\Relay\Relay.exe" --minimized"#;
        let other = r#""D:\portable\Relay.exe""#;
        assert!(is_on(Some(mine), None, exe));
        assert!(is_on(Some(mine), Some(&[2, 0, 0]), exe));
        assert!(
            !is_on(Some(mine), Some(&[3, 0, 0]), exe),
            "off in Task Manager"
        );
        assert!(!is_on(Some(other), None, exe));
        assert!(!is_on(None, None, exe));
        assert!(program_is_gone(other, |_| false));
        assert!(
            !program_is_gone(other, |p| p == r"D:\portable\Relay.exe"),
            "another Relay that exists stays"
        );
        assert!(
            !program_is_gone(r"C:\Program Files\x.exe", |_| false),
            "unquoted: left alone"
        );
    }
}
