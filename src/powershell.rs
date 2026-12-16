//! Runs PowerShell on the remote computer without installing anything: the script travels on
//! the clipboard, the Run dialog starts a hidden PowerShell that executes it, and the output
//! comes back on the clipboard, marked so it can be told apart from anything else copied.

/// First line of every script; the bootstrap runs the clipboard only when it starts with it.
const SCRIPT_MARKER: &str = "#run:";
/// Start of the result that the script puts on the clipboard.
const MARKER: &str = "RUN:";

/// Typed into the Run dialog (which takes at most 259 characters). It runs the clipboard only
/// if it still holds run `id`'s script, not whatever was copied in the meantime.
pub fn bootstrap(id: &str) -> String {
    format!(
        r#"powershell -NoProfile -NonInteractive -ExecutionPolicy Bypass -WindowStyle Hidden -Command "$s=Get-Clipboard -Raw;if($s -like '{SCRIPT_MARKER}{id}*'){{iex $s}}""#
    )
}

/// Longest output returned to the agent.
pub const MAX_OUTPUT: usize = 100_000;

/// A fresh identifier for one run.
pub fn new_id() -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    format!("{:x}{:x}", nanos, std::process::id())
}

/// The script that runs `script` and puts its output, marked with `id`, on the clipboard.
pub fn wrap(script: &str, id: &str) -> String {
    // The script sits in a single-quoted here-string, where nothing is interpreted. Only a
    // line starting with `'@` would end it early.
    let script = script.replace("\r\n", "\n").replace("\n'@", "\n '@");
    let script = script
        .strip_prefix("'@")
        .map_or(script.clone(), |rest| format!(" '@{rest}"));
    let wrapper = format!(
        "{SCRIPT_MARKER}{id}\n\
         $runFailed = @{{ value = $false }}\n\
         $runOutput = & {{\n\
         \x20   try {{\n\
         \x20       $runBlock = [scriptblock]::Create(@'\n\
         {script}\n\
         '@)\n\
         \x20       & $runBlock\n\
         \x20   }} catch {{\n\
         \x20       $_\n\
         \x20       $runFailed.value = $true\n\
         \x20   }}\n\
         }} *>&1 | Out-String -Width 4096\n\
         $runStatus = if ($runFailed.value) {{ 'error' }} elseif ($LASTEXITCODE) {{ \"exit $LASTEXITCODE\" }} else {{ 'ok' }}\n\
         Set-Clipboard -Value (\"{MARKER}{id}:\" + $runStatus + \"`n\" + $runOutput)\n"
    );
    wrapper.replace('\n', "\r\n")
}

/// How a run ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Ok,
    Error,
    Exit(i64),
}

/// The result of run `id` from clipboard text, or `None` if the text is something else.
pub fn parse(text: &str, id: &str) -> Option<(Outcome, String)> {
    let rest = text
        .strip_prefix(MARKER)?
        .strip_prefix(id)?
        .strip_prefix(':')?;
    let (status, output) = rest.split_once('\n').unwrap_or((rest, ""));
    let outcome = match status.trim() {
        "ok" => Outcome::Ok,
        "error" => Outcome::Error,
        other => Outcome::Exit(other.strip_prefix("exit ")?.trim().parse().ok()?),
    };
    let output = output.replace("\r\n", "\n");
    let output = output.trim_end();
    Some((outcome, truncate(output)))
}

fn truncate(output: &str) -> String {
    if output.chars().count() <= MAX_OUTPUT {
        return output.to_owned();
    }
    let kept: String = output.chars().take(MAX_OUTPUT).collect();
    format!(
        "{kept}\n… output cut after {MAX_OUTPUT} characters; write long output to a file instead."
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bootstrap_fits_the_run_dialog_and_checks_the_script() {
        let id = new_id();
        let bootstrap = bootstrap(&id);
        assert!(bootstrap.len() < 259, "{} characters", bootstrap.len());
        assert!(bootstrap.contains(&format!("-like '#run:{id}*'")));
        assert!(wrap("Get-Date", &id).starts_with(&format!("#run:{id}\r\n")));
    }

    #[test]
    fn nothing_sent_to_the_remote_names_the_app() {
        let id = new_id();
        for text in [bootstrap(&id), wrap("Get-Date", &id)] {
            assert!(!text.to_lowercase().contains("rdpilot"), "{text}");
        }
    }

    #[test]
    fn wrapper_keeps_the_script_literal() {
        let wrapped = wrap("Get-Date\n$x = \"a $b\"\n'@\nexit 3", "abc");
        assert!(wrapped.contains("Get-Date\r\n$x = \"a $b\"\r\n '@\r\nexit 3\r\n'@)"));
        assert!(wrapped.contains("RUN:abc:"));
        assert!(wrapped.ends_with("\r\n"));
        assert!(!wrapped.replace("\r\n", "").contains('\n'));
        assert!(wrap("'@ start", "x").contains(" '@ start"));
    }

    #[test]
    fn results_are_recognized_by_id() {
        assert_eq!(
            parse("RUN:abc:ok\r\nhello\r\nworld\r\n\r\n", "abc"),
            Some((Outcome::Ok, "hello\nworld".to_owned()))
        );
        assert_eq!(
            parse("RUN:abc:exit 2\nnope", "abc"),
            Some((Outcome::Exit(2), "nope".into()))
        );
        assert_eq!(
            parse("RUN:abc:error\nboom", "abc").unwrap().0,
            Outcome::Error
        );
        assert_eq!(parse("RUN:other:ok\nx", "abc"), None);
        assert_eq!(parse("something the user copied", "abc"), None);
    }

    #[test]
    fn long_output_is_cut() {
        let long = "x".repeat(MAX_OUTPUT + 10);
        let (_, output) = parse(&format!("RUN:a:ok\n{long}"), "a").unwrap();
        assert!(output.ends_with("write long output to a file instead."));
    }
}
