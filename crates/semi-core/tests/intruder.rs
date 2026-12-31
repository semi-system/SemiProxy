use semi_core::codec::Codec;
use semi_core::intruder::attack::{Attack, Kind, Shot};
use semi_core::intruder::lists;
use semi_core::intruder::payloads::{PayloadSet, Source, Stage, Step};
use semi_core::intruder::template::{Template, auto_mark, clear_marks};

fn list(items: &[&str]) -> PayloadSet {
    PayloadSet::new(Source::List { items: items.iter().map(|item| (*item).to_owned()).collect() })
}

fn all(set: &PayloadSet) -> Vec<String> {
    set.open().unwrap().map(|payload| String::from_utf8(payload.unwrap()).unwrap()).collect()
}

fn shots(raw: &str, kind: Kind, sets: &[PayloadSet]) -> Vec<Shot> {
    Attack::new(raw.as_bytes(), kind, sets).unwrap().collect::<Result<_, _>>().unwrap()
}

fn requests(raw: &str, kind: Kind, sets: &[PayloadSet]) -> Vec<String> {
    shots(raw, kind, sets).into_iter().map(|shot| String::from_utf8(shot.request).unwrap()).collect()
}

#[test]
fn marks_divide_a_request() {
    let template = Template::parse("a=§1§&b=§§&c=\u{ff}".as_bytes()).unwrap();
    assert_eq!(template.positions(), 2);
    assert_eq!(template.fill(&[None, None]), "a=1&b=&c=\u{ff}".as_bytes());
    assert_eq!(template.fill(&[Some(b"x"), None]), "a=x&b=&c=\u{ff}".as_bytes());
    // Bytes that are no text are nothing special.
    assert_eq!(Template::parse(b"\xc2\xa7\xff\xc2\xa7").unwrap().fill(&[None]), b"\xff");
    assert!(Template::parse("a=§1".as_bytes()).unwrap_err().contains("partner"));
    assert_eq!(Template::parse(b"plain").unwrap().positions(), 0);
}

#[test]
fn values_are_marked_by_themselves() {
    let raw = "POST /a?x=1&flag&y=%20 HTTP/1.1\r\nHost: h\r\nCookie: s=abc; t=\r\n\r\nq=1&w=two words";
    let marked = "POST /a?x=§1§&flag&y=§%20§ HTTP/1.1\r\nHost: h\r\nCookie: s=§abc§; t=§§\r\n\r\nq=§1§&w=§two words§";
    assert_eq!(auto_mark(raw.as_bytes()), marked.as_bytes());
    // What was marked before starts anew.
    assert_eq!(auto_mark(marked.as_bytes()), marked.as_bytes());
    assert_eq!(clear_marks(marked.as_bytes()), raw.as_bytes());
    let json = "POST / HTTP/1.1\r\nContent-Type: application/json\r\n\r\n{\"a\": \"x\\\"y\", \"b\": [1, true], \"c\": {\"d\": null}}";
    let marked =
        "POST / HTTP/1.1\r\nContent-Type: application/json\r\n\r\n{\"a\": \"§x\\\"y§\", \"b\": [§1§, §true§], \"c\": {\"d\": §null§}}";
    assert_eq!(auto_mark(json.as_bytes()), marked.as_bytes());
}

#[test]
fn a_sniper_takes_one_position_after_the_other() {
    let found = requests("§a§-§b§", Kind::Sniper, &[list(&["1", "2"])]);
    assert_eq!(found, ["a-b", "1-b", "2-b", "a-1", "a-2"]);
    let shots = shots("§a§-§b§", Kind::Sniper, &[list(&["1", "2"])]);
    assert_eq!(shots.iter().map(|shot| shot.number).collect::<Vec<_>>(), [0, 1, 2, 3, 4]);
    assert_eq!(shots.iter().map(|shot| shot.position).collect::<Vec<_>>(), [None, Some(0), Some(0), Some(1), Some(1)]);
    assert!(shots[0].payloads.is_empty());
    assert_eq!(shots[4].payloads, [b"2".to_vec()]);
}

#[test]
fn a_battering_ram_puts_the_same_everywhere() {
    assert_eq!(requests("§a§-§b§", Kind::BatteringRam, &[list(&["1", "2"])]), ["a-b", "1-1", "2-2"]);
}

#[test]
fn a_pitchfork_goes_through_all_lists_together() {
    let sets = [list(&["1", "2", "3"]), list(&["x", "y"])];
    assert_eq!(requests("§a§-§b§", Kind::Pitchfork, &sets), ["a-b", "1-x", "2-y"]);
}

#[test]
fn a_cluster_bomb_tries_every_combination() {
    let sets = [list(&["1", "2"]), list(&["x", "y"])];
    // The first list turns fastest, as in Burp.
    assert_eq!(requests("§a§-§b§", Kind::ClusterBomb, &sets), ["a-b", "1-x", "2-x", "1-y", "2-y"]);
    assert_eq!(requests("§a§-§b§", Kind::ClusterBomb, &[list(&["1"]), list(&[])]), ["a-b"]);
}

#[test]
fn it_is_known_before_how_many_there_will_be() {
    let count = |kind, sets: &[PayloadSet]| Attack::new("§a§-§b§".as_bytes(), kind, sets).unwrap().total();
    let sets = [list(&["1", "2", "3"]), list(&["x", "y"])];
    assert_eq!(count(Kind::Sniper, &sets[..1]), Some(7));
    assert_eq!(count(Kind::BatteringRam, &sets[..1]), Some(4));
    assert_eq!(count(Kind::Pitchfork, &sets), Some(3));
    assert_eq!(count(Kind::ClusterBomb, &sets), Some(7));
    let endless = PayloadSet::new(Source::Null { count: None });
    assert_eq!(count(Kind::BatteringRam, &[endless]), None);
    // More than can be counted.
    let huge = PayloadSet::new(Source::Brute { alphabet: "abcdefghijklmnopqrstuvwxyz".into(), min: 1, max: 40 });
    assert_eq!(count(Kind::ClusterBomb, &[huge.clone(), huge]), None);
}

#[test]
fn what_cannot_work_is_told_before() {
    let error = |raw: &str, kind, sets: &[PayloadSet]| Attack::new(raw.as_bytes(), kind, sets).err().unwrap();
    assert!(error("plain", Kind::Sniper, &[list(&["1"])]).contains('§'));
    assert!(error("§a§§b§", Kind::Pitchfork, &[list(&["1"])]).contains("2 payload sets"));
    assert!(error("§a", Kind::Sniper, &[list(&["1"])]).contains("partner"));
    let missing = PayloadSet::new(Source::File { path: "/missing/list.txt".into() });
    assert!(error("§a§", Kind::Sniper, &[missing]).contains("list.txt"));
    let empty = PayloadSet::new(Source::Brute { alphabet: String::new(), min: 1, max: 2 });
    assert!(error("§a§", Kind::Sniper, &[empty]).contains("characters"));
    let still = PayloadSet::new(Source::Numbers { from: 1, to: 5, step: 0, digits: 0 });
    assert!(error("§a§", Kind::Sniper, &[still]).contains("step"));
    let mut regex = list(&["1"]);
    regex.steps = vec![Step::Replace { pattern: "(".into(), with: String::new() }.into()];
    assert!(error("§a§", Kind::Sniper, &[regex]).contains("unclosed"));
}

#[test]
fn numbers_and_characters_are_made_as_they_are_needed() {
    let numbers = |from, to, step, digits| all(&PayloadSet::new(Source::Numbers { from, to, step, digits }));
    assert_eq!(numbers(8, 11, 1, 3), ["008", "009", "010", "011"]);
    assert_eq!(numbers(5, 0, -2, 0), ["5", "3", "1"]);
    assert_eq!(numbers(-1, 1, 1, 0), ["-1", "0", "1"]);
    assert_eq!(numbers(i64::MAX - 1, i64::MAX, 1, 0).len(), 2);
    let brute = PayloadSet::new(Source::Brute { alphabet: "aé".into(), min: 1, max: 2 });
    assert_eq!(all(&brute), ["a", "é", "aa", "aé", "éa", "éé"]);
    assert_eq!(brute.count().unwrap(), Some(6));
    assert_eq!(all(&PayloadSet::new(Source::Null { count: Some(3) })), ["", "", ""]);
}

#[test]
fn a_file_is_read_line_by_line_as_it_is() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("danh sách.txt");
    std::fs::write(&path, b"one\r\n\ntwo\xff\nlast").unwrap();
    let set = PayloadSet::new(Source::File { path });
    let found: Vec<_> = set.open().unwrap().map(Result::unwrap).collect();
    assert_eq!(found, [&b"one"[..], b"", b"two\xff", b"last"]);
    assert_eq!(set.count().unwrap(), Some(4));
}

#[test]
fn steps_can_be_left_out() {
    let mut set = PayloadSet::new(Source::List { items: vec!["a".into()] });
    set.steps = vec![Step::Upper.into(), Stage { step: Step::Suffix { text: "b".into() }, off: true }];
    assert_eq!(all(&set), ["A"]);
    let text = serde_json::to_string(&set.steps).unwrap();
    assert_eq!(text, r#"[{"kind":"upper"},{"kind":"suffix","text":"b","off":true}]"#);
    assert_eq!(serde_json::from_str::<Vec<Stage>>(&text).unwrap(), set.steps);
}

#[test]
fn there_are_lists_for_a_quick_look() {
    for name in lists::names() {
        let items = lists::items(name);
        assert!(!items.is_empty(), "{name}");
        let mut once = items.clone();
        once.sort_unstable();
        once.dedup();
        assert_eq!(once.len(), items.len(), "{name}");
    }
    assert!(lists::items("nothing").is_empty());
}

#[test]
fn payloads_go_through_all_steps() {
    let mut set = list(&["Ab c"]);
    let mut check = |steps: Vec<Step>, expected: &str| {
        set.steps = steps.into_iter().map(Stage::from).collect();
        assert_eq!(all(&set), [expected], "{:?}", set.steps);
    };
    check(vec![Step::Prefix { text: "x-".into() }, Step::Suffix { text: "-y".into() }], "x-Ab c-y");
    check(vec![Step::Upper], "AB C");
    check(vec![Step::Lower, Step::Encode { codec: Codec::Base64 }], "YWIgYw==");
    check(vec![Step::Encode { codec: Codec::Hex }, Step::Decode { codec: Codec::Hex }], "Ab c");
    check(vec![Step::Hash { name: "MD5".into() }], &md5(b"Ab c"));
    check(vec![Step::Replace { pattern: "([a-z])".into(), with: "<$1>".into() }], "A<b> <c>");
    // What cannot be decoded stays, as there is still a request to be sent.
    check(vec![Step::Decode { codec: Codec::Hex }], "Ab c");
}

fn md5(bytes: &[u8]) -> String {
    openssl::hash::hash(openssl::hash::MessageDigest::md5(), bytes).unwrap().iter().map(|byte| format!("{byte:02x}")).collect()
}

#[test]
fn signs_that_would_break_a_request_are_encoded() {
    let mut set = list(&["a b&c=/é"]);
    set.encode = " &=".into();
    assert_eq!(all(&set), ["a%20b%26c%3d/é"]);
}

#[test]
fn large_requests_are_marked_quickly() {
    let body = format!("[{}]", (0..100_000).map(|number| number.to_string()).collect::<Vec<_>>().join(","));
    let raw = format!("POST / HTTP/1.1\r\n\r\n{body}");
    let begun = std::time::Instant::now();
    let marked = auto_mark(raw.as_bytes());
    assert_eq!(Template::parse(&marked).unwrap().positions(), 100_000);
    assert_eq!(clear_marks(&marked), raw.as_bytes());
    assert!(begun.elapsed() < std::time::Duration::from_secs(5), "{:?}", begun.elapsed());
}

#[test]
fn a_file_is_only_counted_when_it_has_changed() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("list.txt");
    std::fs::write(&path, "a\nb\n").unwrap();
    let set = PayloadSet::new(Source::File { path: path.clone() });
    assert_eq!((set.count().unwrap(), set.count().unwrap()), (Some(2), Some(2)));
    std::fs::write(&path, "a\nb\nc\n").unwrap();
    assert_eq!(set.count().unwrap(), Some(3));
    std::fs::remove_file(&path).unwrap();
    assert!(set.count().is_err());
}
