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
use crate::sha256::is_sha256_hex;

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
    /// The models on this machine that Halter can run itself, in the order they were added.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub local: Vec<LocalModel>,
    /// The models whose download has not ended, in the order they were begun.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unfinished: Vec<UnfinishedModel>,
}

/// A model that the user agreed to download, with all that was settled about it before.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UnfinishedModel {
    /// What Halter will call it.
    pub id: String,
    /// Its repository, such as `example-lab/example-8b-GGUF`.
    pub repository: String,
    /// The exact version of the repository, as 40 hexadecimal digits.
    pub commit: String,
    /// Its files, the first part first. No two models in the list share the first.
    pub files: Vec<UnfinishedFile>,
    /// The context window it gets on this machine, in tokens.
    pub window_tokens: u64,
    /// The one chat template to run it with, or none to let llama.cpp choose among those in its file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template: Option<String>,
}

/// A file of a repository, as its page listed it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UnfinishedFile {
    /// Its path in the repository.
    pub path: String,
    /// Its size in bytes.
    pub bytes: u64,
    /// The SHA-256 checksum it has to have, in small letters.
    pub sha256: String,
}

/// A model on this machine that Halter can run itself.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LocalModel {
    /// What Halter calls it.
    pub id: String,
    /// Its files, the first part first. The checksum of the first is the one in a profile, and no
    /// two models in the list share it.
    pub files: Vec<LocalFile>,
    /// The context window it gets on this machine, in tokens.
    pub window_tokens: u64,
    /// The one chat template to run it with, or none to let llama.cpp choose among those in its file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template: Option<String>,
    /// What its test told, or none before its first run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub test: Option<ModelTest>,
}

/// What the short test of a model on this machine told.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelTest {
    /// How its call to a made-up tool went.
    pub tool_calls: ToolCalls,
    /// How fast it is, where it answered at all.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speed: Option<ModelSpeed>,
}

/// Whether a model can call a tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolCalls {
    /// It made the call it was asked for.
    Work,
    /// It answered without the call or with a wrong one, twice.
    Fail,
    /// It was still writing when its time or its room was up.
    Unclear,
}

/// How fast a model is on this machine, in tokens per second and never 0.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelSpeed {
    /// How fast it reads what is in no cache.
    pub prompt_processing: u64,
    /// How fast it writes.
    pub generation: u64,
}

/// A file of a model, as it was when Halter last read all of it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LocalFile {
    /// Where it is, from the root folder.
    pub path: PathBuf,
    /// Its size in bytes.
    pub bytes: u64,
    /// Its SHA-256 checksum in small letters.
    pub sha256: String,
    /// When it was last written to, in UTC to the millisecond.
    #[serde(with = "millisecond_time")]
    pub changed: Timestamp,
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
    /// The checksum of its file, or none for a model that Halter doesn't run itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_sha256: Option<String>,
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
    /// A model on this machine has no file, or one without a path from the root folder or without
    /// a checksum. Nothing was written.
    #[error("the model {0} needs a file with its whole path and its SHA-256 checksum")]
    BadLocalModel(String),
    /// A model to download has no file, or one without a checksum or whose path leads out of its
    /// folder. Nothing was written.
    #[error("the download of the model {0} is not described well enough to go on")]
    BadUnfinishedModel(String),
    /// A model on this machine has an empty chat template, for which llama.cpp would take the one in
    /// its file. Nothing was written.
    #[error("the chat template of the model {0} is empty")]
    EmptyTemplate(String),
    /// The first file is that of this model in the list, and another file is not. Nothing was
    /// written.
    #[error(
        "its first file is that of the model {0}, which Halter has, and its other files differ"
    )]
    OtherParts(String),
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
            local: Vec::new(),
            unfinished: Vec::new(),
        }
    }
}

impl ModelList {
    /// The list's file in the home folder `home`.
    pub fn file_in(home: &Path) -> PathBuf {
        home.join("models.toml")
    }

    /// Reads the list of the Halter whose home folder is `home`. A missing file is an empty list.
    pub fn read(home: &Path) -> Result<ModelList, ModelListError> {
        let path = ModelList::file_in(home);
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

    /// Checks that no key stands where the name of its variable belongs, that each model on this
    /// machine can be told from any other file, and that a template has text.
    fn check(&self) -> Result<(), ModelListError> {
        let of_servers = self.servers.iter().map(|server| &server.api_key_env);
        let of_models = self.used.iter().map(|model| &model.api_key_env);
        if of_servers
            .chain(of_models)
            .flatten()
            .any(|name| !is_variable_name(name))
        {
            return Err(ModelListError::BadKeyVariable);
        }
        let is_known = |file: &LocalFile| file.path.is_absolute() && is_sha256_hex(&file.sha256);
        for model in &self.unfinished {
            if !model.is_whole() {
                return Err(ModelListError::BadUnfinishedModel(model.id.clone()));
            }
            check_template(&model.id, model.template.as_deref())?;
        }
        for model in &self.local {
            if model.files.is_empty() || !model.files.iter().all(is_known) {
                return Err(ModelListError::BadLocalModel(model.id.clone()));
            }
            check_template(&model.id, model.template.as_deref())?;
        }
        Ok(())
    }

    /// Fails when a model in the list has the first of `files` and differs in another. Profiles name a
    /// model by its first file alone, so one of the two would run in the place of the other.
    fn refuse_other_parts(&self, files: &[&str]) -> Result<(), ModelListError> {
        let local = self.local.iter();
        let local = local.map(|it| (&it.id, checksums(&it.files)));
        let unfinished = self.unfinished.iter().map(|it| {
            let files = it.files.iter().map(|file| file.sha256.as_str());
            (&it.id, files.collect())
        });
        let mut same_first = local
            .chain(unfinished)
            .filter(|(_, has)| has.first() == files.first());
        match same_first.find(|(_, has)| has != files) {
            Some((id, _)) => Err(ModelListError::OtherParts(id.clone())),
            None => Ok(()),
        }
    }

    /// The model on this machine whose first file has the checksum `file_sha256`.
    pub fn local_model(&self, file_sha256: &str) -> Option<&LocalModel> {
        self.local
            .iter()
            .find(|model| model.file_sha256() == Some(file_sha256))
    }

    /// Adds `model` to the list in `home`, in the place of one with the same files, whose download
    /// has ended with it. Call it once Halter has read all of the files and refused none. Fails when
    /// a model in the list shares only its first file.
    ///
    /// A kill part way, a full disk or a dropped future leaves the list whole, with the change or
    /// without it.
    pub async fn add_local_model(
        home: &Path,
        model: LocalModel,
        clock: &impl Clock,
    ) -> Result<(), ModelListError> {
        change(home, clock, |list| {
            list.refuse_other_parts(&checksums(&model.files))?;
            let file = model.file_sha256();
            list.unfinished.retain(|it| it.file_sha256() != file);
            match list
                .local
                .iter_mut()
                .find(|old| old.file_sha256() == model.file_sha256())
            {
                Some(old) => *old = model,
                None => list.local.push(model),
            }
            Ok(())
        })
        .await
    }

    /// Adds the download of `model` to the list in `home`, in the place of one with the same
    /// files. Call it once the user has agreed, before the first byte. Fails when a model in the list
    /// shares only its first file.
    ///
    /// A kill part way, a full disk or a dropped future leaves the list whole, with the change or
    /// without it.
    pub async fn add_unfinished(
        home: &Path,
        model: UnfinishedModel,
        clock: &impl Clock,
    ) -> Result<(), ModelListError> {
        change(home, clock, |list| {
            let files: Vec<_> = model.files.iter().map(|it| it.sha256.as_str()).collect();
            list.refuse_other_parts(&files)?;
            match list
                .unfinished
                .iter_mut()
                .find(|old| old.file_sha256() == model.file_sha256())
            {
                Some(old) => *old = model,
                None => list.unfinished.push(model),
            }
            Ok(())
        })
        .await
    }

    /// Takes the model whose first file has the checksum `file_sha256` off the list in `home`, with its
    /// uses and its download. Leaves the list as it is when it has none.
    ///
    /// A kill part way, a full disk or a dropped future leaves the list whole, with the change or
    /// without it.
    pub async fn forget_model(
        home: &Path,
        file_sha256: &str,
        clock: &impl Clock,
    ) -> Result<(), ModelListError> {
        change(home, clock, |list| {
            let file = Some(file_sha256);
            list.local.retain(|it| it.file_sha256() != file);
            list.unfinished.retain(|it| it.file_sha256() != file);
            list.used.retain(|it| it.file_sha256.as_deref() != file);
            Ok(())
        })
        .await
    }

    /// Notes what the test of the model with the first file `file_sha256` told, when the list in
    /// `home` has it. The rest of the list stays as it is now.
    ///
    /// A kill part way, a full disk or a dropped future leaves the list whole, with the change or
    /// without it.
    pub async fn note_test(
        home: &Path,
        file_sha256: &str,
        test: ModelTest,
        clock: &impl Clock,
    ) -> Result<(), ModelListError> {
        change(home, clock, |list| {
            let mut local = list.local.iter_mut();
            if let Some(model) = local.find(|it| it.file_sha256() == Some(file_sha256)) {
                model.test = Some(test);
            }
            Ok(())
        })
        .await
    }

    /// Notes the new dates of `files`, which Halter has read all of and found unchanged, at each
    /// model in the list in `home` that has these files. The rest of the list stays as it is now.
    ///
    /// A kill part way, a full disk or a dropped future leaves the list whole, with the change or
    /// without it.
    pub async fn note_dates(
        home: &Path,
        files: &[LocalFile],
        clock: &impl Clock,
    ) -> Result<(), ModelListError> {
        let known_by = |file: &LocalFile| (file.path.clone(), file.sha256.clone());
        change(home, clock, |list| {
            for model in &mut list.local {
                let known = model.files.iter().map(known_by);
                if known.eq(files.iter().map(known_by)) {
                    model.files = files.to_vec();
                }
            }
            Ok(())
        })
        .await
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
            Ok(())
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
            Ok(())
        })
        .await
    }
}

impl LocalModel {
    /// The checksum of its first file, by which a profile names it.
    pub fn file_sha256(&self) -> Option<&str> {
        self.files.first().map(|file| file.sha256.as_str())
    }
}

impl UnfinishedModel {
    /// The checksum of its first file, by which a profile will name it.
    pub fn file_sha256(&self) -> Option<&str> {
        self.files.first().map(|file| file.sha256.as_str())
    }

    /// Whether it says where its files are, without leading out of a folder, and how to check them.
    fn is_whole(&self) -> bool {
        let commit = self.commit.as_bytes();
        let is_known =
            |file: &UnfinishedFile| stays_inside(&file.path) && is_sha256_hex(&file.sha256);
        !self.files.is_empty()
            && self.files.iter().all(is_known)
            && self.repository.split('/').count() == 2
            && stays_inside(&self.repository)
            && commit.len() == 40
            && commit.iter().all(u8::is_ascii_hexdigit)
    }
}

/// Whether each step of `path` goes into a folder or to a file, and none out of one.
fn stays_inside(path: &str) -> bool {
    path.split('/').all(|step| !matches!(step, "" | "." | ".."))
}

/// Fails for an empty `template` of the model `id`, for which llama.cpp would take the one in its
/// file.
fn check_template(id: &str, template: Option<&str>) -> Result<(), ModelListError> {
    if template.is_some_and(|template| template.trim().is_empty()) {
        return Err(ModelListError::EmptyTemplate(id.to_owned()));
    }
    Ok(())
}

impl LocalFile {
    /// The file at `path` as it is now, for a caller that knows its checksum to be `sha256`. Fails
    /// when there is no such file.
    pub fn at(path: PathBuf, sha256: String) -> io::Result<LocalFile> {
        let about = std::fs::metadata(&path)?;
        if !about.is_file() {
            return Err(io::Error::other("it is not a file"));
        }
        let changed = Timestamp::try_from(about.modified()?).map_err(io::Error::other)?;
        Ok(LocalFile {
            path,
            bytes: about.len(),
            sha256,
            changed: Timestamp::from_millisecond(changed.as_millisecond())
                .map_err(io::Error::other)?,
        })
    }
}

impl UsedModel {
    fn is_same_model(&self, other: &UsedModel) -> bool {
        let endpoint = |model: &UsedModel| model.base_url.as_deref().map(one_spelling);
        self.id == other.id
            && self.provider == other.provider
            && self.file_sha256 == other.file_sha256
            && endpoint(self) == endpoint(other)
    }
}

/// `url` in the form that all its spellings share. A text that is no URL stays as it is.
fn one_spelling(url: &str) -> String {
    let url = Url::parse(url).map_or_else(|_| url.to_owned(), String::from);
    url.trim_end_matches('/').to_owned()
}

fn checksums(files: &[LocalFile]) -> Vec<&str> {
    files.iter().map(|file| file.sha256.as_str()).collect()
}

/// Reads the list, lets `make` change it, and writes it, while no other Halter does so. When `make`
/// fails, nothing is written.
async fn change(
    home: &Path,
    clock: &impl Clock,
    make: impl FnOnce(&mut ModelList) -> Result<(), ModelListError>,
) -> Result<(), ModelListError> {
    let path = ModelList::file_in(home);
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
    make(&mut list)?;
    list.check()?;
    let text = toml::to_string(&list).map_err(|error| not_written(io::Error::other(error)))?;
    replace_private_file(&path, &home.join("models.toml.new"), text.as_bytes()).map_err(not_written)
}
