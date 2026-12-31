//! Writes one changed setting into the text of a policy file, with the rest left as it was.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use serde::de::IntoDeserializer;
use serde::{Deserialize, Serialize};
use toml_edit::ser::ValueSerializer;
use toml_edit::{Array, ArrayOfTables, DocumentMut, InlineTable, Item, Key, Table, Value};

use crate::policy::extension_settings::{GITHUB_SERVER, HookTable, hook_settings};
use crate::policy::setting_change::PolicyChange;
use crate::policy::{PolicyError, ServerPlace, applied_folder, expand, name_list};
use crate::tool_word::ToolWord;

/// The project a server is switched in or a host is allowed in.
#[derive(Clone, Copy)]
pub(super) struct ProjectFolder<'a> {
    /// The project's folder, with its links followed.
    pub(super) workspace: &'a Path,
    /// What a `~` at the start of a path in the file stands for.
    pub(super) home: Option<&'a Path>,
}

/// `text`, which reads as a policy, with `change` made, or none where the layout of the file has
/// no place for it. The caller checks that the result says what was wanted.
///
/// `is_made` says whether a text already gives the setting its new value.
pub(super) fn changed_text(
    text: &str,
    change: &PolicyChange,
    project: ProjectFolder<'_>,
    is_made: impl Fn(&str) -> Result<bool, PolicyError>,
) -> Result<Option<String>, PolicyError> {
    // The editor writes every line end as a plain one.
    if !text.contains('\r') {
        return edited(text, change, project, is_made);
    }
    let plain = text.replace("\r\n", "\n");
    let with_returns = |plain: &str| plain.replace('\n', "\r\n");
    if with_returns(&plain) != text {
        return Ok(None);
    }
    Ok(edited(&plain, change, project, is_made)?.map(|text| with_returns(&text)))
}

fn edited(
    text: &str,
    change: &PolicyChange,
    project: ProjectFolder<'_>,
    is_made: impl Fn(&str) -> Result<bool, PolicyError>,
) -> Result<Option<String>, PolicyError> {
    Ok(match change {
        PolicyChange::WhenAsked(who) => with_top_key(text, "when_asked", written(who)),
        PolicyChange::Checkpoints(on) => with_key(text, "checkpoints", "enabled", *on),
        PolicyChange::CheckpointDays(days) => {
            with_key(text, "checkpoints", "keep_days", i64::from(*days))
        }
        PolicyChange::WaitForModel(minutes) => with_top_key(
            text,
            "wait_for_model_minutes",
            Value::from(i64::from(*minutes)),
        ),
        PolicyChange::Search(on) => with_key(text, "search", "enabled", *on),
        PolicyChange::NoteProposals(on) => with_key(text, "notes", "propose", *on),
        PolicyChange::Explorers(on) => with_key(text, "explore", "enabled", *on),
        PolicyChange::Advisor(on) => with_key(text, "advisor", "enabled", *on),
        PolicyChange::NamedAdvisor(advisor) => project
            .as_written(&advisor.profile)
            .and_then(|profile| with_key(text, "advisor", "profile", profile))
            .and_then(|text| with_key(&text, "advisor", "enabled", advisor.enabled)),
        PolicyChange::OnlyLocal(on) => with_key(text, "rules", "local_only", *on),
        PolicyChange::NewServer { name, place } => with_server(text, name, place),
        PolicyChange::GitHubConnection(connection) => {
            with_server_key(text, GITHUB_SERVER, "github_connection", connection)
        }
        PolicyChange::ToolsOff { server, tools } => with_tools_off(text, server, tools),
        PolicyChange::Server { name, on: false } => with_name(text, project, "mcp_off", name),
        PolicyChange::Server { name, on: true } => {
            match without_name(text, project, "mcp_off", name) {
                // The table of a folder above may have it off, or none may have it on.
                Some(text) if !is_made(&text)? => with_name(&text, project, "mcp", name),
                text => text,
            }
        }
        PolicyChange::Skill { name, on: false } => with_name(text, project, "skills_off", name),
        PolicyChange::Skill { name, on: true } => without_name(text, project, "skills_off", name),
        PolicyChange::Host {
            host,
            allowed: true,
        } => with_name(text, project, "public_hosts", host),
        PolicyChange::Host {
            host,
            allowed: false,
        } => without_name(text, project, "public_hosts", host),
        PolicyChange::HideFiles { files } => with_names(text, project, "hidden", files),
        PolicyChange::LeaveReadable { files } => with_names(text, project, "left_readable", files),
        PolicyChange::Hook { hook, on } => with_hook(text, project, hook, *on),
        PolicyChange::Tool { server, tool, word } => with_tool_word(text, server, tool, *word),
    })
}

/// A word such as `ask`, as the file writes it.
fn written(word: impl Serialize) -> Value {
    word.serialize(ValueSerializer::new())
        .expect("a word is written as its name")
}

fn document(text: &str) -> Option<DocumentMut> {
    text.parse().ok()
}

/// `text` with a key set that stands above every table.
fn with_top_key(text: &str, key: &str, value: Value) -> Option<String> {
    let mut document = document(text)?;
    set(document.as_item_mut(), key, value)?;
    Some(document.to_string())
}

/// `text` with a key of a table set. A missing table is added at the end.
fn with_key(text: &str, table: &str, key: &str, value: impl Into<Value>) -> Option<String> {
    let value = value.into();
    let mut document = document(text)?;
    let Some(item) = document.get_mut(table) else {
        return Some(with_lines_at_the_end(
            text,
            &format!("[{table}]\n{key} = {value}\n"),
        ));
    };
    set(item, key, value)?;
    Some(document.to_string())
}

/// `text` with `name` added to a list in the project's own table. A missing table is added at the
/// end.
fn with_name(text: &str, project: ProjectFolder<'_>, list: &str, name: &str) -> Option<String> {
    with_names(text, project, list, &[name.to_owned()])
}

/// `text` with each of `names` that is not there yet added to a list in the project's own table.
/// A missing table is added at the end.
fn with_names(
    text: &str,
    project: ProjectFolder<'_>,
    list: &str,
    names: &[String],
) -> Option<String> {
    let mut document = document(text)?;
    // A list of tables on one line takes no table of its own further down.
    if document.get("project").is_some_and(Item::is_value) {
        return None;
    }
    let Some(table) = own_tables(&mut document, project).next() else {
        let path = Value::from(project.path()?);
        let names: Array = names.iter().collect();
        return Some(with_lines_at_the_end(
            text,
            &format!("[[project]]\npath = {path}\n{list} = {names}\n"),
        ));
    };
    let listed = table
        .entry(list)
        .or_insert_with(|| Item::Value(Value::Array(Array::new())))
        .as_array_mut()?;
    for name in names {
        if !listed.iter().any(|value| value.as_str() == Some(name)) {
            name_list::add(listed, name);
        }
    }
    Some(document.to_string())
}

/// `text` with `name` taken off a list in the project's own tables.
fn without_name(text: &str, project: ProjectFolder<'_>, list: &str, name: &str) -> Option<String> {
    let mut document = document(text)?;
    for table in own_tables(&mut document, project) {
        if let Some(names) = table.get_mut(list).and_then(Item::as_array_mut) {
            name_list::remove(names, name);
        }
    }
    Some(document.to_string())
}

/// `text` with a key set in the table of a server that is there.
fn with_server_key(text: &str, server: &str, key: &str, value: &str) -> Option<String> {
    let mut document = document(text)?;
    let table = document.get_mut("mcp")?.get_mut(server)?;
    set(table, key, Value::from(value))?;
    Some(document.to_string())
}

/// `text` with the table of a new server at its end.
fn with_server(text: &str, name: &str, place: &ServerPlace) -> Option<String> {
    let document = document(text)?;
    // A table on one line takes no table of its own further down.
    if document.get("mcp").is_some_and(Item::is_value) {
        return None;
    }
    Some(with_lines_at_the_end(text, &server_table(name, place)))
}

/// The lines that set up the server `name` at `place`, as the policy file takes them.
pub fn server_table(name: &str, place: &ServerPlace) -> String {
    let list = |words: &[String]| Value::from_iter(words).to_string();
    let mut lines = vec![format!("[mcp.{}]", Key::new(name))];
    match place {
        ServerPlace::Local(local) => {
            lines.push(format!("command = {}", list(&local.command)));
            if !local.credentials.is_empty() {
                lines.push(format!("credentials = {}", list(&local.credentials)));
            }
            if !local.hosts.is_empty() {
                lines.push(format!("hosts = {}", list(&local.hosts)));
            }
        }
        ServerPlace::Hosted { url, token } => {
            lines.push(format!("url = {}", Value::from(url.as_str())));
            if let Some(token) = token {
                lines.push(format!("token = {}", Value::from(token)));
            }
        }
        ServerPlace::GitHub { connection } => {
            lines.push(format!("github_connection = {}", Value::from(connection)));
        }
    }
    lines.join("\n") + "\n"
}

/// `text` with those of a server's `tools` added that it doesn't name yet, each off and on a line of
/// its own.
fn with_tools_off(text: &str, server: &str, tools: &BTreeSet<String>) -> Option<String> {
    let mut document = document(text)?;
    let server = document.get_mut("mcp")?.get_mut(server)?;
    if server.get("tools").is_some()
        && let Some(named) = server.get_mut("tools")
    {
        for tool in tools {
            if named.as_table_like()?.get(tool).is_none() {
                set(named, tool, written(ToolWord::Off))?;
            }
        }
        return Some(document.to_string());
    }
    let words = tools.iter().map(|tool| (tool, written(ToolWord::Off)));
    if let Some(table) = server.as_table_mut() {
        table.insert("tools", Item::Table(words.collect()));
    } else {
        let table = server.as_inline_table_mut()?;
        table.insert("tools", Value::InlineTable(words.collect()));
    }
    Some(document.to_string())
}

/// `text` with the word on a server's tool set. A list of names alone becomes one with words.
fn with_tool_word(text: &str, server: &str, tool: &str, word: ToolWord) -> Option<String> {
    let mut document = document(text)?;
    let server = document
        .get_mut("mcp")?
        .get_mut(server)?
        .as_table_like_mut()?;
    if server.get("tools").is_none() {
        server.insert("tools", Item::Value(InlineTable::new().into()));
    }
    let tools = server.get_mut("tools")?;
    if let Some(names) = tools.as_array_mut() {
        // The words go on one line, where a comment would hide the rest.
        let mut list = names.clone();
        list.decor_mut().clear();
        if list.to_string().contains('#') {
            return None;
        }
        let mut words = InlineTable::new();
        for name in names.iter().filter_map(Value::as_str) {
            words.insert(name, written(ToolWord::Ask));
        }
        words.decor_mut().clone_from(names.decor());
        *tools = Item::Value(words.into());
    }
    set(tools, tool, written(word))?;
    Some(document.to_string())
}

/// `text` with a hook switched off in each table that sets it up for this project, or on in the
/// closest one: that of the deepest folder, or else the one for every project. So a hook that is
/// turned on here is turned on in no more projects than it takes.
fn with_hook(
    text: &str,
    project: ProjectFolder<'_>,
    hook: &BTreeMap<String, serde_json::Value>,
    on: bool,
) -> Option<String> {
    let mut document = document(text)?;
    let is_it = |table: InlineTable| {
        let table = HookTable::deserialize(Value::from(table).into_deserializer());
        let settings = table.map(|table| hook_settings(table, project.home));
        settings.is_ok_and(|settings| settings.is_ok_and(|settings| settings.pinned() == *hook))
    };
    let tables = project_tables(&mut document, |path| project.folder(path).is_some());
    let folders = tables.filter(|table| {
        let hooks = table.get("hooks").map(hooks_in);
        hooks.is_some_and(|hooks| hooks.into_iter().any(is_it))
    });
    let folder_of = |table: &mut Table| project.folder(table.get("path")?.as_str()?);
    // Folders that all hold the project lie in each other, so the longest is the closest.
    let closest = folders
        .filter_map(folder_of)
        .max_by_key(|folder| folder.components().count());
    if let Some(hooks) = document.get_mut("hooks")
        && (!on || closest.is_none())
    {
        switch_hook(hooks, is_it, on)?;
    }
    let is_switched = |path: &str| {
        let folder = project.folder(path);
        folder.is_some() && (!on || folder == closest)
    };
    for table in project_tables(&mut document, is_switched) {
        if let Some(hooks) = table.get_mut("hooks") {
            switch_hook(hooks, is_it, on)?;
        }
    }
    Some(document.to_string())
}

/// The tables of a list of hooks, however it is laid out.
fn hooks_in(hooks: &Item) -> Vec<InlineTable> {
    if let Some(tables) = hooks.as_array_of_tables() {
        return tables
            .iter()
            .map(|table| table.clone().into_inline_table())
            .collect();
    }
    let values = hooks.as_array().into_iter().flatten();
    values.filter_map(Value::as_inline_table).cloned().collect()
}

/// Switches the hooks of a list that `is_it` picks. One that has no `enabled` is on.
fn switch_hook(hooks: &mut Item, is_it: impl Fn(InlineTable) -> bool, on: bool) -> Option<()> {
    if let Some(tables) = hooks.as_array_of_tables_mut() {
        for table in tables.iter_mut() {
            if is_it(table.clone().into_inline_table()) && !(on && table.get("enabled").is_none()) {
                set_in_table(table, "enabled", on.into());
            }
        }
        return Some(());
    }
    for value in hooks.as_array_mut()?.iter_mut() {
        let table = value.as_inline_table_mut()?;
        if is_it(table.clone()) && !(on && table.get("enabled").is_none()) {
            set_in_braces(table, "enabled", on.into())?;
        }
    }
    Some(())
}

/// Sets a key of a table. The space and the comments around the old value stay. None when `item`
/// is no table, or when the key is new to one in braces over several lines, where a comment about
/// the last value would end up behind the new one.
fn set(item: &mut Item, key: &str, value: Value) -> Option<()> {
    if let Some(table) = item.as_inline_table_mut() {
        return set_in_braces(table, key, value);
    }
    set_in_table(item.as_table_mut()?, key, value);
    Some(())
}

fn set_in_table(table: &mut Table, key: &str, value: Value) {
    match table.get_mut(key).and_then(Item::as_value_mut) {
        Some(old) => replace(old, value),
        None => {
            table.insert(key, Item::Value(value));
        }
    }
}

fn set_in_braces(table: &mut InlineTable, key: &str, mut value: Value) -> Option<()> {
    if let Some(old) = table.get_mut(key) {
        replace(old, value);
        return Some(());
    }
    // The space around the table is no part of what is in the braces.
    let mut inside = table.clone();
    inside.decor_mut().clear();
    if inside.to_string().contains('\n') {
        return None;
    }
    // The space before the closing brace belongs after the new value.
    if let Some((_, last)) = table.iter_mut().last() {
        let end = last.decor().suffix().cloned().unwrap_or_default();
        value.decor_mut().set_prefix(" ");
        value.decor_mut().set_suffix(end);
        last.decor_mut().set_suffix("");
    }
    table.insert(key, value);
    Some(())
}

/// Puts `new` in the place of `old`, with the space and the comments around that.
fn replace(old: &mut Value, mut new: Value) {
    new.decor_mut().clone_from(old.decor());
    *old = new;
}

/// `text` with whole lines after its last one, set off by a blank line.
fn with_lines_at_the_end(text: &str, lines: &str) -> String {
    let gap = match text {
        "" => "",
        _ if text.ends_with('\n') => "\n",
        _ => "\n\n",
    };
    format!("{text}{gap}{lines}")
}

/// The `[[project]]` tables of exactly this project.
fn own_tables<'a>(
    document: &'a mut DocumentMut,
    project: ProjectFolder<'a>,
) -> impl Iterator<Item = &'a mut Table> {
    project_tables(document, move |path| project.is_at(path))
}

/// The `[[project]]` tables whose `path` is one that `wanted` picks.
fn project_tables<'a>(
    document: &'a mut DocumentMut,
    wanted: impl Fn(&str) -> bool + 'a,
) -> impl Iterator<Item = &'a mut Table> {
    document
        .get_mut("project")
        .and_then(Item::as_array_of_tables_mut)
        .into_iter()
        .flat_map(ArrayOfTables::iter_mut)
        .filter(move |table| {
            table
                .get("path")
                .and_then(Item::as_str)
                .is_some_and(&wanted)
        })
}

impl ProjectFolder<'_> {
    /// Whether a table's `path` names this project's own folder.
    fn is_at(self, path: &str) -> bool {
        self.folder(path)
            .is_some_and(|folder| folder == self.workspace)
    }

    /// The folder that a table's `path` names, where the project lies in it.
    fn folder(self, path: &str) -> Option<PathBuf> {
        applied_folder(&expand(path, self.home).ok()?, self.workspace)
    }

    /// `path` as a person would write it, or none when its name is not text.
    fn as_written(self, path: &Path) -> Option<String> {
        match self.home.and_then(|home| path.strip_prefix(home).ok()) {
            Some(below) => Some(format!("~/{}", below.to_str()?)),
            None => path.to_str().map(str::to_owned),
        }
    }

    /// The project's folder as a person would write it, or none when its name is not text.
    fn path(self) -> Option<String> {
        let home = self.home.and_then(|home| fs::canonicalize(home).ok());
        let below = home.and_then(|home| self.workspace.strip_prefix(home).ok());
        match below {
            Some(below) => Some(format!("~/{}", below.to_str()?)),
            None => self.workspace.to_str().map(str::to_owned),
        }
    }
}
