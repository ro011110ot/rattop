/// A signal the user can send. The numbers are the same on all Linux targets we support.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Signal {
    pub name: &'static str,
    pub number: i32,
    pub meaning: &'static str,
}

const fn signal(name: &'static str, number: i32, meaning: &'static str) -> Signal {
    Signal {
        name,
        number,
        meaning,
    }
}

pub const SIGNALS: [Signal; 9] = [
    signal("SIGTERM", 15, "ask to end"),
    signal("SIGKILL", 9, "end at once, unsaved data is lost"),
    signal("SIGINT", 2, "like Ctrl-C"),
    signal("SIGHUP", 1, "terminal closed, often: reload"),
    signal("SIGQUIT", 3, "end with core dump"),
    signal("SIGSTOP", 19, "freeze"),
    signal("SIGCONT", 18, "continue"),
    signal("SIGUSR1", 10, "depends on the program"),
    signal("SIGUSR2", 12, "depends on the program"),
];
