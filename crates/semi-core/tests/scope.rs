use semi_core::scope::{Scope, ScopeRule};

fn rule(include: bool, text: &str) -> ScopeRule {
    ScopeRule { enabled: true, include, text: text.into(), regex: false }
}

fn scope(rules: &[(bool, &str)]) -> Scope {
    Scope { rules: rules.iter().map(|(include, text)| rule(*include, text)).collect() }
}

#[test]
fn without_rules_everything_is_in_scope() {
    assert!(Scope::default().contains("https://example.test/"));
    let only_excluded = scope(&[(false, "example.test")]);
    assert!(only_excluded.contains("https://other.test/") && !only_excluded.contains("https://example.test/x"));
}

#[test]
fn a_host_means_all_of_it_and_nothing_else() {
    let scope = scope(&[(true, "Example.test")]);
    for url in ["https://example.test/", "http://example.test/a?b", "http://EXAMPLE.test:8080/"] {
        assert!(scope.contains(url), "{url}");
    }
    for url in ["https://example.test.evil/", "https://www.example.test/", "https://notexample.test/", "https://evil/example.test"] {
        assert!(!scope.contains(url), "{url}");
    }
}

#[test]
fn scheme_port_and_path_narrow_it() {
    let scope = scope(&[(true, "https://example.test/api")]);
    assert!(scope.contains("https://example.test/api") && scope.contains("https://example.test/api/v1?x"));
    assert!(scope.contains("https://example.test:443/api"));
    for url in ["http://example.test/api", "https://example.test/", "https://example.test:444/api", "https://example.test/API"] {
        assert!(!scope.contains(url), "{url}");
    }
    let port = Scope { rules: vec![rule(true, "example.test:8080")] };
    assert!(port.contains("http://example.test:8080/") && !port.contains("http://example.test/"));
    let six = Scope { rules: vec![rule(true, "http://[::1]:81/")] };
    assert!(six.contains("http://[::1]:81/a") && !six.contains("http://[::1]/a"));
}

#[test]
fn a_star_means_everything_below() {
    let scope = scope(&[(true, "*.example.test")]);
    assert!(scope.contains("https://a.example.test/") && scope.contains("https://a.b.example.test/"));
    assert!(!scope.contains("https://example.test/") && !scope.contains("https://aexample.test/"));
}

#[test]
fn excluding_wins() {
    let scope = scope(&[(true, "example.test"), (false, "example.test/logout")]);
    assert!(scope.contains("https://example.test/") && !scope.contains("https://example.test/logout?now"));
}

#[test]
fn a_rule_that_is_off_does_not_count() {
    let mut scope = scope(&[(true, "example.test")]);
    scope.rules[0].enabled = false;
    assert!(scope.contains("https://other.test/"));
}

#[test]
fn expressions_see_the_whole_address() {
    let mut scope = Scope { rules: vec![ScopeRule { regex: true, ..rule(true, r"^https://[a-z]+\.example\.test/v\d+/") }] };
    assert!(scope.contains("https://api.example.test/v2/x") && !scope.contains("https://api.example.test/x"));
    assert_eq!(scope.problems(), Vec::<(usize, String)>::new());
    // One that is broken must not let everything in.
    scope.rules[0].text = "(".into();
    assert!(!scope.contains("https://api.example.test/v2/x"));
    assert_eq!(scope.problems()[0].0, 0);
}

#[test]
fn a_rule_without_a_host_is_a_problem() {
    for text in ["", "  ", "https://", "https:///x", "ftp://x/"] {
        assert_eq!(scope(&[(true, text)]).problems().len(), 1, "{text:?}");
        assert!(!scope(&[(true, text)]).contains("https://x/"), "{text:?}");
    }
}

#[test]
fn it_survives_being_stored() {
    let scope = scope(&[(true, "a\"\\.test"), (false, "b.test")]);
    assert_eq!(Scope::from_json(&scope.to_json()), Some(scope));
    assert_eq!(Scope::from_json("nonsense"), None);
}

#[test]
fn an_expression_is_fast_for_many_addresses() {
    let rule = ScopeRule { regex: true, ..rule(true, r"^https?://([\w-]+\.)*example\.com(:\d+)?/") };
    let scope = Scope { rules: vec![rule] };
    let begun = std::time::Instant::now();
    for number in 0..20_000 {
        assert!(scope.contains(&format!("https://a.example.com/{number}")));
    }
    assert!(begun.elapsed() < std::time::Duration::from_secs(3), "{:?}", begun.elapsed());
}

#[test]
fn a_scope_that_names_nothing_names_nothing() {
    assert!(Scope::default().contains("https://a.test/") && !Scope::default().names("https://a.test/"));
    assert!(!scope(&[(false, "b.test")]).names("https://a.test/"));
    let named = scope(&[(true, "https://a.test/app"), (false, "https://a.test/app/private")]);
    for fine in ["https://a.test/app", "https://a.test/app/", "https://a.test/app/x?back=/../admin", "https://a.test/app/a%20b"] {
        assert!(named.names(fine), "{fine}");
    }
    for wrong in ["https://a.test/app/../x", "https://a.test/app/%70rivate", "https://a.test/app/a/..%2fprivate", "https://a.test/"] {
        assert!(!named.names(wrong), "{wrong}");
    }
}
