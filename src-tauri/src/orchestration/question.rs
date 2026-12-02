use super::approval::display;
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashSet};

pub(super) type Answers = BTreeMap<String, Vec<String>>;

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Question {
    id: String,
    header: String,
    prompt: String,
    options: Vec<OptionLabel>,
    multiple: bool,
    allow_text: bool,
    secret: bool,
}

impl Question {
    pub fn prompt(&self) -> &str {
        &self.prompt
    }

    pub fn is_secret(&self) -> bool {
        self.secret
    }
}

#[derive(Clone, Serialize)]
struct OptionLabel {
    label: String,
    description: String,
}

pub(super) struct Questions {
    pub prompts: Vec<Question>,
    claude_input: Option<Value>,
}

impl Questions {
    pub fn parse(data: &Value, claude: bool) -> Option<Self> {
        display(Some(data))?;
        let entries = data["questions"].as_array()?;
        if entries.is_empty() || entries.len() > 8 {
            return None;
        }
        let mut unique = HashSet::new();
        let mut prompts = Vec::new();
        for (index, entry) in entries.iter().enumerate() {
            let prompt = display(entry.get("question"))?.trim().to_owned();
            let id = if claude {
                index.to_string()
            } else {
                let id = entry["id"].as_str()?;
                if id.is_empty() || id.len() > 128 || id.chars().any(char::is_control) {
                    return None;
                }
                id.to_owned()
            };
            if !unique.insert(if claude { prompt.clone() } else { id.clone() }) {
                return None;
            }
            let options = match entry.get("options").filter(|value| !value.is_null()) {
                Some(value) => {
                    let rows = value.as_array()?;
                    if rows.len() > 12 {
                        return None;
                    }
                    let mut seen = HashSet::new();
                    let mut options = Vec::new();
                    for row in rows {
                        let label = display(row.get("label"))?;
                        if !seen.insert(label.clone()) {
                            return None;
                        }
                        options.push(OptionLabel {
                            label,
                            description: row
                                .get("description")
                                .and_then(Value::as_str)
                                .filter(|value| !value.trim().is_empty())
                                .and_then(|_| display(row.get("description")))
                                .unwrap_or_default(),
                        });
                    }
                    options
                }
                None => Vec::new(),
            };
            prompts.push(Question {
                id,
                header: entry
                    .get("header")
                    .filter(|value| value.is_string())
                    .and_then(|value| display(Some(value)))
                    .unwrap_or_default(),
                prompt,
                multiple: claude && entry["multiSelect"] == true,
                allow_text: claude || entry["isOther"] == true || options.is_empty(),
                secret: !claude && entry["isSecret"] == true,
                options,
            });
        }
        Some(Self {
            prompts,
            claude_input: claude.then(|| data.clone()),
        })
    }

    pub fn reply(&self, wire_id: &Value, answers: Answers) -> Result<Value, String> {
        if answers.len() != self.prompts.len() {
            return Err("모든 질문에 답변을 입력해 주세요.".into());
        }
        let mut output = serde_json::Map::new();
        for (index, question) in self.prompts.iter().enumerate() {
            let values = answers
                .get(&question.id)
                .ok_or("질문에 해당하는 답변이 없습니다.")?;
            let mut unique = HashSet::new();
            let max_values = if question.multiple {
                question.options.len() + 1
            } else {
                1
            };
            if values.is_empty()
                || values.len() > max_values
                || values.iter().any(|value| {
                    value.trim().is_empty()
                        || value.len() > 8_000
                        || value.contains('\0')
                        || !unique.insert(value)
                        || (!question.allow_text
                            && !question.options.iter().any(|option| option.label == *value))
                })
            {
                return Err("질문의 입력 조건에 맞는 답변을 입력해 주세요.".into());
            }
            if let Some(input) = &self.claude_input {
                let prompt = input["questions"][index]["question"]
                    .as_str()
                    .expect("validated question");
                output.insert(prompt.into(), json!(values.join(", ")));
            } else {
                output.insert(question.id.clone(), json!({"answers":values}));
            }
        }
        if let Some(mut input) = self.claude_input.clone() {
            input["answers"] = Value::Object(output);
            Ok(json!({"type":"control_response","response":{
                "subtype":"success","request_id":wire_id,"response":{"behavior":"allow","updatedInput":input}
            }}))
        } else {
            Ok(json!({"id":wire_id,"result":{"answers":output}}))
        }
    }
}
