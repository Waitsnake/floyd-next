use std::io::Write;
use std::process::{Command, Stdio};

#[test]
fn compiled_inventory_does_not_append_a_second_nominative_listing() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_floyd"))
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .args(["run", "examples/compiled/zwenkauer_forst.floydc"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(
            concat!(
                "nimm etrex\nw\nn\nn\ngib etrex an cacher\ns\ns\n",
                "gib nüsse an hörnchen\nx stumpf\nnimm feigling\ni\ni\nq\ne\n",
            )
            .as_bytes(),
        )
        .unwrap();
    let output = child.wait_with_output().unwrap();
    let stdout = String::from_utf8(output.stdout).unwrap();
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(output.status.success(), "{stderr}\n{stdout}");
    assert!(stderr.is_empty(), "{stderr}");
    let inventory = "Du trägst:\nein heißgeliebtes Oregon\neinen kleinen Feigling\n";
    assert_eq!(stdout.matches(inventory).count(), 2, "{stdout}");
    assert!(!stdout.contains("ein kleiner Feigling"), "{stdout}");
}
