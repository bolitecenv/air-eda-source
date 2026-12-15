use serde::{Deserialize, Serialize};
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ProjectInfo {
    pub description: String,
    pub product_number: String,
    pub revision: String,
    pub stage: String,
    pub author: String,
    pub organization: String,
    pub tags: Vec<String>,
    pub archived: bool,
    pub thumbnail: String,
}
impl ProjectInfo {
    pub fn empty(&self) -> bool {
        self == &Self::default()
    }
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.description.chars().count() > 4000
            || self
                .description
                .chars()
                .any(|x| x.is_control() && !matches!(x, '\n' | '\r' | '\t'))
        {
            return Err("Description must be at most 4000 characters");
        }
        if !matches!(
            self.stage.as_str(),
            "" | "Prototype" | "EVT" | "DVT" | "PVT" | "MP" | "EOL"
        ) {
            return Err("Invalid development stage");
        }
        if [
            &self.product_number,
            &self.revision,
            &self.author,
            &self.organization,
        ]
        .into_iter()
        .any(|s| s.chars().count() > 120 || s.chars().any(char::is_control))
        {
            return Err("Invalid project field (max 120 characters)");
        }
        if self.tags.len() > 24
            || self.tags.iter().any(|s| {
                s.trim().is_empty() || s.chars().count() > 40 || s.chars().any(char::is_control)
            })
        {
            return Err("Use up to 24 tags of at most 40 characters");
        }
        if !self.thumbnail.is_empty()
            && (self.thumbnail.len() > 350000
                || ![
                    "data:image/png;base64,",
                    "data:image/jpeg;base64,",
                    "data:image/webp;base64,",
                ]
                .iter()
                .any(|p| {
                    self.thumbnail.strip_prefix(p).is_some_and(|v| {
                        !v.is_empty()
                            && v.bytes().all(|b| {
                                b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'=')
                            })
                    })
                }))
        {
            return Err("Invalid thumbnail");
        }
        Ok(())
    }
    // Single pass: a project name is always literal, never another template.
    pub fn expand(&self, name: &str, text: &str) -> String {
        let mut rest = text;
        let mut out = String::new();
        while let Some((before, after)) = rest.split_once("${") {
            out.push_str(before);
            let Some((key, tail)) = after.split_once('}') else {
                out.push_str("${");
                out.push_str(after);
                return out;
            };
            match key {
                "PROJECT_NAME" => out.push_str(name),
                "PRODUCT_NUMBER" => out.push_str(&self.product_number),
                "REVISION" => out.push_str(&self.revision),
                "STAGE" => out.push_str(&self.stage),
                "AUTHOR" => out.push_str(&self.author),
                "ORGANIZATION" => out.push_str(&self.organization),
                _ => {
                    out.push_str("${");
                    out.push_str(key);
                    out.push('}')
                }
            }
            rest = tail;
        }
        out.push_str(rest);
        out
    }
}
