//! Halcyon's side: work goes to the launcher if that runs, and is done here if not.

use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::convert::facts::Facts;
use crate::convert::program::{Stop, Trouble};
use crate::convert::settings::Settings;
use crate::convert::work::Going;
use crate::make::{Placed, Way};
use crate::temp::Temp;
use crate::unpack::{self, Step};
use crate::wire::{Files, First, Heard, Job, Line, Next, Say, VERSION};

const TURN: Duration = Duration::from_millis(50);
/// To take a job, the launcher has only to write it down.
const TAKES: Duration = Duration::from_secs(2);
const LOST: &str = "The launcher has stopped";

/// Where the launcher is.
#[derive(Clone, Debug, Default)]
pub struct Launcher(Option<PathBuf>);

impl Launcher {
    /// All is done here.
    pub fn none() -> Self {
        Self(None)
    }

    pub fn at(socket: Option<PathBuf>) -> Self {
        Self(socket)
    }

    /// The job is in the launcher's list. None: it has to be done here.
    fn give(&self, job: Job) -> Option<Line> {
        let mut line = Line::new(UnixStream::connect(self.0.as_ref()?).ok()?).ok()?;
        line.say(&First::Job { version: VERSION, job }).ok()?;
        match line.hear(Some(TAKES)) {
            Heard::Said(Say::Taken) => Some(line),
            _ => {
                // It may have it all the same, and must not do it a second time.
                let _ = line.say(&Next::Stop);
                log::warn!("[jobs] the launcher doesn't take the job");
                None
            }
        }
    }

    /// Copies or moves files. Not for a frame loop.
    pub fn files(&self, job: Files) -> Placed {
        if job.count() == 0 {
            return Default::default();
        }
        let Some(mut line) = self.give(Job::Files(job.clone())) else {
            return job.run(&mut Way::new(&Stop::default(), &mut |_, _| {}));
        };
        loop {
            match line.hear(None) {
                Heard::Said(Say::Placed { done, problem }) => {
                    let _ = line.say(&Next::Got);
                    return (done, problem);
                }
                Heard::Said(Say::Failed(why)) => return (Vec::new(), Some(why)),
                Heard::Said(Say::Stopped) => return (Vec::new(), Some(crate::make::STOPPED.into())),
                Heard::Said(_) | Heard::Quiet => {}
                // Some of it may be done: it isn't tried again.
                Heard::Ended => return (Vec::new(), Some(LOST.into())),
            }
        }
    }

    /// The conversion is in the launcher's list. None: it has to be done here.
    pub fn convert(&self, path: PathBuf, settings: Settings, facts: Option<Facts>) -> Option<Conversion> {
        self.give(Job::Convert { path, settings, facts }).map(Conversion)
    }

    /// Unpacks an archive into a folder among the temporary files. Not for a frame loop, and for a
    /// thread that does nothing else: see [`unpack::unpack`].
    pub fn unpack(&self, path: &Path, temp: &Temp, reserve: u64, stop: &Stop, report: &mut dyn FnMut(Step)) -> Result<PathBuf, Trouble> {
        let Some(line) = self.give(Job::Unpack { path: path.into() }) else {
            return unpack::unpack(&unpack::open(path)?, path.file_name().unwrap_or_default(), temp, reserve, stop, report);
        };
        let made = wait(line, stop, &mut |say| if let Say::Unpacking(s) = say { report(s) })?;
        // It was done before it heard of that.
        if stop.asked() {
            temp.discard(made);
            return Err(Trouble::Stopped);
        }
        Ok(made)
    }
}

/// One that the launcher has. Without this it goes on.
pub struct Conversion(Line);

impl Conversion {
    /// Waits for its end.
    pub fn wait(self, stop: &Stop, report: &mut dyn FnMut(Going)) -> Result<PathBuf, Trouble> {
        wait(self.0, stop, &mut |say| match say {
            Say::Going { finishing: true, .. } => report(Going::Finishing),
            Say::Going { part, .. } => report(Going::On(part)),
            _ => {}
        })
    }
}

/// Waits for the result of a job. `going`: all that is said before that.
fn wait(mut line: Line, stop: &Stop, going: &mut dyn FnMut(Say)) -> Result<PathBuf, Trouble> {
    let mut told = false;
    loop {
        if stop.asked() && !told {
            told = true;
            let _ = line.say(&Next::Stop);
        }
        match line.hear(Some(TURN)) {
            Heard::Said(Say::Made { file }) => {
                let _ = line.say(&Next::Got);
                return Ok(file);
            }
            Heard::Said(Say::Failed(why)) => return Err(Trouble::Said(why)),
            Heard::Said(Say::Stopped) => return Err(Trouble::Stopped),
            Heard::Said(say) => going(say),
            Heard::Quiet => {}
            Heard::Ended => return Err(if told { Trouble::Stopped } else { Trouble::say(LOST) }),
        }
    }
}
