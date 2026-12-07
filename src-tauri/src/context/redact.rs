pub fn redact(input: &str) -> String {
    let mut output = String::with_capacity(input.len());
    let bytes = input.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        if let Some(length) = secret_at(bytes, index) {
            output.push_str("[redacted]");
            index += length;
            continue;
        }
        let character = input[index..].chars().next().unwrap_or('\u{FFFD}');
        output.push(character);
        index += character.len_utf8();
    }
    output
}

fn secret_at(bytes: &[u8], index: usize) -> Option<usize> {
    const MARKERS: &[&[u8]] = &[
        b"sk-",
        b"sk-ant-",
        b"ghp_",
        b"github_pat_",
        b"xoxb-",
        b"xoxp-",
        b"AKIA",
        b"Bearer ",
        b"token=",
        b"api_key=",
        b"apikey=",
    ];
    let rest = &bytes[index..];
    let marker = MARKERS.iter().find(|marker| rest.starts_with(marker))?;
    let mut length = marker.len();
    let tail = &rest[length..];
    let assignment = marker.ends_with(b" ") || marker.ends_with(b"=");
    // A key starts its own word, so `task-management_service` is not an `sk-` key.
    if !assignment && index > 0 && (bytes[index - 1].is_ascii_alphanumeric() || bytes[index - 1] == b'_') {
        return None;
    }
    if assignment {
        length += tail.iter().take_while(|byte| !byte.is_ascii_whitespace()).count();
        return (length > marker.len()).then_some(length);
    }
    let secret = tail.iter().take_while(|byte| byte.is_ascii_alphanumeric() || **byte == b'-' || **byte == b'_').count();
    (secret >= 12).then_some(length + secret)
}
