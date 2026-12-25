//! What Windows says about the end of a session.

/// Whether WM_ENDSESSION, with this `wParam`, ends the session. Windows also
/// sends it when a sign-out was cancelled after all.
pub fn ends(wparam: usize) -> bool {
    wparam != 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cancelled_sign_out_ends_nothing() {
        assert!(!ends(0));
        assert!(ends(1));
    }
}
