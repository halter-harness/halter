//! Checks what the signed-in user and the GitHub App can access together.

use halter_core::policy::Policy;
use halter_mcp::HostedServer;
use serde::Deserialize;
use serde_json::Value;

use crate::hosted_servers::refused_hosts;

const APP_SLUG: Option<&str> = option_env!("HALTER_GITHUB_APP_SLUG");
const API: &str = "https://api.github.com";
const PAGE_SIZE: usize = 5;
const MAX_PAGES: usize = 4;

pub(crate) fn installation_url() -> Option<String> {
    APP_SLUG.and_then(install_page)
}

fn install_page(slug: &str) -> Option<String> {
    ((1..=100).contains(&slug.len())
        && slug
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-'))
    .then(|| format!("https://github.com/apps/{slug}/installations/new"))
}

pub(crate) async fn example_repository(
    policy: &Policy,
    access_token: &str,
) -> Result<Option<String>, String> {
    let refused = refused_hosts(policy);
    first_repository(async |path| {
        let host = HostedServer::new(&format!("{API}{path}"), Some(access_token), &refused)
            .map_err(|why| format!("Halter can't check repository access: {why}."))?;
        match host.get_json().await {
            Ok((200, reply)) => Ok(reply),
            Ok((401, _)) => Err("GitHub did not accept this sign-in.".to_owned()),
            Ok((403, _)) => Err("GitHub refused the repository check. Check your GitHub account and organization access, then try again.".to_owned()),
            Ok(_) | Err(_) => Err("Halter couldn't check repository access. Try again.".to_owned()),
        }
    }).await
}

#[derive(Deserialize)]
struct Installations {
    total_count: usize,
    installations: Vec<Installation>,
}

#[derive(Deserialize)]
struct Installation {
    id: u64,
    suspended_at: Option<String>,
}

#[derive(Deserialize)]
struct Repositories {
    repositories: Vec<Repository>,
}

#[derive(Deserialize)]
struct Repository {
    full_name: String,
}

async fn first_repository(
    get: impl AsyncFn(String) -> Result<Value, String>,
) -> Result<Option<String>, String> {
    let unreadable = |_| "GitHub sent an unreadable repository access response.".to_owned();
    for page in 1..=MAX_PAGES {
        let reply = get(format!(
            "/user/installations?per_page={PAGE_SIZE}&page={page}"
        ))
        .await?;
        let installations: Installations = serde_json::from_value(reply).map_err(unreadable)?;
        for installation in installations.installations {
            if installation.suspended_at.is_some() {
                continue;
            }
            let id = installation.id;
            let reply = get(format!("/user/installations/{id}/repositories?per_page=1")).await?;
            let repos: Repositories = serde_json::from_value(reply).map_err(unreadable)?;
            if let Some(repo) = repos.repositories.into_iter().next() {
                return Ok(Some(repo.full_name));
            }
        }
        if installations.total_count <= page * PAGE_SIZE {
            return Ok(None);
        }
    }
    Err("Halter couldn't verify access across all installations. Check your selected repositories on GitHub and try again.".to_owned())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn installation_link_stays_on_the_apps_page_on_github() {
        assert_eq!(
            install_page("halter-test").as_deref(),
            Some("https://github.com/apps/halter-test/installations/new")
        );
        for slug in ["", "../login", "a?b", "a%2fb", "a\\b", "a/b"] {
            assert_eq!(install_page(slug), None);
        }
    }

    #[tokio::test]
    async fn authorization_without_an_accessible_repository_is_not_enough() {
        let found = first_repository(async |path| match path.as_str() {
            "/user/installations?per_page=5&page=1" => Ok(json!({
                "total_count": 2, "installations": [{"id": 42}, {"id": 43, "suspended_at": "2026-01-01"}]
            })),
            "/user/installations/42/repositories?per_page=1" => Ok(json!({"repositories": []})),
            _ => panic!("unexpected request: {path}"),
        }).await.unwrap();

        assert_eq!(found, None);
    }

    #[tokio::test]
    async fn a_repository_in_a_later_installation_counts() {
        let found = first_repository(async |path| match path.as_str() {
            "/user/installations?per_page=5&page=1" => Ok(json!({
                "total_count": 2, "installations": [{"id": 42}, {"id": 43}]
            })),
            "/user/installations/42/repositories?per_page=1" => Ok(json!({"repositories": []})),
            "/user/installations/43/repositories?per_page=1" => {
                Ok(json!({"repositories": [{"full_name": "example/test"}]}))
            }
            _ => panic!("unexpected request: {path}"),
        })
        .await
        .unwrap();

        assert_eq!(found.as_deref(), Some("example/test"));
    }

    #[tokio::test]
    async fn a_failed_check_is_not_a_verified_repository() {
        let found = first_repository(async |_| Ok(json!({"message": "unexpected"}))).await;
        assert!(found.is_err());
    }
}
