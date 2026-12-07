//! An AI command provider's command, run in real PowerShell.

use taskproxy_e2e::{GUARD, this_computer};

#[tokio::test]
async fn a_command_reads_the_prompt_from_stdin_and_the_model_from_its_variable() {
    this_computer();
    let reply = taskproxy::e2e::run_ai_command(
        "$model = {model}; $text = [Console]::In.ReadToEnd(); $model + ':' + $text.Substring(0, 6)",
        "opus",
        "System prompt",
    )
    .await
    .unwrap();
    assert_eq!(reply.trim(), "opus:System");
    let error = taskproxy::e2e::run_ai_command("Write-Error 'no sign-in'; exit 3", "opus", "x").await.unwrap_err();
    assert!(error.contains("exit code 3") && error.contains("no sign-in"), "{}", error);
}

#[tokio::test]
async fn a_command_can_write_much_output_before_reading_a_large_prompt() {
    this_computer();
    // Each side fills its pipe before the other reads, which once stopped both for good.
    let prompt = "y".repeat(300_000);
    let reply = tokio::time::timeout(
        GUARD * 4,
        taskproxy::e2e::run_ai_command(
            "[Console]::Out.Write('x' * 200000); [Console]::Out.Flush(); $text = [Console]::In.ReadToEnd(); [Console]::Out.Write(' ' + $text.Length)",
            "opus",
            &prompt,
        ),
    )
    .await
    .expect("the command and Task Proxy each waited for the other")
    .unwrap();
    assert!(reply.starts_with("xxxx"));
    assert!(reply.ends_with(&format!(" {}", prompt.len())), "{}", &reply[reply.len() - 20..]);
}
