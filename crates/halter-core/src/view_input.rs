//! What the model asks of the tool that shows it a file.

use std::fmt::Write as _;

use serde::{Deserialize, Deserializer};
use serde_json::{Value, json};

use crate::file_reader::request::Region;
use crate::tool::ToolSpec;

/// The name the model calls the tool by.
pub const VIEW: &str = "view";

/// A file to show, or a part of it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ViewInput {
    /// The file, as the model named it.
    pub(crate) path: String,
    /// The page of a PDF to show as a picture, from 1.
    #[serde(default)]
    pub(crate) page: Option<u32>,
    /// The part to show at full size.
    #[serde(default, deserialize_with = "region")]
    pub(crate) region: Option<Region>,
}

impl ViewInput {
    /// Asks for all of the file at `path`.
    pub(crate) fn whole(path: &str) -> ViewInput {
        ViewInput {
            path: path.to_owned(),
            page: None,
            region: None,
        }
    }

    /// What `input` asks for, or what is wrong with it.
    pub(crate) fn read(input: &Value) -> Result<ViewInput, String> {
        ViewInput::deserialize(input).map_err(|error| error.to_string())
    }

    /// What is shown, in words that begin a sentence.
    pub(crate) fn named(&self) -> String {
        format!("{}{}", self.path, self.part())
    }

    /// Which page or region is shown, to stand right after the file's name. Empty for all of it.
    pub(crate) fn part(&self) -> String {
        let mut part = String::new();
        if let Some(page) = self.page {
            // Writing to a String cannot fail.
            let _ = write!(part, ", page {page}");
        }
        if let Some(region) = self.region {
            let Region {
                x,
                y,
                width,
                height,
            } = region;
            let _ = write!(part, ", region {x},{y},{width},{height}");
        }
        part
    }
}

fn region<'de, D: Deserializer<'de>>(input: D) -> Result<Option<Region>, D::Error> {
    let Some(text) = Option::<String>::deserialize(input)? else {
        return Ok(None);
    };
    let numbers: Result<Vec<u32>, _> = text.split(',').map(|part| part.trim().parse()).collect();
    match numbers.as_deref() {
        Ok(&[x, y, width, height]) => Ok(Some(Region {
            x,
            y,
            width,
            height,
        })),
        Ok(_) | Err(_) => Err(serde::de::Error::custom(format!(
            "region is {text:?}, and it has to be four whole numbers, as in \"700,300,300,150\""
        ))),
    }
}

/// What the model is told of the tool.
pub(crate) fn tool_spec() -> ToolSpec {
    let mut input_schema = json!({
        "type": "object",
        "properties": {
            "path": { "type": "string", "description": "The file." },
            "page": {
                "type": "integer",
                "minimum": 1,
                "description": "One page of a PDF, sent as a picture. Without it, a PDF's text is \
                    saved to a file you can search."
            },
            "region": {
                "type": "string",
                "description": "\"x,y,width,height\", in pixels of the picture you were shown. \
                    Sends that part at full size. Use it when text is too small to read."
            }
        },
        "required": ["path"],
        "additionalProperties": false
    });
    // A request's hash covers the bytes of the specs, so their fields have one order.
    input_schema.sort_all_objects();
    ToolSpec {
        name: VIEW.to_owned(),
        description: "Look at a picture (PNG, JPEG, GIF, WebP) or a PDF.".to_owned(),
        input_schema,
    }
}
