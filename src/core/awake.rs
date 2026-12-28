//! Keeps the computer from falling asleep while a server runs. Closing a laptop's
//! lid, or choosing Sleep, still works as usual.

use std::sync::Mutex;

use super::lock;

static STATE: Mutex<State> = Mutex::new(State { allowed: false, servers: 0, hold: None });

struct State {
    allowed: bool,
    servers: usize,
    hold: Option<system::Hold>,
}

impl State {
    fn apply(&mut self) {
        let wanted = self.allowed && self.servers > 0;
        if wanted && self.hold.is_none() {
            self.hold = system::Hold::new();
        } else if !wanted {
            self.hold = None;
        }
    }
}

/// One running server's say in the matter, until dropped.
pub struct Guard(());

pub fn guard() -> Guard {
    let mut state = lock(&STATE);
    state.servers += 1;
    state.apply();
    Guard(())
}

impl Drop for Guard {
    fn drop(&mut self) {
        let mut state = lock(&STATE);
        state.servers -= 1;
        state.apply();
    }
}

pub fn allow(allowed: bool) {
    let mut state = lock(&STATE);
    state.allowed = allowed;
    state.apply();
}

/// Both systems come with a small program for this. Each one also gives up by
/// itself if Scamper disappears, so a crash can't leave the computer awake forever.
#[cfg(unix)]
mod system {
    use std::process::{Child, Command, Stdio};

    pub struct Hold(Child);

    impl Hold {
        pub fn new() -> Option<Self> {
            let mut command = if cfg!(target_os = "macos") {
                let mut c = Command::new("/usr/bin/caffeinate");
                c.args(["-i", "-w", &std::process::id().to_string()]);
                c
            } else {
                let mut c = Command::new("systemd-inhibit");
                c.args(["--what=idle:sleep", "--who=Scamper", "--why=A Minecraft server is running"]);
                // `cat` ends when our end of the pipe closes.
                c.args(["--mode=block", "cat"]);
                c
            };
            let child = command.stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
            child.ok().map(Self)
        }
    }

    impl Drop for Hold {
        fn drop(&mut self) {
            drop(self.0.stdin.take());
            if cfg!(target_os = "macos") {
                let _ = self.0.kill();
            }
            let _ = self.0.wait();
        }
    }
}

/// Windows ties the request to the thread that made it, so one waits here.
#[cfg(windows)]
mod system {
    use std::sync::mpsc::{Sender, channel};
    use std::thread::JoinHandle;

    const ES_SYSTEM_REQUIRED: u32 = 0x1;
    const ES_CONTINUOUS: u32 = 0x8000_0000;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn SetThreadExecutionState(flags: u32) -> u32;
    }

    pub struct Hold(Option<(Sender<()>, JoinHandle<()>)>);

    impl Hold {
        pub fn new() -> Option<Self> {
            let (done, wait) = channel::<()>();
            let thread = std::thread::spawn(move || {
                // SAFETY: takes and returns plain numbers.
                unsafe { SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED) };
                let _ = wait.recv();
                unsafe { SetThreadExecutionState(ES_CONTINUOUS) };
            });
            Some(Self(Some((done, thread))))
        }
    }

    impl Drop for Hold {
        fn drop(&mut self) {
            if let Some((done, thread)) = self.0.take() {
                drop(done);
                let _ = thread.join();
            }
        }
    }
}
