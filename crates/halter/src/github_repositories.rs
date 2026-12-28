//! Checks what the signed-in user and the GitHub App can access together.

use serde::Deserialize;
use serde_json::Value;

use crate::github_app::{GitHubApp, NoAnswer};

const PAGE_SIZE: usize = 5;
const MAX_PAGES: usize = 4;

/// A repository that `app` may reach as the user whose access token this is, or none.
pub(crate) async fn example_repository(
    app: &GitHubApp,
    access_token: &str,
    refused_hosts: &[String],
) -> Result<Option<String>, String> {
    first_repository(async |path| {
        let said = match app.get(&path, access_token, refused_hosts).await {
            Ok((200, reply)) => return Ok(reply),
            Ok((401, _)) => {
                "GitHub did not accept this sign-in. Press Esc and choose GitHub again to sign in."
            }
            Ok((403, _)) => {
                "GitHub refused the repository check. Check your GitHub account and organization \
                 access, then try again."
            }
            Ok(_) | Err(NoAnswer) => "Halter couldn't check repository access. Try again.",
        };
        Err(said.to_owned())
    })
    .await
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
    // One organization can refuse the check while another has the repository.
    let mut refused = None;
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
            let found = get(format!("/user/installations/{id}/repositories?per_page=1"))
                .await
                .and_then(|reply| {
                    serde_json::from_value::<Repositories>(reply).map_err(unreadable)
                });
            match found.map(|found| found.repositories.into_iter().next()) {
                Ok(Some(repository)) => return Ok(Some(repository.full_name)),
                Ok(None) => {}
                Err(why) => refused = refused.or(Some(why)),
            }
        }
        if installations.total_count <= page * PAGE_SIZE {
            return refused.map_or(Ok(None), Err);
        }
    }
    Err(
        "Halter couldn't verify access across all installations. Check your selected repositories \
         on GitHub and try again."
            .to_owned(),
    )
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::github_app::tests::FakeGitHub;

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
    async fn no_page_is_asked_for_after_the_last_one() {
        let page = json!({"total_count": 10, "installations": []});
        let github = FakeGitHub::new([(200, page.clone()), (200, page)]);
        let found = example_repository(&github.app, "ghu_madeup", &[]).await;
        assert_eq!(found, Ok(None));
        assert_eq!(github.asked().len(), 2);
    }

    #[tokio::test]
    async fn a_failed_check_is_not_a_verified_repository() {
        let found = first_repository(async |_| Ok(json!({"message": "unexpected"}))).await;
        assert!(found.is_err());
    }

    #[tokio::test]
    async fn an_installation_that_refuses_hides_no_repository_of_another() {
        let installations = json!({"total_count": 2, "installations": [{"id": 42}, {"id": 43}]});
        let has_one = json!({"repositories": [{"full_name": "example/test"}]});
        for (second, expected) in [
            ((200, has_one), Ok(Some("example/test".to_owned()))),
            ((200, json!({"repositories": []})), Err(())),
        ] {
            let github = FakeGitHub::new([(200, installations.clone()), (403, json!({})), second]);
            let found = example_repository(&github.app, "ghu_madeup", &[]).await;
            assert_eq!(found.map_err(|_| ()), expected);
            assert_eq!(
                github.asked()[1],
                "GET /user/installations/42/repositories?per_page=1  Bearer ghu_madeup"
            );
        }
    }

    #[tokio::test]
    async fn a_sign_in_that_github_refuses_leads_back_to_signing_in() {
        let github = FakeGitHub::new([(401, json!({}))]);
        let why = example_repository(&github.app, "ghu_madeup", &[]).await;
        assert!(why.unwrap_err().contains("choose GitHub again"));
    }
}
