use std::io::Write;
use std::process::{Command, Stdio};

fn play(commands: &[u8]) -> String {
    let mut child = Command::new(env!("CARGO_BIN_EXE_floyd"))
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .args(["run", "examples/compiled/zwenkauer_forst.floydc"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(commands).unwrap();
    let result = child.wait_with_output().unwrap();
    let stderr = String::from_utf8(result.stderr).unwrap();
    let stdout = String::from_utf8(result.stdout).unwrap();
    assert!(result.status.success(), "{stderr}\n{stdout}");
    assert!(stderr.is_empty(), "{stderr}");
    stdout
}

#[test]
fn q_and_control_c_share_continue_restart_and_exit_menu() {
    for request in ["q", "\u{3}"] {
        let stdout = play(format!("{request}\nw\ni\n{request}\nn\ni\n{request}\ne\n").as_bytes());
        assert_eq!(
            stdout
                .matches("W = weiterspielen, N = neues Spiel, E = Ende")
                .count(),
            3,
            "{stdout}"
        );
        assert_eq!(
            stdout.matches("IN DEN TIEFEN DES ZWENKAUER FORST").count(),
            2,
            "{stdout}"
        );
        for round in stdout.split("IN DEN TIEFEN DES ZWENKAUER FORST").skip(1) {
            let intro = round.split_once("> ").unwrap().0;
            assert_eq!(
                intro
                    .matches("\nParkplatz vor dem Zwenkauer Forst\n")
                    .count(),
                1,
                "{intro}"
            );
            assert!(
                intro.contains("Auf dem Asphalt des Parkplatzes liegt ein eTrex 30."),
                "{intro}"
            );
            assert!(intro.contains("Gasthaus."), "{intro}");
        }
        assert_eq!(
            stdout
                .matches("Du trägst:\nein heißgeliebtes Oregon")
                .count(),
            2,
            "{stdout}"
        );
        assert!(!stdout.contains("j = ja"), "{stdout}");
    }
}

#[test]
fn game_quit_also_opens_the_same_menu() {
    let stdout = play(
        concat!(
            "nimm etrex\nw\nn\nn\ngib etrex an cacher\ns\ns\n",
            "gib nüsse an hörnchen\nnimm feigling\nw\nw\nnimm eisen\nn\nn\n",
            "gib feigling an jäger\ns\nw\nöffne baum mit eisen\nnimm geocache\n",
            "o\ns\no\no\no\no\ne\n",
        )
        .as_bytes(),
    );
    assert!(stdout.contains("*** Now go and get it! ***"), "{stdout}");
    assert_eq!(
        stdout
            .matches("W = weiterspielen, N = neues Spiel, E = Ende")
            .count(),
        1,
        "{stdout}"
    );
    assert!(!stdout.contains("Spielende"), "{stdout}");
}
