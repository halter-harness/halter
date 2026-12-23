//! What must hold for every provider in Halter's list.

use std::collections::HashSet;

use halter_models::{KNOWN_PROVIDERS, KnownProvider};
use reqwest::Url;

fn host(url: &str) -> String {
    let url = Url::parse(url).expect("the list holds only URLs");
    url.host_str().expect("an https URL has a host").to_owned()
}

#[test]
fn every_address_is_https_and_belongs_to_one_provider() {
    let mut hosts = HashSet::new();
    for provider in &KNOWN_PROVIDERS {
        for url in [provider.base_url, provider.key_page, provider.key_check.url] {
            assert!(url.starts_with("https://"), "{url}");
            assert!(Url::parse(url).is_ok(), "{url}");
        }
        assert!(hosts.insert(host(provider.base_url)), "{}", provider.name);
    }
}

#[test]
fn a_key_is_checked_at_the_company_that_serves_the_models() {
    let company = |url: &str| {
        let host = host(url);
        let parts: Vec<&str> = host.rsplit('.').take(2).collect();
        format!("{}.{}", parts[1], parts[0])
    };
    for provider in &KNOWN_PROVIDERS {
        assert_eq!(
            company(provider.key_check.url),
            company(provider.base_url),
            "{}",
            provider.name
        );
    }
}

#[test]
fn each_key_name_belongs_to_one_provider() {
    let mut names = HashSet::new();
    for provider in &KNOWN_PROVIDERS {
        assert!(!provider.key_names.is_empty(), "{}", provider.name);
        for name in provider.key_names {
            assert!(names.insert(name), "{name}");
        }
    }
}

#[test]
fn a_provider_is_found_by_the_host_of_a_url() {
    let name = |url: &str| KnownProvider::at(url).map(|provider| provider.name);
    for provider in &KNOWN_PROVIDERS {
        assert_eq!(name(provider.base_url), Some(provider.name));
    }
    assert_eq!(name("https://API.DeepSeek.com/v1"), Some("DeepSeek"));
    assert_eq!(name("https://api.together.xyz/v1"), Some("Together"));
    for unknown in [
        "https://api.deepseek.com.example.com",
        "https://example.com/api.deepseek.com",
        "https://api.deepseek.com@example.com",
        "http://localhost:11434/v1",
        "api.deepseek.com",
    ] {
        assert_eq!(name(unknown), None, "{unknown}");
    }
}

#[test]
fn the_most_usual_key_variable_that_is_set_is_found() {
    let google = KnownProvider::at("https://generativelanguage.googleapis.com").unwrap();
    assert_eq!(google.key_set(|_| true), Some("GEMINI_API_KEY"));
    assert_eq!(
        google.key_set(|name| name == "GOOGLE_API_KEY" || name == "OPENAI_API_KEY"),
        Some("GOOGLE_API_KEY")
    );
    assert_eq!(google.key_set(|name| name == "OPENAI_API_KEY"), None);
}
