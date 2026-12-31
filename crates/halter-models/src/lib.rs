//! Halter's model adapters, one for each provider API.
//!
//! No provider's types, errors or field names leave this crate.

mod anthropic;
mod api_key;
mod cache_life;
mod client;
mod download;
mod error_response;
mod file_check;
mod files_on_disk;
mod hugging_face;
mod key_check;
mod known_publishers;
mod limited_body;
mod llama_model;
mod llama_program;
mod local_servers;
mod model_download;
mod model_file;
mod model_fit;
mod model_trial;
mod openai_compatible;
mod openai_responses;
mod picture_data;
mod providers;
mod remote_files;
mod request_text;
mod setup_error;
mod sse;
mod template_rule;
mod this_machine;
mod tool_call_ids;
#[cfg(test)]
mod turn_requests;

pub use anthropic::{ANTHROPIC_BASE_URL, AnthropicModel};
pub use cache_life::{CacheLife, cache_life};
pub use download::{DownloadError, download_text};
pub use files_on_disk::{
    FileProblem, ModelOnDisk, folders_of_models, header_of, model_at, models_on_disk,
};
pub use hugging_face::{
    FoundModels, HeaderError, HubError, HubFiles, HuggingFace, ModelLink, ModelPage, ModelVersion,
    RepositoryFile, SearchText,
};
pub use key_check::{KeyCheck, KeyCheckKind, KeyVerdict, check_key};
pub use known_publishers::KnownPublisher;
pub use llama_model::{LlamaModel, LlamaSetup, NO_TOOL_CALLS, NotTested, while_no_model_runs};
pub use llama_program::{ProgramArchive, ProgramError, ProgramSource};
pub use local_servers::{
    CannotUse, LocalModel, LocalServer, LocalServerKind, SMALLEST_WINDOW, USUAL_PORTS,
    local_server_at, local_servers,
};
pub use model_download::{
    DownloadProgress, DownloadStage, KEPT_FREE, ModelDownloadError, ModelFolder, WantedModel,
    checksum, free_space,
};
pub use model_file::{
    ChatTemplate, ConversationMemory, MOST_HEADER_BYTES, ModelFile, ModelFileError, ModelPart,
    read_model_file,
};
pub use model_fit::{Fit, Machine, ModelChip, ModelFit, model_fit};
pub use openai_compatible::{OpenaiCompatibleModel, PicturePlace};
pub use openai_responses::{OPENAI_BASE_URL, OpenaiResponsesModel};
pub use providers::{KNOWN_PROVIDERS, KnownProvider};
pub use setup_error::SetupError;
pub use template_rule::{MakerTemplate, TemplateRule, WhyReading, template_in, template_rule};
pub use this_machine::UnknownMemory;
