//! Pushes one branch to GitHub for the model, which never sees the user's login.
//!
//! Commands can write the project's `.git`, so nothing it says is taken on trust. The commits to push
//! are copied into a repository of Halter's own, where git works out every object's id from its
//! bytes. What the user is told comes from there, and those same bytes are what is sent.

pub mod ci_files;
pub mod key_search;
pub mod look;
pub mod look_job;
mod own_repository;
pub mod push_facts;
pub mod push_server;
pub mod push_tool;
