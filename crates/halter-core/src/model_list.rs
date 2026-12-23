//! The model servers the user added and the models they used, kept in `models.toml` in Halter's
//! home folder.

use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use thiserror::Error;
use url::Url;

use crate::clock::Clock;
use crate::event::millisecond_time;
use crate::file_lock::FileLock;
use crate::model::{Effort, Provider};
use crate::private_file::{make_private_folder, replace_private_file};
use crate::profile::is_variable_name;
use crate::server_url::ServerUrl;

/// The version of the file that this build reads and writes.
const LIST_VERSION: u32 = 1;

/// How long a change waits while another Halter makes one. A change takes milliseconds.
const LOCK_WAIT: Duration = Duration::from_secs(2);

/// What `models.toml` holds. It never holds a key, only the name of the variable that has it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
// A field that this build does not know would be lost at the next write.
#[serde(deny_unknown_fields)]
pub struct ModelList {
    version: u32,
    /// The servers the user added, in the order they were added.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub servers: Vec<AddedServer>,
    /// The models that were used, the last one first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub used: Vec<UsedModel>,
}

/// A model server that isn't one of the providers Halter knows.
///
/// Being in the list is the user's yes to sending conversations there.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AddedServer {
    /// Where it is reached. No two servers in the list share it.
    pub base_url: ServerUrl,
    /// What a screen calls it.
    pub name: String,
    /// The API format it speaks.
    pub provider: Provider,
    /// The environment variable that holds its key, or none when it needs none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_key_env: Option<String>,
}

/// A model that a session used, with what it takes to use it again.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UsedModel {
    /// The id its provider knows it by.
    pub id: String,
    /// The API format it was reached through.
    pub provider: Provider,
    /// The endpoint, or none for the one of the format's own company.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_url: Option<String>,
    /// The environment variable that holds the key, or none when it needs none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_key_env: Option<String>,
    /// The reasoning effort it was used with, or none for the provider's default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<Effort>,
    /// When it was last used, in UTC to the millisecond.
    #[serde(with = "millisecond_time")]
    pub last_used: Timestamp,
}

/// Why the list could not be read or changed.
#[derive(Debug, Error)]
pub enum ModelListError {
    /// Another Halter was changing the list all the time this one waited.
    #[error("another Halter is changing {}, so try again in a moment", .0.display())]
    InUse(PathBuf),
    /// The file holds something this build does not read. It was left as it is.
    #[error("{} is damaged or from a newer Halter: {problem}", .path.display())]
    NotValid {
        /// The file.
        path: PathBuf,
        /// What is wrong in it.
        problem: String,
    },
    /// A key variable's name isn't one, and may be a key pasted there by mistake. Nothing was
    /// written, and the value is not quoted.
    #[error(
        "a key variable must be the name of an environment variable, such as EXAMPLE_API_KEY: capital letters, digits and '_', not starting with a digit"
    )]
    BadKeyVariable,
    /// The file could not be read.
    #[error("cannot read {}: {source}", .path.display())]
    Unreadable {
        /// The file.
        path: PathBuf,
        /// What the operating system said.
        source: io::Error,
    },
    /// The file could not be written.
    #[error("cannot write {}: {source}", .path.display())]
    NotWritten {
        /// The file.
        path: PathBuf,
        /// What the operating system said.
        source: io::Error,
    },
}

impl Default for ModelList {
    fn default() -> ModelList {
        ModelList {
            version: LIST_VERSION,
            servers: Vec::new(),
            used: Vec::new(),
        }
    }
}

impl ModelList {
    /// Reads the list of the Halter whose home folder is `home`. A missing file is an empty list.
    pub fn read(home: &Path) -> Result<ModelList, ModelListError> {
        let path = list_file(home);
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(source) if source.kind() == io::ErrorKind::NotFound => {
                return Ok(ModelList::default());
            }
            Err(source) => return Err(ModelListError::Unreadable { path, source }),
        };
        let list: ModelList = match toml::from_str(&text) {
            Ok(list) => list,
            Err(error) => {
                let problem = error.message().to_owned();
                return Err(ModelListError::NotValid { path, problem });
            }
        };
        if list.version != LIST_VERSION {
            let problem = format!("its version is {}", list.version);
            return Err(ModelListError::NotValid { path, problem });
        }
        list.check()?;
        Ok(list)
    }

    /// Checks that no key stands where the name of its variable belongs.
    fn check(&self) -> Result<(), ModelListError> {
        let of_servers = self.servers.iter().map(|server| &server.api_key_env);
        let of_models = self.used.iter().map(|model| &model.api_key_env);
        if of_servers
            .chain(of_models)
            .flatten()
            .all(|name| is_variable_name(name))
        {
            Ok(())
        } else {
            Err(ModelListError::BadKeyVariable)
        }
    }

    /// Adds `server` to the list in `home`, in the place of one with the same address. Call it
    /// once the user has agreed that conversations go there.
    ///
    /// A kill part way, a full disk or a dropped future leaves the list whole, with the change or
    /// without it.
    pub async fn add_server(
        home: &Path,
        server: AddedServer,
        clock: &impl Clock,
    ) -> Result<(), ModelListError> {
        change(home, clock, |list| {
            match list
                .servers
                .iter_mut()
                .find(|old| old.base_url == server.base_url)
            {
                Some(old) => *old = server,
                None => list.servers.push(server),
            }
        })
        .await
    }

    /// Puts `model` first among the used models of the list in `home`, in the place of an earlier
    /// use of the same model at the same endpoint, however that is spelled. No endpoint is not the
    /// same as one that is named.
    ///
    /// A kill part way, a full disk or a dropped future leaves the list whole, with the change or
    /// without it.
    pub async fn note_use(
        home: &Path,
        model: UsedModel,
        clock: &impl Clock,
    ) -> Result<(), ModelListError> {
        change(home, clock, |list| {
            list.used.retain(|old| !old.is_same_model(&model));
            list.used.insert(0, model);
        })
        .await
    }
}

impl UsedModel {
    fn is_same_model(&self, other: &UsedModel) -> bool {
        let endpoint = |model: &UsedModel| model.base_url.as_deref().map(one_spelling);
        self.id == other.id && self.provider == other.provider && endpoint(self) == endpoint(other)
    }
}

/// `url` in the form that all its spellings share. A text that is no URL stays as it is.
fn one_spelling(url: &str) -> String {
    let url = Url::parse(url).map_or_else(|_| url.to_owned(), String::from);
    url.trim_end_matches('/').to_owned()
}

fn list_file(home: &Path) -> PathBuf {
    home.join("models.toml")
}

/// Reads the list, lets `make` change it, and writes it, while no other Halter does so.
async fn change(
    home: &Path,
    clock: &impl Clock,
    make: impl FnOnce(&mut ModelList),
) -> Result<(), ModelListError> {
    let path = list_file(home);
    let not_written = |source| ModelListError::NotWritten {
        path: path.clone(),
        source,
    };
    make_private_folder(home).map_err(not_written)?;
    let _lock = FileLock::take(&home.join("models.lock"), LOCK_WAIT, clock)
        .await
        .map_err(not_written)?
        .ok_or_else(|| ModelListError::InUse(path.clone()))?;
    let mut list = ModelList::read(home)?;
    make(&mut list);
    list.check()?;
    let text = toml::to_string(&list).map_err(|error| not_written(io::Error::other(error)))?;
    replace_private_file(&path, &home.join("models.toml.new"), text.as_bytes()).map_err(not_written)
}
