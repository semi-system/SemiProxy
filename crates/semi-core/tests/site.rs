//! The tree of the site map.

use semi_core::site::{Site, is_under};

fn names(site: &Site, path: &[&str]) -> Vec<String> {
    children(site, path, false).into_iter().map(|(name, ..)| name).collect()
}

/// Name, whether there is something below, and whether it was asked for.
fn children(site: &Site, path: &[&str], in_scope: bool) -> Vec<(String, bool, bool)> {
    let path: Vec<_> = path.iter().map(ToString::to_string).collect();
    site.children(&path, in_scope).into_iter().map(|item| (item.name, item.has_children, item.requested)).collect()
}

#[test]
fn addresses_become_a_tree() {
    let mut site = Site::default();
    for address in [
        "https://b.test/",
        "https://a.test/api/v1/users?page=1",
        "https://a.test/api/v1/users?page=2",
        "https://a.test/api/",
        "https://a.test/api/v1/orders/5",
        "http://a.test:8080/x?next=/y/z",
    ] {
        site.add(address, false);
    }
    assert_eq!(names(&site, &[]), ["http://a.test:8080", "https://a.test", "https://b.test"]);
    assert_eq!(children(&site, &["https://b.test"], false), []);
    assert_eq!(children(&site, &["https://a.test"], false), [("api".into(), true, true)]);
    assert_eq!(children(&site, &["https://a.test", "api"], false), [("v1".into(), true, false)]);
    assert_eq!(children(&site, &["https://a.test", "api", "v1"], false), [("orders".into(), true, false), ("users".into(), false, true)]);
    assert_eq!(names(&site, &["http://a.test:8080"]), ["x"]);
    assert_eq!(names(&site, &["nowhere"]), [""; 0]);
    let users = &site.children(&["https://a.test".into(), "api".into(), "v1".into()], false)[1];
    assert_eq!(users.url, "https://a.test/api/v1/users");
}

#[test]
fn only_what_is_in_scope() {
    let mut site = Site::default();
    site.add("https://a.test/in/x", true);
    site.add("https://a.test/out/x", false);
    site.add("https://b.test/", false);
    assert_eq!(children(&site, &[], true), [("https://a.test".into(), true, false)]);
    assert_eq!(children(&site, &["https://a.test"], true), [("in".into(), true, false)]);
}

#[test]
fn a_path_of_only_slashes_is_not_endless() {
    let mut site = Site::default();
    site.add(&format!("https://a.test{}", "/".repeat(60_000)), false);
    let mut path = vec!["https://a.test".to_owned()];
    while let Some(next) = site.children(&path, false).pop() {
        path.push(next.name);
    }
    assert!(path.len() < 50, "{}", path.len());
}

#[test]
fn what_is_under_an_address() {
    for (address, above, under) in [
        ("https://a.test/api/x?y=1", "https://a.test/api/x", true),
        ("https://a.test/api/x/y", "https://a.test/api/x", true),
        ("https://a.test/api/xy", "https://a.test/api/x", false),
        ("https://a.test:444/", "https://a.test", false),
        ("https://a.test/", "https://a.test", true),
        ("https://a.test/api", "https://a.test/api/", false),
    ] {
        assert_eq!(is_under(address, above), under, "{address} {above}");
    }
}
