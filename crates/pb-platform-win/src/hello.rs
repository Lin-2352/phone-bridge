//! Windows Hello as the unlock gate's verifier (M7.2). `hello_state` asks whether Hello can be used at all (no
//! window, safe anywhere); `verify` shows the Hello prompt over a window and waits for the person, so it blocks:
//! call it from a worker thread only, never from a window thread.
#![allow(unsafe_code)]

#[cfg(any(windows, test))]
use std::time::{Duration, Instant};

#[cfg(windows)]
use windows::{
    core::{factory, HSTRING},
    Security::Credentials::UI::{
        UserConsentVerificationResult, UserConsentVerifier, UserConsentVerifierAvailability,
    },
    Win32::{
        Foundation::HWND,
        System::WinRT::{IUserConsentVerifierInterop, RoInitialize, RO_INIT_MULTITHREADED},
    },
};
#[cfg(windows)]
use windows_future::{AsyncStatus, IAsyncOperation};

/// What came of a Hello prompt. An error from [`verify`] is something else: the call itself failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Yes,
    /// The person closed the prompt.
    Canceled,
    /// Windows answered and did not verify: too many tries, busy, not set up, or nobody answered in time.
    Refused(HelloState),
}

/// How long a question about Hello may take, and a prompt that a person is answering.
#[cfg(windows)]
const ASK_LIMIT: Duration = Duration::from_secs(10);
#[cfg(windows)]
const PROMPT_LIMIT: Duration = Duration::from_secs(300);

#[cfg(any(windows, test))]
/// Waits until `done` says so; false when `limit` passed first.
fn wait_until(mut done: impl FnMut() -> bool, limit: Duration) -> bool {
    let end = Instant::now() + limit;
    while !done() {
        if Instant::now() >= end {
            return false;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    true
}

/// The operation's answer, or `None` when it did not come within `limit` (it is then cancelled).
#[cfg(windows)]
fn answer<T: windows::core::RuntimeType + 'static>(
    op: &IAsyncOperation<T>,
    limit: Duration,
) -> windows::core::Result<Option<T>> {
    let started = || matches!(op.Status(), Ok(AsyncStatus::Started));
    if !wait_until(|| !started(), limit) {
        // A hung operation may refuse the cancel too; there is nothing more to do with it.
        let _ = op.Cancel();
        return Ok(None);
    }
    op.GetResults().map(Some)
}

#[cfg(windows)]
fn verdict(r: UserConsentVerificationResult) -> Verdict {
    use UserConsentVerificationResult as R;
    let why = match r {
        R::Verified => return Verdict::Yes,
        R::Canceled => return Verdict::Canceled,
        R::DeviceBusy | R::RetriesExhausted => HelloState::DeviceBusy,
        R::NotConfiguredForUser => HelloState::NotConfigured,
        R::DisabledByPolicy => HelloState::DisabledByPolicy,
        _ => HelloState::Unavailable,
    };
    Verdict::Refused(why)
}

/// What Windows reports about Hello (`UserConsentVerifierAvailability`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HelloState {
    Available,
    NotConfigured,
    DisabledByPolicy,
    DeviceBusy,
    /// Windows did not answer the question (an error, not "no Hello").
    CallFailed,
    Unavailable,
}

#[cfg(windows)]
fn io(e: windows::core::Error) -> std::io::Error {
    std::io::Error::other(e.to_string())
}

/// Whether Windows Hello can verify the user now.
#[cfg(windows)]
pub fn hello_state() -> HelloState {
    // A worker thread has no WinRT apartment yet; an error here means one already exists, which is fine.
    // SAFETY: plain apartment initialisation for this thread.
    let _ = unsafe { RoInitialize(RO_INIT_MULTITHREADED) };
    let asked = UserConsentVerifier::CheckAvailabilityAsync()
        .and_then(|op| answer(&op, ASK_LIMIT))
        .and_then(|a| a.ok_or_else(|| windows::core::Error::from(windows::core::HRESULT(-1))));
    state_of(asked)
}

#[cfg(windows)]
fn state_of(asked: windows::core::Result<UserConsentVerifierAvailability>) -> HelloState {
    match asked {
        Ok(UserConsentVerifierAvailability::Available) => HelloState::Available,
        Ok(UserConsentVerifierAvailability::NotConfiguredForUser) => HelloState::NotConfigured,
        Ok(UserConsentVerifierAvailability::DisabledByPolicy) => HelloState::DisabledByPolicy,
        Ok(UserConsentVerifierAvailability::DeviceBusy) => HelloState::DeviceBusy,
        Ok(_) => HelloState::Unavailable,
        // No answer is not "no Hello": the unlock gate must not open on it.
        Err(_) => HelloState::CallFailed,
    }
}

/// Shows the Hello prompt over `hwnd` with `message` and waits for what comes of it. Blocks: worker threads only.
#[cfg(windows)]
pub fn verify(hwnd: isize, message: &str) -> std::io::Result<Verdict> {
    // SAFETY: plain apartment initialisation for this thread (an error means one exists).
    let _ = unsafe { RoInitialize(RO_INIT_MULTITHREADED) };
    let interop = factory::<UserConsentVerifier, IUserConsentVerifierInterop>().map_err(io)?;
    // SAFETY: `hwnd` is a window of this process (or null); the message is a valid string for the call.
    let op: IAsyncOperation<UserConsentVerificationResult> = unsafe {
        interop.RequestVerificationForWindowAsync(HWND(hwnd as *mut _), &HSTRING::from(message))
    }
    .map_err(io)?;
    let answered = answer(&op, PROMPT_LIMIT);
    // Windows can end a prompt as cancelled with no result: that is the person's no, not a broken Hello.
    if matches!(op.Status(), Ok(AsyncStatus::Canceled)) && !matches!(answered, Ok(None)) {
        return Ok(Verdict::Canceled);
    }
    Ok(answered
        .map_err(io)?
        .map_or(Verdict::Refused(HelloState::DeviceBusy), verdict))
}

/// Not Windows: there is no Hello.
#[cfg(not(windows))]
pub fn hello_state() -> HelloState {
    HelloState::Unavailable
}

/// Not Windows: nothing can verify.
#[cfg(not(windows))]
pub fn verify(_hwnd: isize, _message: &str) -> std::io::Result<Verdict> {
    Ok(Verdict::Refused(HelloState::Unavailable))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_question_that_never_answers_is_given_up() {
        assert!(!wait_until(|| false, Duration::from_millis(60)));
        assert!(wait_until(|| true, Duration::ZERO));
    }

    /// Only closing the prompt is a plain no; every other refusal keeps its reason.
    #[cfg(windows)]
    #[test]
    fn a_refused_prompt_is_not_a_cancelled_one() {
        use UserConsentVerificationResult as R;
        assert_eq!(verdict(R::Verified), Verdict::Yes);
        assert_eq!(verdict(R::Canceled), Verdict::Canceled);
        for (r, why) in [
            (R::DeviceBusy, HelloState::DeviceBusy),
            (R::RetriesExhausted, HelloState::DeviceBusy),
            (R::NotConfiguredForUser, HelloState::NotConfigured),
            (R::DisabledByPolicy, HelloState::DisabledByPolicy),
            (R::DeviceNotPresent, HelloState::Unavailable),
        ] {
            assert_eq!(verdict(r), Verdict::Refused(why), "{r:?}");
        }
    }

    #[test]
    fn hello_state_answers_without_a_window_or_a_panic() {
        // Whatever this machine says (a PC without Hello, a CI runner), asking is safe and gives one of the states.
        let s = hello_state();
        assert!(matches!(
            s,
            HelloState::Available
                | HelloState::NotConfigured
                | HelloState::DisabledByPolicy
                | HelloState::DeviceBusy
                | HelloState::CallFailed
                | HelloState::Unavailable
        ));
    }

    #[cfg(windows)]
    #[test]
    fn a_failed_question_is_not_a_pc_without_hello() {
        let failed = Err(windows::core::Error::from(windows::core::HRESULT(-1)));
        assert_eq!(state_of(failed), HelloState::CallFailed);
        assert_eq!(
            state_of(Ok(UserConsentVerifierAvailability::DeviceNotPresent)),
            HelloState::Unavailable
        );
    }
}
