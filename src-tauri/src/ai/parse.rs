pub fn commit_message(provider: &str, stdout: &str, last_message: Option<&str>) -> Result<String, String> {
    response(provider, stdout, last_message, 4 * 1024)
}

pub fn response(provider: &str, stdout: &str, last_message: Option<&str>, limit: usize) -> Result<String, String> {
    let raw = if provider == "codex" {
        last_message.unwrap_or("").to_owned()
    } else if provider == "claude" {
        claude_result(stdout)?
    } else {
        stdout.to_owned()
    };
    normalize_with_limit(&raw, limit)
}

fn claude_result(stdout: &str) -> Result<String, String> {
    let value: serde_json::Value = serde_json::from_str(stdout.trim()).map_err(|_| "Claude 응답에서 커밋 메시지를 찾지 못했습니다.".to_string())?;
    if value.get("is_error").and_then(|flag| flag.as_bool()) == Some(true) {
        let detail = value.get("result").and_then(|item| item.as_str()).unwrap_or("Claude가 오류를 반환했습니다.");
        return Err(detail.chars().take(300).collect());
    }
    value.get("result").and_then(|item| item.as_str()).map(str::to_owned).ok_or_else(|| "Claude 응답에서 커밋 메시지를 찾지 못했습니다.".into())
}

#[cfg(test)]
pub fn normalize(input: &str) -> Result<String, String> {
    normalize_with_limit(input, 4 * 1024)
}

fn normalize_with_limit(input: &str, limit: usize) -> Result<String, String> {
    let mut text = strip_ansi(input);
    text = text.trim().to_owned();
    if let Some(inner) = text.strip_prefix("```") {
        let inner = inner.trim_start_matches(|character: char| character.is_ascii_alphabetic());
        let inner = inner.trim_start_matches(['\n', '\r']);
        if let Some(body) = inner.strip_suffix("```") {
            text = body.trim().to_owned();
        }
    }
    text.retain(|character| character == '\n' || character == '\t' || !character.is_control());
    let text = text.trim().to_owned();
    if text.is_empty() {
        return Err("커밋 메시지를 생성하지 못했습니다.".into());
    }
    if text.len() > limit {
        return Err("생성된 메시지가 너무 깁니다.".into());
    }
    Ok(text)
}

fn strip_ansi(input: &str) -> String {
    let mut output = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(character) = chars.next() {
        if character == '\u{1b}' {
            if chars.peek() == Some(&'[') {
                chars.next();
                for next in chars.by_ref() {
                    if next.is_ascii_alphabetic() { break; }
                }
            }
            continue;
        }
        output.push(character);
    }
    output
}

pub fn classify(text: &str) -> &'static str {
    let lower = text.to_ascii_lowercase();
    if lower.contains("usage limit") || lower.contains("rate limit") || lower.contains("quota") || lower.contains("hit your limit") {
        "quota"
    } else if lower.contains("not logged") || lower.contains("please log in") || lower.contains("please login") || lower.contains("authentication") {
        "login"
    } else if lower.contains("unknown model") || lower.contains("model is not supported") || lower.contains("invalid model") {
        "model"
    } else if lower.contains("sandbox") || lower.contains("permission denied") {
        "security"
    } else {
        "unknown"
    }
}
