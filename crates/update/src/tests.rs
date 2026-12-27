use std::collections::HashMap;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::PathBuf;

use super::*;

const LATEST: &str = "/purrametric/releases/latest/download/latest.json";
const INSTALLER: &str = "/purrametric/releases/download/v1.2.3/purrametric-1.2.3-setup.exe";
/// `signed-by-test.json` has the size and the hash of this.
const PROGRAM: &[u8] = b"MZ, as far as this test is concerned";
const SIGNED: &[u8] = include_bytes!("tests/signed-by-test.json");

struct Answer {
    status: &'static str,
    headers: String,
    body: Vec<u8>,
}

fn ok(body: &[u8]) -> Answer {
    Answer {
        status: "200 OK",
        headers: format!("Content-Length: {}\r\n", body.len()),
        body: body.to_vec(),
    }
}

/// A server on this PC that answers until the tests end.
fn source(answers: impl IntoIterator<Item = (&'static str, Answer)>) -> Source {
    let answers: HashMap<_, _> = answers.into_iter().collect();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for connection in listener.incoming() {
            let mut connection = connection.unwrap();
            let mut lines = BufReader::new(connection.try_clone().unwrap()).lines();
            let request = lines.next().unwrap().unwrap();
            while !lines.next().unwrap().unwrap().is_empty() {}
            let path = request.split(' ').nth(1).unwrap();
            let missing = Answer {
                status: "404 Not Found",
                headers: "Content-Length: 0\r\n".into(),
                body: Vec::new(),
            };
            let answer = answers.get(path).unwrap_or(&missing);
            let head = format!(
                "HTTP/1.1 {}\r\nConnection: close\r\n{}\r\n",
                answer.status, answer.headers
            );
            connection.write_all(head.as_bytes()).unwrap();
            connection.write_all(&answer.body).unwrap();
        }
    });
    Source {
        server: Server {
            name: "127.0.0.1",
            port,
            is_encrypted: false,
        },
        repository: "/purrametric",
        keys: vec![PublicKey::decode(include_str!("tests/test.pub")).unwrap()],
    }
}

fn folder(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("purrametric-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&folder);
    folder
}

fn version(text: &str) -> Version {
    text.parse().unwrap()
}

#[test]
fn our_keys_can_be_read() {
    assert_eq!(Source::github().keys.len(), 2);
    assert_ne!(KEYS[0], KEYS[1]);
}

#[test]
fn only_newer_versions_are_offered() {
    let source = source([(LATEST, ok(SIGNED))]);
    for (current, is_newer) in [
        ("1.2.2", true),
        ("1.2.3-beta.1", true),
        ("1.2.3", false),
        ("1.2.3+local", false),
        ("1.10.0", false),
    ] {
        let found = source.check(&version(current)).unwrap();
        assert_eq!(found.is_some(), is_newer, "{current}");
    }
}

#[test]
fn no_release_is_no_problem() {
    assert_eq!(source([]).check(&version("0.1.0")).unwrap(), None);
}

#[test]
fn a_server_without_an_answer_is_a_problem() {
    let broken = Answer {
        status: "503 Service Unavailable",
        headers: String::new(),
        body: Vec::new(),
    };
    let result = source([(LATEST, broken)]).check(&version("0.1.0"));
    assert!(matches!(result, Err(Problem::Server(503))), "{result:?}");
    let mut offline = source([]);
    offline.server.name = "purrametric.invalid";
    let result = offline.check(&version("0.1.0"));
    assert!(matches!(result, Err(Problem::Offline(_))), "{result:?}");
}

#[test]
fn only_what_we_signed_is_used() {
    let changed = String::from_utf8_lossy(SIGNED).replace("1.2.3", "9.9.9");
    let stranger = include_bytes!("tests/signed-by-stranger.json");
    for body in [changed.as_bytes(), stranger, b"{}", b"<html>"] {
        let result = source([(LATEST, ok(body))]).check(&version("0.1.0"));
        assert!(matches!(result, Err(Problem::NotOurs)), "{result:?}");
    }
}

#[test]
fn a_download_that_is_not_what_was_signed_is_deleted() {
    let mut other = PROGRAM.to_vec();
    other[5] ^= 1;
    let cut = Answer {
        status: "200 OK",
        headers: format!("Content-Length: {}\r\n", PROGRAM.len()),
        body: PROGRAM[..10].to_vec(),
    };
    let cut_without_length = Answer {
        status: "200 OK",
        headers: String::new(),
        body: PROGRAM[..10].to_vec(),
    };
    let longer = [PROGRAM, b"!"].concat();
    let folder = folder("damaged");
    for answer in [ok(&other), cut, cut_without_length, ok(&longer)] {
        let source = source([(LATEST, ok(SIGNED)), (INSTALLER, answer)]);
        let release = source.check(&version("0.1.0")).unwrap().unwrap();
        let result = source.download(&release, &folder, |_| {});
        let problem = result.err().expect("this must not be accepted");
        assert!(
            matches!(problem, Problem::Damaged | Problem::Offline(_)),
            "{problem:?}"
        );
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 0);
    }
    fs::remove_dir(&folder).unwrap();
}

#[test]
fn a_checked_download_stays_as_it_is() {
    let moved = Answer {
        status: "302 Found",
        headers: "Location: /elsewhere\r\nContent-Length: 0\r\n".into(),
        body: Vec::new(),
    };
    let source = source([
        (LATEST, ok(SIGNED)),
        (INSTALLER, moved),
        ("/elsewhere", ok(PROGRAM)),
    ]);
    let folder = folder("checked");
    let release = source.check(&version("0.1.0")).unwrap().unwrap();
    let progress = std::cell::Cell::new(0.0);
    let installer = source
        .download(&release, &folder, |part| progress.set(part))
        .unwrap();
    assert_eq!(progress.get(), 1.0);

    let path = folder.join("purrametric-1.2.3-setup.exe");
    assert!(fs::write(&path, b"something else").is_err());
    assert!(fs::rename(&path, folder.join("other.exe")).is_err());
    clear_downloads(&folder);
    assert_eq!(fs::read(&path).unwrap(), PROGRAM);

    drop(installer);
    clear_downloads(&folder);
    fs::remove_dir(&folder).unwrap();
}

#[test]
fn news_are_everything_since_the_last_version() {
    let changelog = "# Changelog\n\n## 0.3.0\n\n- C\n\n## 0.2.0\n\n- B\n\n## 0.1.0\n\n- A\n";
    let since = |seen, current| news(changelog, &version(seen), &version(current));
    assert_eq!(since("0.2.0", "0.3.0"), "- C");
    assert_eq!(since("0.1.0", "0.2.0"), "- B");
    assert_eq!(
        since("0.1.0", "0.3.0"),
        "## 0.3.0\n\n- C\n\n## 0.2.0\n\n- B"
    );
    assert_eq!(since("0.3.0", "0.3.0"), "");
}
