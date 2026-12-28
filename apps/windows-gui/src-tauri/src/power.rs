//! Windows sleep prevention while a Mix, Auto-Mix, or Maker Offer runs.
//!
//! `SetThreadExecutionState` is per-thread state: the request lasts only
//! while the calling thread lives and until that same thread clears it.
//! A dedicated thread therefore owns the state for the whole process;
//! other threads only send it the desired on/off value. The display is
//! never kept on (`ES_DISPLAY_REQUIRED` is not used) — only system
//! sleep is prevented, so an unattended Auto-Mix is not interrupted by
//! the PC suspending. Outside Windows this is a no-op.

#[cfg(windows)]
mod imp {
    use std::sync::mpsc::{channel, Sender};
    use std::sync::OnceLock;

    enum Request {
        Set(bool),
        /// Restore the default state and acknowledge, for quit.
        Restore(Sender<()>),
    }

    static SENDER: OnceLock<Sender<Request>> = OnceLock::new();

    fn sender() -> &'static Sender<Request> {
        SENDER.get_or_init(|| {
            let (tx, rx) = channel::<Request>();
            std::thread::Builder::new()
                .name("keep-awake".into())
                .spawn(move || {
                    use windows_sys::Win32::System::Power::{
                        SetThreadExecutionState, ES_CONTINUOUS, ES_SYSTEM_REQUIRED,
                    };
                    while let Ok(request) = rx.recv() {
                        match request {
                            // Applied on every poll (not just on change)
                            // so a failed call self-heals 10s later.
                            Request::Set(want) => {
                                let flags = if want {
                                    ES_CONTINUOUS | ES_SYSTEM_REQUIRED
                                } else {
                                    ES_CONTINUOUS
                                };
                                // SAFETY: plain Win32 call with flag
                                // constants; no pointers involved.
                                unsafe { SetThreadExecutionState(flags) };
                            }
                            Request::Restore(ack) => {
                                // SAFETY: as above.
                                unsafe { SetThreadExecutionState(ES_CONTINUOUS) };
                                let _ = ack.send(());
                            }
                        }
                    }
                })
                .expect("failed to spawn keep-awake thread");
            tx
        })
    }

    pub fn set_keep_awake(active: bool) {
        let _ = sender().send(Request::Set(active));
    }

    pub fn restore() {
        let (ack_tx, ack_rx) = channel::<()>();
        if sender().send(Request::Restore(ack_tx)).is_ok() {
            // Bounded: never hang quit on the power thread.
            let _ = ack_rx.recv_timeout(std::time::Duration::from_secs(2));
        }
    }
}

#[cfg(not(windows))]
mod imp {
    pub fn set_keep_awake(_active: bool) {}
    pub fn restore() {}
}

/// Prevent system sleep while `active`, allow it again when not.
/// Idempotent; safe to call from the periodic activity poll.
pub fn set_keep_awake(active: bool) {
    imp::set_keep_awake(active);
}

/// Restore the default power state (allow sleep), waiting briefly for
/// the owning thread to apply it. Called on every quit path.
pub fn restore() {
    imp::restore();
}
