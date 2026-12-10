//! What the native app's tests share: PowerShell played on the app's played computer (`taskproxy::os`), so a test
//! that runs a script needs no PowerShell installed.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use taskproxy::app::AppCtx;
use taskproxy::os::Call;

/// A script PowerShell was started with: the script file's text, the arguments after it, and the folder it ran in.
#[derive(Clone, Debug, Default)]
pub struct Ran {
    pub script: String,
    pub args: Vec<String>,
    pub cwd: PathBuf,
}

impl Ran {
    /// The value given for `-name`, as PowerShell passes a script's parameter.
    pub fn param(&self, name: &str) -> Option<&str> {
        let flag = format!("-{name}");
        let at = self.args.iter().position(|a| a.eq_ignore_ascii_case(&flag))?;
        self.args.get(at + 1).map(String::as_str)
    }
}

/// Installs PowerShell on `app`'s computer, playing each script with `play` (given what it was started with, and the
/// run itself to print to; its exit code is what `play` returns). Every script started is kept, in order.
pub fn play_pwsh(app: &AppCtx, play: impl Fn(&Ran, &mut Call) -> i32 + Send + Sync + 'static) -> Arc<Mutex<Vec<Ran>>> {
    play_pwsh_on(&taskproxy::shell_view::testing::play_computer(app), play)
}

/// As `play_pwsh`, on a played computer the test scripts further (its home, its files).
pub fn play_pwsh_on(played: &taskproxy::os::Played, play: impl Fn(&Ran, &mut Call) -> i32 + Send + Sync + 'static) -> Arc<Mutex<Vec<Ran>>> {
    let kept: Arc<Mutex<Vec<Ran>>> = Arc::default();
    let runs = kept.clone();
    played.pwsh(move |mut call| {
        let file = call.arg_after("-File").map(String::from).unwrap_or_default();
        // `get`, as `-File` may be the last argument, with no script after it (2026-12-09: slicing past the end
        // panicked the played program)
        let after = call.args.iter().position(|a| a == "-File").and_then(|at| call.args.get(at + 2..)).map_or(Vec::new(), <[String]>::to_vec);
        let ran = Ran { script: std::fs::read_to_string(&file).unwrap_or_default(), args: after, cwd: call.cwd.clone().unwrap_or_default() };
        if let Ok(mut runs) = runs.lock() {
            runs.push(ran.clone());
        }
        play(&ran, &mut call)
    });
    kept
}

#[cfg(test)]
mod tests {
    use super::*;
    use taskproxy::os::{Os, Spec};

    /// A run with `-File` as its last argument is kept, with no arguments, rather than panicking the played PowerShell.
    #[test]
    fn a_run_ending_in_file_is_kept_with_no_arguments() {
        let played = taskproxy::os::Played::new();
        let runs = play_pwsh_on(&played, |_, _| 0);
        let ran = played.run(&Spec::new("pwsh").arg("-File"), None).unwrap();
        assert!(ran.success(), "it ended well");
        let runs = runs.lock().unwrap();
        assert_eq!(runs.len(), 1, "kept");
        assert!(runs[0].args.is_empty());
    }
}
